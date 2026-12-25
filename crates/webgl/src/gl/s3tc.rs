//! Texturas S3TC (`WEBGL_compressed_texture_s3tc` y su variante sRGB): medidas validas y
//! descompresion de los bloques a RGBA de 8 bits, que es como se guardan en la GPU.

use super::consts::*;
use super::formats::Storage;

/// Formatos de `WEBGL_compressed_texture_s3tc`.
pub const FORMATS: [u32; 4] = [COMPRESSED_RGB_S3TC_DXT1_EXT, COMPRESSED_RGBA_S3TC_DXT1_EXT, COMPRESSED_RGBA_S3TC_DXT3_EXT, COMPRESSED_RGBA_S3TC_DXT5_EXT];
/// Formatos de `WEBGL_compressed_texture_s3tc_srgb`.
pub const SRGB_FORMATS: [u32; 4] =
    [COMPRESSED_SRGB_S3TC_DXT1_EXT, COMPRESSED_SRGB_ALPHA_S3TC_DXT1_EXT, COMPRESSED_SRGB_ALPHA_S3TC_DXT3_EXT, COMPRESSED_SRGB_ALPHA_S3TC_DXT5_EXT];

pub fn is_s3tc(format: u32) -> bool {
    FORMATS.contains(&format) || SRGB_FORMATS.contains(&format)
}

/// Como se guarda en la GPU una vez descomprimida.
pub fn storage(format: u32) -> Storage {
    if SRGB_FORMATS.contains(&format) { Storage::Srgb8A8 } else { Storage::Rgba8 }
}

/// Bytes de un bloque de 4x4.
fn block_bytes(format: u32) -> usize {
    match format {
        COMPRESSED_RGB_S3TC_DXT1_EXT | COMPRESSED_RGBA_S3TC_DXT1_EXT | COMPRESSED_SRGB_S3TC_DXT1_EXT | COMPRESSED_SRGB_ALPHA_S3TC_DXT1_EXT => 8,
        _ => 16,
    }
}

/// Bytes de una imagen de `w` x `h` (los bloques del borde van enteros).
pub fn image_bytes(format: u32, w: u32, h: u32) -> usize {
    (w as usize).div_ceil(4) * (h as usize).div_ceil(4) * block_bytes(format)
}

/// Medidas que admite un nivel entero: multiplos de 4 y, bajo el nivel 0, tambien 0, 1 o 2.
pub fn valid_size(level: u32, w: u32, h: u32) -> bool {
    let ok = |v: u32| v.is_multiple_of(4) || (level > 0 && v <= 2);
    ok(w) && ok(h)
}

fn rgb565(c: u16) -> [u8; 3] {
    let (r, g, b) = ((c >> 11) as u8, ((c >> 5) & 63) as u8, (c & 31) as u8);
    [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]
}

/// Los 16 colores de un bloque de color. Con `four`, o si el primer color es mayor, son cuatro
/// escalones; si no, tres y negro, que es transparente si `punch`.
fn color_block(b: &[u8], four: bool, punch: bool) -> [[u8; 4]; 16] {
    let (c0, c1) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
    let (a, z) = (rgb565(c0), rgb565(c1));
    let mix = |wa: u32, wz: u32| {
        let v = [0, 1, 2].map(|k| ((u32::from(a[k]) * wa + u32::from(z[k]) * wz) / (wa + wz)) as u8);
        [v[0], v[1], v[2], 255]
    };
    let table =
        if four || c0 > c1 { [mix(1, 0), mix(0, 1), mix(2, 1), mix(1, 2)] } else { [mix(1, 0), mix(0, 1), mix(1, 1), [0, 0, 0, if punch { 0 } else { 255 }]] };
    let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    std::array::from_fn(|i| table[((bits >> (2 * i)) & 3) as usize])
}

/// Los 16 alfas de un bloque DXT5: dos extremos y seis indices de 3 bits.
fn alpha_block(b: &[u8]) -> [u8; 16] {
    let (a, z) = (u32::from(b[0]), u32::from(b[1]));
    let table: [u32; 8] = std::array::from_fn(|i| {
        let i = i as u32;
        match i {
            0 => a,
            1 => z,
            _ if a > z => ((8 - i) * a + (i - 1) * z) / 7,
            6 => 0,
            7 => 255,
            _ => ((6 - i) * a + (i - 1) * z) / 5,
        }
    });
    let bits = u64::from_le_bytes([b[2], b[3], b[4], b[5], b[6], b[7], 0, 0]);
    std::array::from_fn(|i| table[((bits >> (3 * i)) & 7) as usize] as u8)
}

/// RGBA de 8 bits de una imagen de `w` x `h`; lo que falte en `data` queda transparente.
pub fn decode(format: u32, w: u32, h: u32, data: &[u8]) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let mut out = vec![0u8; w * h * 4];
    let n = block_bytes(format);
    let punch = matches!(format, COMPRESSED_RGBA_S3TC_DXT1_EXT | COMPRESSED_SRGB_ALPHA_S3TC_DXT1_EXT);
    for (i, b) in data.chunks_exact(n).enumerate() {
        let (bx, by) = (i % w.div_ceil(4).max(1) * 4, i / w.div_ceil(4).max(1) * 4);
        let mut px = color_block(&b[n - 8..], n == 16, punch);
        match format {
            COMPRESSED_RGBA_S3TC_DXT3_EXT | COMPRESSED_SRGB_ALPHA_S3TC_DXT3_EXT => {
                for (k, p) in px.iter_mut().enumerate() {
                    p[3] = ((b[k / 2] >> (4 * (k % 2))) & 15) * 17;
                }
            }
            COMPRESSED_RGBA_S3TC_DXT5_EXT | COMPRESSED_SRGB_ALPHA_S3TC_DXT5_EXT => {
                for (p, a) in px.iter_mut().zip(alpha_block(b)) {
                    p[3] = a;
                }
            }
            _ => {}
        }
        for (k, p) in px.iter().enumerate() {
            let (x, y) = (bx + k % 4, by + k / 4);
            if x < w && y < h {
                out[(y * w + x) * 4..][..4].copy_from_slice(p);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los tres modos de un bloque de color y los dos de un bloque de alfa, con valores a mano.
    #[test]
    fn blocks_decode_to_the_expected_texels() {
        // Rojo (0xF800) > azul (0x001F): cuatro escalones; indices 0, 1, 2 y 3 en la primera fila.
        let four = [0x00, 0xF8, 0x1F, 0x00, 0b1110_0100, 0, 0, 0];
        let px = decode(COMPRESSED_RGB_S3TC_DXT1_EXT, 4, 4, &four);
        assert_eq!(&px[..16], &[255, 0, 0, 255, 0, 0, 255, 255, 170, 0, 85, 255, 85, 0, 170, 255]);
        // Al reves: la mitad y negro, transparente solo en el formato con alfa.
        let three = [0x1F, 0x00, 0x00, 0xF8, 0b1110_0100, 0, 0, 0];
        assert_eq!(&decode(COMPRESSED_RGBA_S3TC_DXT1_EXT, 4, 4, &three)[8..16], &[127, 0, 127, 255, 0, 0, 0, 0]);
        assert_eq!(&decode(COMPRESSED_RGB_S3TC_DXT1_EXT, 4, 4, &three)[12..16], &[0, 0, 0, 255]);
        // DXT3: 4 bits de alfa por texel; el color va siempre en cuatro escalones.
        let mut dxt3 = [0u8; 16];
        dxt3[0] = 0xF1;
        dxt3[8..].copy_from_slice(&three);
        let px = decode(COMPRESSED_RGBA_S3TC_DXT3_EXT, 4, 4, &dxt3);
        assert_eq!((&px[..4], px[7], &px[12..15]), (&[0, 0, 255, 17][..], 255, &[170, 0, 85][..]));
        // DXT5: extremos 255 y 0 (ocho escalones) y 0 y 255 (seis, mas 0 y 255).
        let mut dxt5 = [0u8; 16];
        dxt5[..3].copy_from_slice(&[255, 0, 0b10_001_000]);
        assert_eq!([0, 1, 2].map(|i| decode(COMPRESSED_RGBA_S3TC_DXT5_EXT, 4, 4, &dxt5)[i * 4 + 3]), [255, 0, 218]);
        dxt5[..4].copy_from_slice(&[0, 255, 0b11_111_110, 0]);
        assert_eq!([0, 1, 2].map(|i| decode(COMPRESSED_RGBA_S3TC_DXT5_EXT, 4, 4, &dxt5)[i * 4 + 3]), [0, 255, 102]);
        // Una imagen que no llena los bloques del borde.
        assert_eq!(image_bytes(COMPRESSED_RGBA_S3TC_DXT5_EXT, 6, 2), 32);
        assert_eq!(decode(COMPRESSED_RGB_S3TC_DXT1_EXT, 2, 1, &four), [255, 0, 0, 255, 0, 0, 255, 255]);
    }
}
