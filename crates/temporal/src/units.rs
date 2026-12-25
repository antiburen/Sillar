//! Unidades de `largestUnit`, `smallestUnit` y `unit`, de mayor a menor.

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Unit {
    Year,
    Month,
    Week,
    Day,
    Hour,
    Minute,
    Second,
    Millisecond,
    Microsecond,
    Nanosecond,
}

pub const NS_PER_DAY: i128 = 86_400_000_000_000;

impl Unit {
    pub const ALL: [Unit; 10] =
        [Unit::Year, Unit::Month, Unit::Week, Unit::Day, Unit::Hour, Unit::Minute, Unit::Second, Unit::Millisecond, Unit::Microsecond, Unit::Nanosecond];

    /// El nombre en singular o en plural.
    pub fn parse(s: &str) -> Option<Unit> {
        Self::ALL.into_iter().find(|u| {
            let name = u.name();
            s == name || s.strip_suffix('s') == Some(name)
        })
    }

    pub fn name(self) -> &'static str {
        ["year", "month", "week", "day", "hour", "minute", "second", "millisecond", "microsecond", "nanosecond"][self as usize]
    }

    /// Unidad del calendario, de duracion variable.
    pub fn is_calendar(self) -> bool {
        self <= Unit::Week
    }

    /// Categoria de fecha (dia o mayor).
    pub fn is_date(self) -> bool {
        self <= Unit::Day
    }

    /// Nanosegundos de un dia o menor. Las del calendario no tienen duracion fija.
    pub fn nanos(self) -> i128 {
        match self {
            Unit::Year | Unit::Month | Unit::Week | Unit::Day => NS_PER_DAY,
            Unit::Hour => 3_600_000_000_000,
            Unit::Minute => 60_000_000_000,
            Unit::Second => 1_000_000_000,
            Unit::Millisecond => 1_000_000,
            Unit::Microsecond => 1_000,
            Unit::Nanosecond => 1,
        }
    }

    /// LargerOfTwoTemporalUnits.
    pub fn larger(self, other: Unit) -> Unit {
        self.min(other)
    }

    /// MaximumTemporalDurationRoundingIncrement.
    pub fn maximum_increment(self) -> Option<u64> {
        match self {
            Unit::Year | Unit::Month | Unit::Week | Unit::Day => None,
            Unit::Hour => Some(24),
            Unit::Minute | Unit::Second => Some(60),
            _ => Some(1000),
        }
    }
}
