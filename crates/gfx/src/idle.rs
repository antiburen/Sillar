//! Cuando soltar una copia de pixeles que solo sirve para pintar encima de lo ya pintado: la de una
//! pagina en su proceso y la de una ventana en el navegador. Lo mismo esta en memoria compartida, y
//! de ella vuelve. El plazo lo pone cada una; lo demas es igual para las dos.

use std::time::{Duration, Instant};

/// Tampoco se suelta antes de este tiempo desde un pintado de cualquier tamano.
const BUSY_PAINT: Duration = Duration::from_millis(150);
/// Ni con mas de dos pintados en este tiempo (una animacion, escribir seguido): habria que
/// reservarla una y otra vez.
const PAINT_PERIOD: Duration = Duration::from_secs(1);
/// Un pintado es mucho si cubre mas de esta fraccion de la copia.
const LARGE_PAINT: u64 = 16;

/// Lo pintado en una copia: cuando fue el ultimo pintado de mucho y los tres ultimos de cualquier
/// tamano. El plazo se cuenta desde el de mucho; los pequenos (el cursor que parpadea) solo lo
/// alargan mientras siguen llegando.
#[derive(Clone, Copy, Debug)]
pub struct Paints {
    large: Instant,
    /// El mas reciente primero.
    last: [Instant; 3],
}

impl Paints {
    pub fn new(now: Instant) -> Self {
        Paints { large: now, last: [now; 3] }
    }

    /// Apunta un pintado de `area` pixeles en una copia de `width` x `height`.
    pub fn painted(&mut self, area: u64, width: u32, height: u32, now: Instant) {
        if area.saturating_mul(LARGE_PAINT) > u64::from(width) * u64::from(height) {
            self.large = now;
        }
        self.last = [now, self.last[0], self.last[1]];
    }

    /// Cuando soltar la copia: `idle` despues del ultimo pintado de mucho, y no antes de lo que
    /// piden los ultimos pintados.
    pub fn release_at(&self, idle: Duration) -> Instant {
        (self.large + idle).max(self.last[0] + BUSY_PAINT).max(self.last[2] + PAINT_PERIOD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los momentos en que se soltaria (ms desde un pintado de mucho) pintando algo pequeno cada
    /// `every` ms durante 30 s.
    fn releases(idle: Duration, every: u64) -> Vec<u64> {
        let start = Instant::now();
        let mut paints = Paints::new(start);
        let mut at = Vec::new();
        for n in 1..=30_000 / every {
            let now = start + Duration::from_millis(n * every);
            let due = paints.release_at(idle);
            if due < now {
                at.push(due.duration_since(start).as_millis() as u64);
            }
            paints.painted(100, 1920, 992, now);
        }
        at
    }

    #[test]
    fn small_paints_delay_the_release_only_while_they_keep_coming() {
        let ten = Duration::from_secs(10);
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        // Sin pintar nada mas, al cabo del plazo.
        assert_eq!(Paints::new(start).release_at(ten), ms(10_000));
        // El cursor: al cabo del plazo y despues de cada parpadeo.
        assert_eq!(releases(ten, 530)[..3], [10_000, 10_220, 10_750]);
        // Cinco o diez fotogramas por segundo, o teclas seguidas: nunca.
        for idle in [Duration::from_millis(1500), ten] {
            assert!([50, 100, 200, 300].iter().all(|&every| releases(idle, every).is_empty()), "{idle:?}");
        }
        // Con un plazo corto, el cursor tampoco la retiene: se suelta entre parpadeos.
        assert_eq!(releases(Duration::from_millis(1500), 530)[..3], [1500, 1740, 2270]);
        // Dos pintados juntos no bastan para retenerla, y se espera 150 ms tras el ultimo.
        let mut paints = Paints::new(start);
        for at in [18_000, 20_000, 20_050] {
            paints.painted(1, 1920, 992, ms(at));
        }
        assert_eq!(paints.release_at(ten), ms(20_200));
    }

    #[test]
    fn only_a_paint_of_more_than_a_sixteenth_starts_the_time_again() {
        let start = Instant::now();
        let later = start + Duration::from_secs(20);
        let idle = Duration::from_secs(10);
        for (area, large) in [(0, false), (2 * 40, false), (1920 * 62, false), (1920 * 63, true), (u64::MAX, true)] {
            let mut paints = Paints::new(start);
            paints.painted(area, 1920, 992, later);
            assert_eq!(paints.release_at(idle) == later + idle, large, "{area}");
        }
    }
}
