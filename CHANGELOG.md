# Changelog

All notable changes to rawpeg are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-05

First public release.

### Added
- Batch-first darkroom UI with Library/Develop modes, filmstrip, virtualized
  grid, filters, bulk selection and keyboard shortcuts.
- RAW decoding via `imagepipe`/`rawler` with a linear f32 edit pipeline
  (white balance, exposure, highlights/shadows, whites/blacks, contrast,
  vibrance, saturation, auto tone).
- GPU-accelerated interactive previews via `wgpu` compute, with a CPU fallback
  when no adapter is available.
- Batch export to JPEG (quality 98, 4:4:4), PNG and TIFF, with long-edge resize,
  EXIF copy, overwrite/skip, progress and cancel.
- Multi-core export using `rayon`, configurable thread count and parallel photo
  concurrency.
- Windows x64 and macOS universal app bundles with embedded icons.
- GitHub Actions CI and tag-driven releases (`v*`) publishing both bundles plus
  `SHA256SUMS.txt`.

### Known limitations
- macOS and Windows builds are unsigned; expect Gatekeeper/SmartScreen warnings.
- TIFF export does not embed EXIF; PNG/TIFF output is 8-bit only.
- High-quality demosaic (AHD/DCB) and camera support past ~2019 are not yet
  implemented.
