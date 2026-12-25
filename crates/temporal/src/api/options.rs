//! Los objetos de opciones, leidos en el orden y con las conversiones de la norma.

use super::Cx;
use crate::format::{Precision, ShowCalendar};
use crate::num::RoundingMode;
use crate::units::Unit;
use crate::zone::Disambiguation;
use crate::{Error, R, Type, Val};

/// Un objeto de opciones, ninguno o la forma abreviada de una cadena (`round("day")`).
#[derive(Clone, Copy)]
pub enum Options {
    Empty,
    Object(Val),
    Short(&'static str, Val),
}

#[derive(Clone, Copy, PartialEq)]
pub enum UnitValue {
    Auto,
    Unit(Unit),
}

#[derive(Clone, Copy, PartialEq)]
pub enum OffsetOption {
    Prefer,
    Use,
    Ignore,
    Reject,
}

impl Cx<'_> {
    /// GetOptionsObject.
    pub fn options(&mut self, v: Val) -> R<Options> {
        match self.h.type_of(v) {
            Type::Undefined => Ok(Options::Empty),
            Type::Object => Ok(Options::Object(v)),
            _ => Err(Error::type_("options must be an object")),
        }
    }

    /// El argumento obligatorio que puede ser una cadena: la forma abreviada de `name`.
    pub fn short_options(&mut self, v: Val, name: &'static str) -> R<Options> {
        match self.h.type_of(v) {
            Type::Undefined => Err(Error::type_(format!("{name} is required"))),
            Type::String => Ok(Options::Short(name, v)),
            _ => self.options(v),
        }
    }

    pub fn option(&mut self, o: Options, name: &str) -> R<Val> {
        match o {
            Options::Object(obj) => self.h.get(obj, name),
            Options::Short(n, v) if n == name => Ok(v),
            _ => Ok(self.h.undefined()),
        }
    }

    pub fn option_string(&mut self, o: Options, name: &str) -> R<Option<String>> {
        let v = self.option(o, name)?;
        if self.is_undefined(v) { Ok(None) } else { self.h.to_string(v).map(Some) }
    }

    /// Una opcion de cadena limitada a unos valores.
    pub fn option_enum<T: Copy>(&mut self, o: Options, name: &str, allowed: &[(&str, T)]) -> R<Option<T>> {
        let Some(s) = self.option_string(o, name)? else { return Ok(None) };
        match allowed.iter().find(|a| a.0 == s) {
            Some(a) => Ok(Some(a.1)),
            None => Err(Error::range(format!("invalid value for option {name}"))),
        }
    }

    /// `overflow`: si es `reject`.
    pub fn overflow(&mut self, o: Options) -> R<bool> {
        Ok(self.option_enum(o, "overflow", &[("constrain", false), ("reject", true)])?.unwrap_or(false))
    }

    pub fn disambiguation(&mut self, o: Options) -> R<Disambiguation> {
        use Disambiguation::*;
        let all = [("compatible", Compatible), ("earlier", Earlier), ("later", Later), ("reject", Reject)];
        Ok(self.option_enum(o, "disambiguation", &all)?.unwrap_or(Compatible))
    }

    pub fn offset_option(&mut self, o: Options, default: OffsetOption) -> R<OffsetOption> {
        use OffsetOption::*;
        let all = [("prefer", Prefer), ("use", Use), ("ignore", Ignore), ("reject", Reject)];
        Ok(self.option_enum(o, "offset", &all)?.unwrap_or(default))
    }

    pub fn rounding_mode(&mut self, o: Options, default: RoundingMode) -> R<RoundingMode> {
        Ok(self.option_enum(o, "roundingMode", &RoundingMode::NAMES)?.unwrap_or(default))
    }

    pub fn rounding_increment(&mut self, o: Options) -> R<u64> {
        let v = self.option(o, "roundingIncrement")?;
        if self.is_undefined(v) {
            return Ok(1);
        }
        let n = self.integer(v)?;
        if !(1.0..=1e9).contains(&n) {
            return Err(Error::range("roundingIncrement is out of range"));
        }
        Ok(n as u64)
    }

    pub fn unit_option(&mut self, o: Options, name: &str) -> R<Option<UnitValue>> {
        let Some(s) = self.option_string(o, name)? else { return Ok(None) };
        if s == "auto" {
            return Ok(Some(UnitValue::Auto));
        }
        match Unit::parse(&s) {
            Some(u) => Ok(Some(UnitValue::Unit(u))),
            None => Err(Error::range(format!("invalid value for option {name}"))),
        }
    }

    /// `fractionalSecondDigits`.
    pub fn fraction_digits(&mut self, o: Options) -> R<Precision> {
        let v = self.option(o, "fractionalSecondDigits")?;
        let bad = || Error::range("fractionalSecondDigits is out of range");
        match self.h.type_of(v) {
            Type::Undefined => Ok(Precision::Auto),
            Type::Number => {
                let n = self.h.to_number(v)?.floor();
                if (0.0..=9.0).contains(&n) { Ok(Precision::Digits(n as u8)) } else { Err(bad()) }
            }
            _ => {
                if self.h.to_string(v)? == "auto" {
                    Ok(Precision::Auto)
                } else {
                    Err(bad())
                }
            }
        }
    }

    pub fn show_calendar(&mut self, o: Options) -> R<ShowCalendar> {
        use ShowCalendar::*;
        let all = [("auto", Auto), ("always", Always), ("never", Never), ("critical", Critical)];
        Ok(self.option_enum(o, "calendarName", &all)?.unwrap_or(Auto))
    }
}

/// Exige que la unidad sea de fecha, de hora o cualquiera.
pub fn check_unit(value: Option<UnitValue>, allowed: fn(Unit) -> bool, auto: bool) -> R<Option<UnitValue>> {
    match value {
        Some(UnitValue::Unit(u)) if !allowed(u) => Err(Error::range(format!("{} is not a valid unit here", u.name()))),
        Some(UnitValue::Auto) if !auto => Err(Error::range("auto is not a valid unit here")),
        v => Ok(v),
    }
}

pub fn time_units(u: Unit) -> bool {
    !u.is_date()
}

pub fn date_units(u: Unit) -> bool {
    u.is_date()
}

pub fn any_unit(_: Unit) -> bool {
    true
}

/// ValidateTemporalRoundingIncrement.
pub fn check_increment(increment: u64, dividend: u64, inclusive: bool) -> R<()> {
    let maximum = if inclusive { dividend } else { dividend.saturating_sub(1) };
    if increment > maximum || !dividend.is_multiple_of(increment) {
        return Err(Error::range("roundingIncrement does not divide the unit"));
    }
    Ok(())
}

/// La precision con que escribe un `toString` y a cuanto redondea.
#[derive(Clone, Copy)]
pub struct Seconds {
    pub precision: Precision,
    pub unit: Unit,
    pub increment: u64,
}

/// ToSecondsStringPrecisionRecord.
pub fn seconds_precision(smallest: Option<Unit>, digits: Precision) -> Seconds {
    let fixed = |precision, unit, increment| Seconds { precision, unit, increment };
    match smallest {
        Some(Unit::Minute) => fixed(Precision::Minute, Unit::Minute, 1),
        Some(Unit::Second) => fixed(Precision::Digits(0), Unit::Second, 1),
        Some(Unit::Millisecond) => fixed(Precision::Digits(3), Unit::Millisecond, 1),
        Some(Unit::Microsecond) => fixed(Precision::Digits(6), Unit::Microsecond, 1),
        Some(Unit::Nanosecond) => fixed(Precision::Digits(9), Unit::Nanosecond, 1),
        _ => match digits {
            Precision::Digits(0) => fixed(digits, Unit::Second, 1),
            Precision::Digits(d @ 1..=3) => fixed(digits, Unit::Millisecond, 10u64.pow(u32::from(3 - d))),
            Precision::Digits(d @ 4..=6) => fixed(digits, Unit::Microsecond, 10u64.pow(u32::from(6 - d))),
            Precision::Digits(d) => fixed(digits, Unit::Nanosecond, 10u64.pow(u32::from(9 - d.min(9)))),
            _ => fixed(Precision::Auto, Unit::Nanosecond, 1),
        },
    }
}
