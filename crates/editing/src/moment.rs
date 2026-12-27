//! Campos de fecha y hora (`date`, `month`, `week`, `time` y `datetime-local`): las partes que
//! el usuario edita una a una y el valor que dan. Los valores, sus limites y como los escribe
//! cada idioma son de [`sillar_formvalue`]. Se maqueta y se comporta como en Chrome.

pub use sillar_formvalue::{Kind, Limits, MomentType, Part, Piece, Style};

/// Si un campo de este tipo lleva segundos: los pide `step`, o los trae el valor.
pub fn wants_seconds(step: Option<&str>, value: &str) -> bool {
    let step = step.and_then(|s| {
        let s = s.trim();
        if s.eq_ignore_ascii_case("any") { Some(0.001) } else { s.parse::<f64>().ok().filter(|v| *v > 0.0) }
    });
    let time = value.split_once('T').map_or(value, |(_, t)| t);
    step.is_some_and(|s| s % 60.0 != 0.0) || time.matches(':').count() == 2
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
    /// Una parte en la que solo hay ceros y que no admite el cero: se ve asi, y toma su minimo
    /// al salir de ella.
    zeros: Option<Part>,
    /// El valor del que salieron las partes, o que dieron por ultima vez.
    synced: Option<String>,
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
        self.empty();
        self.synced = Some(value.to_string());
        if sillar_formvalue::sanitize(ty, value).is_some() {
            self.read(ty, style.twelve, value);
        }
    }

    /// Deja todas las partes sin escribir.
    pub fn empty(&mut self) {
        *self = Moment { active: self.active, ..Moment::default() };
    }

    /// Las partes de un valor valido.
    fn read(&mut self, ty: MomentType, twelve: bool, value: &str) {
        let (date, time) = match ty {
            MomentType::Date => (Some(value), None),
            MomentType::Time => (None, Some(value)),
            MomentType::DateTime => value.split_once(['T', ' ']).map_or((None, None), |(d, t)| (Some(d), Some(t))),
            MomentType::Month => {
                if let Some((y, m)) = sillar_formvalue::read_month(value) {
                    (self.values[Part::Year as usize], self.values[Part::Month as usize]) = (Some(y), Some(m));
                }
                (None, None)
            }
            MomentType::Week => {
                if let Some((y, w)) = sillar_formvalue::read_week(value) {
                    (self.values[Part::Year as usize], self.values[Part::Week as usize]) = (Some(y), Some(w));
                }
                (None, None)
            }
        };
        if let Some((y, m, d)) = date.and_then(sillar_formvalue::read_date) {
            self.set(Part::Year, Some(y));
            self.set(Part::Month, Some(m));
            self.set(Part::Day, Some(d));
        }
        if let Some(t) = time.and_then(sillar_formvalue::read_time) {
            self.set(Part::Minute, Some(t.minute));
            self.set(Part::Second, t.second);
            self.fraction = t.fraction.to_string();
            self.set(Part::Hour, Some(if twelve { (t.hour + 11) % 12 + 1 } else { t.hour }));
            self.set(Part::Period, twelve.then_some(u32::from(t.hour >= 12)));
        }
    }

    /// El valor que dan las partes: vacio mientras falte alguna o no formen una fecha. Los
    /// segundos sin escribir cuentan como cero.
    pub fn value(&self, ty: MomentType, style: &Style, seconds: bool) -> String {
        self.compose(ty, style, seconds).unwrap_or_default()
    }

    fn compose(&self, ty: MomentType, style: &Style, seconds: bool) -> Option<String> {
        let year = || self.get(Part::Year).filter(|y| *y > 0);
        let date = || {
            let (y, m, d) = (year()?, self.get(Part::Month)?, self.get(Part::Day)?);
            Some(format!("{y:04}-{m:02}-{d:02}"))
        };
        let time = || {
            let mut hour = self.get(Part::Hour)?;
            if style.twelve {
                hour = hour % 12 + 12 * self.get(Part::Period)?;
            }
            let mut out = format!("{hour:02}:{:02}", self.get(Part::Minute)?);
            if seconds {
                let s = self.get(Part::Second).unwrap_or(0);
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
        let value = match ty {
            MomentType::Date => date()?,
            MomentType::Time => time()?,
            MomentType::DateTime => format!("{}T{}", date()?, time()?),
            MomentType::Month => format!("{:04}-{:02}", year()?, self.get(Part::Month)?),
            MomentType::Week => format!("{:04}-W{:02}", year()?, self.get(Part::Week)?),
        };
        // Un 31 de febrero o una semana 53 que el año no tiene no dan valor.
        sillar_formvalue::sanitize(ty, &value).map(|_| value)
    }

    /// Hay partes escritas pero no dan un valor (`validity.badInput`).
    pub fn bad(&self, ty: MomentType, style: &Style, seconds: bool) -> bool {
        Moment::parts(ty, style, seconds).iter().any(|p| self.get(*p).is_some()) && self.compose(ty, style, seconds).is_none()
    }

    /// Lo que se ve en una parte, escrita o por escribir.
    pub fn text(&self, ty: MomentType, style: &Style, part: Part) -> String {
        let named = ty == MomentType::Month;
        if self.zeros == Some(part) {
            return if part == Part::Year { "0000" } else { "00" }.to_string();
        }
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
    fn range(style: &Style, part: Part) -> (u32, u32) {
        match part {
            Part::Year => (1, sillar_formvalue::MAX_YEAR),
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
        self.leave();
        self.active = index.min(count.saturating_sub(1));
    }

    /// Se sale de la parte elegida (tambien al perder el campo el foco).
    pub fn leave(&mut self) {
        self.typed = 0;
        if let Some(part) = self.zeros.take() {
            // En un reloj de 12 horas, las 00 son las 12.
            self.set(part, Some(if part == Part::Hour { 12 } else { 1 }));
        }
    }

    /// Una cifra, o `a` o `p` en la parte del mediodia. Como en Chrome, los separadores no
    /// hacen nada.
    pub fn type_char(&mut self, c: char, style: &Style, parts: &[Part]) {
        let Some(&part) = parts.get(self.active) else { return };
        if part == Part::Period {
            match c.to_ascii_lowercase() {
                'a' => self.set(part, Some(0)),
                'p' => self.set(part, Some(1)),
                _ => {}
            }
            return;
        }
        let Some(digit) = c.to_digit(10) else { return };
        let (min, max) = Self::range(style, part);
        let year = part == Part::Year;
        // Dos cifras llenan una parte (seis el año); las siguientes empiezan de nuevo, menos en
        // el año, que se queda con las ultimas.
        if !year && self.typed >= 2 {
            self.typed = 0;
        }
        let before = if self.typed > 0 { self.entry } else { 0 };
        let v = before.saturating_mul(10).saturating_add(digit) % 1_000_000;
        self.typed += 1;
        self.entry = v;
        let full = if year { self.typed >= 6 } else { self.typed >= 2 || v * 10 > max };
        let shown = v.min(max);
        self.zeros = (shown < min).then_some(part);
        self.set(part, (shown >= min).then_some(shown));
        if full && self.active + 1 < parts.len() {
            self.choose(self.active + 1, parts.len());
        } else if full && shown < min {
            self.leave();
        }
    }

    /// Flecha arriba (`up`) o abajo: el numero siguiente que admiten los limites, dando la
    /// vuelta.
    pub fn step(&mut self, up: bool, style: &Style, parts: &[Part], arrows: &Arrows) {
        let Some(&part) = parts.get(self.active) else { return };
        self.typed = 0;
        self.zeros = None;
        let (lo, hi) = arrows.range(style, part);
        let old = self.get(part);
        let v = match part {
            // Sin año escrito, ambas flechas dan el de hoy.
            Part::Year if old.is_none() => arrows.year.clamp(lo, hi),
            _ => {
                let (step, base) = arrows.step(style, part);
                // El primero y el ultimo de los que caen en el paso.
                let first = lo + (base + step - lo % step) % step;
                let (first, step) = if first <= hi { (first, step) } else { (lo, 1) };
                let last = first + (hi - first) / step * step;
                match old {
                    None if up => first,
                    None => last,
                    Some(v) if up => {
                        let next = if v < first { first } else { first + ((v - first) / step + 1) * step };
                        if next > last { first } else { next }
                    }
                    Some(v) => {
                        if v <= first || v > hi {
                            last
                        } else {
                            first + (v - first - 1) / step * step
                        }
                    }
                }
            }
        };
        self.set(part, Some(v));
    }

    /// Borra la parte elegida.
    pub fn clear(&mut self, parts: &[Part]) {
        let Some(&part) = parts.get(self.active) else { return };
        self.typed = 0;
        self.zeros = None;
        self.set(part, None);
    }

    /// Anota el valor que las partes acaban de dar, para no rehacerlas a partir de el.
    pub fn remember(&mut self, value: &str) {
        self.synced = Some(value.to_string());
    }
}

/// Por donde pasan las flechas: los limites y el paso del campo, y el año en curso.
#[derive(Clone, Copy, Debug)]
pub struct Arrows {
    pub limits: Limits,
    pub year: u32,
}

impl Arrows {
    /// Los numeros que recorre una parte. Como en Chrome, `min` y `max` la acotan cuando
    /// coinciden en todo lo que va delante de ella.
    fn range(&self, style: &Style, part: Part) -> (u32, u32) {
        let whole = Moment::range(style, part);
        let sillar_formvalue::Kind::Moment(ty) = self.limits.kind else { return whole };
        let read = |x: Option<f64>| {
            let value = sillar_formvalue::format(ty, x?)?;
            let mut m = Moment::default();
            m.read(ty, style.twelve, &value);
            Some(m)
        };
        let (min, max) = (read(self.limits.min), read(self.limits.max));
        if part == Part::Year {
            let at = |m: &Option<Moment>, or| m.as_ref().and_then(|m| m.get(Part::Year)).unwrap_or(or);
            let (lo, hi) = (at(&min, whole.0), at(&max, whole.1));
            return if lo <= hi { (lo, hi) } else { whole };
        }
        let (Some(min), Some(max)) = (min, max) else { return whole };
        let before: &[Part] = match part {
            Part::Month | Part::Week => &[Part::Year],
            Part::Day => &[Part::Year, Part::Month],
            Part::Hour => &[Part::Year, Part::Month, Part::Day, Part::Period],
            Part::Minute => &[Part::Year, Part::Month, Part::Day, Part::Period, Part::Hour],
            Part::Second => &[Part::Year, Part::Month, Part::Day, Part::Period, Part::Hour, Part::Minute],
            Part::Year | Part::Period => return whole,
        };
        if before.iter().any(|p| min.get(*p) != max.get(*p)) {
            return whole;
        }
        match (min.get(part), max.get(part)) {
            (Some(lo), Some(hi)) if lo <= hi => (lo, hi),
            _ => whole,
        }
    }

    /// De cuanto en cuanto avanza una parte, y desde donde se cuenta.
    fn step(&self, style: &Style, part: Part) -> (u32, u32) {
        let (unit, size) = match part {
            Part::Hour if style.twelve => (3_600_000, 43_200_000),
            Part::Hour => (3_600_000, 86_400_000),
            Part::Minute => (60_000, 3_600_000),
            Part::Second => (1000, 60_000),
            _ => return (1, 0),
        };
        let Some(step) = self.limits.step.map(|s| s.round() as i64).filter(|s| *s > 0) else { return (1, 0) };
        let step = if step % size == 0 { size } else { step };
        if size % step != 0 || step % unit != 0 {
            return (1, 0);
        }
        let base = (self.limits.base as i64).rem_euclid(size) / unit;
        ((step / unit) as u32, base as u32 % (step / unit) as u32)
    }
}

#[cfg(test)]
mod tests;
