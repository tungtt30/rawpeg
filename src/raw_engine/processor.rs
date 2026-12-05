//! Image processing pipeline: exposure, contrast, highlights/shadows and white
//! balance applied on linear RGB buffers.
//!
//! Fixed operation order: white balance → exposure → highlights/shadows →
//! contrast. All math runs in linear space; the buffer may exceed `1.0` after
//! edits and is only rolled off / clipped at sRGB encode time.

use std::sync::OnceLock;

use rayon::prelude::*;

use crate::models::EditParams;
use crate::raw_engine::color::{self, Mat3};
use crate::raw_engine::decoder::DecodedImage;

/// sRGB piecewise curve threshold (`12.92*c` below, `1.055*c^(1/2.4)-0.055` above).
const SRGB_CUTOFF: f32 = 0.003_130_8;
/// Start of the highlight soft shoulder, as a fraction of full scale.
const SHOULDER_START: f32 = 0.8;
/// Shoulder width that makes the knee C1-continuous with the linear segment.
const SHOULDER_WIDTH: f32 = 0.2;
/// Mid-gray anchor for the contrast S-curve.
const MID_GRAY: f32 = 0.18;
/// Below this pixel count the row-parallel path is not worth the rayon overhead.
const PARALLEL_MIN_PIXELS: usize = 16_384;
/// Pixels per rayon work unit. Large enough to amortize scheduling, small
/// enough to balance work across cores.
const PARALLEL_CHUNK_PIXELS: usize = 16_384;

/// Linear luminance (Rec. 709 weights) of one pixel.
pub fn luminance(pixel: [f32; 3]) -> f32 {
    0.2126 * pixel[0] + 0.7152 * pixel[1] + 0.0722 * pixel[2]
}

#[derive(Clone, Copy)]
struct CompiledParams {
    wb: Mat3,
    gain: f32,
    highlights: f32,
    shadows: f32,
    whites: f32,
    blacks: f32,
    gamma: f32,
    vibrance: f32,
    saturation: f32,
    has_tone_masks: bool,
    has_color: bool,
}

impl CompiledParams {
    fn from_edit(params: &EditParams) -> Self {
        Self {
            wb: white_balance_gains(params),
            gain: 2f32.powf(params.exposure),
            highlights: params.highlights as f32 / 100.0,
            shadows: params.shadows as f32 / 100.0,
            whites: params.whites as f32 / 100.0,
            blacks: params.blacks as f32 / 100.0,
            gamma: 1.0 + params.contrast as f32 * 0.01,
            vibrance: params.vibrance as f32 / 100.0,
            saturation: params.saturation as f32 / 100.0,
            has_tone_masks: params.highlights != 0
                || params.shadows != 0
                || params.whites != 0
                || params.blacks != 0,
            has_color: params.vibrance != 0 || params.saturation != 0,
        }
    }
}

/// Applies the full edit chain to a linear image, returning an edited linear
/// buffer (values may exceed `1.0`; clipping happens at encode time).
pub fn apply(image: &DecodedImage, params: &EditParams) -> Vec<[f32; 3]> {
    let compiled = CompiledParams::from_edit(params);

    image
        .data
        .par_iter()
        .map(|p| edit_pixel(*p, &compiled))
        .collect()
}

/// Applies the edit chain and encodes the result to sRGB 8-bit.
pub fn apply_srgb(image: &DecodedImage, params: &EditParams) -> Vec<u8> {
    let mut out = vec![0u8; image.data.len() * 3];
    apply_srgb_into(image, params, &mut out);
    out
}

/// Applies the edit chain and writes sRGB 8-bit bytes into `out`, without
/// allocating a full edited linear buffer.
///
/// `out.len()` must be exactly `image.data.len() * 3`. Rows are processed in
/// parallel in fixed-size chunks, which keeps peak memory close to the decoded
/// image plus the final 8-bit output.
pub fn apply_srgb_into(image: &DecodedImage, params: &EditParams, out: &mut [u8]) {
    assert_eq!(
        out.len(),
        image.data.len() * 3,
        "sRGB output buffer has the wrong length"
    );
    let compiled = CompiledParams::from_edit(params);

    if image.data.len() >= PARALLEL_MIN_PIXELS {
        out.par_chunks_mut(PARALLEL_CHUNK_PIXELS * 3)
            .zip(image.data.par_chunks(PARALLEL_CHUNK_PIXELS))
            .for_each(|(dst, src)| edit_and_encode_chunk(dst, src, &compiled));
    } else {
        edit_and_encode_chunk(out, &image.data, &compiled);
    }
}

fn edit_and_encode_chunk(out: &mut [u8], src: &[[f32; 3]], compiled: &CompiledParams) {
    debug_assert_eq!(out.len(), src.len() * 3);
    for (dst, pixel) in out.as_chunks_mut::<3>().0.iter_mut().zip(src) {
        let edited = edit_pixel(*pixel, compiled);
        dst[0] = encode_channel(edited[0]);
        dst[1] = encode_channel(edited[1]);
        dst[2] = encode_channel(edited[2]);
    }
}

/// Encodes a linear `0.0..=` buffer to sRGB 8-bit.
///
/// Values above `SHOULDER_START` pass through a soft exponential shoulder
/// (C1-continuous, asymptotic to `1.0`) so over-exposed highlights roll off
/// gradually instead of clipping at a hard threshold.
pub fn encode_srgb(data: &[[f32; 3]]) -> Vec<u8> {
    let mut out = vec![0u8; data.len() * 3];
    if data.len() >= PARALLEL_MIN_PIXELS {
        out.par_chunks_mut(PARALLEL_CHUNK_PIXELS * 3)
            .zip(data.par_chunks(PARALLEL_CHUNK_PIXELS))
            .for_each(|(dst, src)| {
                for (dst, pixel) in dst.as_chunks_mut::<3>().0.iter_mut().zip(src) {
                    dst[0] = encode_channel(pixel[0]);
                    dst[1] = encode_channel(pixel[1]);
                    dst[2] = encode_channel(pixel[2]);
                }
            });
    } else {
        for (dst, pixel) in out.as_chunks_mut::<3>().0.iter_mut().zip(data) {
            dst[0] = encode_channel(pixel[0]);
            dst[1] = encode_channel(pixel[1]);
            dst[2] = encode_channel(pixel[2]);
        }
    }
    out
}

fn edit_pixel(p: [f32; 3], params: &CompiledParams) -> [f32; 3] {
    // 1. White balance (relative to as-shot: identity at 6500K / tint 0).
    let mut c = color::apply(&params.wb, p);

    // 2. Exposure.
    let gain = params.gain;
    c[0] *= gain;
    c[1] *= gain;
    c[2] *= gain;

    // 3-4. Tone adjustments run on luminance only; the resulting luminance
    // ratio is applied to all channels so hue and chroma ratios are preserved.
    let y0 = luminance(c);
    let mut y = y0.max(0.0);
    if params.has_tone_masks {
        // Masks are evaluated in a perceptual (gamma) domain with smoothstep
        // roll-offs so they match what the eye sees as shadows / highlights.
        let perceptual = y.powf(1.0 / 2.4);
        let shadow_mask = 1.0 - smoothstep(0.10, 0.60, perceptual);
        let highlight_mask = smoothstep(0.40, 0.90, perceptual);
        let black_mask = 1.0 - smoothstep(0.0, 0.35, perceptual);
        let white_mask = smoothstep(0.65, 1.0, perceptual);

        let lift = params.shadows * 0.3 * shadow_mask + params.blacks * 0.12 * black_mask;
        let compress = params.highlights * 0.3 * highlight_mask;
        let white_scale = 1.0 + params.whites * 0.35 * white_mask;
        y = ((y + lift - compress * y) * white_scale).max(0.0);
    }
    if params.gamma != 1.0 {
        y = MID_GRAY * (y / MID_GRAY).powf(params.gamma);
    }

    if y != y0 {
        if y0 > 1e-6 {
            let ratio = y / y0;
            c = [c[0] * ratio, c[1] * ratio, c[2] * ratio];
        } else {
            c = [y, y, y];
        }
    }
    c = [c[0].max(0.0), c[1].max(0.0), c[2].max(0.0)];

    // 5. Vibrance & Saturation (luminance-preserving chroma scaling).
    if params.has_color {
        let yc = luminance(c);
        let max_c = c[0].max(c[1]).max(c[2]);
        let min_c = c[0].min(c[1]).min(c[2]);
        let sat = if max_c > 1e-6 {
            (max_c - min_c) / max_c
        } else {
            0.0
        };
        let sat_gain = (1.0 + params.saturation) * (1.0 + params.vibrance * (1.0 - sat));
        c = [
            (yc + (c[0] - yc) * sat_gain).max(0.0),
            (yc + (c[1] - yc) * sat_gain).max(0.0),
            (yc + (c[2] - yc) * sat_gain).max(0.0),
        ];
    }

    c
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Per-channel linear gains from temperature/tint (relative to as-shot).
///
/// Warmer temperature (above 6500K) raises red and lowers blue; positive tint
/// shifts toward magenta (red/blue up, green down).
fn white_balance_gains(params: &EditParams) -> Mat3 {
    color::white_balance_matrix(params.temperature as f32, params.tint as f32)
}

const SRGB_LUT_SIZE: usize = 4096;
const SRGB_LUT_MAX: f32 = 2.5;

fn encode_channel_exact(c: f32) -> u8 {
    let c = c.max(0.0);
    let c = if c <= SHOULDER_START {
        c
    } else {
        SHOULDER_START + SHOULDER_WIDTH * (1.0 - (-(c - SHOULDER_START) / SHOULDER_WIDTH).exp())
    };
    let srgb = if c <= SRGB_CUTOFF {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (srgb * 255.0).round().clamp(0.0, 255.0) as u8
}

fn srgb_lut() -> &'static [u8; SRGB_LUT_SIZE + 1] {
    static LUT: OnceLock<[u8; SRGB_LUT_SIZE + 1]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0u8; SRGB_LUT_SIZE + 1];
        for (i, slot) in table.iter_mut().enumerate() {
            let t = i as f32 / SRGB_LUT_SIZE as f32;
            let c = t * t * SRGB_LUT_MAX;
            *slot = encode_channel_exact(c);
        }
        table
    })
}

#[inline]
fn encode_channel(c: f32) -> u8 {
    if c <= 0.0 {
        return 0;
    }
    if c >= SRGB_LUT_MAX {
        return 255;
    }
    let idx = ((c * (1.0 / SRGB_LUT_MAX)).sqrt() * SRGB_LUT_SIZE as f32 + 0.5) as usize;
    srgb_lut()[idx.min(SRGB_LUT_SIZE)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(pixels: Vec<[f32; 3]>) -> DecodedImage {
        DecodedImage {
            width: pixels.len(),
            height: 1,
            data: pixels,
        }
    }

    fn neutral() -> EditParams {
        EditParams::default()
    }

    #[test]
    fn neutral_params_are_identity() {
        let buffer = vec![[0.0, 0.1, 0.2], [0.18, 0.5, 0.9], [1.0, 2.0, 4.0]];
        let image = img(buffer.clone());
        assert_eq!(apply(&image, &neutral()), buffer);
    }

    #[test]
    fn exposure_doubles_and_halves_linear_values() {
        let image = img(vec![[0.25, 0.5, 0.75]]);
        let plus = apply(
            &image,
            &EditParams {
                exposure: 1.0,
                ..neutral()
            },
        );
        assert_eq!(plus[0], [0.5, 1.0, 1.5]);
        let minus = apply(
            &image,
            &EditParams {
                exposure: -1.0,
                ..neutral()
            },
        );
        assert_eq!(minus[0], [0.125, 0.25, 0.375]);
    }

    #[test]
    fn contrast_spreads_values_around_mid_gray() {
        let image = img(vec![[0.05; 3], [0.18; 3], [0.5; 3]]);
        let high = apply(
            &image,
            &EditParams {
                contrast: 50,
                ..neutral()
            },
        );
        assert!(high[0][0] < 0.05, "darks get darker");
        assert!(
            (high[1][1] - 0.18).abs() < 1e-5,
            "mid-gray is a fixed point"
        );
        assert!(high[2][2] > 0.5, "brights get brighter");
        let low = apply(
            &image,
            &EditParams {
                contrast: -50,
                ..neutral()
            },
        );
        assert!(low[0][0] > 0.05, "darks get lighter");
        assert!(low[2][2] < 0.5, "brights get darker");
    }

    #[test]
    fn tone_changes_preserve_chroma_ratios() {
        let image = img(vec![[0.4, 0.2, 0.1]]);
        let out = apply(
            &image,
            &EditParams {
                contrast: 40,
                shadows: 50,
                highlights: 30,
                ..neutral()
            },
        );
        let (a, b) = (image.data[0], out[0]);
        assert!(((a[0] / a[1]) - (b[0] / b[1])).abs() < 1e-4);
        assert!(((a[1] / a[2]) - (b[1] / b[2])).abs() < 1e-4);
    }

    #[test]
    fn highlights_and_shadows_only_touch_their_masked_region() {
        let image = img(vec![[0.02, 0.02, 0.02], [0.9, 0.9, 0.9]]);
        let lifted = apply(
            &image,
            &EditParams {
                shadows: 100,
                ..neutral()
            },
        );
        assert!(lifted[0][0] > 0.02, "shadows lifted");
        assert_eq!(lifted[1], [0.9, 0.9, 0.9], "highlights untouched");
        let compressed = apply(
            &image,
            &EditParams {
                highlights: 100,
                ..neutral()
            },
        );
        assert_eq!(compressed[0], [0.02, 0.02, 0.02], "shadows untouched");
        assert!(compressed[1][0] < 0.9, "highlights compressed");
    }

    #[test]
    fn highlights_and_shadows_are_symmetric_for_negative_values() {
        let image = img(vec![[0.02, 0.02, 0.02], [0.9, 0.9, 0.9]]);
        let dark = apply(
            &image,
            &EditParams {
                shadows: -100,
                ..neutral()
            },
        );
        assert_eq!(dark[0], [0.0, 0.0, 0.0], "negative shadows crush to zero");
        let bright = apply(
            &image,
            &EditParams {
                highlights: -100,
                ..neutral()
            },
        );
        assert!(bright[1][0] > 0.9, "negative highlights brighten");
    }

    #[test]
    fn white_balance_direction_follows_temperature_and_tint() {
        let image = img(vec![[0.5, 0.5, 0.5]]);
        let warm = apply(
            &image,
            &EditParams {
                temperature: 10000,
                ..neutral()
            },
        );
        assert!(
            warm[0][0] > 0.5 && warm[0][2] < 0.5,
            "warm: red up, blue down"
        );
        let cool = apply(
            &image,
            &EditParams {
                temperature: 2000,
                ..neutral()
            },
        );
        assert!(
            cool[0][2] > 0.5 && cool[0][0] < 0.5,
            "cool: blue up, red down"
        );
        let magenta = apply(
            &image,
            &EditParams {
                tint: 100,
                ..neutral()
            },
        );
        assert!(
            magenta[0][0] > 0.5 && magenta[0][1] < 0.5,
            "positive tint: magenta shift"
        );
        assert_eq!(apply(&image, &neutral())[0], [0.5, 0.5, 0.5]);
    }

    #[test]
    fn encode_srgb_endpoints_and_monotonicity() {
        assert_eq!(encode_srgb(&[[0.0, 0.0, 0.0]])[0], 0);
        assert_eq!(encode_srgb(&[[100.0, 100.0, 100.0]])[0], 255);
        let mut prev = 0u8;
        let mut c = 0.0;
        while c <= 3.0 {
            let v = encode_srgb(&[[c, 0.0, 0.0]])[0];
            assert!(v >= prev, "non-decreasing at c={c}");
            prev = v;
            c += 0.01;
        }
    }

    #[test]
    fn encode_srgb_soft_shoulder_rolls_off_gradually() {
        let full = encode_srgb(&[[1.0, 0.0, 0.0]])[0];
        assert!(
            (240..255).contains(&full),
            "full-scale passes through the shoulder, got {full}"
        );
        assert!(
            encode_srgb(&[[2.0, 0.0, 0.0]])[0] >= full,
            "shoulder is monotonic beyond 1.0"
        );
        let at_knee = encode_srgb(&[[0.8, 0.0, 0.0]])[0];
        let just_below = encode_srgb(&[[0.7999, 0.0, 0.0]])[0];
        let just_above = encode_srgb(&[[0.8001, 0.0, 0.0]])[0];
        assert!((at_knee - just_below) <= 2 && (just_above - at_knee) <= 2);
    }

    #[test]
    fn apply_srgb_outputs_valid_bytes() {
        let image = img(vec![[0.0, 0.18, 1.0], [2.0, 0.5, 0.01]]);
        let out = apply_srgb(
            &image,
            &EditParams {
                exposure: 0.5,
                ..neutral()
            },
        );
        assert_eq!(out.len(), 6);
    }

    #[test]
    fn chunked_apply_matches_apply_then_encode_on_large_buffer() {
        let width = 200;
        let height = 200;
        let mut data = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let r = (x as f32 / width as f32) * 1.5;
                let g = (y as f32 / height as f32) * 0.8;
                let b = ((x + y) as f32 / (width + height) as f32) * 2.0;
                data.push([r, g, b]);
            }
        }
        let image = DecodedImage {
            width,
            height,
            data,
        };
        let params = EditParams {
            exposure: 0.4,
            contrast: 25,
            highlights: -15,
            shadows: 10,
            temperature: 7200,
            tint: -5,
            ..neutral()
        };

        let expected = encode_srgb(&apply(&image, &params));
        let mut actual = vec![0u8; image.data.len() * 3];
        apply_srgb_into(&image, &params, &mut actual);

        assert_eq!(actual, expected);
        assert_eq!(actual, apply_srgb(&image, &params));
        assert!(actual.len() >= PARALLEL_MIN_PIXELS * 3);
    }

    #[test]
    fn saturation_minus_100_produces_monochrome_preserving_luminance() {
        let pixel = [0.6, 0.2, 0.1];
        let image = img(vec![pixel]);
        let out = apply(
            &image,
            &EditParams {
                saturation: -100,
                ..neutral()
            },
        );
        let y = luminance(pixel);
        assert!((out[0][0] - y).abs() < 1e-5);
        assert!((out[0][1] - y).abs() < 1e-5);
        assert!((out[0][2] - y).abs() < 1e-5);
    }

    #[test]
    fn vibrance_boosts_muted_colors_more_than_saturated() {
        let muted = [0.35, 0.30, 0.28];
        let vivid = [0.80, 0.10, 0.10];
        let image = img(vec![muted, vivid]);
        let out = apply(
            &image,
            &EditParams {
                vibrance: 80,
                ..neutral()
            },
        );
        let spread = |p: [f32; 3]| p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]);
        let muted_gain = spread(out[0]) / spread(muted);
        let vivid_gain = spread(out[1]) / spread(vivid);
        assert!(
            muted_gain > vivid_gain,
            "muted {muted_gain} vs vivid {vivid_gain}"
        );
    }

    #[test]
    fn whites_and_blacks_adjust_endpoints() {
        let image = img(vec![[0.01; 3], [0.85; 3]]);
        let lifted = apply(
            &image,
            &EditParams {
                blacks: 50,
                whites: 50,
                ..neutral()
            },
        );
        assert!(lifted[0][0] > 0.01);
        assert!(lifted[1][0] > 0.85);
    }

    #[test]
    fn encode_lut_matches_exact_within_one_code_value() {
        for i in 0..=4000 {
            let c = i as f32 * 0.001;
            let fast = encode_channel(c) as i32;
            let exact = encode_channel_exact(c) as i32;
            assert!(
                (fast - exact).abs() <= 1,
                "LUT mismatch at c={c}: fast={fast} exact={exact}"
            );
        }
    }

    #[test]
    #[should_panic(expected = "wrong length")]
    fn apply_srgb_into_rejects_wrong_buffer_size() {
        let image = img(vec![[0.1, 0.2, 0.3]]);
        let mut out = vec![0u8; 2];
        apply_srgb_into(&image, &neutral(), &mut out);
    }
}
