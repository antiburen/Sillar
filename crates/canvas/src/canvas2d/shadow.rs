//! La sombra de una capa: su alfa con el color de la sombra, desenfocado. Los canales de color de
//! una sombra negra son cero y el de un canal al maximo es igual al alfa, asi que casi siempre
//! (sombra negra, blanca o gris) basta desenfocar uno o dos planos en vez de cuatro. El desenfoque
//! trata cada canal por separado: da lo mismo que desenfocar los cuatro juntos.

use sillar_gfx::Color;
use sillar_gfx::blend::blur;

/// Convierte `layer` (BGRA premultiplicado, de `w`x`h`) en su sombra de color `colour`,
/// desenfocada con `sigma`.
pub(super) fn cast(layer: &mut [u8], w: usize, h: usize, colour: Color, sigma: f32) {
    let pixels = layer.as_chunks_mut::<4>().0;
    // Lo que vale cada canal (BGRA) donde el alfa de la sombra es 255.
    let channels = [colour.b, colour.g, colour.r, 255];
    let alpha: Vec<u8> = pixels.iter().map(|px| (u32::from(px[3]) * u32::from(colour.a) / 255) as u8).collect();
    // Un plano desenfocado por cada valor distinto; el de un canal a cero es cero entero.
    let mut planes: Vec<(u8, Vec<u8>)> = Vec::with_capacity(4);
    for value in channels {
        if value != 0 && !planes.iter().any(|p| p.0 == value) {
            let mut plane: Vec<u8> = alpha.iter().map(|a| (u32::from(value) * u32::from(*a) / 255) as u8).collect();
            blur(&mut plane, w, h, 1, sigma);
            planes.push((value, plane));
        }
    }
    let zero = vec![0; alpha.len()];
    let [b, g, r, a] = channels.map(|value| planes.iter().find(|p| p.0 == value).map_or(&zero, |p| &p.1));
    for (px, (((b, g), r), a)) in pixels.iter_mut().zip(b.iter().zip(g).zip(r).zip(a)) {
        *px = [*b, *g, *r, *a];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plane_by_plane_is_the_same_as_the_four_channels_at_once() {
        let mut seed = 0x2545_F491u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for round in 0..400 {
            let (w, h) = (1 + next() as usize % 60, 1 + next() as usize % 50);
            // Sin desenfoque, con las cajas solas y reduciendo la imagen.
            let sigma = [0.0, 0.4, 1.0, 2.5, 5.0, 7.0, 13.0, 30.0][next() as usize % 8];
            let level = |n: u32| [0, 255, 128, (n >> 8) as u8][(n % 4) as usize];
            let colour = Color { r: level(next()), g: level(next()), b: level(next()), a: level(next()) };
            // Ruido, o un rectangulo como el que deja `fillRect`.
            let rect = next() % 2 == 0;
            let mut layer: Vec<u8> = (0..w * h)
                .flat_map(|i| {
                    let (x, y) = (i % w, i / w);
                    let a = if !rect {
                        next() as u8
                    } else if x > w / 5 && x < w - w / 6 && y > h / 4 && y < h - h / 5 {
                        255
                    } else {
                        0
                    };
                    [a / 2, a / 3, a, a]
                })
                .collect();
            let mut expected = layer.clone();
            for px in expected.as_chunks_mut::<4>().0 {
                let a = u32::from(px[3]) * u32::from(colour.a) / 255;
                let m = |v: u8| (u32::from(v) * a / 255) as u8;
                *px = [m(colour.b), m(colour.g), m(colour.r), a as u8];
            }
            blur(&mut expected, w, h, 4, sigma);
            cast(&mut layer, w, h, colour, sigma);
            assert!(layer == expected, "ronda {round}: {w}x{h} sigma {sigma} {colour:?}");
        }
    }
}
