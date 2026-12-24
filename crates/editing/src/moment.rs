//! Campos de fecha y hora (`date`, `month`, `week`, `time` y `datetime-local`): las partes que
//! el usuario edita una a una, como se escriben en cada idioma y el valor que dan (HTML). Se
//! maqueta y se comporta como en Chrome.

/// Cual de los cinco campos es.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MomentType {
    Date,
    Month,
    Week,
    Time,
    DateTime,
}

impl MomentType {
    pub(crate) fn of(ty: &str) -> Option<MomentType> {
        Some(match ty {
            "date" => MomentType::Date,
            "month" => MomentType::Month,
            "week" => MomentType::Week,
            "time" => MomentType::Time,
            "datetime-local" => MomentType::DateTime,
            _ => return None,
        })
    }
}

/// Una parte editable.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Year,
    Month,
    Week,
    Day,
    Hour,
    Minute,
    Second,
    /// Antes o despues del mediodia.
    Period,
}

/// Un trozo de lo que se ve: una parte o el texto fijo que las separa.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Piece {
    Field(Part),
    Fixed(&'static str),
}

/// Como escribe fechas y horas un idioma.
#[derive(Clone, Copy, Debug)]
pub struct Style {
    /// Orden de dia, mes y año, y lo que va entre ellos.
    order: [Part; 3],
    separator: &'static str,
    /// Reloj de 12 horas.
    pub twelve: bool,
    spanish: bool,
}

impl Default for Style {
    fn default() -> Style {
        Style::of("en-US")
    }
}

impl Style {
    /// El estilo de una etiqueta de idioma (`es-ES`, `en-US`...). Los que no se conocen, dia,
    /// mes y año con reloj de 24 horas.
    pub fn of(language: &str) -> Style {
        use Part::{Day, Month, Year};
        let tag = language.to_ascii_lowercase();
        let (primary, region) = tag.split_once('-').unwrap_or((&tag, ""));
        let american = primary == "en" && matches!(region, "" | "us" | "ph");
        let (order, separator) = match primary {
            _ if american => ([Month, Day, Year], "/"),
            "ja" | "zh" | "ko" | "hu" | "lt" => ([Year, Month, Day], "/"),
            "de" | "ru" | "pl" | "cs" | "da" | "fi" | "nb" | "tr" | "uk" => ([Day, Month, Year], "."),
            _ => ([Day, Month, Year], "/"),
        };
        Style { order, separator, twelve: american, spanish: primary == "es" }
    }

    /// Lo que se ve, de izquierda a derecha.
    pub fn pieces(&self, ty: MomentType, seconds: bool) -> Vec<Piece> {
        use Piece::{Field, Fixed};
        let mut out = Vec::with_capacity(12);
        let date = |out: &mut Vec<Piece>| {
            for (i, part) in self.order.iter().enumerate() {
                if i > 0 {
                    out.push(Fixed(self.separator));
                }
                out.push(Field(*part));
            }
        };
        let time = |out: &mut Vec<Piece>| {
            out.extend([Field(Part::Hour), Fixed(":"), Field(Part::Minute)]);
            if seconds {
                out.extend([Fixed(":"), Field(Part::Second)]);
            }
            if self.twelve {
                out.extend([Fixed(" "), Field(Part::Period)]);
            }
        };
        match ty {
            MomentType::Date => date(&mut out),
            MomentType::Time => time(&mut out),
            MomentType::DateTime => {
                date(&mut out);
                out.push(Fixed(" "));
                time(&mut out);
            }
            MomentType::Month => {
                out.extend([Field(Part::Month), Fixed(if self.spanish { " de " } else { " " }), Field(Part::Year)]);
            }
            MomentType::Week => {
                let word = if self.spanish { "Semana " } else { "Week " };
                out.extend([Fixed(word), Field(Part::Week), Fixed(", "), Field(Part::Year)]);
            }
        }
        out
    }

    fn month_name(&self, month: u32) -> &'static str {
        const ES: [&str; 12] = ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"];
        const EN: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
        let names = if self.spanish { &ES } else { &EN };
        names[(month.clamp(1, 12) - 1) as usize]
    }
}

/// Si un campo de este tipo lleva segundos: los pide `step`, o los trae el valor.
pub fn wants_seconds(step: Option<&str>, value: &str) -> bool {
    let step = step.and_then(|s| {
        let s = s.trim();
        if s.eq_ignore_ascii_case("any") { Some(0.001) } else { s.parse::<f64>().ok().filter(|v| *v > 0.0) }
    });
    let time = value.split_once('T').map_or(value, |(_, t)| t);
    step.is_some_and(|s| s % 60.0 != 0.0) || time.matches(':').count() == 2
}

/// El valor saneado (HTML): el que es valido para el tipo, o vacio.
pub(crate) fn sanitize(ty: MomentType, value: &str) -> String {
    let mut m = Moment::default();
    m.sync(ty, &Style::of("es"), value);
    if m.values == [None; 8] {
        return String::new();
    }
    value.replacen(' ', "T", 1)
}

/// Lo que hay escrito en las partes de un campo. La hora se guarda como se ve (1 a 12 con reloj
/// de 12 horas).
#[derive(Clone, Default, Debug)]
pub struct Moment {
    values: [Option<u32>; 8],
    /// Decimas, centesimas... del valor: no se editan, pero no se pierden.
    fraction: String,
    /// Parte elegida, contando solo las editables.
    pub active: usize,
    /// Cifras ya tecleadas en la parte elegida, y el numero que van formando.
    typed: u32,
    entry: u32,
    /// El valor del que salieron las partes, o que dieron por ultima vez.
    synced: Option<String>,
}

fn days_in(year: u32, month: u32) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => 29,
        2 => 28,
        _ => 31,
    }
}

/// Semanas ISO que tiene un año: 53 si empieza en jueves, o en miercoles y es bisiesto.
fn weeks_in(year: u32) -> u32 {
    let y = u64::from(year);
    let start = |y: u64| (y + y / 4 - y / 100 + y / 400) % 7;
    if start(y) == 4 || start(y.saturating_sub(1)) == 3 { 53 } else { 52 }
}

fn number(s: &str, digits: std::ops::RangeInclusive<usize>) -> Option<u32> {
    (digits.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

impl Moment {
    fn get(&self, part: Part) -> Option<u32> {
        self.values[part as usize]
    }

    fn set(&mut self, part: Part, value: Option<u32>) {
        self.values[part as usize] = value;
    }

    /// Si `value` es otro que el que dieron las partes (lo cambio un script, o el atributo),
    /// las vuelve a sacar de el. Lo que no es un valor valido las deja vacias.
    pub fn sync(&mut self, ty: MomentType, style: &Style, value: &str) {
        if self.synced.as_deref() == Some(value) {
            return;
        }
        self.synced = Some(value.to_string());
        self.typed = 0;
        self.values = [None; 8];
        self.fraction.clear();
        if self.read(ty, style, value).is_none() {
            self.values = [None; 8];
        }
    }

    fn read(&mut self, ty: MomentType, style: &Style, value: &str) -> Option<()> {
        match ty {
            MomentType::Date => self.read_date(value),
            MomentType::Time => self.read_time(style, value),
            MomentType::DateTime => {
                let (date, time) = value.split_once(['T', ' '])?;
                self.read_date(date)?;
                self.read_time(style, time)
            }
            MomentType::Month => {
                let (y, m) = value.split_once('-')?;
                self.set(Part::Year, Some(number(y, 4..=6).filter(|y| *y > 0)?));
                self.set(Part::Month, Some(number(m, 2..=2).filter(|m| (1..=12).contains(m))?));
                Some(())
            }
            MomentType::Week => {
                let (y, w) = value.split_once("-W")?;
                let year = number(y, 4..=6).filter(|y| *y > 0)?;
                self.set(Part::Year, Some(year));
                self.set(Part::Week, Some(number(w, 2..=2).filter(|w| (1..=weeks_in(year)).contains(w))?));
                Some(())
            }
        }
    }

    fn read_date(&mut self, value: &str) -> Option<()> {
        let mut it = value.split('-');
        let (y, m, d) = (it.next()?, it.next()?, it.next()?);
        let year = number(y, 4..=6).filter(|y| *y > 0)?;
        let month = number(m, 2..=2).filter(|m| (1..=12).contains(m))?;
        let day = number(d, 2..=2).filter(|d| (1..=days_in(year, month)).contains(d))?;
        it.next().is_none().then(|| {
            self.set(Part::Year, Some(year));
            self.set(Part::Month, Some(month));
            self.set(Part::Day, Some(day));
        })
    }

    fn read_time(&mut self, style: &Style, value: &str) -> Option<()> {
        let (h, rest) = value.split_once(':')?;
        let hour = number(h, 2..=2).filter(|h| *h < 24)?;
        let (m, s) = match rest.split_once(':') {
            Some((m, s)) => (m, Some(s)),
            None => (rest, None),
        };
        self.set(Part::Minute, Some(number(m, 2..=2).filter(|m| *m < 60)?));
        if let Some(s) = s {
            let (s, fraction) = s.split_once('.').map_or((s, ""), |(s, f)| (s, f));
            self.set(Part::Second, Some(number(s, 2..=2).filter(|s| *s < 60)?));
            if !fraction.is_empty() {
                number(fraction, 1..=3)?;
                self.fraction = fraction.to_string();
            }
        }
        if style.twelve {
            self.set(
                Part::Hour,
                Some(match hour % 12 {
                    0 => 12,
                    h => h,
                }),
            );
            self.set(Part::Period, Some(u32::from(hour >= 12)));
        } else {
            self.set(Part::Hour, Some(hour));
        }
        Some(())
    }

    /// El valor que dan las partes: vacio mientras falte alguna o no formen una fecha.
    pub fn value(&self, ty: MomentType, style: &Style, seconds: bool) -> String {
        self.compose(ty, style, seconds).unwrap_or_default()
    }

    fn compose(&self, ty: MomentType, style: &Style, seconds: bool) -> Option<String> {
        let year = || self.get(Part::Year).filter(|y| *y > 0);
        let date = || {
            let (y, m, d) = (year()?, self.get(Part::Month)?, self.get(Part::Day)?);
            (d <= days_in(y, m)).then(|| format!("{y:04}-{m:02}-{d:02}"))
        };
        let time = || {
            let mut hour = self.get(Part::Hour)?;
            if style.twelve {
                hour = hour % 12 + 12 * self.get(Part::Period)?;
            }
            let mut out = format!("{hour:02}:{:02}", self.get(Part::Minute)?);
            if seconds {
                let s = self.get(Part::Second)?;
                if s > 0 || !self.fraction.is_empty() {
                    out.push_str(&format!(":{s:02}"));
                }
                if !self.fraction.is_empty() {
                    out.push('.');
                    out.push_str(&self.fraction);
                }
            }
            Some(out)
        };
        match ty {
            MomentType::Date => date(),
            MomentType::Time => time(),
            MomentType::DateTime => Some(format!("{}T{}", date()?, time()?)),
            MomentType::Month => Some(format!("{:04}-{:02}", year()?, self.get(Part::Month)?)),
            MomentType::Week => {
                let (y, w) = (year()?, self.get(Part::Week)?);
                (w <= weeks_in(y)).then(|| format!("{y:04}-W{w:02}"))
            }
        }
    }

    /// Lo que se ve en una parte, escrita o por escribir.
    pub fn text(&self, ty: MomentType, style: &Style, part: Part) -> String {
        let named = ty == MomentType::Month;
        let Some(v) = self.get(part) else {
            let hint = match part {
                Part::Day => "dd",
                Part::Month if named && style.spanish => "----------",
                Part::Month if named => "---------",
                Part::Month => "mm",
                Part::Year if matches!(ty, MomentType::Month | MomentType::Week) => "----",
                Part::Year if style.spanish => "aaaa",
                Part::Year => "yyyy",
                _ => "--",
            };
            return hint.to_string();
        };
        match part {
            Part::Year => format!("{v:04}"),
            Part::Month if named => style.month_name(v).to_string(),
            Part::Period => (if v == 0 { "AM" } else { "PM" }).to_string(),
            _ => format!("{v:02}"),
        }
    }

    /// Los limites de una parte.
    fn range(&self, style: &Style, part: Part) -> (u32, u32) {
        match part {
            Part::Year => (1, 275_760),
            Part::Month => (1, 12),
            Part::Week => (1, 53),
            Part::Day => (1, 31),
            Part::Hour if style.twelve => (1, 12),
            Part::Hour => (0, 23),
            Part::Minute | Part::Second => (0, 59),
            Part::Period => (0, 1),
        }
    }

    /// Las partes que se pueden elegir, de izquierda a derecha.
    pub fn parts(ty: MomentType, style: &Style, seconds: bool) -> Vec<Part> {
        style.pieces(ty, seconds).into_iter().filter_map(|p| if let Piece::Field(f) = p { Some(f) } else { None }).collect()
    }

    /// Elige la parte `index`, acotada a las que hay.
    pub fn choose(&mut self, index: usize, count: usize) {
        self.active = index.min(count.saturating_sub(1));
        self.typed = 0;
    }

    /// Una cifra, `a` o `p` en la parte elegida, o un separador para pasar a la siguiente.
    pub fn type_char(&mut self, c: char, style: &Style, parts: &[Part]) {
        let Some(&part) = parts.get(self.active) else { return };
        let next = self.active + 1;
        if part == Part::Period {
            match c.to_ascii_lowercase() {
                'a' => self.set(part, Some(0)),
                'p' => self.set(part, Some(1)),
                _ => {}
            }
            return;
        }
        let Some(digit) = c.to_digit(10) else {
            if matches!(c, '/' | '-' | '.' | ':' | ' ' | ',') && self.typed > 0 {
                self.choose(next, parts.len());
            }
            return;
        };
        let (min, max) = self.range(style, part);
        let before = if self.typed > 0 { self.entry } else { 0 };
        let mut v = before.saturating_mul(10).saturating_add(digit);
        if v > max {
            v = digit;
        }
        self.typed += 1;
        self.entry = v;
        // Un cero a la izquierda se ve como el minimo hasta que llega la cifra siguiente.
        self.set(part, Some(v.max(min)));
        let full = if part == Part::Year { self.typed >= 6 } else { self.typed >= 2 || v.saturating_mul(10) > max };
        if full {
            self.choose(next, parts.len());
        }
    }

    /// Flecha arriba (`up`) o abajo: el numero siguiente, dando la vuelta.
    pub fn step(&mut self, up: bool, style: &Style, parts: &[Part]) {
        let Some(&part) = parts.get(self.active) else { return };
        let (min, max) = self.range(style, part);
        let v = match self.get(part) {
            None if up => min,
            None => max,
            Some(v) if up => {
                if v >= max {
                    min
                } else {
                    v + 1
                }
            }
            Some(v) => {
                if v <= min {
                    max
                } else {
                    v - 1
                }
            }
        };
        self.typed = 0;
        self.set(part, Some(v));
    }

    /// Borra la parte elegida.
    pub fn clear(&mut self, parts: &[Part]) {
        let Some(&part) = parts.get(self.active) else { return };
        self.typed = 0;
        self.set(part, None);
    }

    /// Anota el valor que las partes acaban de dar, para no rehacerlas a partir de el.
    pub fn remember(&mut self, value: &str) {
        self.synced = Some(value.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(m: &Moment, ty: MomentType, style: &Style, seconds: bool) -> String {
        style
            .pieces(ty, seconds)
            .into_iter()
            .map(|p| match p {
                Piece::Field(f) => m.text(ty, style, f),
                Piece::Fixed(s) => s.to_string(),
            })
            .collect()
    }

    fn shown(language: &str, ty: MomentType, value: &str, seconds: bool) -> String {
        let style = Style::of(language);
        let mut m = Moment::default();
        m.sync(ty, &style, value);
        text(&m, ty, &style, seconds)
    }

    #[test]
    fn dates_and_times_are_written_as_each_language_does() {
        use MomentType::{Date, DateTime, Month, Time, Week};
        assert_eq!(shown("es-ES", Date, "", false), "dd/mm/aaaa");
        assert_eq!(shown("es-ES", Date, "2024-03-05", false), "05/03/2024");
        assert_eq!(shown("en-US", Date, "", false), "mm/dd/yyyy");
        assert_eq!(shown("en-US", Date, "2024-03-05", false), "03/05/2024");
        assert_eq!(shown("es-ES", Time, "", false), "--:--");
        assert_eq!(shown("en-US", Time, "", false), "--:-- --");
        assert_eq!(shown("es-ES", Time, "14:07", false), "14:07");
        assert_eq!(shown("en-US", Time, "14:07", false), "02:07 PM");
        assert_eq!(shown("es-ES", Time, "14:07:09", true), "14:07:09");
        assert_eq!(shown("es-ES", DateTime, "2024-03-05T14:07", false), "05/03/2024 14:07");
        assert_eq!(shown("en-US", DateTime, "2024-03-05T14:07", false), "03/05/2024 02:07 PM");
        assert_eq!(shown("es-ES", Month, "2024-03", false), "marzo de 2024");
        assert_eq!(shown("es-ES", Month, "", false), "---------- de ----");
        assert_eq!(shown("en-US", Month, "2024-03", false), "March 2024");
        assert_eq!(shown("es-ES", Week, "2024-W10", false), "Semana 10, 2024");
        assert_eq!(shown("en-US", Week, "", false), "Week --, ----");
        // Lo que no es un valor valido no deja nada escrito.
        assert_eq!(shown("es-ES", Date, "2023-02-29", false), "dd/mm/aaaa");
        assert_eq!(shown("es-ES", Week, "2023-W53", false), "Semana --, ----");
    }

    fn typed(language: &str, ty: MomentType, keys: &str) -> (String, String) {
        let style = Style::of(language);
        let parts = Moment::parts(ty, &style, false);
        let mut m = Moment::default();
        m.sync(ty, &style, "");
        for c in keys.chars() {
            m.type_char(c, &style, &parts);
        }
        (m.value(ty, &style, false), text(&m, ty, &style, false))
    }

    #[test]
    fn typing_fills_one_part_after_another() {
        use MomentType::{Date, Month, Time, Week};
        assert_eq!(typed("es-ES", Date, "05032024").0, "2024-03-05");
        // Una cifra que no admite otra detras salta sola; y un separador tambien.
        assert_eq!(typed("es-ES", Date, "532024").0, "2024-03-05");
        assert_eq!(typed("es-ES", Date, "5/3/2024").0, "2024-03-05");
        assert_eq!(typed("en-US", Date, "03052024").0, "2024-03-05");
        assert_eq!(typed("es-ES", Date, "0503"), (String::new(), "05/03/aaaa".to_string()));
        // Una fecha que no existe no da valor.
        assert_eq!(typed("es-ES", Date, "31022024").0, "");
        assert_eq!(typed("es-ES", Time, "1407").0, "14:07");
        assert_eq!(typed("en-US", Time, "0207p").0, "14:07");
        assert_eq!(typed("en-US", Time, "1207a").0, "00:07");
        assert_eq!(typed("en-US", Time, "0207").0, "");
        assert_eq!(typed("es-ES", Month, "32024").0, "2024-03");
        assert_eq!(typed("es-ES", Week, "102024").0, "2024-W10");
    }

    #[test]
    fn the_arrows_step_the_chosen_part_and_wrap_around() {
        let style = Style::of("es-ES");
        let parts = Moment::parts(MomentType::Time, &style, false);
        let mut m = Moment::default();
        m.sync(MomentType::Time, &style, "23:00");
        m.step(true, &style, &parts);
        assert_eq!(m.value(MomentType::Time, &style, false), "00:00");
        m.choose(1, parts.len());
        m.step(false, &style, &parts);
        assert_eq!(m.value(MomentType::Time, &style, false), "00:59");
        m.clear(&parts);
        assert_eq!(m.value(MomentType::Time, &style, false), "");
        // Las fracciones de segundo del valor no se pierden al editar otra parte.
        m.sync(MomentType::Time, &style, "10:20:30.5");
        m.choose(0, 3);
        m.step(true, &style, &Moment::parts(MomentType::Time, &style, true));
        assert_eq!(m.value(MomentType::Time, &style, true), "11:20:30.5");
    }
}
