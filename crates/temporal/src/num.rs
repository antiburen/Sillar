//! Aritmetica exacta: redondeo a un incremento y cocientes convertidos a numero con un solo
//! redondeo. Todo lo que la norma pide con numeros matematicos pasa por enteros.

/// Los nueve modos de `roundingMode`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RoundingMode {
    Ceil,
    Floor,
    Expand,
    Trunc,
    HalfCeil,
    HalfFloor,
    HalfExpand,
    HalfTrunc,
    HalfEven,
}

/// Modo sobre magnitudes, una vez conocido el signo.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unsigned {
    Zero,
    Infinity,
    HalfZero,
    HalfInfinity,
    HalfEven,
}

impl RoundingMode {
    pub const NAMES: [(&'static str, RoundingMode); 9] = [
        ("ceil", RoundingMode::Ceil),
        ("floor", RoundingMode::Floor),
        ("expand", RoundingMode::Expand),
        ("trunc", RoundingMode::Trunc),
        ("halfCeil", RoundingMode::HalfCeil),
        ("halfFloor", RoundingMode::HalfFloor),
        ("halfExpand", RoundingMode::HalfExpand),
        ("halfTrunc", RoundingMode::HalfTrunc),
        ("halfEven", RoundingMode::HalfEven),
    ];

    /// NegateRoundingMode: el de `since`.
    pub fn negate(self) -> Self {
        match self {
            Self::Ceil => Self::Floor,
            Self::Floor => Self::Ceil,
            Self::HalfCeil => Self::HalfFloor,
            Self::HalfFloor => Self::HalfCeil,
            m => m,
        }
    }

    fn unsigned(self, negative: bool) -> Unsigned {
        match (self, negative) {
            (Self::Expand, _) | (Self::Ceil, false) | (Self::Floor, true) => Unsigned::Infinity,
            (Self::Trunc, _) | (Self::Ceil, true) | (Self::Floor, false) => Unsigned::Zero,
            (Self::HalfExpand, _) | (Self::HalfCeil, false) | (Self::HalfFloor, true) => Unsigned::HalfInfinity,
            (Self::HalfTrunc, _) | (Self::HalfCeil, true) | (Self::HalfFloor, false) => Unsigned::HalfZero,
            (Self::HalfEven, _) => Unsigned::HalfEven,
        }
    }

    /// Si una magnitud que esta a `below` del multiplo de abajo y a `above` del de arriba
    /// (ambas positivas) sube. `odd` dice si el multiplo de abajo es impar.
    pub fn rounds_up(self, negative: bool, below: u128, above: u128, odd: bool) -> bool {
        match self.unsigned(negative) {
            Unsigned::Zero => false,
            Unsigned::Infinity => true,
            m => {
                if below != above {
                    return below > above;
                }
                match m {
                    Unsigned::HalfZero => false,
                    Unsigned::HalfInfinity => true,
                    _ => odd,
                }
            }
        }
    }
}

/// RoundNumberToIncrement. `increment` es positivo.
pub fn round_to_increment(x: i128, increment: i128, mode: RoundingMode) -> i128 {
    let inc = increment.unsigned_abs().max(1);
    let mag = x.unsigned_abs();
    let (q, r) = (mag / inc, mag % inc);
    if r == 0 {
        return x;
    }
    let q = if mode.rounds_up(x < 0, r, inc - r, q & 1 == 1) { q + 1 } else { q };
    let v = q.saturating_mul(inc).min(i128::MAX as u128) as i128;
    if x < 0 { -v } else { v }
}

/// RoundNumberToIncrementAsIfPositive: redondea hacia abajo o arriba como si `x` fuera positivo
/// (los instantes anteriores a 1970 se redondean en el mismo sentido que los posteriores).
pub fn round_as_if_positive(x: i128, increment: i128, mode: RoundingMode) -> i128 {
    let inc = increment.max(1);
    let (q, r) = (x.div_euclid(inc), x.rem_euclid(inc));
    if r == 0 {
        return x;
    }
    let up = mode.rounds_up(false, r as u128, (inc - r) as u128, q & 1 != 0);
    (q + i128::from(up)).saturating_mul(inc)
}

/// `num / den` como el numero mas cercano (empates al par).
pub fn ratio_to_f64(num: i128, den: i128) -> f64 {
    if num == 0 || den == 0 {
        return 0.0;
    }
    let negative = (num < 0) != (den < 0);
    let (n, d) = (num.unsigned_abs(), den.unsigned_abs());
    const EXACT: u128 = 1 << 53;
    let v = if n < EXACT && d < EXACT {
        // Ambos son exactos: la division ya redondea una sola vez.
        n as f64 / d as f64
    } else {
        // Cociente con mas de 54 bits y un bit de resto: convertirlo redondea bien.
        let (mut q, mut r) = (n / d, n % d);
        let mut scale = 0i32;
        while q < (1 << 62) {
            q <<= 1;
            r <<= 1;
            if r >= d {
                r -= d;
                q |= 1;
            }
            scale -= 1;
        }
        while q >= (1 << 63) {
            r |= q & 1;
            q >>= 1;
            scale += 1;
        }
        let sticky = u64::from(r != 0);
        ((q as u64) | sticky) as f64 * 2f64.powi(scale)
    };
    if negative { -v } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_modes_on_both_signs() {
        use RoundingMode::*;
        let cases = [
            (Ceil, 3, -2),
            (Floor, 2, -3),
            (Expand, 3, -3),
            (Trunc, 2, -2),
            (HalfCeil, 3, -2),
            (HalfFloor, 2, -3),
            (HalfExpand, 3, -3),
            (HalfTrunc, 2, -2),
            (HalfEven, 2, -2),
        ];
        for (mode, pos, neg) in cases {
            assert_eq!(round_to_increment(25, 10, mode), pos * 10, "{mode:?}");
            assert_eq!(round_to_increment(-25, 10, mode), neg * 10, "{mode:?}");
        }
        assert_eq!(round_as_if_positive(-25, 10, HalfExpand), -20);
        assert_eq!(round_as_if_positive(-25, 10, Trunc), -30);
    }

    #[test]
    fn huge_increments_do_not_overflow() {
        for m in RoundingMode::NAMES {
            let v = round_to_increment(i128::MAX - 1, i128::MAX, m.1);
            assert!(v == 0 || v == i128::MAX);
        }
    }

    #[test]
    fn ratios_round_once() {
        assert_eq!(ratio_to_f64(1, 3), 1.0 / 3.0);
        // 2^53 + 1 no es exacto: en dos redondeos daria otra cosa.
        assert_eq!(ratio_to_f64((1 << 53) * 3 + 3, 3), 9_007_199_254_740_992.0);
        assert_eq!(ratio_to_f64(34_560_000_000_000_000_000_000, 86_400_000_000_000), 400_000_000.0);
        assert_eq!(ratio_to_f64(-(1 << 100), 1 << 40), -(2f64.powi(60)));
    }
}
