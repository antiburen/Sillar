//! Calendarios. Todos son aritmeticos: cada ano se describe con su primer dia y los dias de sus
//! meses ([`Shape`]), y las operaciones de la norma son comunes. Los que necesitan tablas o
//! astronomia (chino, dangi, umm al-qura) no estan: dan `RangeError`.

use crate::duration::DateDur;
use crate::iso::{self, IsoDate, epoch_days};
use crate::units::Unit;
use crate::{Error, R};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Calendar {
    Iso,
    Gregory,
    Japanese,
    Roc,
    Buddhist,
    Coptic,
    Ethiopic,
    Ethioaa,
    Indian,
    IslamicCivil,
    IslamicTbla,
    Persian,
    Hebrew,
}

/// Los nombres canonicos, en el orden del enumerado.
pub const IDS: [&str; 13] =
    ["iso8601", "gregory", "japanese", "roc", "buddhist", "coptic", "ethiopic", "ethioaa", "indian", "islamic-civil", "islamic-tbla", "persian", "hebrew"];

const ALL: [Calendar; 13] = {
    use Calendar::*;
    [Iso, Gregory, Japanese, Roc, Buddhist, Coptic, Ethiopic, Ethioaa, Indian, IslamicCivil, IslamicTbla, Persian, Hebrew]
};

/// Numeros de dia juliano de las epocas, pasados a dias desde 1970.
const UNIX_JD: i64 = 2_440_588;
const COPTIC_OFFSET: i64 = 1_824_665 - UNIX_JD;
const ETHIOPIC_OFFSET: i64 = 1_723_856 - UNIX_JD;
const ISLAMIC_CIVIL: i64 = 1_948_440 - UNIX_JD;
const ISLAMIC_TBLA: i64 = 1_948_439 - UNIX_JD;
const PERSIAN: i64 = 1_948_320 - UNIX_JD;
const HEBREW: i64 = -1_373_427 - 719_163;

/// El ano de calendario mas lejano que se calcula (los limites ISO caen mucho antes).
const YEAR_LIMIT: i64 = 700_000;

/// Un ano de un calendario.
struct Shape {
    /// Primer dia, en dias desde 1970.
    start: i64,
    months: u8,
    len: [u8; 13],
}

impl Shape {
    fn new(start: i64, len: impl IntoIterator<Item = u8>) -> Shape {
        let mut s = Shape { start, months: 0, len: [0; 13] };
        for l in len.into_iter().take(13) {
            s.len[usize::from(s.months)] = l;
            s.months += 1;
        }
        s
    }
    fn days_before(&self, month: u8) -> i64 {
        self.len.iter().take(usize::from(month.saturating_sub(1))).map(|l| i64::from(*l)).sum()
    }
    fn days(&self) -> i64 {
        self.days_before(self.months + 1)
    }
    fn month_days(&self, month: u8) -> u8 {
        self.len[usize::from(month.clamp(1, self.months) - 1)]
    }
}

fn hebrew_leap(year: i64) -> bool {
    (7 * year + 1).rem_euclid(19) < 7
}

/// Dias desde la epoca hebrea hasta el ano nuevo, sin las correcciones de duracion.
fn hebrew_elapsed(year: i64) -> i64 {
    let months = (235 * year - 234).div_euclid(19);
    let parts = 12_084 + 13_753 * months;
    let days = 29 * months + parts.div_euclid(25_920);
    if (3 * (days + 1)).rem_euclid(7) < 3 { days + 1 } else { days }
}

fn hebrew_new_year(year: i64) -> i64 {
    let (a, b, c) = (hebrew_elapsed(year - 1), hebrew_elapsed(year), hebrew_elapsed(year + 1));
    let delay = if c - b == 356 {
        2
    } else if b - a == 382 {
        1
    } else {
        0
    };
    HEBREW + b + delay
}

/// El codigo de mes: numero y si es intercalar.
pub type MonthCode = (u8, bool);

pub fn month_code_string(c: MonthCode) -> String {
    format!("M{:02}{}", c.0, if c.1 { "L" } else { "" })
}

impl Calendar {
    pub fn id(self) -> &'static str {
        IDS[self as usize]
    }

    /// CanonicalizeCalendar: sin distinguir mayusculas y con los alias. `None` si no se admite.
    pub fn parse(s: &str) -> Option<Calendar> {
        let s = s.to_ascii_lowercase();
        let s = match s.as_str() {
            "islamicc" => "islamic-civil",
            "ethiopic-amete-alem" => "ethioaa",
            s => s,
        };
        IDS.iter().position(|i| *i == s).map(|i| ALL[i])
    }

    pub fn has_eras(self) -> bool {
        self != Calendar::Iso
    }

    /// Si la era puede cambiar a mitad de un ano.
    pub fn era_within_year(self) -> bool {
        self == Calendar::Japanese
    }

    fn months_per_year(self) -> u8 {
        match self {
            Calendar::Coptic | Calendar::Ethiopic | Calendar::Ethioaa => 13,
            _ => 12,
        }
    }

    /// Diferencia entre el ano ISO y el de los calendarios que comparten sus meses.
    fn iso_offset(self) -> Option<i64> {
        match self {
            Calendar::Iso | Calendar::Gregory | Calendar::Japanese => Some(0),
            Calendar::Roc => Some(-1911),
            Calendar::Buddhist => Some(543),
            _ => None,
        }
    }

    fn shape(self, year: i64) -> Shape {
        if let Some(off) = self.iso_offset() {
            let y = year - off;
            return Shape::new(epoch_days(y, 1, 1), (1..=12).map(|m| iso::days_in_month(y, m)));
        }
        match self {
            Calendar::Coptic | Calendar::Ethiopic | Calendar::Ethioaa => {
                let y = if self == Calendar::Ethioaa { year - 5500 } else { year };
                let offset = if self == Calendar::Coptic { COPTIC_OFFSET } else { ETHIOPIC_OFFSET };
                let last = if y.rem_euclid(4) == 3 { 6 } else { 5 };
                Shape::new(offset + 365 * y + y.div_euclid(4), (0..13).map(|m| if m == 12 { last } else { 30 }))
            }
            Calendar::Indian => {
                let gy = year + 78;
                let leap = iso::is_leap(gy);
                let first = if leap { 31 } else { 30 };
                Shape::new(
                    epoch_days(gy, 3, if leap { 21 } else { 22 }),
                    (1..=12).map(|m| {
                        if m == 1 {
                            first
                        } else if m <= 6 {
                            31
                        } else {
                            30
                        }
                    }),
                )
            }
            Calendar::IslamicCivil | Calendar::IslamicTbla => {
                let epoch = if self == Calendar::IslamicCivil { ISLAMIC_CIVIL } else { ISLAMIC_TBLA };
                let leap = (14 + 11 * year).rem_euclid(30) < 11;
                Shape::new(epoch + (year - 1) * 354 + (3 + 11 * year).div_euclid(30), (1..=12).map(|m| if m % 2 == 1 || (m == 12 && leap) { 30 } else { 29 }))
            }
            Calendar::Persian => {
                let leap = (25 * year + 11).rem_euclid(33) < 8;
                Shape::new(
                    PERSIAN + 365 * (year - 1) + (8 * year + 21).div_euclid(33),
                    (1..=12).map(|m| {
                        if m <= 6 {
                            31
                        } else if m < 12 || leap {
                            30
                        } else {
                            29
                        }
                    }),
                )
            }
            _ => {
                let start = hebrew_new_year(year);
                let len = hebrew_new_year(year + 1) - start;
                let heshvan = if len % 10 == 5 { 30 } else { 29 };
                let kislev = if len % 10 == 3 { 29 } else { 30 };
                let mut months = vec![30, heshvan, kislev, 29, 30, 30, 29, 30, 29, 30, 29, 30, 29];
                if !hebrew_leap(year) {
                    // Sin Adar I.
                    months.remove(5);
                }
                Shape::new(start, months)
            }
        }
    }

    fn leap_ordinal(self, year: i64) -> Option<u8> {
        (self == Calendar::Hebrew && hebrew_leap(year)).then_some(6)
    }

    pub fn month_code(self, year: i64, month: u8) -> MonthCode {
        match self.leap_ordinal(year) {
            Some(l) if month == l => (month - 1, true),
            Some(l) if month > l => (month - 1, false),
            _ => (month, false),
        }
    }

    fn code_exists(self, code: MonthCode) -> bool {
        match code {
            (5, true) => self == Calendar::Hebrew,
            (n, false) => n >= 1 && n <= self.months_per_year(),
            _ => false,
        }
    }

    /// El mes de `year` con ese codigo; `None` si ese ano no lo tiene.
    fn ordinal(self, year: i64, code: MonthCode) -> Option<u8> {
        let leap = self.leap_ordinal(year);
        match code {
            (_, true) => leap,
            (n, false) => Some(n + u8::from(leap.is_some_and(|l| n >= l))),
        }
    }

    /// El ordinal, poniendo el mes que sigue donde no hay intercalar.
    fn ordinal_constrained(self, year: i64, code: MonthCode) -> u8 {
        self.ordinal(year, code).unwrap_or(code.0 + 1)
    }

    /// Meses transcurridos desde el principio del calendario hasta el primero de `year`.
    fn month_index(self, year: i64) -> i64 {
        match self {
            Calendar::Hebrew => (235 * year - 234).div_euclid(19),
            c => year * i64::from(c.months_per_year()),
        }
    }

    /// El ano y el mes de un numero de mes.
    fn month_at_index(self, index: i64) -> R<(i64, u8)> {
        let year = match self {
            Calendar::Hebrew => {
                let mut y = index.saturating_mul(19).saturating_add(234).div_euclid(235);
                if self.month_index(y + 1) <= index {
                    y += 1;
                }
                y
            }
            c => index.div_euclid(i64::from(c.months_per_year())),
        };
        check_year(year)?;
        let base = self.month_index(year);
        Ok((year, (index - base + 1) as u8))
    }

    /// (ano, mes, dia) de una fecha ISO.
    pub fn from_iso(self, d: IsoDate) -> (i64, u8, u8) {
        if let Some(off) = self.iso_offset() {
            return (i64::from(d.year) + off, d.month, d.day);
        }
        let days = d.epoch_days();
        // Una estimacion con el ano medio, que se corrige en uno o dos pasos.
        let average = match self {
            Calendar::IslamicCivil | Calendar::IslamicTbla => 354.367,
            _ => 365.2466,
        };
        let mut year = ((days - self.shape(1).start) as f64 / average).floor() as i64 + 1;
        while self.shape(year).start > days {
            year -= 1;
        }
        while self.shape(year + 1).start <= days {
            year += 1;
        }
        let shape = self.shape(year);
        let mut rest = days - shape.start;
        let mut month = 1;
        while month < shape.months && rest >= i64::from(shape.month_days(month)) {
            rest -= i64::from(shape.month_days(month));
            month += 1;
        }
        (year, month, rest as u8 + 1)
    }

    /// La fecha ISO de un dia que existe en el calendario.
    fn to_iso(self, year: i64, month: u8, day: u8) -> R<IsoDate> {
        check_year(year)?;
        let shape = self.shape(year);
        IsoDate::from_days(shape.start + shape.days_before(month) + i64::from(day) - 1)
    }

    /// La era y el ano dentro de ella.
    pub fn era(self, year: i64, iso: IsoDate) -> Option<(&'static str, i64)> {
        let before_common = |y: i64| if y >= 1 { ("ce", y) } else { ("bce", 1 - y) };
        Some(match self {
            Calendar::Iso => return None,
            Calendar::Gregory => before_common(year),
            Calendar::Japanese => {
                let key = (iso.year, iso.month, iso.day);
                let eras = [
                    ("reiwa", (2019, 5, 1), 2018),
                    ("heisei", (1989, 1, 8), 1988),
                    ("showa", (1926, 12, 25), 1925),
                    ("taisho", (1912, 7, 30), 1911),
                    ("meiji", (1873, 1, 1), 1867),
                ];
                match eras.iter().find(|e| key >= e.1) {
                    Some(e) => (e.0, year - e.2),
                    None => before_common(year),
                }
            }
            Calendar::Roc => {
                if year >= 1 {
                    ("roc", year)
                } else {
                    ("broc", 1 - year)
                }
            }
            Calendar::Buddhist => ("be", year),
            Calendar::Coptic => ("am", year),
            Calendar::Ethiopic => {
                if year >= 1 {
                    ("am", year)
                } else {
                    ("aa", year + 5500)
                }
            }
            Calendar::Ethioaa => ("aa", year),
            Calendar::Indian => ("shaka", year),
            Calendar::IslamicCivil | Calendar::IslamicTbla => {
                if year >= 1 {
                    ("ah", year)
                } else {
                    ("bh", 1 - year)
                }
            }
            Calendar::Persian => ("ap", year),
            Calendar::Hebrew => ("am", year),
        })
    }

    /// El ano de calendario de una era y un ano dentro de ella. `None` si la era no es suya.
    fn year_from_era(self, era: &str, y: i64) -> Option<i64> {
        use Calendar::*;
        Some(match (self, era) {
            (Gregory | Japanese, "ce" | "ad") => y,
            (Gregory | Japanese, "bce" | "bc") => 1 - y,
            (Japanese, "reiwa") => y + 2018,
            (Japanese, "heisei") => y + 1988,
            (Japanese, "showa") => y + 1925,
            (Japanese, "taisho") => y + 1911,
            (Japanese, "meiji") => y + 1867,
            (Roc, "roc") => y,
            (Roc, "broc") => 1 - y,
            (Buddhist, "be") => y,
            (Coptic, "am") => y,
            (Ethiopic, "am") => y,
            (Ethiopic, "aa") => y - 5500,
            (Ethioaa, "aa") => y,
            (Indian, "shaka") => y,
            (IslamicCivil | IslamicTbla, "ah") => y,
            (IslamicCivil | IslamicTbla, "bh") => 1 - y,
            (Persian, "ap") => y,
            (Hebrew, "am") => y,
            _ => return None,
        })
    }
}

fn check_year(year: i64) -> R<()> {
    if year.unsigned_abs() > YEAR_LIMIT as u64 {
        return Err(Error::range("date is outside of supported range"));
    }
    Ok(())
}

/// CalendarISOToDate: lo que leen los accesores.
pub struct CalendarDate {
    pub era: Option<(&'static str, i64)>,
    pub year: i64,
    pub month: u8,
    pub month_code: MonthCode,
    pub day: u8,
    pub day_of_year: i64,
    pub days_in_month: u8,
    pub days_in_year: i64,
    pub months_in_year: u8,
    pub in_leap_year: bool,
}

impl Calendar {
    pub fn date(self, iso: IsoDate) -> CalendarDate {
        let (year, month, day) = self.from_iso(iso);
        let shape = self.shape(year);
        let in_leap_year = match self {
            Calendar::Hebrew => hebrew_leap(year),
            Calendar::Coptic | Calendar::Ethiopic | Calendar::Ethioaa => shape.len[12] == 6,
            Calendar::IslamicCivil | Calendar::IslamicTbla => shape.len[11] == 30,
            Calendar::Persian => shape.len[11] == 30,
            Calendar::Indian => shape.len[0] == 31,
            _ => shape.len[1] == 29,
        };
        CalendarDate {
            era: self.era(year, iso),
            year,
            month,
            month_code: self.month_code(year, month),
            day,
            day_of_year: shape.days_before(month) + i64::from(day),
            days_in_month: shape.month_days(month),
            days_in_year: shape.days(),
            months_in_year: shape.months,
            in_leap_year,
        }
    }
}

/// Los campos de calendario de un objeto, ya convertidos.
#[derive(Default, Clone)]
pub struct Fields {
    pub era: Option<String>,
    pub era_year: Option<f64>,
    pub year: Option<f64>,
    pub month: Option<f64>,
    pub month_code: Option<MonthCode>,
    pub day: Option<f64>,
}

impl Fields {
    /// CalendarMergeFields: lo que da `add` manda, y arrastra lo que dependia de ello.
    pub fn merge(mut self, add: &Fields) -> Fields {
        if add.month.is_some() || add.month_code.is_some() {
            (self.month, self.month_code) = (None, None);
        }
        if add.era.is_some() || add.era_year.is_some() || add.year.is_some() {
            (self.era, self.era_year, self.year) = (None, None, None);
        }
        Fields {
            era: add.era.clone().or(self.era),
            era_year: add.era_year.or(self.era_year),
            year: add.year.or(self.year),
            month: add.month.or(self.month),
            month_code: add.month_code.or(self.month_code),
            day: add.day.or(self.day),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum FieldsFor {
    Date,
    YearMonth,
    MonthDay,
}

/// Un numero de los campos como entero acotado (los que no caben dan luego `RangeError`).
fn int(x: f64) -> i64 {
    x.clamp(-1e12, 1e12) as i64
}

impl Calendar {
    /// Los TypeError de los campos que faltan, antes que cualquier RangeError.
    fn require(self, f: &Fields, kind: FieldsFor) -> R<()> {
        let missing = |what: &str| Err(Error::type_(format!("required property '{what}' is missing or undefined")));
        if self.has_eras() && f.era.is_some() != f.era_year.is_some() {
            return Err(Error::type_("era and eraYear must be given together"));
        }
        let has_year = f.year.is_some() || f.era_year.is_some();
        // Fuera de ISO, un mes por numero no dice que mes es sin el ano.
        let needs_year = kind != FieldsFor::MonthDay || (self != Calendar::Iso && (f.month_code.is_none() || f.month.is_some()));
        if needs_year && !has_year {
            return missing("year");
        }
        if kind != FieldsFor::YearMonth && f.day.is_none() {
            return missing("day");
        }
        if f.month.is_none() && f.month_code.is_none() {
            return missing("month");
        }
        Ok(())
    }

    /// El ano de los campos, si lo dan.
    fn resolve_year(self, f: &Fields) -> R<Option<i64>> {
        let year = f.year.map(int);
        let (Some(era), Some(era_year), true) = (&f.era, f.era_year, self.has_eras()) else { return Ok(year) };
        let from_era = self.year_from_era(era, int(era_year)).ok_or_else(|| Error::range("invalid era"))?;
        if year.is_some_and(|y| y != from_era) {
            return Err(Error::range("year and eraYear disagree"));
        }
        Ok(Some(from_era))
    }

    /// Mes de los campos en `year`, segun el desbordamiento.
    fn resolve_month(self, f: &Fields, year: i64, reject: bool) -> R<u8> {
        let months = self.shape(year).months;
        let Some(code) = f.month_code else {
            let m = int(f.month.unwrap_or(1.0)).max(1);
            if reject && m > i64::from(months) {
                return Err(Error::range("month out of range"));
            }
            return Ok(m.min(i64::from(months)) as u8);
        };
        let month = match self.ordinal(year, code) {
            Some(m) => m,
            None if !reject => code.0 + 1,
            None => return Err(Error::range("month code is not in that year")),
        };
        if f.month.is_some_and(|m| int(m) != i64::from(month)) {
            return Err(Error::range("month and monthCode disagree"));
        }
        Ok(month)
    }

    fn check_code(self, f: &Fields) -> R<()> {
        match f.month_code {
            Some(c) if !self.code_exists(c) => Err(Error::range("invalid month code")),
            _ => Ok(()),
        }
    }

    fn resolve_date(self, f: &Fields, year: i64, reject: bool) -> R<IsoDate> {
        check_year(year)?;
        let month = self.resolve_month(f, year, reject)?;
        let max = self.shape(year).month_days(month);
        let day = int(f.day.unwrap_or(1.0)).max(1);
        if reject && day > i64::from(max) {
            return Err(Error::range("day out of range"));
        }
        self.to_iso(year, month, day.min(i64::from(max)) as u8)
    }

    /// CalendarDateFromFields.
    pub fn date_from_fields(self, f: &Fields, reject: bool) -> R<IsoDate> {
        self.require(f, FieldsFor::Date)?;
        self.check_code(f)?;
        let year = self.resolve_year(f)?.unwrap_or(0);
        self.resolve_date(f, year, reject)?.check_limits()
    }

    /// CalendarYearMonthFromFields: el primer dia del mes.
    pub fn year_month_from_fields(self, f: &Fields, reject: bool) -> R<IsoDate> {
        self.require(f, FieldsFor::YearMonth)?;
        self.check_code(f)?;
        let year = self.resolve_year(f)?.unwrap_or(0);
        check_year(year)?;
        let month = self.resolve_month(f, year, reject)?;
        let date = self.to_iso(year, month, 1)?;
        if !date.year_month_within_limits() {
            return Err(Error::range("year-month is outside of supported range"));
        }
        Ok(date)
    }

    /// CalendarMonthDayFromFields: la fecha de referencia, la ultima hasta 1972 con ese codigo
    /// de mes y ese dia (o la primera posterior).
    pub fn month_day_from_fields(self, f: &Fields, reject: bool) -> R<IsoDate> {
        self.require(f, FieldsFor::MonthDay)?;
        self.check_code(f)?;
        let year = self.resolve_year(f)?;
        if self == Calendar::Iso {
            // El ano solo decide si es bisiesto: vale su equivalente del ciclo de 400.
            let year = f.year.map_or(1972, |y| 2000 + y.rem_euclid(400.0) as i64);
            let d = self.resolve_date(f, year, reject)?;
            return IsoDate::new(1972, d.month, d.day);
        }
        let (code, day) = match year {
            // Con ano, el dia se ajusta en ese ano (dentro de los limites).
            Some(y) => {
                let date = self.resolve_date(f, y, reject)?.check_limits()?;
                let (y, m, d) = self.from_iso(date);
                (self.month_code(y, m), d)
            }
            None => {
                let code = f.month_code.unwrap_or((1, false));
                if f.month.is_some_and(|m| int(m) != i64::from(code.0 + u8::from(code.1))) && self != Calendar::Hebrew {
                    return Err(Error::range("month and monthCode disagree"));
                }
                let max = self.longest_month(code);
                let day = int(f.day.unwrap_or(1.0)).max(1);
                if reject && day > i64::from(max) {
                    return Err(Error::range("day out of range"));
                }
                (code, day.min(i64::from(max)) as u8)
            }
        };
        self.reference_date(code, day)
    }

    fn reference_date(self, code: MonthCode, day: u8) -> R<IsoDate> {
        let limit = epoch_days(1972, 12, 31);
        let top = self.from_iso(IsoDate { year: 1972, month: 12, day: 31 }).0;
        let found = |year: i64| {
            let month = self.ordinal(year, code)?;
            let shape = self.shape(year);
            (day <= shape.month_days(month)).then(|| shape.start + shape.days_before(month) + i64::from(day) - 1)
        };
        // Los meses y dias mas raros salen en pocos decenios.
        let back = (0..60).find_map(|i| found(top - i).filter(|d| *d <= limit));
        let days = back.or_else(|| (0..60).find_map(|i| found(top + i))).ok_or_else(|| Error::range("month and day never occur"))?;
        IsoDate::from_days(days)
    }

    fn longest_month(self, code: MonthCode) -> u8 {
        let top = self.from_iso(IsoDate { year: 1972, month: 12, day: 31 }).0;
        (0..40).filter_map(|i| Some(self.shape(top - i).month_days(self.ordinal(top - i, code)?))).max().unwrap_or(30)
    }

    /// CalendarDateAdd.
    pub fn date_add(self, date: IsoDate, dur: DateDur, reject: bool) -> R<IsoDate> {
        let (year, month, day) = self.from_iso(date);
        let code = self.month_code(year, month);
        let target = year.saturating_add(dur.years);
        check_year(target)?;
        let month = match self.ordinal(target, code) {
            Some(m) => m,
            None if !reject => code.0 + 1,
            None => return Err(Error::range("month code is not in that year")),
        };
        let index = (self.month_index(target) + i64::from(month) - 1).saturating_add(dur.months);
        let (year, month) = self.month_at_index(index)?;
        let max = self.shape(year).month_days(month);
        if reject && day > max {
            return Err(Error::range("day out of range"));
        }
        let regulated = self.to_iso(year, month, day.min(max))?;
        let extra = dur.weeks.saturating_mul(7).saturating_add(dur.days);
        regulated.add_days(extra)?.check_limits()
    }

    /// Si sumar anos y meses (sin ajustar el dia) pasa de `two`: al sumar solo anos, ni por el
    /// codigo del mes ni por el mes en que cae.
    fn surpasses(self, sign: i64, one: (i64, u8, u8), two: (i64, u8, u8), years: i64, months: i64) -> bool {
        let (y, m, d) = one;
        let code = self.month_code(y, m);
        let past = |a: (i64, i64, i64), b: (i64, i64, i64)| if sign > 0 { a > b } else { a < b };
        let target = y + years;
        if months == 0 {
            // Por codigo de mes: el intercalar va detras del mes de su numero.
            let key = |c: MonthCode| i64::from(c.0) * 2 + i64::from(c.1);
            if past((target, key(code), i64::from(d)), (two.0, key(self.month_code(two.0, two.1)), i64::from(two.2))) {
                return true;
            }
        }
        let index = self.month_index(target) + i64::from(self.ordinal_constrained(target, code)) - 1 + months;
        let Ok((year, month)) = self.month_at_index(index) else { return true };
        past((year, i64::from(month), i64::from(d)), (two.0, i64::from(two.1), i64::from(two.2)))
    }

    /// CalendarDateUntil.
    pub fn date_until(self, a: IsoDate, b: IsoDate, largest: Unit) -> R<DateDur> {
        let sign: i64 = match b.cmp(&a) {
            std::cmp::Ordering::Equal => return Ok(DateDur::default()),
            std::cmp::Ordering::Greater => 1,
            std::cmp::Ordering::Less => -1,
        };
        let (mut years, mut months) = (0i64, 0i64);
        let one = self.from_iso(a);
        let two = self.from_iso(b);
        let mut from = a.epoch_days();
        if largest <= Unit::Month {
            // Contando en meses no hay anos: se cuentan los meses desde la primera fecha.
            if largest == Unit::Year {
                let mut candidate = two.0 - one.0;
                if candidate != 0 {
                    candidate -= sign;
                }
                while !self.surpasses(sign, one, two, candidate, 0) {
                    years = candidate;
                    candidate += sign;
                }
            }
            // Los meses: de una estimacion por el indice de mes, hacia atras y hacia delante.
            let target = one.0 + years;
            let base = self.month_index(target) + i64::from(self.ordinal_constrained(target, self.month_code(one.0, one.1))) - 1;
            let mut candidate = self.month_index(two.0) + i64::from(two.1) - 1 - base;
            candidate -= sign * 2;
            if candidate * sign <= 0 || self.surpasses(sign, one, two, years, candidate) {
                candidate = sign;
            }
            while !self.surpasses(sign, one, two, years, candidate) {
                months = candidate;
                candidate += sign;
            }
            let (year, month) = self.month_at_index(base + months)?;
            let max = self.shape(year).month_days(month);
            from = self.to_iso(year, month, one.2.min(max))?.epoch_days();
        }
        let mut days = b.epoch_days() - from;
        let mut weeks = 0;
        if largest == Unit::Week {
            weeks = days / 7;
            days %= 7;
        }
        Ok(DateDur { years, months, weeks, days })
    }

    /// ISODateToFields: el ano, el codigo de mes y el dia de una fecha.
    pub fn fields(self, date: IsoDate, kind: FieldsFor) -> Fields {
        let (year, month, day) = self.from_iso(date);
        Fields {
            year: (kind != FieldsFor::MonthDay).then_some(year as f64),
            month_code: Some(self.month_code(year, month)),
            day: (kind != FieldsFor::YearMonth).then_some(f64::from(day)),
            ..Fields::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u8, day: u8) -> IsoDate {
        IsoDate { year: y, month: m, day }
    }

    #[test]
    fn known_dates_in_each_calendar() {
        use Calendar::*;
        for (cal, iso, expected) in [
            (Hebrew, d(2024, 10, 3), (5785, 1, 1)),
            (Hebrew, d(2024, 4, 23), (5784, 8, 15)),
            (IslamicCivil, d(2024, 3, 11), (1445, 9, 1)),
            (Persian, d(2024, 3, 20), (1403, 1, 1)),
            (Persian, d(2025, 3, 21), (1404, 1, 1)),
            (Indian, d(2024, 3, 21), (1946, 1, 1)),
            (Indian, d(2025, 3, 22), (1947, 1, 1)),
            (Coptic, d(2024, 9, 11), (1741, 1, 1)),
            (Ethiopic, d(2024, 9, 11), (2017, 1, 1)),
            (Ethioaa, d(2024, 9, 11), (7517, 1, 1)),
            (Roc, d(2024, 1, 1), (113, 1, 1)),
            (Buddhist, d(2024, 1, 1), (2567, 1, 1)),
        ] {
            assert_eq!(cal.from_iso(iso), expected, "{}", cal.id());
            assert_eq!(cal.to_iso(expected.0, expected.1, expected.2).unwrap(), iso, "{}", cal.id());
        }
    }

    #[test]
    fn every_day_round_trips() {
        for cal in ALL {
            for days in (-800_000..800_000).step_by(997).chain(-400..400) {
                let iso = IsoDate::from_days(days).unwrap();
                let (y, m, day) = cal.from_iso(iso);
                assert_eq!(cal.to_iso(y, m, day).unwrap(), iso, "{} {days}", cal.id());
                assert_eq!(cal.month_at_index(cal.month_index(y) + i64::from(m) - 1).unwrap(), (y, m), "{}", cal.id());
            }
        }
    }

    #[test]
    fn differences_and_additions_agree() {
        for cal in ALL {
            for (a, b) in [(0, 1), (0, 29), (0, 31), (100, 40_000), (-500, 800), (59, 425), (11_000, 11_383)] {
                for (a, b) in [(a, b), (b, a)] {
                    let (a, b) = (IsoDate::from_days(a).unwrap(), IsoDate::from_days(b).unwrap());
                    for largest in [Unit::Year, Unit::Month, Unit::Week, Unit::Day] {
                        let dur = cal.date_until(a, b, largest).unwrap();
                        assert_eq!(cal.date_add(a, dur, false).unwrap(), b, "{} {a:?} {b:?} {largest:?} {dur:?}", cal.id());
                    }
                }
            }
        }
    }

    #[test]
    fn huge_amounts_are_rejected_at_once() {
        let start = d(2000, 1, 1);
        for dur in [
            DateDur { years: i64::MAX, ..DateDur::default() },
            DateDur { months: i64::MIN, ..DateDur::default() },
            DateDur { weeks: i64::MAX, ..DateDur::default() },
            DateDur { days: 4_000_000_000, ..DateDur::default() },
        ] {
            for cal in ALL {
                assert!(cal.date_add(start, dur, false).is_err());
            }
        }
        for cal in ALL {
            let a = IsoDate::from_days(-100_000_000).unwrap();
            let b = IsoDate::from_days(100_000_000).unwrap();
            assert!(cal.date_until(a, b, Unit::Month).is_ok());
        }
    }
}
