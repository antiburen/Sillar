//! Las sustituciones de GSUB, sin aplicarlas: que glifo puede salir de cuales. Sirve para volver de
//! los glifos al texto (una ligadura o una forma contextual no estan en `cmap`).

use super::layout::{read_lookup, resolve_extension};
use super::reader::*;

/// Trabajo maximo, contado en glifos mirados.
const MAX_STEPS: u32 = 1 << 20;

/// Llama a `f` con cada `(salida, entradas)`: `salida` puede sustituir a la secuencia `entradas`. De
/// una sustitucion multiple, el primer glifo lleva la entrada y los demas van sin ninguna.
pub(crate) fn for_each(gsub: &[u8], f: &mut dyn FnMut(u16, &[u16])) {
    let Some(list) = off16(gsub, 0, 8) else { return };
    let mut steps = MAX_STEPS;
    for idx in 0..u16_at(gsub, list).unwrap_or(0) {
        let Some((ty, _, mut subs)) = read_lookup(gsub, list, idx) else { continue };
        let ty = resolve_extension(gsub, ty, 7, &mut subs);
        for s in subs.into_iter().filter(|&s| s != usize::MAX) {
            if subtable(gsub, ty, s, &mut steps, f).is_none() && steps == 0 {
                return;
            }
        }
    }
}

/// Gasta un paso; `None` cuando no quedan.
fn step(steps: &mut u32) -> Option<()> {
    *steps = steps.checked_sub(1)?;
    Some(())
}

/// Los glifos de una tabla de cobertura, cada uno con su indice.
fn covered(d: &[u8], off: usize, steps: &mut u32) -> Option<Vec<(u16, u16)>> {
    let mut out = Vec::new();
    let n = u16_at(d, off + 2)? as usize;
    match u16_at(d, off)? {
        1 => {
            for i in 0..n {
                step(steps)?;
                out.push((u16_at(d, off + 4 + i * 2)?, i as u16));
            }
        }
        2 => {
            for r in 0..n {
                let at = off + 4 + r * 6;
                let (first, last, index) = (u16_at(d, at)?, u16_at(d, at + 2)?, u16_at(d, at + 4)?);
                for g in first..=last {
                    step(steps)?;
                    out.push((g, index.wrapping_add(g - first)));
                }
            }
        }
        _ => return None,
    }
    Some(out)
}

fn subtable(d: &[u8], ty: u16, s: usize, steps: &mut u32, f: &mut dyn FnMut(u16, &[u16])) -> Option<()> {
    let format = u16_at(d, s)?;
    let table = off16(d, s, s + 2)?;
    match ty {
        1 => {
            for (g, i) in covered(d, table, steps)? {
                let out = match format {
                    1 => g.wrapping_add(u16_at(d, s + 4)?),
                    2 if i < u16_at(d, s + 4)? => u16_at(d, s + 6 + usize::from(i) * 2)?,
                    _ => continue,
                };
                f(out, &[g]);
            }
        }
        2 | 3 => {
            for (g, i) in covered(d, table, steps)? {
                if i >= u16_at(d, s + 4)? {
                    continue;
                }
                let at = off16(d, s, s + 6 + usize::from(i) * 2)?;
                for k in 0..usize::from(u16_at(d, at)?) {
                    step(steps)?;
                    let out = u16_at(d, at + 2 + k * 2)?;
                    // En una alternativa cualquiera de ellos vale por la entrada.
                    if ty == 3 || k == 0 { f(out, &[g]) } else { f(out, &[]) }
                }
            }
        }
        4 => {
            for (g, i) in covered(d, table, steps)? {
                if i >= u16_at(d, s + 4)? {
                    continue;
                }
                let set = off16(d, s, s + 6 + usize::from(i) * 2)?;
                for k in 0..usize::from(u16_at(d, set)?) {
                    let at = off16(d, set, set + 2 + k * 2)?;
                    let count = usize::from(u16_at(d, at + 2)?);
                    let mut all = vec![g];
                    for c in 1..count {
                        step(steps)?;
                        all.push(u16_at(d, at + 4 + (c - 1) * 2)?);
                    }
                    step(steps)?;
                    f(u16_at(d, at)?, &all);
                }
            }
        }
        8 => {
            let mut p = s + 4;
            for _ in 0..2 {
                p += 2 + usize::from(u16_at(d, p)?) * 2;
            }
            for (g, i) in covered(d, table, steps)? {
                if i < u16_at(d, p)? {
                    f(u16_at(d, p + 2 + usize::from(i) * 2)?, &[g]);
                }
            }
        }
        _ => {}
    }
    Some(())
}
