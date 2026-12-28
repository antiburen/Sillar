use super::*;

fn corners(r: f32, k: f32) -> Corners {
    Corners { radii: [(r, r); 4], k: [k; 4] }
}

fn close(a: f32, b: f32, tolerance: f32) -> bool {
    (a - b).abs() <= tolerance
}

/// Distancia de `p` al borde del poligono.
fn distance(p: (f32, f32), poly: &[(f32, f32)]) -> f32 {
    (0..poly.len())
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            let d = (b.0 - a.0, b.1 - a.1);
            let l = d.0 * d.0 + d.1 * d.1;
            let t = if l > 0.0 { (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / l).clamp(0.0, 1.0) } else { 0.0 };
            (p.0 - a.0 - d.0 * t).hypot(p.1 - a.1 - d.1 * t)
        })
        .fold(f32::MAX, f32::min)
}

#[test]
fn keywords_cross_the_diagonal_where_the_spec_says() {
    assert_eq!(half_corner(f32::NEG_INFINITY), 0.0);
    assert_eq!(half_corner(f32::INFINITY), 1.0);
    assert_eq!(half_corner(0.0), 0.5);
    assert!((half_corner(1.0) - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-12);
    assert!((half_corner(-1.0) - (1.0 - std::f64::consts::FRAC_1_SQRT_2)).abs() < 1e-12);
    for k in [-30.0, -3.0, -1.0, -0.25, 0.25, 1.0, 2.0, 7.5, 30.0] {
        assert!(close(from_half_corner(half_corner(k)), k, 1e-3), "{k}");
    }
}

#[test]
fn interpolation_goes_through_the_half_corner() {
    assert_eq!(interpolate(1.0, 3.0, 0.0), 1.0);
    assert_eq!(interpolate(1.0, 3.0, 1.0), 3.0);
    assert_eq!(interpolate(f32::NEG_INFINITY, f32::INFINITY, 0.5), 0.0);
    // De `round` a `square`, a medias: la media esquina (1 + 0.7071) / 2.
    assert!(close(interpolate(1.0, f32::INFINITY, 0.5), 2.1304, 1e-3));
    assert_eq!(interpolate(1.0, 2.0, 40.0), f32::INFINITY);
    assert_eq!(interpolate(1.0, 2.0, -40.0), f32::NEG_INFINITY);
}

#[test]
fn each_keyword_cuts_its_shape() {
    // En una caja de 100 con radios de 40, el punto de la diagonal de la esquina superior
    // izquierda donde empieza lo cubierto es 40 * (1 - media esquina).
    for k in [f32::NEG_INFINITY, -2.0, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, f32::INFINITY] {
        let c = Contour::new(100.0, 100.0, &corners(40.0, k), [0.0; 4]);
        let cut = 40.0 * (1.0 - half_corner(k) as f32);
        // En la concava con -1 < K < 0 la norma usa las tangentes, no la superelipse.
        if k != -0.5 {
            for (x, y) in [(cut, cut), (100.0 - cut, cut), (100.0 - cut, 100.0 - cut), (cut, 100.0 - cut)] {
                let (dx, dy) = (if x < 50.0 { 0.6 } else { -0.6 }, if y < 50.0 { 0.6 } else { -0.6 });
                assert!(c.contains(x + dx, y + dy), "{k}: dentro ({x}, {y})");
                assert!(k == f32::INFINITY || !c.contains(x - dx, y - dy), "{k}: fuera ({x}, {y})");
            }
        }
        assert!(c.contains(50.0, 0.5) && c.contains(0.5, 50.0) && c.contains(99.5, 50.0));
        assert!(!c.contains(50.0, -0.5) && !c.contains(100.5, 50.0));
    }
}

#[test]
fn notch_and_bevel_polygons() {
    let notch = Contour::new(100.0, 80.0, &corners(20.0, f32::NEG_INFINITY), [0.0; 4]).polygon();
    for p in [(80.0, 0.0), (80.0, 20.0), (100.0, 20.0), (100.0, 60.0), (80.0, 80.0), (20.0, 60.0), (0.0, 20.0), (20.0, 0.0)] {
        assert!(distance(p, &notch) < 0.01, "{p:?} en {notch:?}");
    }
    assert!(distance((90.0, 10.0), &notch) > 9.0);
    let bevel = Contour::new(100.0, 80.0, &corners(20.0, 0.0), [0.0; 4]).polygon();
    assert!(distance((90.0, 10.0), &bevel) < 0.01);
}

#[test]
fn the_inner_contour_keeps_its_distance() {
    // Con el mismo grosor en los cuatro lados, cada punto de la curva interior queda a ese grosor
    // de la exterior (3.7), en las formas que la norma desplaza por la normal.
    for k in [f32::NEG_INFINITY, -1.0, 0.0, 1.0, 2.0] {
        let c = corners(60.0, k);
        let outer = Contour::new(300.0, 200.0, &c, [0.0; 4]).polygon();
        let inner = Contour::new(300.0, 200.0, &c, [10.0; 4]).polygon();
        assert!(!inner.is_empty());
        for &p in &inner {
            let d = distance(p, &outer);
            let limit = match k {
                k if k == f32::NEG_INFINITY => 14.2,
                // Entre dos superelipses de radios 60 y 50 hay 11.9 en la diagonal.
                2.0 => 12.0,
                _ => 10.4,
            };
            assert!(d > 9.4 && d < limit, "{k}: {p:?} a {d}");
        }
    }
}

#[test]
fn outer_contours_grow_past_the_box() {
    for k in [f32::NEG_INFINITY, -3.0, -1.0, -0.5, 0.0, 0.5, 1.0, 4.0, f32::INFINITY] {
        let c = corners(30.0, k);
        let base = Contour::new(100.0, 100.0, &c, [0.0; 4]);
        for spread in [1.0, 10.0, 60.0] {
            let grown = Contour::new(100.0, 100.0, &c, [-spread; 4]);
            assert!(grown.contains(50.0, -spread + 0.5) && grown.contains(100.0 + spread - 0.5, 50.0), "{k} {spread}");
            for y in 1..99 {
                if let (Some(a), Some(b)) = (base.span(y as f32 + 0.5), grown.span(y as f32 + 0.5)) {
                    assert!(b.0 <= a.0 + 0.01 && b.1 >= a.1 - 0.01, "{k} {spread} fila {y}: {a:?} {b:?}");
                }
            }
        }
    }
}

#[test]
fn opposite_concave_corners_do_not_overlap() {
    let mut radii = [(0.0, 0.0); 4];
    (radii[0], radii[2]) = ((80.0, 80.0), (80.0, 80.0));
    let k = [-1.0; 4];
    // Con esquinas convexas no hay tope: no se cruzan.
    assert_eq!(scale_factor(100.0, 100.0, radii, [1.0; 4]), 1.0);
    let f = scale_factor(100.0, 100.0, radii, k);
    // Las diagonales de los dos cascos, x + y = 113.1 f y x + y = 200 - 113.1 f, se tocan.
    assert!(close(f, 0.8839, 1e-3), "{f}");
    let used = Corners { radii: radii.map(|(x, y)| (x * f, y * f)), k };
    let c = Contour::new(100.0, 100.0, &used, [0.0; 4]);
    assert!((1..100).all(|y| c.span(y as f32).is_some()));
    // Con `notch` y medios lados de mas, el tope es el que las deja tocandose.
    let f = scale_factor(100.0, 100.0, [(80.0, 80.0); 4], [f32::NEG_INFINITY; 4]);
    assert!(close(f, 0.625, 1e-3), "{f}");
}

#[test]
fn adjacent_radii_are_reduced_together() {
    assert_eq!(scale_factor(100.0, 100.0, [(100.0, 100.0); 4], [1.0; 4]), 0.5);
}

#[test]
fn hostile_values_neither_panic_nor_escape() {
    let odd = [0.0, -1.0, 1.0, 1e-30, 1e30, f32::INFINITY, f32::NEG_INFINITY, f32::NAN];
    for &a in &odd {
        for &b in &odd {
            let c = Corners { radii: [(a, b), (b, a), (a, a), (b, b)], k: [a, b, a, b] };
            scale_factor(a, b, c.radii, c.k);
            for insets in [[a; 4], [b, a, b, a]] {
                let contour = Contour::new(100.0, 100.0, &c, insets);
                contour.span(50.0);
                let p = contour.polygon();
                assert!(p.len() < 4000 && p.iter().all(|q| q.0.is_finite() && q.1.is_finite()), "{a} {b}");
            }
        }
    }
}

#[test]
fn insets_larger_than_the_box_leave_nothing() {
    let c = corners(10.0, -1.0);
    assert!(Contour::new(20.0, 20.0, &c, [15.0; 4]).polygon().is_empty());
    assert!(!Contour::new(20.0, 20.0, &c, [15.0; 4]).contains(10.0, 10.0));
}
