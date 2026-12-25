//! El desplazamiento al acercarse al borde de lo que se desplaza.

/// Anchura de la franja y lo que se avanza en cada paso, en px CSS.
pub const BELT: f32 = 20.0;
pub const STEP: f32 = 12.0;

/// Cuanto desplazar la caja `(x, y, ancho, alto)` con el raton en `(px, py)`.
pub fn velocity((x, y, w, h): (f32, f32, f32, f32), (px, py): (f32, f32)) -> (f32, f32) {
    if px < x || py < y || px >= x + w || py >= y + h {
        return (0.0, 0.0);
    }
    // En una caja estrecha la franja no llega al medio.
    let axis = |p: f32, lo: f32, len: f32| {
        let belt = BELT.min(len / 4.0);
        if p < lo + belt {
            -STEP
        } else if p >= lo + len - belt {
            STEP
        } else {
            0.0
        }
    };
    (axis(px, x, w), axis(py, y, h))
}
