//! `cbrt`, `expm1` y `log1p` redondeadas correctamente, y `asinh`, `acosh` y `atanh` con sus
//! formulas de manual sobre ellas: bit a bit, lo que dan los otros navegadores (las funciones de
//! la biblioteca del sistema fallan el ultimo bit en parte de los argumentos, y una huella de la
//! maquina lo nota).
//!
//! Aritmetica doble-doble propia: un numero es la suma sin redondear de dos `f64`. Cada funcion
//! calcula primero con un error relativo por debajo de 2^-59 y, solo si el redondeo depende de
//! el (cerca de una de cada cien veces), otra vez con todos los terminos.

#[path = "math_exact_table.rs"]
mod table;

use table::{LN_2_64_HI, LN_2_64_LO, LN_2_64_MID, LOG_FIRST, LOGS, POW2_64TH};

/// Numero doble-doble: `.0 + .1`, con `.1` por debajo del redondeo de `.0`.
type Dd = (f64, f64);

/// La suma exacta de dos numeros.
fn two_sum(a: f64, b: f64) -> Dd {
    let s = a + b;
    let bb = s - a;
    (s, (a - (s - bb)) + (b - bb))
}

/// El producto exacto (Dekker), para factores muy por debajo del desbordamiento.
fn two_prod(a: f64, b: f64) -> Dd {
    let split = |x: f64| {
        let c = 134_217_729.0 * x;
        let hi = c - (c - x);
        (hi, x - hi)
    };
    let p = a * b;
    let ((ah, al), (bh, bl)) = (split(a), split(b));
    (p, ((ah * bh - p) + ah * bl + al * bh) + al * bl)
}

fn add(a: Dd, b: Dd) -> Dd {
    let (s, t) = (two_sum(a.0, b.0), two_sum(a.1, b.1));
    let u = two_sum(s.0, s.1 + t.0);
    two_sum(u.0, u.1 + t.1)
}

fn mul(a: Dd, b: Dd) -> Dd {
    let p = two_prod(a.0, b.0);
    two_sum(p.0, p.1 + a.0 * b.1 + a.1 * b.0)
}

/// 2^`n`, para `n` de -1074 a 1023.
fn pow2(n: i64) -> f64 {
    if n >= -1022 { f64::from_bits(((n + 1023) as u64) << 52) } else { f64::from_bits(1 << (n + 1074).clamp(0, 51)) }
}

/// El redondeo de `v` si no depende del error relativo de 2^-59 con el que se conoce.
fn certain(v: Dd) -> Option<f64> {
    let err = v.0.abs() * pow2(-59);
    let low = v.0 + (v.1 - err);
    (low == v.0 + (v.1 + err)).then_some(low)
}

/// `e^x = 2^q * (t + t * p)` con `t` de la tabla de 2^(j/64) y `p = e^r - 1`, `|r| < 0.0055`.
/// Sin `precise`, `p` lleva un error relativo de 2^-61. `|x|` menor que 1000.
fn exp_parts(x: f64, precise: bool) -> (i64, Dd, Dd) {
    // El entero mas cercano: sumar y restar 1,5 * 2^52 redondea sin llamar a la biblioteca.
    let shift = 6_755_399_441_055_744.0;
    let k = (x * (64.0 * std::f64::consts::LOG2_E) + shift) - shift;
    // `x - k * ln2 / 64`: la parte alta del logaritmo tiene ceros de sobra para que la primera
    // resta sea exacta, y el redondeo de `k * MID` queda muy por debajo de lo que importa.
    let high = x - k * LN_2_64_HI;
    let r = if precise {
        let product = two_prod(k, LN_2_64_MID);
        let r = two_sum(high, -product.0);
        two_sum(r.0, r.1 - product.1 - k * LN_2_64_LO)
    } else {
        let r = two_sum(high, -(k * LN_2_64_MID));
        (r.0, r.1 - k * LN_2_64_LO)
    };
    let p = if precise {
        // Serie de Taylor entera en doble-doble: 1/2! a 1/12!.
        let mut tail = table::TAYLOR[table::TAYLOR.len() - 1];
        for &c in table::TAYLOR.iter().rev().skip(1) {
            tail = add(mul(tail, r), c);
        }
        add(r, mul(mul(r, r), tail))
    } else {
        let h = r.0;
        let [c3, c4, c5, c6, c7] = [1, 2, 3, 4, 5].map(|i| table::TAYLOR[i].0);
        two_sum(h, h * h * (0.5 + h * (c3 + h * (c4 + h * (c5 + h * (c6 + h * c7))))) + r.1 * (1.0 + h))
    };
    let k = k as i64;
    (k.div_euclid(64), POW2_64TH[k.rem_euclid(64) as usize], p)
}

/// `e^x - 1` en doble-doble con un error relativo menor que 2^-59, para `x` entre -40 y 600.
fn expm1_fast(x: f64) -> Dd {
    let (q, t, p) = exp_parts(x, false);
    if q == 0 && t.0 == 1.0 {
        return p;
    }
    let s = pow2(q);
    let u = two_prod(t.0, p.0);
    let a = two_sum(t.0 * s, -1.0);
    let b = two_sum(a.0, u.0 * s);
    two_sum(b.0, a.1 + b.1 + (u.1 + t.0 * p.1 + t.1 * (1.0 + p.0)) * s)
}

/// Como [`expm1_fast`] con todos los terminos, para decidir los redondeos apurados.
fn expm1_dd(x: f64) -> Dd {
    let (q, t, p) = exp_parts(x, true);
    let u = mul(t, p);
    let s = pow2(q);
    add(add(two_sum(t.0 * s, -1.0), (u.0 * s, u.1 * s)), (t.1 * s, 0.0))
}

pub(super) fn expm1(x: f64) -> f64 {
    if x.is_nan() || x == f64::INFINITY || x.abs() < pow2(-54) {
        x
    } else if x < -38.0 {
        -1.0
    } else if x > 709.782_712_893_384 {
        f64::INFINITY
    } else if x > 600.0 {
        // Restar 1 ya no cambia nada, y 2^q puede pasar del mayor exponente: en dos pasos.
        let round = |precise| {
            let (q, t, p) = exp_parts(x, precise);
            (q, add(t, mul(t, p)))
        };
        let (q, v) = round(false);
        let v = certain(v).unwrap_or_else(|| {
            let (_, v) = round(true);
            v.0 + v.1
        });
        v * pow2(q - 1) * 2.0
    } else {
        certain(expm1_fast(x)).unwrap_or_else(|| {
            let v = expm1_dd(x);
            v.0 + v.1
        })
    }
}

/// `ln(1 + x)` en doble-doble con un error relativo menor que 2^-59, para `x` finito mayor que -1.
fn log1p_fast(x: f64) -> Dd {
    // `1 + x = 2^e * (m + rest)`, con `m` entre raiz de 1/2 y raiz de 2.
    let u = two_sum(1.0, x);
    let bits = u.0.to_bits();
    let mut e = (bits >> 52) as i64 - 1023;
    let mut m = f64::from_bits((bits & ((1 << 52) - 1)) | (1023 << 52));
    if m >= std::f64::consts::SQRT_2 {
        m *= 0.5;
        e += 1;
    }
    let (inverse, log_hi, log_lo) = LOGS[(m * 128.0 + 0.5) as usize - LOG_FIRST];
    // `r = (m + rest) * inverse - 1`, menor que 0.0056.
    let product = two_prod(m, inverse);
    let r = two_sum(product.0 - 1.0, product.1 + u.1 * pow2(-e) * inverse);
    let h = r.0;
    let series = h * h * (-0.5 + h * (1.0 / 3.0 + h * (-0.25 + h * (0.2 + h * (-1.0 / 6.0 + h * (1.0 / 7.0 + h * -0.125))))));
    let scale = (e * 64) as f64;
    let a = two_sum(scale * LN_2_64_HI, log_hi);
    let b = two_sum(a.0, h);
    two_sum(b.0, a.1 + b.1 + log_lo + scale * LN_2_64_MID + scale * LN_2_64_LO + series + r.1 * (1.0 - h))
}

/// El redondeo apurado de `ln(1 + x)`: un paso de Newton desde `y`, `y + (1 + x - e^y) / e^y`.
#[cold]
fn log1p_hard(x: f64, y: f64) -> f64 {
    let step = if x.abs() < 0.5 {
        // Con `e^y - 1`, para no perder los bits de un `x` pequeno en el 1.
        let e = expm1_dd(y);
        let d = add((x, 0.0), (-e.0, -e.1));
        (d.0 + d.1) / (1.0 + e.0)
    } else {
        let (q, t, p) = exp_parts(y, true);
        let e = add(t, mul(t, p));
        // `1 + x` es exacto en doble-doble; se escala a la vez que `e^y`, en dos pasos porque
        // 2^-q puede no ser un numero normal.
        let (a, b) = (pow2(-q / 2), pow2(-q - (-q / 2)));
        let target = two_sum(1.0, x);
        let d = add((target.0 * a * b, target.1 * a * b), (-e.0, -e.1));
        (d.0 + d.1) / e.0
    };
    y + step
}

pub(super) fn log1p(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 || x == f64::INFINITY || x.abs() < pow2(-54) {
        return x;
    }
    if x <= -1.0 {
        return if x == -1.0 { f64::NEG_INFINITY } else { f64::NAN };
    }
    let v = log1p_fast(x);
    certain(v).unwrap_or_else(|| log1p_hard(x, v.0))
}

pub(super) fn cbrt(x: f64) -> f64 {
    if x == 0.0 || !x.is_finite() {
        return x;
    }
    // `|x| = m * 2^(3k)` con `m` en [1, 8).
    let (mut a, mut scale) = (x.abs(), 0);
    if a < f64::MIN_POSITIVE {
        a *= pow2(54);
        scale = -54;
    }
    let exponent = (a.to_bits() >> 52) as i64 - 1023 + scale;
    let k = exponent.div_euclid(3);
    let m = f64::from_bits((a.to_bits() & ((1 << 52) - 1)) | (((1023 + exponent - 3 * k) as u64) << 52));
    // Un paso de Newton con el cubo exacto: la correccion queda muy por debajo del redondeo.
    let y = m.cbrt();
    let square = two_prod(y, y);
    let cube = two_prod(square.0, y);
    // `cube.0 - m` es exacto: difieren en los ultimos bits.
    let rest = (cube.0 - m) + cube.1 + square.1 * y;
    let root = y - rest / (3.0 * square.0);
    (root * pow2(k)).copysign(x)
}

pub(super) fn asinh(x: f64) -> f64 {
    let a = x.abs();
    if !a.is_finite() || a < pow2(-28) {
        return x;
    }
    let w = if a > pow2(28) {
        a.ln() + std::f64::consts::LN_2
    } else if a > 2.0 {
        (2.0 * a + 1.0 / ((a * a + 1.0).sqrt() + a)).ln()
    } else {
        let t = a * a;
        log1p(a + t / (1.0 + (1.0 + t).sqrt()))
    };
    w.copysign(x)
}

pub(super) fn acosh(x: f64) -> f64 {
    if x.is_nan() || x < 1.0 {
        f64::NAN
    } else if x >= pow2(28) {
        x.ln() + std::f64::consts::LN_2
    } else if x == 1.0 {
        0.0
    } else if x > 2.0 {
        (2.0 * x - 1.0 / (x + (x * x - 1.0).sqrt())).ln()
    } else {
        let t = x - 1.0;
        log1p(t + (2.0 * t + t * t).sqrt())
    }
}

pub(super) fn atanh(x: f64) -> f64 {
    let a = x.abs();
    if a.is_nan() || a > 1.0 {
        return f64::NAN;
    }
    if a < pow2(-28) {
        return x;
    }
    let w = if a == 1.0 {
        f64::INFINITY
    } else if a < 0.5 {
        let t = a + a;
        0.5 * log1p(t + t * a / (1.0 - a))
    } else {
        0.5 * log1p((a + a) / (1.0 - a))
    };
    w.copysign(x)
}
