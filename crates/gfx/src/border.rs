//! Lo de los bordes CSS que comparten el rasterizado y quien los pinta con otros contornos.

use crate::geom::{Color, Rect};
use crate::list::{BorderSide, BorderStyle};

/// Grosor usado de cada lado (arriba, derecha, abajo, izquierda): sin estilo no hay borde.
pub fn used_widths(sides: &[BorderSide; 4]) -> [f32; 4] {
    sides.map(|s| if s.width.is_finite() && !matches!(s.style, BorderStyle::None | BorderStyle::Hidden) { s.width.max(0.0) } else { 0.0 })
}

/// Region de cada lado cuando las esquinas son curvas: la curva puede entrar en el rectangulo
/// interior, asi que las diagonales siguen hasta las lineas medias y se cierran en el centro.
pub fn curved_regions(rect: Rect, w: [f32; 4]) -> [Vec<(f32, f32)>; 4] {
    let (l, tp, r, b) = (rect.x, rect.y, rect.right(), rect.bottom());
    let c = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    let diag = |o: (f32, f32), d: (f32, f32)| -> (f32, f32) {
        let kx = if d.0.abs() > 1e-6 { (c.0 - o.0) / d.0 } else { f32::MAX };
        let ky = if d.1.abs() > 1e-6 { (c.1 - o.1) / d.1 } else { f32::MAX };
        let k = kx.abs().min(ky.abs());
        if k == f32::MAX { c } else { (o.0 + d.0 * k, o.1 + d.1 * k) }
    };
    let tl = diag((l, tp), (w[3].max(1e-3), w[0].max(1e-3)));
    let tr = diag((r, tp), (-w[1].max(1e-3), w[0].max(1e-3)));
    let br = diag((r, b), (-w[1].max(1e-3), -w[2].max(1e-3)));
    let bl = diag((l, b), (w[3].max(1e-3), -w[2].max(1e-3)));
    [vec![(l, tp), (r, tp), tr, c, tl], vec![(r, tp), (r, b), br, c, tr], vec![(r, b), (l, b), bl, c, br], vec![(l, b), (l, tp), tl, c, bl]]
}

/// Los lados que se ven, agrupados como se pintan: los lisos del mismo color (y los de relieve que
/// ademas comparten estilo y tono) van juntos, sin costura en la esquina que comparten. La entrada de cada lado que abre un grupo tiene un bit por
/// lado de el; las demas, cero. `true` si el unico grupo no necesita recortarse a sus regiones.
pub fn side_groups(sides: &[BorderSide; 4], w: [f32; 4]) -> (bool, [u8; 4]) {
    let visible = |k: usize| w[k] > 0.0 && sides[k].color.a > 0;
    let solid = |k: usize| matches!(sides[k].style, BorderStyle::Solid);
    let relief = |k: usize| matches!(sides[k].style, BorderStyle::Inset | BorderStyle::Outset | BorderStyle::Groove | BorderStyle::Ridge);
    // Arriba y a la izquierda un tono; a la derecha y abajo, el otro.
    let lit = |k: usize| k == 1 || k == 2;
    let tone = |a: usize, k: usize| relief(a) && sides[a].style == sides[k].style && lit(a) == lit(k);
    let same = |a: usize, k: usize| sides[a].color == sides[k].color && (solid(a) && solid(k) || tone(a, k));
    // Un lado con grosor pero transparente tambien ocupa su region: sin el recorte, el anillo de
    // los demas la invadiria (las flechas hechas con bordes saldrian rectangulos).
    let uniform = (0..4).filter(|&k| w[k] > 0.0).all(|k| visible(k) && (0..4).filter(|&a| visible(a)).all(|a| same(a, k)))
        || (!relief(0) && sides.iter().all(|s| s.color == sides[0].color && s.style == sides[0].style) && w.iter().all(|&x| x == w[0]));
    let mut done = 0u8;
    let mut groups = [0u8; 4];
    for (side, opens) in groups.iter_mut().enumerate() {
        if !visible(side) || done & (1 << side) != 0 {
            continue;
        }
        let with = |k: &usize| visible(*k) && done & (1 << k) == 0 && (uniform || *k == side || same(side, *k));
        let group = (0..4).filter(with).fold(0, |m, k| m | 1 << k);
        *opens = group;
        done |= group;
    }
    (uniform, groups)
}

/// Los dos tonos de un borde en relieve (`inset`, `outset`, `groove` y `ridge`) de color `c`: el
/// del lado en sombra y el del lado con luz, con la regla observada en otros navegadores (CSS la
/// deja libre). Cada tono quita o suma 0,33 al canal mas alto y escala los demas igual. Un color
/// casi negro (hasta la luminancia de `#202020`) se aclara una vez y dos; uno mas claro que
/// `#ebebeb` queda igual en el lado con luz.
pub fn bevel(c: Color) -> (Color, Color) {
    let y = luminance(c);
    if y <= luminance(Color { r: 32, g: 32, b: 32, a: 255 }) {
        let once = shifted(c, 0.33);
        (once, shifted(once, 0.33))
    } else if y > luminance(Color { r: 235, g: 235, b: 235, a: 255 }) {
        (shifted(c, -0.33), c)
    } else {
        (shifted(c, -0.33), shifted(c, 0.33))
    }
}

/// `c` con su canal mas alto movido `by` (de 0 a 1) y los demas en proporcion.
fn shifted(c: Color, by: f32) -> Color {
    let top = f32::from(c.r.max(c.g).max(c.b)) / 255.0;
    // Del todo negro no hay proporcion: queda gris.
    if top == 0.0 {
        let g = (by.max(0.0) * 255.99) as u8;
        return Color { r: g, g, b: g, a: c.a };
    }
    let k = (top + by).clamp(0.0, 1.0) / top;
    let m = |v: u8| (k * (f32::from(v) / 255.0) * 255.99) as u8;
    Color { r: m(c.r), g: m(c.g), b: m(c.b), a: c.a }
}

/// Luminancia relativa de sRGB.
fn luminance(c: Color) -> f32 {
    let linear = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_tonos_en_relieve_son_los_medidos() {
        let rgb = |r, g, b| Color { r, g, b, a: 255 };
        let gray = |v| rgb(v, v, v);
        // (color, sombra, luz)
        for (c, dark, light) in [
            (gray(0), gray(84), gray(168)),
            (gray(32), gray(116), gray(200)),
            (gray(33), gray(0), gray(117)),
            (gray(51), gray(0), gray(135)),
            (gray(128), gray(44), gray(212)),
            (gray(235), gray(151), gray(255)),
            (gray(236), gray(152), gray(236)),
            (gray(238), gray(154), gray(238)),
            (gray(255), gray(171), gray(255)),
            (rgb(255, 0, 0), rgb(171, 0, 0), rgb(255, 0, 0)),
            (rgb(10, 0, 0), rgb(94, 0, 0), rgb(178, 0, 0)),
            (rgb(74, 0, 0), rgb(0, 0, 0), rgb(158, 0, 0)),
            (rgb(0, 0, 144), rgb(0, 0, 60), rgb(0, 0, 229)),
            (rgb(18, 52, 86), rgb(0, 1, 1), rgb(35, 103, 170)),
            (rgb(215, 250, 250), rgb(143, 166, 166), rgb(215, 250, 250)),
        ] {
            assert_eq!(bevel(c), (dark, light), "{c:?}");
        }
        assert_eq!(bevel(Color { r: 0, g: 0, b: 0, a: 128 }).0, Color { r: 84, g: 84, b: 84, a: 128 });
    }

    #[test]
    fn cada_tono_de_un_relieve_en_su_grupo() {
        let side = |style| BorderSide { width: 4.0, color: Color { r: 0, g: 0, b: 0, a: 255 }, style };
        for style in [BorderStyle::Inset, BorderStyle::Outset, BorderStyle::Groove, BorderStyle::Ridge] {
            assert_eq!(side_groups(&[side(style); 4], [4.0; 4]), (false, [0b1001, 0b0110, 0, 0]), "{style:?}");
        }
        assert_eq!(side_groups(&[side(BorderStyle::Solid); 4], [4.0; 4]), (true, [0b1111, 0, 0, 0]));
    }
}
