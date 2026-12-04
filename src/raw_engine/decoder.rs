use std::io::BufReader;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use exif::{In, Reader, Tag, Value};
use imagepipe::Pipeline;
use rayon::prelude::*;

use crate::models::ExifSummary;

/// File extensions accepted by the raw engine (case-insensitive).
pub const RAW_EXTENSIONS: &[&str] = &[
    "3fr", "ari", "arw", "cr2", "cr3", "dcr", "dng", "erf", "iiq", "kdc", "mef", "mos", "mrw",
    "nef", "nrw", "orf", "pef", "raf", "raw", "rw2", "srw", "x3f",
];

/// A decoded image stored as linear RGB.
///
/// All edit operations (exposure, contrast, white balance, ...) run on this
/// buffer, in linear light space, before an sRGB gamma encoding is applied at
/// the end for display or export.
#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: usize,
    pub height: usize,
    /// Row-major pixels, each channel normalized to `0.0..=1.0`.
    pub data: Vec<[f32; 3]>,
}

/// Why a raw file cannot be processed by the bundled library, classified so
/// the UI can show a precise reason instead of a generic decode error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeStatus {
    /// The file decodes fine.
    Supported,
    /// The camera model is missing from the library's camera table (rawloader
    /// 0.37.2 only covers bodies up to ~2019).
    UnsupportedCamera(String),
    /// The file format/compression is not supported (e.g. phone DNGs that
    /// make the decoder panic).
    UnsupportedFormat(String),
    /// Any other failure (I/O, corrupt file).
    Error(String),
}

impl DecodeStatus {
    /// True when the file cannot be decoded at all.
    pub fn is_unsupported(&self) -> bool {
        !matches!(self, DecodeStatus::Supported)
    }
}

/// Cheaply probes whether `path` can be decoded without decoding pixel data.
///
/// Uses rawloader's dummy decode (metadata-only) so unsupported cameras are
/// detected at import time and can be flagged / skipped gracefully.
pub fn probe_support(path: &Path) -> DecodeStatus {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) => return DecodeStatus::Error(format!("open: {e}")),
    };
    let mut reader = BufReader::new(file);
    // rawler first (covers newer cameras); then the legacy rawloader table.
    if let Ok(source) = rawler::rawsource::RawSource::new(path)
        && rawler::decode_dummy(&source).is_ok()
    {
        return DecodeStatus::Supported;
    }
    match rawloader::decode_dummy(&mut reader) {
        Ok(_) => DecodeStatus::Supported,
        Err(e) => classify_rawloader_error(&e.to_string()),
    }
}

/// Maps a rawloader error message to a [`DecodeStatus`].
fn classify_rawloader_error(msg: &str) -> DecodeStatus {
    if msg.contains("Couldn't find camera") {
        DecodeStatus::UnsupportedCamera(msg.to_string())
    } else if msg.contains("Caught a panic")
        || msg.contains("Couldn't find a decoder")
        || msg.contains("Don't know how to decode")
    {
        DecodeStatus::UnsupportedFormat(msg.to_string())
    } else {
        DecodeStatus::Error(msg.to_string())
    }
}

/// Returns true when the file path has a raw extension.
pub fn is_raw_path(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext {
        Some(ext) => RAW_EXTENSIONS.iter().any(|candidate| *candidate == ext),
        None => false,
    }
}

/// Scans a directory (non-recursive) and returns the sorted list of raw files.
pub fn scan_directory(dir: &Path) -> Result<Vec<PathBuf>> {
    let entries = std::fs::read_dir(dir)
        .with_context(|| format!("failed to read directory '{}'", dir.display()))?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() && is_raw_path(&path) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// Decodes the full-resolution image into linear RGB (base tone curve disabled).
pub fn decode_linear(path: &Path) -> Result<DecodedImage> {
    decode_linear_scaled(path, 0)
}

/// Decodes the image into linear RGB, constraining the longer side to `max_dim`
/// pixels (0 means full resolution). The camera base tone curve is disabled so
/// highlight detail stays in the linear range for later editing.
///
/// Note: imagepipe's built-in demosaic is a coarse fast path (neighbor
/// averaging, no AHD/DCB). For previews and interactive editing this is fine;
/// the Milestone 4 exporter should evaluate a proper demosaic on the raw CFA
/// data for maximum export quality.
pub fn decode_linear_scaled(path: &Path, max_dim: usize) -> Result<DecodedImage> {
    // Preferred path: rawler (newer camera database, PPG demosaic, camera
    // colour matrix → linear sRGB). Falls back to imagepipe when rawler cannot
    // handle the file.
    match decode_linear_rawler(path, max_dim) {
        Ok(image) => return Ok(image),
        Err(e) => log::debug!("rawler failed for '{}': {e}; using imagepipe", path.display()),
    }
    decode_linear_imagepipe(path, max_dim)
}

/// Decodes with rawler into linear sRGB (D65). Values are not clipped above 1.0.
pub fn decode_linear_rawler(path: &Path, max_dim: usize) -> Result<DecodedImage> {
    use rawler::imgop::develop::{ProcessingStep, RawDevelop};

    let path = path.to_path_buf();
    let result = std::panic::catch_unwind(move || -> Result<DecodedImage> {
        let raw = rawler::decode_file(&path)
            .map_err(|e| anyhow!("rawler decode '{}': {e}", path.display()))?;
        let develop = RawDevelop::new_with(&[
            ProcessingStep::Rescale,
            ProcessingStep::Demosaic,
            ProcessingStep::FujiRotate,
            ProcessingStep::CropActiveArea,
            ProcessingStep::WhiteBalance,
            ProcessingStep::Calibrate,
            ProcessingStep::CropDefault,
        ]);
        let rgb = match develop
            .develop_intermediate(&raw)
            .map_err(|e| anyhow!("rawler develop '{}': {e}", path.display()))?
        {
            rawler::imgop::develop::Intermediate::ThreeColor(rgb) => rgb,
            _ => return Err(anyhow!("rawler produced a non-RGB image")),
        };
        let (width, height) = (rgb.width, rgb.height);
        if width == 0 || height == 0 || rgb.data.len() != width * height {
            return Err(anyhow!("rawler returned an invalid buffer"));
        }
        let data: Vec<[f32; 3]> = rgb
            .data
            .into_par_iter()
            .map(|p| [p[0].max(0.0), p[1].max(0.0), p[2].max(0.0)])
            .collect();
        Ok(box_downscale(
            DecodedImage {
                width,
                height,
                data,
            },
            max_dim,
        ))
    });
    match result {
        Ok(r) => r,
        Err(_) => Err(anyhow!("rawler panicked")),
    }
}

/// Integer-factor box downscale so the longer side is `<= max_dim` (0 = keep).
/// Averaging happens in linear light.
pub fn box_downscale(image: DecodedImage, max_dim: usize) -> DecodedImage {
    let longest = image.width.max(image.height);
    if max_dim == 0 || longest <= max_dim {
        return image;
    }
    let f = longest.div_ceil(max_dim);
    let (nw, nh) = (image.width / f, image.height / f);
    if nw == 0 || nh == 0 {
        return image;
    }
    let src = &image.data;
    let w = image.width;
    let mut data = vec![[0.0f32; 3]; nw * nh];
    data.par_chunks_mut(nw).enumerate().for_each(|(y, row)| {
        for (x, out) in row.iter_mut().enumerate() {
            let mut acc = [0.0f32; 3];
            for dy in 0..f {
                let base = (y * f + dy) * w + x * f;
                for p in &src[base..base + f] {
                    acc[0] += p[0];
                    acc[1] += p[1];
                    acc[2] += p[2];
                }
            }
            let n = (f * f) as f32;
            *out = [acc[0] / n, acc[1] / n, acc[2] / n];
        }
    });
    DecodedImage {
        width: nw,
        height: nh,
        data,
    }
}

fn decode_linear_imagepipe(path: &Path, max_dim: usize) -> Result<DecodedImage> {
    let mut pipeline = new_pipeline(path, max_dim)?;
    pipeline.ops.basecurve.points = vec![];
    pipeline.ops.basecurve.exposure = 0.0;
    pipeline.globals.settings.linear = true;

    // Read imagepipe's linear f32 buffer directly instead of going through the
    // 16-bit output path, which quantizes and then converts serially. The
    // returned buffer has `colors` channels per pixel (4 for RAW pipelines).
    let buffer = pipeline.run(None);
    let colors = buffer.colors;
    if !matches!(colors, 3 | 4) {
        return Err(anyhow!(
            "imagepipe returned {colors} channels for '{}'",
            path.display()
        ));
    }
    let expected = buffer
        .width
        .checked_mul(buffer.height)
        .and_then(|pixels| pixels.checked_mul(colors))
        .ok_or_else(|| anyhow!("decoded image dimensions overflow"))?;
    if buffer.data.len() != expected {
        return Err(anyhow!(
            "imagepipe returned {} values for {}x{}x{} image",
            buffer.data.len(),
            buffer.width,
            buffer.height,
            colors
        ));
    }

    let data = if buffer.data.len() >= 16_384 * 4 {
        buffer
            .data
            .par_chunks_exact(colors)
            .map(|p| {
                [
                    p[0].max(0.0),
                    p[1].max(0.0),
                    p[2].max(0.0),
                ]
            })
            .collect()
    } else {
        buffer
            .data
            .chunks_exact(colors)
            .map(|p| {
                [
                    p[0].max(0.0),
                    p[1].max(0.0),
                    p[2].max(0.0),
                ]
            })
            .collect()
    };
    Ok(DecodedImage {
        width: buffer.width,
        height: buffer.height,
        data,
    })
}

/// Estimates the as-shot correlated colour temperature (K) from the camera's
/// white-balance multipliers and colour matrix (McCamy approximation).
/// Results are cached per path.
pub fn as_shot_kelvin(path: &Path) -> Option<f32> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Option<f32>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = cache.lock().ok()?.get(path) {
        return *hit;
    }
    let value = std::panic::catch_unwind(|| compute_as_shot_kelvin(path))
        .ok()
        .flatten();
    if let Ok(mut map) = cache.lock() {
        map.insert(path.to_path_buf(), value);
    }
    value
}

fn compute_as_shot_kelvin(path: &Path) -> Option<f32> {
    let source = rawler::rawsource::RawSource::new(path).ok()?;
    let raw = rawler::decode_dummy(&source).ok()?;
    let wb = raw.wb_coeffs;
    if !wb[..3].iter().all(|v| v.is_finite() && *v > 0.0) {
        return None;
    }
    let m = raw.cam_to_xyz();
    let neutral = [1.0 / wb[0], 1.0 / wb[1], 1.0 / wb[2]];
    let xyz: Vec<f32> = m
        .iter()
        .map(|row| row[0] * neutral[0] + row[1] * neutral[1] + row[2] * neutral[2])
        .collect();
    let sum = xyz[0] + xyz[1] + xyz[2];
    if !sum.is_finite() || sum <= 0.0 {
        return None;
    }
    let (x, y) = (xyz[0] / sum, xyz[1] / sum);
    let n = (x - 0.3320) / (0.1858 - y);
    let cct = 449.0 * n.powi(3) + 3525.0 * n * n + 6823.3 * n + 5520.33;
    cct.is_finite().then_some(cct.clamp(2000.0, 12000.0))
}
/// Decodes a small sRGB 8-bit preview (embedded preview via the pipeline at a
/// reduced demosaic size). Returns `(width, height, rgb8 data)`.
pub fn decode_thumbnail_srgb(path: &Path, max_dim: u32) -> Result<(u32, u32, Vec<u8>)> {
    let mut pipeline = new_pipeline(path, max_dim as usize)?;
    let img = pipeline
        .output_8bit(None)
        .map_err(|e| anyhow!("imagepipe failed to process '{}': {}", path.display(), e))?;
    Ok((img.width as u32, img.height as u32, img.data))
}

/// Reads a short EXIF summary from the file (used by the top bar).
pub fn extract_exif_summary(path: &Path) -> Result<ExifSummary> {
    let file = std::fs::File::open(path)
        .with_context(|| format!("failed to open '{}'", path.display()))?;
    let exif = Reader::new()
        .read_from_container(&mut BufReader::new(file))
        .with_context(|| format!("failed to parse EXIF from '{}'", path.display()))?;

    let get = |tag: Tag| -> Option<String> {
        exif.get_field(tag, In::PRIMARY).map(|f| match &f.value {
            Value::Ascii(parts) => parts
                .first()
                .map(|s| {
                    String::from_utf8_lossy(s)
                        .trim_matches('\0')
                        .trim()
                        .to_string()
                })
                .unwrap_or_default(),
            _ => f.display_value().to_string(),
        })
    };

    Ok(ExifSummary {
        model: get(Tag::Model),
        iso: get(Tag::PhotographicSensitivity),
        aperture: get(Tag::FNumber),
        shutter: get(Tag::ExposureTime),
        focal_length: get(Tag::FocalLength),
    })
}

fn new_pipeline(path: &Path, max_dim: usize) -> Result<Pipeline> {
    let mut pipeline = Pipeline::new_from_file(path)
        .map_err(|e| anyhow!("imagepipe failed to decode '{}': {}", path.display(), e))?;
    pipeline.globals.settings.maxwidth = max_dim;
    pipeline.globals.settings.maxheight = max_dim;
    Ok(pipeline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifier_recognizes_unsupported_camera() {
        let status =
            classify_rawloader_error("Couldn't find camera \"SONY\" \"ILCE-7M4\" mode \"\"");
        assert_eq!(
            status,
            DecodeStatus::UnsupportedCamera(
                "Couldn't find camera \"SONY\" \"ILCE-7M4\" mode \"\"".to_string()
            )
        );
        assert!(status.is_unsupported());
    }

    #[test]
    fn classifier_recognizes_decoder_panic_and_unknown_format() {
        assert_eq!(
            classify_rawloader_error("Caught a panic while decoding"),
            DecodeStatus::UnsupportedFormat("Caught a panic while decoding".to_string())
        );
        assert_eq!(
            classify_rawloader_error("Don't know how to decode image"),
            DecodeStatus::UnsupportedFormat("Don't know how to decode image".to_string())
        );
    }

    #[test]
    fn classifier_defaults_unknown_errors_to_generic() {
        assert_eq!(
            classify_rawloader_error("some io error"),
            DecodeStatus::Error("some io error".to_string())
        );
    }

    #[test]
    fn probe_support_reports_unsupported_camera_for_newer_sony() {
        let dir = std::env::var("RAW_DIR").unwrap_or_else(|_| "rawimage".to_string());
        let path = Path::new(&dir).join("DSC00085.ARW");
        if !path.exists() {
            eprintln!("skipped: {} not present", path.display());
            return;
        }
        let status = probe_support(&path);
        assert!(
            matches!(status, DecodeStatus::UnsupportedCamera(_)),
            "expected UnsupportedCamera, got {status:?}"
        );
    }
}
