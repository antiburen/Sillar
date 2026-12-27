//! PBKDF2 (RFC 8018, 5.2) sobre el HMAC propio. Las dos mitades de la clave (ipad y opad) se preparan una vez y cada
//! iteracion parte de sus estados: dos bloques de resumen por iteracion y ninguna reserva de memoria.

use super::hkdf::Hmac;
use crate::{Hash, wipe};

/// Cada cuantas iteraciones se pregunta si hay que parar.
const STOP_EVERY: u64 = 4096;

/// Deriva `out.len()` bytes. Pregunta `stop` cada [`STOP_EVERY`] iteraciones y, si dice que si, para, borra `out` y
/// devuelve `false`. `None` si `iterations` es cero o la salida pide mas bloques de los que numera la norma.
pub(crate) fn derivar(h: Hash, password: &[u8], salt: &[u8], iterations: u64, out: &mut [u8], stop: &dyn Fn() -> bool) -> Option<bool> {
    let hl = h.len();
    if iterations == 0 || u32::try_from(out.len().div_ceil(hl)).is_err() {
        return None;
    }
    let base = Hmac::con(h, password);
    let (mut u, mut t) = ([0u8; 64], [0u8; 64]);
    let mut done = 0u64;
    let mut all = true;
    'bloques: for (index, block) in (1u32..).zip(out.chunks_mut(hl)) {
        let mut m = base.clone();
        m.update(salt);
        m.update(&index.to_be_bytes());
        m.finish_en(&mut u[..hl]);
        t = u;
        for _ in 1..iterations {
            done += 1;
            if done.is_multiple_of(STOP_EVERY) && stop() {
                all = false;
                break 'bloques;
            }
            let mut m = base.clone();
            m.update(&u[..hl]);
            m.finish_en(&mut u[..hl]);
            t.iter_mut().zip(&u).for_each(|(t, u)| *t ^= u);
        }
        block.copy_from_slice(&t[..block.len()]);
    }
    if !all {
        wipe(out);
    }
    wipe(&mut u);
    wipe(&mut t);
    Some(all)
}
