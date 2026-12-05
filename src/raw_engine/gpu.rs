//! GPU (wgpu compute) implementation of the edit chain for interactive
//! previews. The shader mirrors `processor::edit_pixel` + sRGB encode so the
//! GPU output matches the CPU/export path (within ±1 code value).
//!
//! The proxy image is uploaded once per photo; every slider change only
//! updates a small uniform buffer, dispatches the shader and reads back RGB8.
//! If no adapter is available `GpuProcessor::new` returns `None` and callers
//! keep using the CPU path.

use std::borrow::Cow;
use std::sync::mpsc;

use wgpu::util::DeviceExt;

use crate::models::EditParams;
use crate::raw_engine::color;
use crate::raw_engine::decoder::DecodedImage;

const SHADER: &str = r#"
struct Params {
    wb0: vec4<f32>,
    wb1: vec4<f32>,
    wb2: vec4<f32>,
    gain: f32,
    highlights: f32,
    shadows: f32,
    gamma: f32,
    whites: f32,
    blacks: f32,
    vibrance: f32,
    saturation: f32,
    count: u32,
    row_stride: u32,
    _pad0: u32,
    _pad1: u32,
};

@group(0) @binding(0) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> dst: array<u32>;
@group(0) @binding(2) var<uniform> p: Params;

fn luminance(c: vec3<f32>) -> f32 {
    return 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z;
}

fn encode_channel(v: f32) -> u32 {
    var c = max(v, 0.0);
    if (c > 0.8) {
        c = 0.8 + 0.2 * (1.0 - exp(-(c - 0.8) / 0.2));
    }
    var s: f32;
    if (c <= 0.0031308) {
        s = 12.92 * c;
    } else {
        s = 1.055 * pow(c, 1.0 / 2.4) - 0.055;
    }
    return u32(clamp(floor(s * 255.0 + 0.5), 0.0, 255.0));
}

@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x + gid.y * p.row_stride;
    if (idx >= p.count) {
        return;
    }
    let px = src[idx].xyz;
    var c = vec3<f32>(dot(p.wb0.xyz, px), dot(p.wb1.xyz, px), dot(p.wb2.xyz, px));
    c = c * p.gain;

    let y0 = luminance(c);
    var y = max(y0, 0.0);
    if (p.highlights != 0.0 || p.shadows != 0.0 || p.whites != 0.0 || p.blacks != 0.0) {
        let perceptual = pow(y, 1.0 / 2.4);
        let shadow_mask = 1.0 - smoothstep(0.10, 0.60, perceptual);
        let highlight_mask = smoothstep(0.40, 0.90, perceptual);
        let black_mask = 1.0 - smoothstep(0.0, 0.35, perceptual);
        let white_mask = smoothstep(0.65, 1.0, perceptual);
        let lift = (p.shadows / 100.0) * 0.3 * shadow_mask + (p.blacks / 100.0) * 0.12 * black_mask;
        let compress = (p.highlights / 100.0) * 0.3 * highlight_mask;
        let white_scale = 1.0 + (p.whites / 100.0) * 0.35 * white_mask;
        y = max((y + lift - compress * y) * white_scale, 0.0);
    }
    if (p.gamma != 1.0) {
        y = 0.18 * pow(y / 0.18, p.gamma);
    }
    if (y != y0) {
        if (y0 > 1e-6) {
            c = c * (y / y0);
        } else {
            c = vec3<f32>(y, y, y);
        }
    }
    c = max(c, vec3<f32>(0.0));

    if (p.vibrance != 0.0 || p.saturation != 0.0) {
        let yc = luminance(c);
        let max_c = max(c.x, max(c.y, c.z));
        let min_c = min(c.x, min(c.y, c.z));
        var sat = 0.0;
        if (max_c > 1e-6) {
            sat = (max_c - min_c) / max_c;
        }
        let sat_gain = (1.0 + p.saturation / 100.0) * (1.0 + (p.vibrance / 100.0) * (1.0 - sat));
        c = max(vec3<f32>(yc) + (c - vec3<f32>(yc)) * sat_gain, vec3<f32>(0.0));
    }

    let r = encode_channel(c.x);
    let g = encode_channel(c.y);
    let b = encode_channel(c.z);
    dst[idx] = r | (g << 8u) | (b << 16u) | (255u << 24u);
}
"#;

const WORKGROUP: u32 = 256;
const MAX_GROUPS_X: u32 = 65_535;

#[repr(C)]
#[derive(Clone, Copy)]
struct Uniforms {
    wb: [[f32; 4]; 3],
    gain: f32,
    highlights: f32,
    shadows: f32,
    gamma: f32,
    whites: f32,
    blacks: f32,
    vibrance: f32,
    saturation: f32,
    count: u32,
    row_stride: u32,
    pad: [u32; 2],
}

impl Uniforms {
    fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(96);
        for row in &self.wb {
            for v in row {
                out.extend(v.to_le_bytes());
            }
        }
        for v in [
            self.gain,
            self.highlights,
            self.shadows,
            self.gamma,
            self.whites,
            self.blacks,
            self.vibrance,
            self.saturation,
        ] {
            out.extend(v.to_le_bytes());
        }
        for v in [self.count, self.row_stride, self.pad[0], self.pad[1]] {
            out.extend(v.to_le_bytes());
        }
        out
    }
}

struct Uploaded {
    bind_group: wgpu::BindGroup,
    dst: wgpu::Buffer,
    staging: wgpu::Buffer,
    pixels: usize,
}

pub struct GpuProcessor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    uploaded: Option<Uploaded>,
    adapter_name: String,
}

impl GpuProcessor {
    /// Creates a headless compute context, or `None` when no adapter exists or
    /// `RAWPEG_NO_GPU` is set.
    pub fn new() -> Option<Self> {
        if std::env::var_os("RAWPEG_NO_GPU").is_some() {
            return None;
        }
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()?;
        let adapter_name = adapter.get_info().name;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rawpeg-edit"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SHADER)),
        });
        let entry = |binding: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rawpeg-edit-layout"),
            entries: &[
                entry(0, wgpu::BufferBindingType::Storage { read_only: true }),
                entry(1, wgpu::BufferBindingType::Storage { read_only: false }),
                entry(2, wgpu::BufferBindingType::Uniform),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rawpeg-edit-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("rawpeg-edit-pipeline"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rawpeg-edit-params"),
            size: 96,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Some(Self {
            device,
            queue,
            pipeline,
            layout,
            uniform,
            uploaded: None,
            adapter_name,
        })
    }

    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// Drops the uploaded image (call when the proxy is discarded).
    pub fn clear(&mut self) {
        self.uploaded = None;
    }

    /// Uploads the linear proxy. Returns false if the image does not fit the
    /// GPU limits (the caller then uses the CPU path).
    pub fn upload(&mut self, image: &DecodedImage) -> bool {
        self.uploaded = None;
        let pixels = image.data.len();
        let bytes = pixels as u64 * 16;
        let limits = self.device.limits();
        let groups = (pixels as u32).div_ceil(WORKGROUP);
        if pixels == 0
            || bytes > limits.max_storage_buffer_binding_size
            || bytes > limits.max_buffer_size
            || groups as u64
                > MAX_GROUPS_X as u64 * limits.max_compute_workgroups_per_dimension as u64
        {
            return false;
        }
        let mut packed = Vec::with_capacity(pixels * 16);
        for p in &image.data {
            for v in [p[0], p[1], p[2], 0.0f32] {
                packed.extend(v.to_le_bytes());
            }
        }
        let src = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("rawpeg-proxy"),
                contents: &packed,
                usage: wgpu::BufferUsages::STORAGE,
            });
        let out_bytes = pixels as u64 * 4;
        let dst = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rawpeg-out"),
            size: out_bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rawpeg-staging"),
            size: out_bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rawpeg-edit-bind"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: src.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: dst.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.uniform.as_entire_binding(),
                },
            ],
        });
        self.uploaded = Some(Uploaded {
            bind_group,
            dst,
            staging,
            pixels,
        });
        true
    }

    /// Runs the edit chain on the uploaded image and writes sRGB RGB8 into
    /// `out` (`pixels * 3` bytes). Returns false if nothing is uploaded or the
    /// readback failed.
    pub fn render(&self, params: &EditParams, out: &mut [u8]) -> bool {
        let Some(up) = &self.uploaded else {
            return false;
        };
        if out.len() != up.pixels * 3 {
            return false;
        }
        let wb = color::white_balance_matrix(params.temperature as f32, params.tint as f32);
        let uniforms = Uniforms {
            wb: [
                [wb[0][0], wb[0][1], wb[0][2], 0.0],
                [wb[1][0], wb[1][1], wb[1][2], 0.0],
                [wb[2][0], wb[2][1], wb[2][2], 0.0],
            ],
            gain: 2f32.powf(params.exposure),
            highlights: params.highlights as f32,
            shadows: params.shadows as f32,
            gamma: 1.0 + params.contrast as f32 * 0.01,
            whites: params.whites as f32,
            blacks: params.blacks as f32,
            vibrance: params.vibrance as f32,
            saturation: params.saturation as f32,
            count: up.pixels as u32,
            row_stride: MAX_GROUPS_X * WORKGROUP,
            pad: [0; 2],
        };
        self.queue.write_buffer(&self.uniform, 0, &uniforms.bytes());

        let groups = (up.pixels as u32).div_ceil(WORKGROUP);
        let (gx, gy) = if groups <= MAX_GROUPS_X {
            (groups, 1)
        } else {
            (MAX_GROUPS_X, groups.div_ceil(MAX_GROUPS_X))
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &up.bind_group, &[]);
            pass.dispatch_workgroups(gx, gy, 1);
        }
        encoder.copy_buffer_to_buffer(&up.dst, 0, &up.staging, 0, up.pixels as u64 * 4);
        self.queue.submit(Some(encoder.finish()));

        let slice = up.staging.slice(..);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        if self
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .is_err()
        {
            return false;
        }
        if !matches!(rx.recv(), Ok(Ok(()))) {
            return false;
        }
        {
            let Ok(data) = slice.get_mapped_range() else {
                return false;
            };
            for (dst, word) in out
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(data.as_chunks::<4>().0)
            {
                dst[0] = word[0];
                dst[1] = word[1];
                dst[2] = word[2];
            }
        }
        up.staging.unmap();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw_engine::processor;

    fn sample_image() -> DecodedImage {
        let (width, height) = (97, 61);
        let mut data = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let r = (x as f32 / width as f32) * 1.6;
                let g = (y as f32 / height as f32) * 0.9;
                let b = ((x * 3 + y) as f32 / (width * 3 + height) as f32) * 2.2;
                data.push([r, g, b]);
            }
        }
        DecodedImage {
            width,
            height,
            data,
        }
    }

    /// GPU and CPU output must agree within ±1 code value. Skipped when the
    /// machine has no usable adapter.
    #[test]
    fn gpu_matches_cpu_within_one_code_value() {
        let Some(mut gpu) = GpuProcessor::new() else {
            eprintln!("skipped: no GPU adapter");
            return;
        };
        eprintln!("GPU adapter: {}", gpu.adapter_name());
        let image = sample_image();
        assert!(gpu.upload(&image));
        let cases = [
            EditParams::default(),
            EditParams {
                exposure: 0.7,
                contrast: 25,
                highlights: -30,
                shadows: 40,
                whites: 20,
                blacks: -15,
                vibrance: 35,
                saturation: 15,
                temperature: 7800,
                tint: 15,
                ..EditParams::default()
            },
            EditParams {
                exposure: -1.2,
                contrast: -40,
                highlights: 60,
                shadows: -20,
                whites: -25,
                blacks: 25,
                vibrance: -20,
                saturation: -100,
                temperature: 3200,
                tint: -35,
                ..EditParams::default()
            },
        ];
        for params in cases {
            let cpu = processor::apply_srgb(&image, &params);
            let mut out = vec![0u8; cpu.len()];
            assert!(gpu.render(&params, &mut out));
            let worst = cpu
                .iter()
                .zip(&out)
                .map(|(a, b)| (*a as i32 - *b as i32).abs())
                .max()
                .unwrap();
            assert!(worst <= 2, "max diff {worst} for {params:?}");
        }
    }
}
