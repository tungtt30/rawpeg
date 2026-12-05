//! Colour science helpers: physically based white balance (Planckian locus +
//! Bradford chromatic adaptation in linear sRGB) and a minimal sRGB ICC
//! profile for embedding in exported files.

pub type Mat3 = [[f32; 3]; 3];

pub const IDENTITY: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Reference temperature at which the slider is neutral.
pub const REFERENCE_KELVIN: f32 = 6500.0;
/// Tint (`-100..=100`) to Duv: ±100 → ±0.02 in CIE 1960 uv.
const DUV_PER_TINT: f32 = 0.0002;

const XYZ_TO_SRGB: Mat3 = [
    [3.240_454_2, -1.537_138_5, -0.498_531_4],
    [-0.969_266, 1.876_010_8, 0.041_556],
    [0.055_643_4, -0.204_025_9, 1.057_225_2],
];
const SRGB_TO_XYZ: Mat3 = [
    [0.412_456_4, 0.357_576_1, 0.180_437_5],
    [0.212_672_9, 0.715_152_2, 0.072_175],
    [0.019_333_9, 0.119_192, 0.950_304_1],
];
const BRADFORD: Mat3 = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];
const BRADFORD_INV: Mat3 = [
    [0.986_993, -0.147_054, 0.159_963],
    [0.432_305, 0.518_360, 0.049_291],
    [-0.008_529, 0.040_043, 0.968_487],
];

pub fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

pub fn apply(m: &Mat3, p: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2],
        m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2],
        m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2],
    ]
}

/// CIE xy chromaticity of a blackbody / daylight-like source (Kim et al.
/// cubic spline approximation, valid 1667–25000 K).
pub fn kelvin_to_xy(kelvin: f32) -> (f32, f32) {
    let t = kelvin.clamp(1667.0, 25000.0);
    let (t2, t3) = (t * t, t * t * t);
    let x = if t <= 4000.0 {
        -0.266_123_9e9 / t3 - 0.234_358_9e6 / t2 + 0.877_695_6e3 / t + 0.179_910
    } else {
        -3.025_846_9e9 / t3 + 2.107_038e6 / t2 + 0.222_634_7e3 / t + 0.240_390
    };
    let y = if t <= 2222.0 {
        -1.106_381_4 * x * x * x - 1.348_110_2 * x * x + 2.185_558_3 * x - 0.202_196_83
    } else if t <= 4000.0 {
        -0.954_947_6 * x * x * x - 1.374_185_9 * x * x + 2.091_37 * x - 0.167_488_67
    } else {
        3.081_758 * x * x * x - 5.873_387 * x * x + 3.751_129_9 * x - 0.370_014_83
    };
    (x, y)
}

fn xy_to_uv(x: f32, y: f32) -> (f32, f32) {
    let d = -2.0 * x + 12.0 * y + 3.0;
    (4.0 * x / d, 6.0 * y / d)
}

fn uv_to_xy(u: f32, v: f32) -> (f32, f32) {
    let d = 2.0 * u - 8.0 * v + 4.0;
    (3.0 * u / d, 2.0 * v / d)
}

/// Chromaticity of the illuminant described by `kelvin` and `tint`
/// (positive tint moves toward green, perpendicular to the Planckian locus).
pub fn illuminant_xy(kelvin: f32, tint: f32) -> (f32, f32) {
    let (x, y) = kelvin_to_xy(kelvin);
    if tint == 0.0 {
        return (x, y);
    }
    let (u, v) = xy_to_uv(x, y);
    let (xa, ya) = kelvin_to_xy(kelvin - 50.0);
    let (xb, yb) = kelvin_to_xy(kelvin + 50.0);
    let (ua, va) = xy_to_uv(xa, ya);
    let (ub, vb) = xy_to_uv(xb, yb);
    let (du, dv) = (ub - ua, vb - va);
    let len = (du * du + dv * dv).sqrt().max(1e-9);
    let (mut nu, mut nv) = (-dv / len, du / len);
    if nv < 0.0 {
        nu = -nu;
        nv = -nv;
    }
    let duv = tint * DUV_PER_TINT;
    uv_to_xy(u + nu * duv, v + nv * duv)
}

fn xy_to_xyz(x: f32, y: f32) -> [f32; 3] {
    [x / y, 1.0, (1.0 - x - y) / y]
}

/// Linear-sRGB matrix that re-balances an image assuming the scene was lit by
/// `kelvin`/`tint`, relative to the neutral reference. Identity at the
/// reference (6500 K, tint 0). Higher kelvin → warmer result.
pub fn white_balance_matrix(kelvin: f32, tint: f32) -> Mat3 {
    if (kelvin - REFERENCE_KELVIN).abs() < 0.5 && tint == 0.0 {
        return IDENTITY;
    }
    let (sx, sy) = illuminant_xy(kelvin, tint);
    let (dx, dy) = kelvin_to_xy(REFERENCE_KELVIN);
    let src = apply(&BRADFORD, xy_to_xyz(sx, sy));
    let dst = apply(&BRADFORD, xy_to_xyz(dx, dy));
    let scale: Mat3 = [
        [dst[0] / src[0], 0.0, 0.0],
        [0.0, dst[1] / src[1], 0.0],
        [0.0, 0.0, dst[2] / src[2]],
    ];
    let cat = mul(&BRADFORD_INV, &mul(&scale, &BRADFORD));
    let mut m = mul(&XYZ_TO_SRGB, &mul(&cat, &SRGB_TO_XYZ));
    // Keep the luminance of white constant so WB never changes exposure.
    let w = apply(&m, [1.0; 3]);
    let y = 0.2126 * w[0] + 0.7152 * w[1] + 0.0722 * w[2];
    if y > 1e-6 {
        for row in &mut m {
            for cell in row {
                *cell /= y;
            }
        }
    }
    m
}

/// Converts the slider's relative temperature into the absolute Kelvin shown to
/// the user, anchoring the neutral reference to the camera's as-shot value.
/// The shift is applied in mireds, which is how colour temperature shifts add up.
pub fn display_kelvin(slider: f32, as_shot: f32) -> f32 {
    let mired = 1e6 / as_shot + (1e6 / slider - 1e6 / REFERENCE_KELVIN);
    (1e6 / mired.max(50.0)).clamp(1500.0, 40000.0)
}

/// Inverse of [`display_kelvin`].
pub fn slider_from_display(display: f32, as_shot: f32) -> f32 {
    let mired = 1e6 / REFERENCE_KELVIN + (1e6 / display - 1e6 / as_shot);
    1e6 / mired.max(50.0)
}
// ---------------------------------------------------------------- ICC ----

fn s15f16(v: f64) -> [u8; 4] {
    ((v * 65536.0).round() as i32).to_be_bytes()
}

fn xyz_tag(x: f64, y: f64, z: f64) -> Vec<u8> {
    let mut d = b"XYZ \0\0\0\0".to_vec();
    d.extend(s15f16(x));
    d.extend(s15f16(y));
    d.extend(s15f16(z));
    d
}

fn srgb_eotf(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Builds a compact ICC v2 sRGB profile (D50-adapted primaries, 1024-point
/// tone curve).
pub fn srgb_icc_profile() -> Vec<u8> {
    let mut desc = b"desc\0\0\0\0".to_vec();
    let text = b"sRGB IEC61966-2.1\0";
    desc.extend((text.len() as u32).to_be_bytes());
    desc.extend(text);
    desc.extend([0u8; 4 + 4 + 2 + 1 + 67]);

    let mut cprt = b"text\0\0\0\0".to_vec();
    cprt.extend(b"Public Domain\0");

    let mut curv = b"curv\0\0\0\0".to_vec();
    curv.extend(1024u32.to_be_bytes());
    for i in 0..1024 {
        let y = srgb_eotf(i as f64 / 1023.0);
        curv.extend(((y * 65535.0).round() as u16).to_be_bytes());
    }

    let trc_index = 6;
    let tags: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"desc", desc),
        (b"cprt", cprt),
        (b"wtpt", xyz_tag(0.9642, 1.0, 0.8249)),
        (b"rXYZ", xyz_tag(0.436_074_7, 0.222_504_5, 0.013_932_2)),
        (b"gXYZ", xyz_tag(0.385_064_9, 0.716_878_6, 0.097_104_5)),
        (b"bXYZ", xyz_tag(0.143_080_4, 0.060_616_9, 0.714_173_3)),
        (b"rTRC", curv),
    ];
    let table_len = 4 + 12 * (tags.len() + 2);
    let mut offset = 128 + table_len;
    let mut table = ((tags.len() + 2) as u32).to_be_bytes().to_vec();
    let mut body = Vec::new();
    let mut trc_offset = (0u32, 0u32);
    for (i, (sig, data)) in tags.iter().enumerate() {
        table.extend(*sig);
        table.extend((offset as u32).to_be_bytes());
        table.extend((data.len() as u32).to_be_bytes());
        if i == trc_index {
            trc_offset = (offset as u32, data.len() as u32);
        }
        body.extend(data);
        let pad = (4 - data.len() % 4) % 4;
        body.extend(std::iter::repeat_n(0u8, pad));
        offset += data.len() + pad;
    }
    for sig in [b"gTRC", b"bTRC"] {
        table.extend(sig);
        table.extend(trc_offset.0.to_be_bytes());
        table.extend(trc_offset.1.to_be_bytes());
    }

    let total = 128 + table.len() + body.len();
    let mut header = vec![0u8; 128];
    header[0..4].copy_from_slice(&(total as u32).to_be_bytes());
    header[8..12].copy_from_slice(&0x0210_0000u32.to_be_bytes());
    header[12..16].copy_from_slice(b"mntr");
    header[16..20].copy_from_slice(b"RGB ");
    header[20..24].copy_from_slice(b"XYZ ");
    header[24..26].copy_from_slice(&2024u16.to_be_bytes());
    header[26..28].copy_from_slice(&1u16.to_be_bytes());
    header[28..30].copy_from_slice(&1u16.to_be_bytes());
    header[36..40].copy_from_slice(b"acsp");
    header[68..72].copy_from_slice(&s15f16(0.9642));
    header[72..76].copy_from_slice(&s15f16(1.0));
    header[76..80].copy_from_slice(&s15f16(0.8249));
    let mut out = header;
    out.extend(table);
    out.extend(body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_is_identity() {
        assert_eq!(white_balance_matrix(6500.0, 0.0), IDENTITY);
    }

    #[test]
    fn matrix_preserves_gray_luminance_roughly_and_rows_are_sane() {
        for k in [2500.0, 4000.0, 9000.0] {
            let m = white_balance_matrix(k, 0.0);
            let g = apply(&m, [0.5, 0.5, 0.5]);
            let y = 0.2126 * g[0] + 0.7152 * g[1] + 0.0722 * g[2];
            assert!((y - 0.5).abs() < 0.08, "k={k} y={y}");
        }
    }

    #[test]
    fn warm_and_cool_directions() {
        let warm = apply(&white_balance_matrix(10000.0, 0.0), [0.5; 3]);
        assert!(warm[0] > warm[2]);
        let cool = apply(&white_balance_matrix(3000.0, 0.0), [0.5; 3]);
        assert!(cool[2] > cool[0]);
        let magenta = apply(&white_balance_matrix(6500.0, 100.0), [0.5; 3]);
        assert!(magenta[1] < magenta[0] && magenta[1] < magenta[2]);
    }

    #[test]
    fn icc_profile_is_well_formed() {
        let p = srgb_icc_profile();
        assert_eq!(&p[36..40], b"acsp");
        assert_eq!(
            u32::from_be_bytes(p[0..4].try_into().unwrap()) as usize,
            p.len()
        );
        assert_eq!(p.len() % 4, 0);
    }
}
