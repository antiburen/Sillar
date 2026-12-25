//! Las conversiones de valores del script a fechas, horas, instantes y zonas (`ToTemporalX` de
//! la norma), con las propiedades leidas en orden alfabetico.

use super::Cx;
use super::options::{OffsetOption, Options};
use crate::calendar::{Calendar, Fields, FieldsFor, MonthCode};
use crate::duration::Duration;
use crate::iso::{DateTime, IsoDate, Time, check_instant};
use crate::parse::{self, Parsed, ZoneId};
use crate::zone::{Disambiguation, TimeZone};
use crate::{Error, R, Slot, Type, Val};

pub const DAY: u16 = 1 << 0;
pub const ERA: u16 = 1 << 1;
pub const ERA_YEAR: u16 = 1 << 2;
pub const HOUR: u16 = 1 << 3;
pub const MICROSECOND: u16 = 1 << 4;
pub const MILLISECOND: u16 = 1 << 5;
pub const MINUTE: u16 = 1 << 6;
pub const MONTH: u16 = 1 << 7;
pub const MONTH_CODE: u16 = 1 << 8;
pub const NANOSECOND: u16 = 1 << 9;
pub const OFFSET: u16 = 1 << 10;
pub const SECOND: u16 = 1 << 11;
pub const TIME_ZONE: u16 = 1 << 12;
pub const YEAR: u16 = 1 << 13;

pub const DATE_FIELDS: u16 = DAY | MONTH | MONTH_CODE | YEAR;
pub const TIME_FIELDS: u16 = HOUR | MICROSECOND | MILLISECOND | MINUTE | NANOSECOND | SECOND;

/// Los nombres en orden alfabetico, que es el de lectura.
const NAMES: [&str; 14] =
    ["day", "era", "eraYear", "hour", "microsecond", "millisecond", "minute", "month", "monthCode", "nanosecond", "offset", "second", "timeZone", "year"];

/// Los campos leidos de un objeto.
#[derive(Default)]
pub struct Bag {
    pub date: Fields,
    /// Hora, minuto, segundo, ms, us y ns.
    pub time: [Option<f64>; 6],
    pub offset: Option<i64>,
    pub zone: Option<TimeZone>,
    any: bool,
}

impl Bag {
    pub fn time_values(&self) -> [f64; 6] {
        self.time.map(|v| v.unwrap_or(0.0))
    }
}

/// Como se entendio el desplazamiento de una fecha y hora de zona.
#[derive(Clone, Copy, PartialEq)]
pub enum OffsetBehaviour {
    /// Manda `offset`.
    Option,
    /// Se escribio `Z`.
    Exact,
    /// Solo hay hora de pared.
    Wall,
}

pub struct Zoned {
    pub date: IsoDate,
    /// `None`: principio del dia.
    pub time: Option<Time>,
    pub behaviour: OffsetBehaviour,
    pub offset: i64,
    /// Si el desplazamiento escrito se puede redondear al minuto para compararlo.
    pub match_minutes: bool,
}

fn invalid(what: &str) -> Error {
    Error::range(format!("invalid {what} string"))
}

impl Cx<'_> {
    /// ToIntegerWithTruncation.
    pub fn integer(&mut self, v: Val) -> R<f64> {
        let n = self.h.to_number(v)?;
        if !n.is_finite() {
            return Err(Error::range("value must be a finite number"));
        }
        Ok(n.trunc() + 0.0)
    }

    pub fn positive_integer(&mut self, v: Val) -> R<f64> {
        let n = self.integer(v)?;
        if n <= 0.0 {
            return Err(Error::range("value must be a positive integer"));
        }
        Ok(n)
    }

    /// ToIntegerIfIntegral.
    pub fn integral(&mut self, v: Val) -> R<f64> {
        let n = self.h.to_number(v)?;
        if !n.is_finite() || n.fract() != 0.0 {
            return Err(Error::range("value must be an integer"));
        }
        Ok(n + 0.0)
    }

    /// Un argumento opcional de un constructor: cero si no se da.
    pub fn integer_or(&mut self, i: usize, default: f64) -> R<f64> {
        let v = self.arg(i);
        if self.is_undefined(v) { Ok(default) } else { self.integer(v) }
    }

    fn primitive_string(&mut self, v: Val, what: &str) -> R<String> {
        let p = self.h.to_primitive_string(v)?;
        if self.h.type_of(p) != Type::String {
            return Err(Error::type_(format!("{what} must be a string")));
        }
        self.h.to_string(p)
    }

    fn month_code(&mut self, v: Val) -> R<MonthCode> {
        let s = self.primitive_string(v, "monthCode")?;
        let b = s.as_bytes();
        let bad = || Error::range("invalid monthCode");
        let leap = b.len() == 4 && b[3] == b'L';
        if !(b.len() == 3 || leap) || b[0] != b'M' || !b[1].is_ascii_digit() || !b[2].is_ascii_digit() {
            return Err(bad());
        }
        let n = (b[1] - b'0') * 10 + (b[2] - b'0');
        if n == 0 && !leap {
            return Err(bad());
        }
        Ok((n, leap))
    }

    fn offset_field(&mut self, v: Val) -> R<i64> {
        let s = self.primitive_string(v, "offset")?;
        parse::offset(&s).map(|o| o.nanos).ok_or_else(|| invalid("offset"))
    }

    // ---- calendarios y zonas ----

    /// CanonicalizeCalendar.
    pub fn calendar_id(&mut self, s: &str) -> R<Calendar> {
        Calendar::parse(s).ok_or_else(|| Error::range("unknown or unsupported calendar"))
    }

    /// ToTemporalCalendarIdentifier.
    pub fn calendar_from(&mut self, v: Val) -> R<Calendar> {
        if let Some(c) = self.h.slot(v).and_then(|s| s.calendar()) {
            return Ok(c);
        }
        if self.h.type_of(v) != Type::String {
            return Err(Error::type_("calendar must be a string"));
        }
        let s = self.h.to_string(v)?;
        if let Some(p) = parse::any(&s) {
            let id = p.calendar.unwrap_or("iso8601");
            return self.calendar_id(id);
        }
        if !parse::annotation_value(&s) {
            return Err(invalid("calendar"));
        }
        self.calendar_id(&s)
    }

    /// El calendario de un constructor: una cadena con el identificador, sin mas.
    pub fn calendar_arg(&mut self, i: usize) -> R<Calendar> {
        let v = self.arg(i);
        match self.h.type_of(v) {
            Type::Undefined => Ok(Calendar::Iso),
            Type::String => {
                let s = self.h.to_string(v)?;
                self.calendar_id(&s)
            }
            _ => Err(Error::type_("calendar must be a string")),
        }
    }

    /// GetTemporalCalendarIdentifierWithISODefault.
    fn calendar_property(&mut self, obj: Val) -> R<Calendar> {
        if let Some(c) = self.h.slot(obj).and_then(|s| s.calendar()) {
            return Ok(c);
        }
        let v = self.h.get(obj, "calendar")?;
        if self.is_undefined(v) {
            return Ok(Calendar::Iso);
        }
        self.calendar_from(v)
    }

    /// La zona de un identificador ya analizado.
    pub fn zone_of(&mut self, id: ZoneId<'_>) -> R<TimeZone> {
        match id {
            ZoneId::Offset(m) => Ok(TimeZone::Offset(m)),
            ZoneId::Name(n) => self.h.named_zone(n).map(TimeZone::Named).ok_or_else(|| Error::range("unknown time zone")),
        }
    }

    /// ToTemporalTimeZoneIdentifier.
    pub fn zone_from(&mut self, v: Val) -> R<TimeZone> {
        if let Some(Slot::Zoned(_, tz, _)) = self.h.slot(v) {
            return Ok(tz);
        }
        if self.h.type_of(v) != Type::String {
            return Err(Error::type_("time zone must be a string"));
        }
        let s = self.h.to_string(v)?;
        self.zone_from_str(&s)
    }

    /// ParseTemporalTimeZoneString: un identificador o una fecha que lo lleve.
    pub fn zone_from_str(&mut self, s: &str) -> R<TimeZone> {
        if let Some(id) = parse::zone_identifier(s) {
            return self.zone_of(id);
        }
        let p = parse::any(s).ok_or_else(|| invalid("time zone"))?;
        if let Some(name) = p.zone {
            let id = parse::zone_identifier(name).ok_or_else(|| invalid("time zone"))?;
            return self.zone_of(id);
        }
        if p.z {
            return self.zone_of(ZoneId::Name("UTC"));
        }
        match p.offset {
            Some(o) if !o.has_seconds => Ok(TimeZone::Offset((o.nanos / 60_000_000_000) as i32)),
            _ => Err(invalid("time zone")),
        }
    }

    // ---- objetos con campos ----

    /// PrepareCalendarFields. `partial` es para `with`; `need_zone`, para una fecha de zona.
    pub fn fields(&mut self, obj: Val, cal: Calendar, mut wanted: u16, partial: bool, need_zone: bool) -> R<Bag> {
        if cal.has_eras() && wanted & YEAR != 0 {
            wanted |= ERA | ERA_YEAR;
        }
        let mut bag = Bag::default();
        for (i, name) in NAMES.iter().enumerate() {
            let flag = 1u16 << i;
            if wanted & flag == 0 {
                continue;
            }
            let v = self.h.get(obj, name)?;
            if self.is_undefined(v) {
                if flag == TIME_ZONE && need_zone {
                    return Err(Error::type_("required property 'timeZone' is missing or undefined"));
                }
                continue;
            }
            bag.any = true;
            match flag {
                DAY => bag.date.day = Some(self.positive_integer(v)?),
                ERA => bag.date.era = Some(self.h.to_string(v)?),
                ERA_YEAR => bag.date.era_year = Some(self.integer(v)?),
                HOUR => bag.time[0] = Some(self.integer(v)?),
                MINUTE => bag.time[1] = Some(self.integer(v)?),
                SECOND => bag.time[2] = Some(self.integer(v)?),
                MILLISECOND => bag.time[3] = Some(self.integer(v)?),
                MICROSECOND => bag.time[4] = Some(self.integer(v)?),
                NANOSECOND => bag.time[5] = Some(self.integer(v)?),
                MONTH => bag.date.month = Some(self.positive_integer(v)?),
                MONTH_CODE => bag.date.month_code = Some(self.month_code(v)?),
                OFFSET => bag.offset = Some(self.offset_field(v)?),
                TIME_ZONE => bag.zone = Some(self.zone_from(v)?),
                _ => bag.date.year = Some(self.integer(v)?),
            }
        }
        if partial && !bag.any {
            return Err(Error::type_("object has no temporal properties"));
        }
        Ok(bag)
    }

    /// RejectTemporalObjectType y IsPartialTemporalObject: el argumento de `with`.
    pub fn partial_object(&mut self, v: Val) -> R<()> {
        let bad = || Error::type_("argument must be a plain object with temporal properties");
        if self.h.type_of(v) != Type::Object || self.h.slot(v).is_some_and(|s| !matches!(s, Slot::Duration(_) | Slot::Instant(_))) {
            return Err(bad());
        }
        for name in ["calendar", "timeZone"] {
            let p = self.h.get(v, name)?;
            if !self.is_undefined(p) {
                return Err(bad());
            }
        }
        Ok(())
    }

    // ---- ToTemporalX ----

    /// El segundo argumento de un `from`: las opciones con `overflow`.
    fn read_overflow(&mut self, options: Val) -> R<bool> {
        let o = self.options(options)?;
        self.overflow(o)
    }

    pub fn date_arg(&mut self, item: Val, options: Val) -> R<(IsoDate, Calendar)> {
        if self.h.type_of(item) == Type::Object {
            let found = match self.h.slot(item) {
                Some(Slot::Date(d, c)) => Some((d, c)),
                Some(Slot::DateTime(dt, c)) => Some((dt.date, c)),
                Some(Slot::Zoned(ns, tz, c)) => {
                    // Las opciones se leen antes de calcular nada.
                    self.read_overflow(options)?;
                    return Ok((tz.local(ns)?.date, c));
                }
                _ => None,
            };
            if let Some(found) = found {
                self.read_overflow(options)?;
                return Ok(found);
            }
            let cal = self.calendar_property(item)?;
            let bag = self.fields(item, cal, DATE_FIELDS, false, false)?;
            let reject = self.read_overflow(options)?;
            return Ok((cal.date_from_fields(&bag.date, reject)?, cal));
        }
        let s = self.string_item(item)?;
        let p = parse::date_time(&s).filter(|p| !p.z).ok_or_else(|| invalid("date"))?;
        let cal = self.calendar_id(p.calendar.unwrap_or("iso8601"))?;
        let date = parsed_date(&p)?;
        self.read_overflow(options)?;
        Ok((date.check_limits()?, cal))
    }

    fn string_item(&mut self, item: Val) -> R<String> {
        if self.h.type_of(item) != Type::String {
            return Err(Error::type_("argument must be an object or a string"));
        }
        self.h.to_string(item)
    }

    pub fn date_time_arg(&mut self, item: Val, options: Val) -> R<(DateTime, Calendar)> {
        if self.h.type_of(item) == Type::Object {
            match self.h.slot(item) {
                Some(Slot::DateTime(dt, c)) => {
                    self.read_overflow(options)?;
                    return Ok((dt, c));
                }
                Some(Slot::Zoned(ns, tz, c)) => {
                    self.read_overflow(options)?;
                    return Ok((tz.local(ns)?, c));
                }
                Some(Slot::Date(d, c)) => {
                    self.read_overflow(options)?;
                    return Ok((DateTime::new(d, Time::default()).check_limits()?, c));
                }
                _ => {}
            }
            let cal = self.calendar_property(item)?;
            let bag = self.fields(item, cal, DATE_FIELDS | TIME_FIELDS, false, false)?;
            let reject = self.read_overflow(options)?;
            let date = cal.date_from_fields(&bag.date, reject)?;
            let time = Time::regulate(bag.time_values(), reject)?;
            return Ok((DateTime::new(date, time).check_limits()?, cal));
        }
        let s = self.string_item(item)?;
        let p = parse::date_time(&s).filter(|p| !p.z).ok_or_else(|| invalid("date-time"))?;
        let cal = self.calendar_id(p.calendar.unwrap_or("iso8601"))?;
        let dt = DateTime::new(parsed_date(&p)?, p.time.unwrap_or_default());
        self.read_overflow(options)?;
        Ok((dt.check_limits()?, cal))
    }

    pub fn time_arg(&mut self, item: Val, options: Val) -> R<Time> {
        if self.h.type_of(item) == Type::Object {
            let found = match self.h.slot(item) {
                Some(Slot::Time(t)) => Some(t),
                Some(Slot::DateTime(dt, _)) => Some(dt.time),
                Some(Slot::Zoned(ns, tz, _)) => Some(tz.local(ns)?.time),
                _ => None,
            };
            if let Some(t) = found {
                self.read_overflow(options)?;
                return Ok(t);
            }
            let bag = self.fields(item, Calendar::Iso, TIME_FIELDS, true, false)?;
            let reject = self.read_overflow(options)?;
            return Time::regulate(bag.time_values(), reject);
        }
        let s = self.string_item(item)?;
        let p = parse::time(&s).ok_or_else(|| invalid("time"))?;
        self.read_overflow(options)?;
        Ok(p.time.unwrap_or_default())
    }

    pub fn instant_arg(&mut self, item: Val) -> R<i128> {
        let item = if self.h.type_of(item) == Type::Object {
            match self.h.slot(item) {
                Some(Slot::Instant(ns) | Slot::Zoned(ns, ..)) => return Ok(ns),
                _ => self.h.to_primitive_string(item)?,
            }
        } else {
            item
        };
        if self.h.type_of(item) != Type::String {
            return Err(Error::type_("instant must be a string"));
        }
        let s = self.h.to_string(item)?;
        let p = parse::instant(&s).ok_or_else(|| invalid("instant"))?;
        let offset = if p.z { 0 } else { p.offset.map_or(0, |o| o.nanos) };
        let dt = DateTime::new(parsed_date(&p)?, p.time.unwrap_or_default()).add_nanos(-i128::from(offset))?;
        dt.date.check_days_range()?;
        check_instant(dt.utc_nanos())
    }

    pub fn year_month_arg(&mut self, item: Val, options: Val) -> R<(IsoDate, Calendar)> {
        if self.h.type_of(item) == Type::Object {
            if let Some(Slot::YearMonth(d, c)) = self.h.slot(item) {
                self.read_overflow(options)?;
                return Ok((d, c));
            }
            let cal = self.calendar_property(item)?;
            let bag = self.fields(item, cal, MONTH | MONTH_CODE | YEAR, false, false)?;
            let reject = self.read_overflow(options)?;
            return Ok((cal.year_month_from_fields(&bag.date, reject)?, cal));
        }
        let s = self.string_item(item)?;
        let p = parse::year_month(&s).ok_or_else(|| invalid("year-month"))?;
        let cal = self.calendar_id(p.calendar.unwrap_or("iso8601"))?;
        let date = IsoDate::new(i64::from(p.year.unwrap_or(1972)), p.month, p.day.unwrap_or(1))?;
        self.read_overflow(options)?;
        if !date.year_month_within_limits() {
            return Err(Error::range("year-month is outside of supported range"));
        }
        let fields = cal.fields(date, FieldsFor::YearMonth);
        Ok((cal.year_month_from_fields(&fields, false)?, cal))
    }

    pub fn month_day_arg(&mut self, item: Val, options: Val) -> R<(IsoDate, Calendar)> {
        if self.h.type_of(item) == Type::Object {
            if let Some(Slot::MonthDay(d, c)) = self.h.slot(item) {
                self.read_overflow(options)?;
                return Ok((d, c));
            }
            let cal = self.calendar_property(item)?;
            let bag = self.fields(item, cal, DATE_FIELDS, false, false)?;
            let reject = self.read_overflow(options)?;
            return Ok((cal.month_day_from_fields(&bag.date, reject)?, cal));
        }
        let s = self.string_item(item)?;
        let p = parse::month_day(&s).ok_or_else(|| invalid("month-day"))?;
        let cal = self.calendar_id(p.calendar.unwrap_or("iso8601"))?;
        self.read_overflow(options)?;
        let day = p.day.unwrap_or(1);
        if cal == Calendar::Iso {
            return Ok((IsoDate::new(1972, p.month, day)?, cal));
        }
        let date = IsoDate::new(i64::from(p.year.unwrap_or(1972)), p.month, day)?.check_limits()?;
        let fields = cal.fields(date, FieldsFor::MonthDay);
        Ok((cal.month_day_from_fields(&fields, false)?, cal))
    }

    pub fn duration_arg(&mut self, item: Val) -> R<Duration> {
        if let Some(Slot::Duration(d)) = self.h.slot(item) {
            return Ok(d);
        }
        if self.h.type_of(item) != Type::Object {
            let s = self.string_item(item)?;
            let v = parse::duration(&s).ok_or_else(|| invalid("duration"))?;
            return Duration::new(v);
        }
        let v = self.partial_duration(item, [0.0; 10])?;
        Duration::new(v)
    }

    /// ToTemporalPartialDurationRecord sobre `base`.
    pub fn partial_duration(&mut self, item: Val, base: [f64; 10]) -> R<[f64; 10]> {
        if self.h.type_of(item) != Type::Object {
            return Err(Error::type_("duration must be an object"));
        }
        let names = [
            (3, "days"),
            (4, "hours"),
            (8, "microseconds"),
            (7, "milliseconds"),
            (5, "minutes"),
            (1, "months"),
            (9, "nanoseconds"),
            (6, "seconds"),
            (2, "weeks"),
            (0, "years"),
        ];
        let mut out = base;
        let mut any = false;
        for (i, name) in names {
            let v = self.h.get(item, name)?;
            if !self.is_undefined(v) {
                out[i] = self.integral(v)?;
                any = true;
            }
        }
        if !any {
            return Err(Error::type_("object has no duration properties"));
        }
        Ok(out)
    }

    /// InterpretISODateTimeOffset: el instante de una fecha y hora de zona.
    pub fn interpret(&mut self, z: &Zoned, tz: &TimeZone, how: Disambiguation, option: OffsetOption) -> R<i128> {
        let Some(time) = z.time else { return tz.start_of_day(z.date) };
        let dt = DateTime::new(z.date, time);
        if z.behaviour == OffsetBehaviour::Wall || (z.behaviour == OffsetBehaviour::Option && option == OffsetOption::Ignore) {
            return tz.epoch_nanos(dt, how);
        }
        if z.behaviour == OffsetBehaviour::Exact || option == OffsetOption::Use {
            let moved = dt.add_nanos(-i128::from(z.offset))?;
            moved.date.check_days_range()?;
            return check_instant(moved.utc_nanos());
        }
        z.date.check_days_range()?;
        let utc = dt.utc_nanos();
        let possible = tz.possible(dt)?;
        for c in &possible {
            let offset = utc - c;
            let minute = 60_000_000_000;
            if offset == i128::from(z.offset)
                || (z.match_minutes && crate::num::round_to_increment(offset, minute, crate::num::RoundingMode::HalfExpand) == i128::from(z.offset))
            {
                return Ok(*c);
            }
        }
        if option == OffsetOption::Reject {
            return Err(Error::range("offset does not match the time zone"));
        }
        tz.disambiguate(&possible, dt, how)
    }

    /// Lee la zona, la hora y el desplazamiento de una cadena con `[Zona]`.
    fn zoned_string(&mut self, p: &Parsed<'_>) -> R<(TimeZone, Zoned)> {
        let name = p.zone.ok_or_else(|| invalid("zoned date-time"))?;
        let id = parse::zone_identifier(name).ok_or_else(|| invalid("time zone"))?;
        let tz = self.zone_of(id)?;
        let offset = p.offset;
        let behaviour = if p.z {
            OffsetBehaviour::Exact
        } else if offset.is_none() {
            OffsetBehaviour::Wall
        } else {
            OffsetBehaviour::Option
        };
        let zoned = Zoned {
            date: parsed_date(p)?,
            time: p.time,
            behaviour,
            offset: offset.map_or(0, |o| o.nanos),
            match_minutes: offset.is_none_or(|o| !o.has_seconds),
        };
        Ok((tz, zoned))
    }

    /// ToTemporalZonedDateTime, con las opciones `disambiguation`, `offset` y `overflow`.
    pub fn zoned_arg(&mut self, item: Val, options: Val) -> R<(i128, TimeZone, Calendar)> {
        if self.h.type_of(item) == Type::Object {
            if let Some(Slot::Zoned(ns, tz, c)) = self.h.slot(item) {
                self.zoned_options(options)?;
                return Ok((ns, tz, c));
            }
            let cal = self.calendar_property(item)?;
            let bag = self.fields(item, cal, DATE_FIELDS | TIME_FIELDS | OFFSET | TIME_ZONE, false, true)?;
            let (how, option, reject) = self.zoned_options(options)?;
            let date = cal.date_from_fields(&bag.date, reject)?;
            let time = Time::regulate(bag.time_values(), reject)?;
            let tz = bag.zone.clone().ok_or_else(|| Error::type_("timeZone is required"))?;
            let behaviour = if bag.offset.is_some() { OffsetBehaviour::Option } else { OffsetBehaviour::Wall };
            let z = Zoned { date, time: Some(time), behaviour, offset: bag.offset.unwrap_or(0), match_minutes: false };
            let ns = self.interpret(&z, &tz, how, option)?;
            return Ok((ns, tz, cal));
        }
        let s = self.string_item(item)?;
        let p = parse::date_time(&s).ok_or_else(|| invalid("zoned date-time"))?;
        let (tz, z) = self.zoned_string(&p)?;
        let cal = self.calendar_id(p.calendar.unwrap_or("iso8601"))?;
        let (how, option, _) = self.zoned_options(options)?;
        let ns = self.interpret(&z, &tz, how, option)?;
        Ok((ns, tz, cal))
    }

    fn zoned_options(&mut self, options: Val) -> R<(Disambiguation, OffsetOption, bool)> {
        let o = self.options(options)?;
        let how = self.disambiguation(o)?;
        let offset = self.offset_option(o, OffsetOption::Reject)?;
        let reject = self.overflow(o)?;
        Ok((how, offset, reject))
    }

    /// GetTemporalRelativeToOption.
    pub fn relative_to(&mut self, o: Options) -> R<Relative> {
        let v = self.option(o, "relativeTo")?;
        if self.is_undefined(v) {
            return Ok(Relative::None);
        }
        let (tz, z, cal);
        if self.h.type_of(v) == Type::Object {
            match self.h.slot(v) {
                Some(Slot::Zoned(ns, tz, c)) => return Ok(Relative::Zoned(ns, tz, c)),
                Some(Slot::Date(d, c)) => return Ok(Relative::Plain(d, c)),
                Some(Slot::DateTime(dt, c)) => return Ok(Relative::Plain(dt.date.check_limits()?, c)),
                _ => {}
            }
            cal = self.calendar_property(v)?;
            let bag = self.fields(v, cal, DATE_FIELDS | TIME_FIELDS | OFFSET | TIME_ZONE, false, false)?;
            let date = cal.date_from_fields(&bag.date, false)?;
            let time = Time::regulate(bag.time_values(), false)?;
            let behaviour = if bag.offset.is_some() { OffsetBehaviour::Option } else { OffsetBehaviour::Wall };
            z = Zoned { date, time: Some(time), behaviour, offset: bag.offset.unwrap_or(0), match_minutes: false };
            tz = bag.zone;
        } else {
            let s = self.string_item(v)?;
            let p = parse::date_time(&s).filter(|p| !p.z || p.zone.is_some()).ok_or_else(|| invalid("relativeTo"))?;
            if p.zone.is_some() {
                let (zone, zoned) = self.zoned_string(&p)?;
                (tz, z) = (Some(zone), zoned);
            } else {
                (tz, z) = (None, Zoned { date: parsed_date(&p)?, time: p.time, behaviour: OffsetBehaviour::Wall, offset: 0, match_minutes: false });
            }
            cal = self.calendar_id(p.calendar.unwrap_or("iso8601"))?;
        }
        match tz {
            None => Ok(Relative::Plain(z.date.check_limits()?, cal)),
            Some(tz) => {
                let ns = self.interpret(&z, &tz, Disambiguation::Compatible, OffsetOption::Reject)?;
                Ok(Relative::Zoned(ns, tz, cal))
            }
        }
    }
}

/// `relativeTo`.
pub enum Relative {
    None,
    Plain(IsoDate, Calendar),
    Zoned(i128, TimeZone, Calendar),
}

/// La fecha de una cadena (la gramatica ya comprobo que existe).
fn parsed_date(p: &Parsed<'_>) -> R<IsoDate> {
    IsoDate::new(i64::from(p.year.unwrap_or(1972)), p.month, p.day.unwrap_or(1))
}
