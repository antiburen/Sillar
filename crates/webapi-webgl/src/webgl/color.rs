//! `drawingBufferColorSpace` y `unpackColorSpace`: sRGB y Display P3 comparten la curva de
//! transferencia y difieren en los primarios (CSS Color 4, 10.3 y 10.4). Lo que cae fuera de
//! sRGB se recorta.

use std::sync::LazyLock;

/// De un espacio a otro, con valores lineales.
type Matrix = [[f32; 3]; 3];
const P3_TO_SRGB: Matrix = [[1.224_940_2, -0.224_940_18, 0.0], [-0.042_056_955, 1.042_056_9, 0.0], [-0.019_637_555, -0.078_636_05, 1.098_273_6]];
const SRGB_TO_P3: Matrix = [[0.822_461_96, 0.177_538_04, 0.0], [0.033_194_2, 0.966_805_8, 0.0], [0.017_082_63, 0.072_397_44, 0.910_519_9]];
/// Pasos en los que se busca el valor codificado: cerca del negro, menos de un nivel cada uno.
const STEPS: usize = 4095;

/// La curva: de 8 bits a lineal y de vuelta.
static CURVE: LazyLock<([f32; 256], [u8; STEPS + 1])> = LazyLock::new(|| {
    let decode = std::array::from_fn(|i| {
        let v = i as f32 / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    let encode = std::array::from_fn(|i| {
        let l = i as f32 / STEPS as f32;
        let v = if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0).round() as u8
    });
    (decode, encode)
});

fn convert(rgb: [u8; 3], m: &Matrix) -> [u8; 3] {
    // Las filas suman uno: los grises no cambian.
    if rgb[0] == rgb[1] && rgb[1] == rgb[2] {
        return rgb;
    }
    let (decode, encode) = &*CURVE;
    let l = rgb.map(|c| decode[usize::from(c)]);
    m.map(|row| encode[((row[0] * l[0] + row[1] * l[1] + row[2] * l[2]).clamp(0.0, 1.0) * STEPS as f32 + 0.5) as usize])
}

/// Un color Display P3 del bufer de dibujo, en sRGB para componerlo. `premultiplied`: con el alfa
/// ya aplicado, que no es lineal y se quita para convertir.
pub(super) fn shown(rgb: [u8; 3], alpha: u8, premultiplied: bool) -> [u8; 3] {
    if !premultiplied || alpha == 255 || alpha == 0 {
        return convert(rgb, &P3_TO_SRGB);
    }
    let a = u32::from(alpha);
    let straight = rgb.map(|c| ((u32::from(c) * 255 + a / 2) / a).min(255) as u8);
    convert(straight, &P3_TO_SRGB).map(|c| ((u32::from(c) * a + 127) / 255) as u8)
}

/// Lleva a Display P3 una imagen sRGB (RGBA sin premultiplicar) que se sube a una textura.
pub(super) fn to_p3(rgba: &mut [u8]) {
    for p in rgba.as_chunks_mut::<4>().0 {
        let [r, g, b] = convert([p[0], p[1], p[2]], &SRGB_TO_P3);
        (p[0], p[1], p[2]) = (r, g, b);
    }
}
