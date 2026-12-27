//! Fechas en el calendario gregoriano: patrones de CLDR por estilo o por campos e intervalos. Las reglas de las
//! zonas horarias las sabe quien llama (`ZoneClock`).

use crate::data::{self, Node};
use crate::pattern::{Part, Piece, fill_str, join, pieces};
use sillar_js_base::date::{days_from_civil, fields};

/// El reloj de quien formatea: segundos al este de UTC de una zona en `t`.
pub trait ZoneClock {
    fn zone_offset(&self, zone: Zone, t: f64) -> i32;
    /// Sin horario de verano, en torno a `t`.
    fn zone_standard(&self, zone: Zone, t: f64) -> i32;
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Zone {
    Utc,
    /// Minutos al este de UTC.
    Offset(i32),
    /// Tabla del anfitrion.
    Local,
    /// Estandar, verano y regla (`E` europea, `U` estadounidense).
    Rule(i32, i32, u8),
    /// La tabla `zones[i]` del runtime.
    Table(u16),
}

#[derive(Default, Clone)]
pub struct Want {
    pub weekday: Option<&'static str>,
    pub era: Option<&'static str>,
    pub year: Option<&'static str>,
    pub month: Option<&'static str>,
    pub day: Option<&'static str>,
    pub day_period: Option<&'static str>,
    pub hour: Option<&'static str>,
    pub minute: Option<&'static str>,
    pub second: Option<&'static str>,
    pub fraction: Option<u32>,
    pub zone_name: Option<&'static str>,
}

#[derive(Clone)]
pub struct DateFormat {
    pub locale: String,
    pub node: Node,
    pub data: &'static str,
    pub calendar: &'static str,
    pub zone: Zone,
    pub zone_name: String,
    pub hour_cycle: Option<&'static str>,
    /// El ciclo que se usaria si hubiera hora, y lo que se pidio antes de rellenarlo: de ahi
    /// salen los formatos de `Temporal`.
    pub hour_default: &'static str,
    pub asked: Want,
    pub date_style: Option<&'static str>,
    pub time_style: Option<&'static str>,
    pub want: Want,
    /// Patrones de fecha y de hora (vacios si no hay) y el que los une.
    pub date_pat: String,
    pub time_pat: String,
    pub glue: String,
    /// Como `glue`, para un intervalo de horas dentro de un dia.
    pub range_glue: String,
}

/// Campos (clase, longitud) de un patron o de un esqueleto.
pub type Skeleton = Vec<(char, usize)>;
/// Candidato: distancia, patron y su esqueleto.
type Candidate = (usize, &'static str, Skeleton);

pub const MS_DAY: f64 = 86_400_000.0;

/// Instante UTC (ms) de las `hour` horas UTC del domingo n-esimo (o ultimo, n = 0) de un mes.
fn nth_sunday(year: f64, month: f64, n: u32, hour: f64) -> f64 {
    let first = days_from_civil(year, month, 1.0);
    let dow = (first + 4.0).rem_euclid(7.0);
    let first_sunday = first + (7.0 - dow) % 7.0;
    let day = if n == 0 {
        let next = if month == 12.0 { days_from_civil(year + 1.0, 1.0, 1.0) } else { days_from_civil(year, month + 1.0, 1.0) };
        let mut d = first_sunday;
        while d + 7.0 < next {
            d += 7.0;
        }
        d
    } else {
        first_sunday + 7.0 * (n as f64 - 1.0)
    };
    day * MS_DAY + hour * 3_600_000.0
}

/// Inicio y fin del horario de verano de un año segun la regla.
pub fn rule_span(rule: u8, std: i32, dst: i32, year: f64) -> (f64, f64) {
    if rule == b'E' {
        (nth_sunday(year, 3.0, 0, 1.0), nth_sunday(year, 10.0, 0, 1.0))
    } else {
        (nth_sunday(year, 3.0, 2, 2.0) - std as f64 * 60_000.0, nth_sunday(year, 11.0, 1, 2.0) - dst as f64 * 60_000.0)
    }
}

/// Grupos de zonas conocidas: (estandar, verano, regla, nombres).
pub fn zone_groups() -> impl Iterator<Item = (i32, i32, u8, &'static str)> {
    let t = data::table("zones");
    (0..t.len()).filter_map(move |i| {
        let (sig, names) = t.s(i).split_once(';')?;
        let mut p = sig.split(',');
        let std = p.next()?.parse().ok()?;
        let dst = p.next()?.parse().ok()?;
        let rule = p.next()?.bytes().next()?;
        Some((std, dst, rule, names))
    })
}

pub fn offset_name(min: i32) -> String {
    format!("{}{:02}:{:02}", if min < 0 { '-' } else { '+' }, min.abs() / 60, min.abs() % 60)
}

// ---- patrones ----

/// Un numero con `n` cifras como minimo (una o dos).
fn pad(v: u32, n: usize) -> String {
    if v >= 100 {
        return v.to_string();
    }
    let mut s = String::with_capacity(2);
    if v >= 10 {
        s.push(char::from(b'0' + (v / 10) as u8));
    } else if n >= 2 {
        s.push('0');
    }
    s.push(char::from(b'0' + (v % 10) as u8));
    s
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Lit(String),
    Field(char, usize),
}

/// Un trozo de un patron: un caracter de texto o un campo.
enum Mark {
    Text(char),
    Field(char, usize),
}

/// Los trozos de un patron, de uno en uno y sin construir nada.
fn marks(p: &str) -> impl Iterator<Item = Mark> {
    let mut chars = p.chars().peekable();
    let mut quoted = false;
    std::iter::from_fn(move || {
        loop {
            let c = chars.next()?;
            if c == '\'' {
                if chars.next_if_eq(&'\'').is_some() {
                    return Some(Mark::Text('\''));
                }
                quoted = !quoted;
            } else if !quoted && c.is_ascii_alphabetic() {
                let mut n = 1;
                while chars.next_if_eq(&c).is_some() {
                    n += 1;
                }
                return Some(Mark::Field(c, n));
            } else {
                return Some(Mark::Text(c));
            }
        }
    })
}

pub fn tokenize(p: &str) -> Vec<Tok> {
    let mut out: Vec<Tok> = Vec::new();
    for mark in marks(p) {
        match mark {
            Mark::Field(c, n) => out.push(Tok::Field(c, n)),
            Mark::Text(c) => match out.last_mut() {
                Some(Tok::Lit(s)) => s.push(c),
                _ => out.push(Tok::Lit(c.to_string())),
            },
        }
    }
    out
}

fn untokenize(toks: &[Tok]) -> String {
    let mut s = String::new();
    for t in toks {
        match t {
            Tok::Field(c, n) => (0..*n).for_each(|_| s.push(*c)),
            Tok::Lit(l) => {
                if l.chars().any(|c| c.is_ascii_alphabetic() || c == '\'') {
                    s.push('\'');
                    s.push_str(&l.replace('\'', "''"));
                    s.push('\'');
                } else {
                    s.push_str(l);
                }
            }
        }
    }
    s
}

/// Clase de un campo para comparar esqueletos.
fn class(c: char) -> char {
    match c {
        'L' => 'M',
        'c' => 'E',
        'K' => 'h',
        'k' => 'H',
        'z' | 'O' | 'v' | 'V' | 'Z' | 'x' | 'X' => 'z',
        c => c,
    }
}

/// Campos (clase, longitud) de un esqueleto o de un patron.
pub fn skeleton(p: &str) -> Vec<(char, usize)> {
    let mut out: Vec<(char, usize)> = Vec::new();
    for t in tokenize(p) {
        if let Tok::Field(c, n) = t
            && c != 'a'
            && !out.iter().any(|f| f.0 == class(c))
        {
            // `E`, `EE` y `EEE` (y la era) son la misma forma abreviada.
            out.push((class(c), if matches!(c, 'E' | 'c' | 'G') { n.max(3) } else { n }));
        }
    }
    out
}

fn is_text(c: char, n: usize) -> bool {
    matches!(c, 'E' | 'G' | 'B') || (c == 'M' && n >= 3)
}

/// Distancia entre lo pedido y un esqueleto con los mismos campos; None si los campos difieren.
fn distance(want: &[(char, usize)], have: &[(char, usize)]) -> Option<usize> {
    if want.len() != have.len() {
        return None;
    }
    let mut d = 0;
    for (c, n) in want {
        let h = have.iter().find(|h| h.0 == *c)?;
        d += if is_text(*c, *n) != is_text(*c, h.1) { 16 } else { n.abs_diff(h.1) };
    }
    Some(d)
}

/// Ajusta un patron a las anchuras pedidas. Un campo pedido con la anchura de su esqueleto
/// conserva la del patron: `yMd` puede dar `dd/MM/y` en un idioma.
fn adjust(pattern: &str, want: &[(char, usize)], have: &[(char, usize)], hour: char, zone: (char, usize)) -> String {
    let mut toks = tokenize(pattern);
    for t in &mut toks {
        if let Tok::Field(c, n) = t {
            let k = class(*c);
            if k == 'z' {
                (*c, *n) = zone;
                continue;
            }
            if matches!(k, 'h' | 'H') {
                *c = hour;
            }
            let Some(w) = want.iter().find(|w| w.0 == k) else { continue };
            let same = have.iter().any(|h| h.0 == k && h.1 == w.1);
            // Minutos y segundos conservan siempre la anchura del patron del idioma.
            if same || matches!(k, 'm' | 's') || is_text(k, *n) != is_text(k, w.1) || (k == 'E' && w.1 <= 3 && *n <= 3) {
                continue;
            }
            *n = w.1;
        }
    }
    untokenize(&toks)
}

impl DateFormat {
    fn hour_char(&self) -> char {
        match self.hour_cycle {
            Some("h11") => 'K',
            Some("h12") => 'h',
            Some("h24") => 'k',
            _ => 'H',
        }
    }
    /// Campo de zona horaria pedido.
    fn zone_field(&self) -> (char, usize) {
        match self.want.zone_name {
            Some("long") => ('z', 4),
            Some("shortOffset") => ('O', 1),
            Some("longOffset") => ('O', 4),
            Some("shortGeneric") => ('v', 1),
            Some("longGeneric") => ('v', 4),
            _ => ('z', 1),
        }
    }
    /// Patron de CLDR que tiene exactamente los campos pedidos.
    fn exact(&self, want: &[(char, usize)]) -> Option<String> {
        let avail = self.node.sub("d.avail");
        // Los patrones de los estilos tambien son candidatos. Su esqueleto no lo declara CLDR,
        // asi que sus campos toman siempre la anchura pedida.
        let styles = [self.node.sub("d.df"), self.node.sub("d.tf")].into_iter().flat_map(|t| (0..4).map(move |i| (t.s(i), t.s(i))));
        let mut best: Option<Candidate> = None;
        for (key, pat) in styles.chain((0..avail.len()).map(|i| avail.entry(i)).map(|(k, p)| (k, p.str()))) {
            let have = skeleton(key);
            if let Some(d) = distance(want, &have)
                && best.as_ref().is_none_or(|b| d < b.0)
            {
                best = Some((d, pat, if key == pat { Vec::new() } else { have }));
            }
        }
        best.map(|(d, pat, have)| {
            if d == 0 { adjust(pat, &[], &have, self.hour_char(), self.zone_field()) } else { adjust(pat, want, &have, self.hour_char(), self.zone_field()) }
        })
    }
    /// Mejor patron de CLDR para unos campos.
    pub fn best(&self, want: &[(char, usize)]) -> String {
        if want.is_empty() {
            return String::new();
        }
        if let Some(p) = self.exact(want) {
            return p;
        }
        let hour = self.hour_char();
        if want.len() == 1 {
            let (c, n) = match want[0] {
                ('h' | 'H', n) => (hour, n),
                ('z', _) => self.zone_field(),
                f => f,
            };
            return (0..n).map(|_| c).collect();
        }
        // El esqueleto que cubra mas campos, y el resto a un lado.
        let avail = self.node.sub("d.avail");
        let mut partial: Option<(Candidate, Skeleton)> = None;
        for i in 0..avail.len() {
            let (key, pat) = avail.entry(i);
            let have = skeleton(key);
            if have.is_empty() || have.len() >= want.len() || !have.iter().all(|h| want.iter().any(|w| w.0 == h.0)) {
                continue;
            }
            let sub: Vec<(char, usize)> = want.iter().filter(|w| have.iter().any(|h| h.0 == w.0)).copied().collect();
            let d = distance(&sub, &have).unwrap_or(99);
            if partial.as_ref().is_none_or(|((e, _, h), _)| have.len() > h.len() || (have.len() == h.len() && d < *e)) {
                partial = Some(((d, pat.str(), have), sub));
            }
        }
        match partial {
            Some(((_, pat, have), sub)) => {
                let rest: Vec<(char, usize)> = want.iter().filter(|w| !sub.iter().any(|s| s.0 == w.0)).copied().collect();
                let main = adjust(pat, &sub, &have, hour, self.zone_field());
                let extra = self.best(&rest);
                if rest.iter().any(|r| matches!(r.0, 'G' | 'z')) { format!("{main} {extra}") } else { format!("{extra} {main}") }
            }
            None => want.iter().map(|w| self.best(&[*w])).collect::<Vec<_>>().join(" "),
        }
    }

    /// Construye los patrones a partir de los campos pedidos.
    pub fn build_from_fields(&mut self) {
        let w = self.want.clone();
        let text = |v: Option<&str>| match v {
            Some("long") => 4,
            Some("narrow") => 5,
            _ => 3,
        };
        let num = |v: Option<&str>| if v == Some("2-digit") { 2 } else { 1 };
        let mut date: Vec<(char, usize)> = Vec::new();
        if let Some(e) = w.era {
            date.push(('G', text(Some(e))));
        }
        if w.year.is_some() {
            date.push(('y', num(w.year)));
        }
        if let Some(m) = w.month {
            date.push(('M', if matches!(m, "numeric" | "2-digit") { num(Some(m)) } else { text(Some(m)) }));
        }
        if w.weekday.is_some() {
            date.push(('E', text(w.weekday)));
        }
        if w.day.is_some() {
            date.push(('d', num(w.day)));
        }
        let mut time: Vec<(char, usize)> = Vec::new();
        let twelve = matches!(self.hour_cycle, Some("h11" | "h12"));
        if let Some(p) = w.day_period
            && (w.hour.is_none() || twelve)
        {
            time.push(('B', if p == "short" { 1 } else { text(Some(p)) }));
        }
        if w.hour.is_some() {
            time.push((if twelve { 'h' } else { 'H' }, num(w.hour)));
        }
        if w.minute.is_some() {
            time.push(('m', num(w.minute)));
        }
        if w.second.is_some() {
            time.push(('s', num(w.second)));
        }
        if w.zone_name.is_some() {
            time.push(('z', self.zone_field().1));
        }
        let all: Vec<(char, usize)> = date.iter().chain(&time).copied().collect();
        let whole = if date.is_empty() || time.is_empty() || w.fraction.is_some() { None } else { self.exact(&all) };
        let mut t = match whole {
            Some(p) => p,
            None => {
                self.date_pat = self.best(&date);
                self.best(&time)
            }
        };
        if let Some(n) = w.fraction {
            let frac: String = (0..n).map(|_| 'S').collect();
            let mut toks = tokenize(&t);
            match toks.iter().position(|k| matches!(k, Tok::Field('s', _))) {
                Some(i) => {
                    toks.insert(i + 1, Tok::Field('S', n as usize));
                    toks.insert(i + 1, Tok::Lit(self.node.sub("n.sym").s(0).to_string()));
                    t = untokenize(&toks);
                }
                None => t = if t.is_empty() { frac } else { format!("{t} {frac}") },
            }
        }
        self.time_pat = t;
        let month = date.iter().find(|d| d.0 == 'M').map_or(0, |d| d.1);
        let idx = match (month, w.weekday.is_some()) {
            (4, true) => 0,
            (4, false) => 1,
            (3, _) => 2,
            _ => 3,
        };
        self.set_glue(idx);
    }

    fn set_glue(&mut self, style: usize) {
        self.glue = self.node.sub("d.dtfat").s(style).to_string();
        self.range_glue = self.node.sub("d.dtf").s(2).to_string();
    }

    /// Construye los patrones a partir de `dateStyle` y `timeStyle`.
    pub fn build_from_styles(&mut self) {
        let idx = |s: &str| ["full", "long", "medium", "short"].iter().position(|x| *x == s).unwrap_or(2);
        if let Some(d) = self.date_style {
            self.date_pat = self.node.sub("d.df").s(idx(d)).to_string();
            self.set_glue(idx(d));
        }
        if let Some(t) = self.time_style {
            let pat = self.node.sub("d.tf").s(idx(t));
            let toks = tokenize(pat);
            let current = toks.iter().find_map(|k| match k {
                Tok::Field(c @ ('h' | 'H' | 'K' | 'k'), _) => Some(*c),
                _ => None,
            });
            let wanted = self.hour_char();
            self.time_pat = if current == Some(wanted) || current.is_none() {
                pat.to_string()
            } else {
                // Otro ciclo horario: se rehace la parte de la hora y se conserva la de la zona.
                let last = toks.iter().rposition(|k| matches!(k, Tok::Field(c, _) if class(*c) != 'z')).unwrap_or(0);
                let core: Vec<(char, usize)> = skeleton(&untokenize(&toks[..=last]))
                    .into_iter()
                    .map(|(c, n)| (if matches!(c, 'h' | 'H') { if matches!(wanted, 'h' | 'K') { 'h' } else { 'H' } } else { c }, n))
                    .collect();
                format!("{}{}", self.best(&core), untokenize(&toks[last + 1..]))
            };
        }
    }

    fn pattern(&self) -> String {
        match (self.date_pat.is_empty(), self.time_pat.is_empty()) {
            (false, false) => fill_str(&self.glue, &[&self.time_pat, &self.date_pat]),
            (false, true) => self.date_pat.clone(),
            _ => self.time_pat.clone(),
        }
    }

    /// `off`: segundos al este de UTC.
    fn gmt(&self, off: i32, long: bool) -> String {
        let f = self.node.sub("tz.fmt");
        let (pos, neg) = f.s(0).split_once(';').unwrap_or(("+HH:mm", "-HH:mm"));
        let sign: String = if off < 0 { neg } else { pos }.chars().take_while(|c| !c.is_ascii_alphabetic()).collect();
        let (h, m, s) = (off.abs() / 3600, off.abs() / 60 % 60, off.abs() % 60);
        let mut body = if long {
            format!("{sign}{h:02}:{m:02}")
        } else if m == 0 && s == 0 {
            format!("{sign}{h}")
        } else {
            format!("{sign}{h}:{m:02}")
        };
        // Las horas solares de antes de 1900 llevan segundos.
        if s != 0 {
            body.push_str(&format!(":{s:02}"));
        }
        fill_str(f.s(1), &[&body])
    }

    fn zone_text(&self, rt: &impl ZoneClock, t: f64, c: char, n: usize) -> String {
        let off = rt.zone_offset(self.zone, t);
        let long = n >= 4;
        if c == 'O' {
            return self.gmt(off, long);
        }
        let names = self.node.sub("tz.meta");
        let w = if long { 'l' } else { 's' };
        if self.zone == Zone::Utc || self.zone_name == "UTC" {
            return names.get_str(&format!("UTC/{w}s")).unwrap_or("UTC").to_string();
        }
        let find = |kind: char| {
            let own = names.get_str(&format!("{}/{w}{kind}", self.zone_name));
            own.or_else(|| names.get_str(&format!("{}/{w}{kind}", data::table("tzmeta").get_str(&self.zone_name)?)))
        };
        let standard = rt.zone_standard(self.zone, t);
        if c != 'v' {
            return find(if off != standard { 'd' } else { 's' }).map_or_else(|| self.gmt(off, long), str::to_string);
        }
        // Nombre generico: el de la zona, el estandar si no cambia de hora, o su pais o ciudad.
        let changes = match self.zone {
            Zone::Local | Zone::Rule(..) | Zone::Table(_) => {
                rt.zone_offset(self.zone, t - 183.0 * MS_DAY) != off || rt.zone_offset(self.zone, t + 183.0 * MS_DAY) != off || off != standard
            }
            _ => false,
        };
        if let Some(s) = if changes { find('g') } else { find('s').or(find('g')) } {
            return s.to_string();
        }
        let place = match data::table("tzcountry").get_str(&self.zone_name).and_then(|c| self.node.sub("dn.region").get_str(c)) {
            Some(c) => c.to_string(),
            None if self.zone_name.starts_with("Etc/") || !self.zone_name.contains('/') => return self.gmt(off, long),
            None => self.zone_name.rsplit('/').next().unwrap_or("").replace('_', " "),
        };
        fill_str(self.node.sub("tz.fmt").s(3), &[&place])
    }

    fn day_period(&self, hour: u32, minute: u32, n: usize) -> Option<&'static str> {
        let rules = data::table("dayperiods").get_str(self.data.split('-').next().unwrap_or(""))?;
        let now = hour * 60 + minute;
        let hm = |s: &str| s.split_once(':').and_then(|(h, m)| Some(h.parse::<u32>().ok()? * 60 + m.parse::<u32>().ok()?));
        let width = match n {
            4 => 'w',
            5 => 'n',
            _ => 'a',
        };
        let mut found = None;
        for r in rules.split(';') {
            let Some((name, span)) = r.split_once('=') else { continue };
            let Some((a, b)) = span.split_once('-').and_then(|(a, b)| Some((hm(a)?, hm(b)?))) else { continue };
            let hit = if a == b {
                now == a
            } else if a < b {
                (a..b).contains(&now)
            } else {
                now >= a || now < b
            };
            if hit
                && name != "midnight"
                && let Some(s) = self.node.sub("d.dp").get_str(&format!("{name}-{width}"))
            {
                if a == b {
                    return Some(s);
                }
                found = found.or(Some(s));
            }
        }
        found
    }

    /// Formatea un instante con un patron.
    fn format_with(&self, rt: &impl ZoneClock, pattern: &str, t: f64) -> Vec<Part> {
        let local = t + rt.zone_offset(self.zone, t) as f64 * 1000.0;
        let f = fields(local);
        let (year, month, day, hour, minute, second, ms, weekday) =
            (f[0], f[1] as usize % 12, f[2] as u32, f[3] as u32, f[4] as u32, f[5] as u32, f[6] as u32, f[7] as usize % 7);
        let mut out: Vec<Part> = Vec::with_capacity(16);
        for mark in marks(pattern) {
            match mark {
                Mark::Text(l) => match out.last_mut() {
                    Some(p) if p.0 == "literal" => p.1.push(l),
                    _ => out.push(("literal", l.to_string())),
                },
                Mark::Field(c, n) => {
                    let w3 = |n: usize| match n {
                        4 => 1,
                        5 => 2,
                        _ => 0,
                    };
                    let part: Part = match c {
                        'G' => ("era", self.node.sub("d.era").s(w3(n) * 2 + usize::from(year > 0.0)).to_string()),
                        'y' | 'Y' | 'u' | 'r' => {
                            let y = if year > 0.0 { year } else { 1.0 - year };
                            ("year", if n == 2 { pad((y as i64 % 100) as u32, 2) } else { format!("{:0n$}", y as i64) })
                        }
                        'M' | 'L' => (
                            "month",
                            match n {
                                1 | 2 => pad(month as u32 + 1, n),
                                _ => self.node.sub("d.mon").at(w3(n) + if c == 'L' { 3 } else { 0 }).s(month).to_string(),
                            },
                        ),
                        'd' => ("day", pad(day, n.min(2))),
                        'E' | 'c' | 'e' => {
                            let w = match n {
                                4 => 1,
                                5 => 2,
                                6 => 3,
                                _ => 0,
                            };
                            ("weekday", self.node.sub("d.day").at(w + if c == 'c' { 4 } else { 0 }).s(weekday).to_string())
                        }
                        'a' => ("dayPeriod", self.node.sub("d.ampm").s(w3(n) * 2 + usize::from(hour >= 12)).to_string()),
                        'B' | 'b' => {
                            ("dayPeriod", self.day_period(hour, minute, n).unwrap_or_else(|| self.node.sub("d.ampm").s(usize::from(hour >= 12))).to_string())
                        }
                        'h' => ("hour", pad(if hour.is_multiple_of(12) { 12 } else { hour % 12 }, n.min(2))),
                        'K' => ("hour", pad(hour % 12, n.min(2))),
                        'H' => ("hour", pad(hour, n.min(2))),
                        'k' => ("hour", pad(if hour == 0 { 24 } else { hour }, n.min(2))),
                        'm' => ("minute", pad(minute, n.min(2))),
                        's' => ("second", pad(second, n.min(2))),
                        'S' => ("fractionalSecond", format!("{ms:03}").chars().chain(std::iter::repeat('0')).take(n.min(9)).collect()),
                        'z' | 'v' | 'O' | 'V' | 'Z' | 'x' | 'X' => {
                            ("timeZoneName", self.zone_text(rt, t, if matches!(c, 'z' | 'v' | 'O') { c } else { 'O' }, n))
                        }
                        _ => continue,
                    };
                    out.push(part);
                }
            }
        }
        // Como los demas navegadores, sin espacios finos: hay paginas que buscan el normal.
        for p in &mut out {
            if p.1.contains(['\u{202f}', '\u{2009}']) {
                p.1 = p.1.replace(['\u{202f}', '\u{2009}'], " ");
            }
        }
        out
    }

    pub fn parts(&self, rt: &impl ZoneClock, t: f64) -> Vec<Part> {
        self.format_with(rt, &self.pattern(), t)
    }

    /// Patron de intervalo de CLDR para un patron simple y el mayor campo que cambia.
    fn interval(&self, pattern: &str, diff: char) -> Option<(String, String)> {
        let want = skeleton(pattern);
        let table = self.node.sub("d.int");
        let hour = self.hour_char();
        let mut best: Option<Candidate> = None;
        for i in 0..table.len() {
            let (key, pat) = table.entry(i);
            let Some((skel, field)) = key.split_once('/') else { continue };
            if field.chars().next().map(class) != Some(class(diff)) && !(diff == 'a' && matches!(field, "a" | "B")) {
                continue;
            }
            let have = skeleton(skel);
            if let Some(d) = distance(&want, &have)
                && best.as_ref().is_none_or(|b| d < b.0)
            {
                best = Some((d, pat.str(), have));
            }
        }
        let (_, pat, have) = best?;
        let toks = tokenize(pat);
        // El segundo tramo empieza en el primer campo repetido.
        let mut seen: Vec<char> = Vec::new();
        let mut cut = None;
        for (i, t) in toks.iter().enumerate() {
            if let Tok::Field(c, _) = t {
                if seen.contains(&class(*c)) {
                    cut = Some(i);
                    break;
                }
                seen.push(class(*c));
            }
        }
        let cut = cut?;
        let fit = |t: &[Tok]| adjust(&untokenize(t), &want, &have, hour, self.zone_field());
        Some((fit(&toks[..cut]), fit(&toks[cut..])))
    }

    /// Une los dos extremos completos con el separador del idioma.
    fn join_range(&self, out: &mut Vec<Part>, src: &mut Vec<&'static str>, x: Vec<Part>, y: Vec<Part>) {
        for piece in pieces(self.node.get_str("d.intfb").unwrap_or("{0} – {1}")) {
            let (parts, s) = match piece {
                Piece::Lit(l) => (vec![("literal", l.replace('\u{2009}', " "))], "shared"),
                Piece::Arg(0) => (x.clone(), "startRange"),
                Piece::Arg(_) => (y.clone(), "endRange"),
            };
            src.extend(parts.iter().map(|_| s));
            out.extend(parts);
        }
    }

    /// Partes de un intervalo y origen de cada una.
    pub fn range_parts(&self, rt: &impl ZoneClock, a: f64, b: f64) -> (Vec<Part>, Vec<&'static str>) {
        let la = fields(a + rt.zone_offset(self.zone, a) as f64 * 1000.0);
        let lb = fields(b + rt.zone_offset(self.zone, b) as f64 * 1000.0);
        let diff = if (la[0] > 0.0) != (lb[0] > 0.0) {
            'G'
        } else if la[0] != lb[0] {
            'y'
        } else if la[1] != lb[1] {
            'M'
        } else if la[2] != lb[2] {
            'd'
        } else if (la[3] >= 12.0) != (lb[3] >= 12.0) {
            'a'
        } else if la[3] != lb[3] {
            'h'
        } else if la[4] != lb[4] {
            'm'
        } else {
            's'
        };
        let date_level = matches!(diff, 'G' | 'y' | 'M' | 'd');
        // Si lo que cambia no esta en el formato, se añade: si no, los extremos se confundirian.
        if date_level && diff != 'G' {
            let mut date = skeleton(&self.date_pat);
            if date.is_empty() && !self.time_pat.is_empty() && !skeleton(&self.time_pat).iter().any(|f| matches!(f.0, 'd' | 'E')) {
                let pat = self.best(&[('y', 1), ('M', 1), ('d', 1)]);
                let glue = self.node.sub("d.dtfat").s(3);
                let full = fill_str(glue, &[&self.time_pat, &pat]);
                let mut out = Vec::new();
                let mut src = Vec::new();
                self.join_range(&mut out, &mut src, self.format_with(rt, &full, a), self.format_with(rt, &full, b));
                return (out, src);
            }
            if diff == 'y' && self.time_pat.is_empty() && date.iter().any(|f| f.0 == 'M') && !date.iter().any(|f| f.0 == 'y') {
                date.push(('y', 1));
                let full = self.best(&date);
                let mut out = Vec::new();
                let mut src = Vec::new();
                self.join_range(&mut out, &mut src, self.format_with(rt, &full, a), self.format_with(rt, &full, b));
                return (out, src);
            }
        }
        let (pa, pb) = (self.parts(rt, a), self.parts(rt, b));
        if join(&pa) == join(&pb) {
            let n = pa.len();
            return (pa, vec!["shared"; n]);
        }
        let mut out: Vec<Part> = Vec::new();
        let mut src: Vec<&'static str> = Vec::new();
        // Intervalo dentro de un patron simple (solo fecha o solo hora).
        let simple = |out: &mut Vec<Part>, src: &mut Vec<&'static str>, pattern: &str| {
            let diff = if matches!(self.hour_cycle, Some("h11" | "h12")) || !matches!(diff, 'a' | 'h') { diff } else { 'H' };
            match self.interval(pattern, diff) {
                Some((first, second)) => {
                    let (x, y) = (self.format_with(rt, &first, a), self.format_with(rt, &second, b));
                    let repeated = |p: &Part| p.0 != "literal" && x.iter().any(|q| q.0 == p.0) && y.iter().any(|q| q.0 == p.0);
                    for (list, s) in [(&x, "startRange"), (&y, "endRange")] {
                        for (i, p) in list.iter().enumerate() {
                            let inner = p.0 == "literal" && i > 0 && i + 1 < list.len() && repeated(&list[i - 1]) && repeated(&list[i + 1]);
                            src.push(if repeated(p) || inner { s } else { "shared" });
                            out.push(p.clone());
                        }
                    }
                }
                None => self.join_range(out, src, self.format_with(rt, pattern, a), self.format_with(rt, pattern, b)),
            }
        };
        match (self.date_pat.is_empty(), self.time_pat.is_empty()) {
            (false, false) if date_level => self.join_range(&mut out, &mut src, pa, pb),
            (false, false) => {
                let date = self.format_with(rt, &self.date_pat, a);
                let mut time = Vec::new();
                let mut tsrc = Vec::new();
                simple(&mut time, &mut tsrc, &self.time_pat);
                let (mut date, mut time) = (Some(date), Some((time, tsrc)));
                for piece in pieces(&self.range_glue) {
                    match piece {
                        Piece::Lit(l) => {
                            out.push(("literal", l.to_string()));
                            src.push("shared");
                        }
                        Piece::Arg(0) => {
                            let (p, s) = time.take().unwrap_or_default();
                            out.extend(p);
                            src.extend(s);
                        }
                        Piece::Arg(_) => {
                            for p in date.take().unwrap_or_default() {
                                out.push(p);
                                src.push("shared");
                            }
                        }
                    }
                }
            }
            (false, true) => simple(&mut out, &mut src, &self.date_pat),
            _ => simple(&mut out, &mut src, &self.time_pat),
        }
        (out, src)
    }
}

/// Ciclo horario habitual de una region: "h11", "h12", "h23" o "h24".
pub fn default_hour_cycle(lang: &str, region: &str) -> &'static str {
    let t = data::table("timedata");
    let p = t.get_str(&format!("{lang}-{region}")).or(t.get_str(region)).or(t.get_str("001")).unwrap_or("H");
    match p {
        "h" => "h12",
        "K" => "h11",
        "k" => "h24",
        _ => "h23",
    }
}
