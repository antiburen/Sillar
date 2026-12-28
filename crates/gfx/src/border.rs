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

/// Los lados que se ven, agrupados como se pintan: los lisos del mismo color van juntos, sin
/// costura en la esquina que comparten. La entrada de cada lado que abre un grupo tiene un bit por
/// lado de el; las demas, cero. `true` si el unico grupo no necesita recortarse a sus regiones.
pub fn side_groups(sides: &[BorderSide; 4], w: [f32; 4]) -> (bool, [u8; 4]) {
    let visible = |k: usize| w[k] > 0.0 && sides[k].color.a > 0;
    let solid = |k: usize| matches!(sides[k].style, BorderStyle::Solid);
    let same = |a: usize, k: usize| solid(a) && solid(k) && sides[a].color == sides[k].color;
    // Un lado con grosor pero transparente tambien ocupa su region: sin el recorte, el anillo de
    // los demas la invadiria (las flechas hechas con bordes saldrian rectangulos).
    let uniform = (0..4).filter(|&k| w[k] > 0.0).all(|k| visible(k) && (0..4).filter(|&a| visible(a)).all(|a| same(a, k)))
        || (sides.iter().all(|s| s.color == sides[0].color && s.style == sides[0].style) && w.iter().all(|&x| x == w[0]));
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

/// El color oscurecido de los estilos con relieve.
pub fn shade(c: Color, f: f32) -> Color {
    let m = |v: u8| ((v as f32 * f).round().clamp(0.0, 255.0)) as u8;
    Color { r: m(c.r), g: m(c.g), b: m(c.b), a: c.a }
}
