//! La aritmetica de una linea de vista (scroll-animations-1 3.1 y 3.2) sobre un eje, con el
//! principio en las coordenadas bajas: en que desplazamiento empieza y acaba cada tramo.

/// La caja y la zona visible en el eje de la linea.
pub(crate) struct Axis<'a> {
    /// Del borde inicial de la zona visible (ya metido lo que diga `view-timeline-inset`) al de la
    /// caja, sin desplazar.
    pub(crate) at: f32,
    pub(crate) len: f32,
    /// Largo de la zona visible.
    pub(crate) view: f32,
    /// Cuanto la aparta `sticky` con cada desplazamiento.
    pub(crate) shift: &'a dyn Fn(f32) -> f32,
    /// Donde puede cambiar de pendiente `shift`, en orden. Fuera de ellos es constante.
    pub(crate) turns: &'a [f32],
}

/// Menos que esto se toma por cero: los bordes que `sticky` mantiene juntos no salen exactos.
const TOUCH: f32 = 0.01;

impl Axis<'_> {
    /// Donde esta el borde inicial de la caja respecto al de la zona visible, mas `plus`, con el
    /// desplazamiento `u`.
    fn edge(&self, u: f32, plus: f32) -> f32 {
        let d = self.at + (self.shift)(u) - u + plus;
        if d.abs() < TOUCH { 0.0 } else { d }
    }

    /// El primer desplazamiento en que ese borde ya no esta por delante.
    fn first(&self, plus: f32) -> f32 {
        let Some((&start, rest)) = self.turns.split_first() else { return self.at + plus };
        let (mut at, mut d) = (start, self.edge(start, plus));
        if d <= 0.0 {
            return at + d;
        }
        for &next in rest {
            let e = self.edge(next, plus);
            if e <= 0.0 {
                return at + (next - at) * d / (d - e);
            }
            (at, d) = (next, e);
        }
        at + d
    }

    /// El ultimo desplazamiento en que ese borde aun no ha quedado atras.
    fn last(&self, plus: f32) -> f32 {
        let Some((&end, rest)) = self.turns.split_last() else { return self.at + plus };
        let (mut at, mut d) = (end, self.edge(end, plus));
        if d >= 0.0 {
            return at + d;
        }
        for &before in rest.iter().rev() {
            let e = self.edge(before, plus);
            if e >= 0.0 {
                return before + (at - before) * e / (e - d);
            }
            (at, d) = (before, e);
        }
        at + d
    }

    /// Principio y final de cada tramo, en desplazamientos y en el orden de `TimelineRangeName`;
    /// `max` es el recorrido del contenedor.
    pub(crate) fn ranges(&self, max: f32) -> [(f32, f32); 7] {
        let (len, view) = (self.len, self.view);
        // El borde inicial de la caja llega al final de la zona visible; el final, al principio.
        let cover = (self.last(-view), self.first(len));
        // El borde inicial llega al principio, y el final al final.
        let (start_in, start_out) = (self.first(0.0), self.last(0.0));
        let (end_in, end_out) = (self.first(len - view), self.last(len - view));
        let contain = (start_in.min(end_in), start_out.max(end_out));
        [cover, contain, (cover.0, contain.0), (contain.1, cover.1), (cover.0, end_in), (start_out, cover.1), (0.0, max)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranges(at: f32, len: f32, view: f32) -> [(f32, f32); 7] {
        Axis { at, len, view, shift: &|_| 0.0, turns: &[] }.ranges(540.0)
    }

    #[test]
    fn caja_menor_y_mayor_que_la_zona_visible() {
        // Caja de 40 en 300, zona de 100.
        let small = ranges(300.0, 40.0, 100.0);
        assert_eq!(small, [(200.0, 340.0), (240.0, 300.0), (200.0, 240.0), (300.0, 340.0), (200.0, 240.0), (300.0, 340.0), (0.0, 540.0)]);
        // Mayor que la zona: `contain` es mientras la cubre entera, y los cruces duran lo que ella.
        let large = ranges(300.0, 200.0, 100.0);
        assert_eq!(large, [(200.0, 500.0), (300.0, 400.0), (200.0, 300.0), (400.0, 500.0), (200.0, 400.0), (300.0, 500.0), (0.0, 540.0)]);
    }

    /// `position: sticky; top: 0` en un contenedor de 200 que empieza en 300: pegada de 300 a 460.
    #[test]
    fn pegada_los_tramos_toman_la_primera_o_la_ultima_posicion() {
        let shift = |u: f32| (u - 300.0).clamp(0.0, 160.0);
        let axis = Axis { at: 300.0, len: 40.0, view: 100.0, shift: &shift, turns: &[300.0, 460.0] };
        let r = axis.ranges(540.0);
        assert_eq!(r[0], (200.0, 500.0), "cover");
        assert_eq!(r[1], (240.0, 460.0), "contain");
        assert_eq!(r[4], (200.0, 240.0), "entry-crossing");
        assert_eq!(r[5], (460.0, 500.0), "exit-crossing");
    }

    #[test]
    fn numeros_fuera_de_escala_no_cuelgan_ni_dan_nan() {
        for (at, len, view) in [(1e38, 40.0, 100.0), (0.0, 1e38, -1e38), (-1e38, 1e38, 1e38), (0.0, 0.0, 0.0)] {
            assert!(ranges(at, len, view).iter().all(|r| !r.0.is_nan() && !r.1.is_nan()), "{at} {len} {view}");
        }
    }
}
