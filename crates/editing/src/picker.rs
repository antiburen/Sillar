//! Lo que hay en el calendario desplegable y en las listas de hora de los campos de fecha y
//! hora: que casillas hay, cuales se admiten, como se recorren con el teclado y que valor dan.
//! Lo pinta y lo maneja sillar-engine.
//!
//! Los valores van en las unidades de [`sillar_formvalue::number`]. Ningun recorrido es abierto:
//! buscar el siguiente valor admitido es una cuenta, con `step` enorme o sin ninguno que valga.

pub mod color;
mod draw;
mod layout;
mod nav;

use crate::forms::{self, Forms};
pub use draw::{Look, Op, Rgb, draw, font};
pub use layout::{Act, Item, Shown, place};
pub use nav::{End, Outcome, Press, State, Stop};
use sillar_dom::{Document, NodeId};
use sillar_formvalue::{Kind, Limits, MAX_YEAR, MomentType, Part, Style, days_from_civil, days_in_month};

const DAY: f64 = 86_400_000.0;
/// Vueltas que da como mucho la busqueda de un valor admitido: la del rango de horas que pasa
/// por medianoche y las de un paso menor que un milisegundo.
const TRIES: usize = 64;

/// Teclas con las que se recorre.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

/// Una casilla: un dia, una semana, un mes o un numero de una columna.
#[derive(Clone, PartialEq, Debug)]
pub struct Cell {
    pub text: String,
    /// El valor que da elegirla; `None` si no se admite.
    pub value: Option<f64>,
    /// Es la del valor del campo (en una semana, toda su fila).
    pub selected: bool,
    /// Es hoy, o la semana o el mes de hoy.
    pub today: bool,
    /// Dia de otro mes que el que se ve.
    pub outside: bool,
    /// Es donde estan las flechas: el valor, o hoy.
    pub cursor: bool,
}

/// El selector abierto en un campo de fecha, hora o color.
pub struct Open {
    /// El foco al abrirlo: si se va a otro sitio, se cierra.
    pub focus: Option<NodeId>,
    /// El valor al abrirlo, que Escape devuelve, y el del ultimo `change`.
    original: String,
    pub changed: String,
    /// La casilla bajo el raton.
    pub hover: Option<usize>,
    pub body: Body,
}

/// Que selector es.
pub enum Body {
    /// El de fecha u hora: donde esta el teclado y que se ve.
    Moment(MomentType, State),
    Color(Box<color::Palette>),
}

impl Open {
    pub fn new(body: Body, focus: Option<NodeId>, value: String) -> Open {
        Open { focus, original: value.clone(), changed: value, hover: None, body }
    }

    /// Se solto el raton, o se vuelve a pulsar: ya no se arrastra nada.
    pub fn release(&mut self) {
        if let Body::Color(palette) = &mut self.body {
            palette.drag = None;
        }
    }

    /// El valor al que vuelve Escape, que ya no dara `change`.
    pub fn restore(&mut self) -> String {
        self.changed.clone_from(&self.original);
        std::mem::take(&mut self.original)
    }
}

/// Un campo de fecha u hora con su selector abierto, tal como esta ahora.
#[derive(Clone, Copy, Debug)]
pub struct Model {
    pub ty: MomentType,
    pub limits: Limits,
    pub style: Style,
    pub seconds: bool,
    /// La hora local, en milisegundos desde 1970.
    pub now: f64,
    /// El valor del campo; `None` si esta vacio.
    pub value: Option<f64>,
}

impl Model {
    pub fn new(ty: MomentType, limits: Limits, style: Style, seconds: bool, now: f64, value: &str) -> Model {
        let now = if now.is_finite() { now } else { 0.0 };
        Model { ty, limits, style, seconds, now, value: sillar_formvalue::number(Kind::Moment(ty), value) }
    }

    /// El selector del campo `n` tal como esta, si sigue siendo de tipo `ty`, a la hora local:
    /// la de ahora mas `offset_ms`.
    pub fn of(forms: &Forms, doc: &Document, n: NodeId, ty: MomentType, offset_ms: f64) -> Option<Model> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64) + offset_ms;
        let c = forms.get(n).filter(|c| c.kind == forms::Kind::Moment(ty))?;
        let value = c.edit.text();
        let limits = forms::limits(doc, n, Kind::Moment(ty));
        let seconds = crate::moment::wants_seconds(doc.attr(n, "step"), value);
        Some(Model::new(ty, limits, forms.moment_style(), seconds, now, value))
    }

    /// Hay calendario o rejilla de meses (la primera seccion del teclado).
    pub fn has_grid(&self) -> bool {
        self.ty != MomentType::Time
    }

    /// Las columnas de hora, de izquierda a derecha.
    pub fn columns(&self) -> Vec<Part> {
        if !matches!(self.ty, MomentType::Time | MomentType::DateTime) {
            return Vec::new();
        }
        let mut out = vec![Part::Hour, Part::Minute];
        if self.seconds {
            out.push(Part::Second);
        }
        if self.style.twelve {
            out.push(Part::Period);
        }
        out
    }

    /// Partes del selector entre las que va el teclado: la rejilla y cada columna.
    pub fn sections(&self) -> usize {
        usize::from(self.has_grid()) + self.columns().len()
    }

    /// El texto con el que se escribe un valor.
    pub fn string(&self, x: f64) -> Option<String> {
        sillar_formvalue::format(self.ty, x)
    }

    /// Lo que puede guardar un campo de este tipo, sin contar `min` ni `max`.
    fn span(&self) -> (f64, f64) {
        let day = |y: i64, m: u32, d: u32| days_from_civil(y, m, d) as f64 * DAY;
        let (first, last) = (day(1, 1, 1), day(i64::from(MAX_YEAR), 9, 13));
        match self.ty {
            MomentType::Date | MomentType::DateTime => (first, last + if self.ty == MomentType::Date { 0.0 } else { DAY - 1.0 }),
            // 0001-W01 empieza el lunes 1 de enero; la ultima, el lunes 8 de septiembre.
            MomentType::Week => (first, day(i64::from(MAX_YEAR), 9, 8)),
            MomentType::Month => (f64::from((1 - 1970) * 12), f64::from((MAX_YEAR as i32 - 1970) * 12 + 8)),
            MomentType::Time => (0.0, DAY - 1.0),
        }
    }

    /// El rango admitido: el del tipo acotado por `min` y `max`.
    fn range(&self) -> (f64, f64) {
        let (lo, hi) = self.span();
        if self.limits.reversed() {
            return (lo, hi);
        }
        (self.limits.min.map_or(lo, |m| m.max(lo)), self.limits.max.map_or(hi, |m| m.min(hi)))
    }

    /// El primer valor admitido desde `x`, hacia delante o hacia atras; `None` si no hay.
    pub fn find(&self, x: f64, forward: bool) -> Option<f64> {
        let (lo, hi) = self.range();
        if lo > hi || x.is_nan() {
            return None;
        }
        let mut x = if forward { x.max(lo) } else { x.min(hi) };
        for _ in 0..TRIES {
            let c = match self.limits.step {
                Some(s) if self.limits.step_mismatch(x) => {
                    let k = (x - self.limits.base) / s;
                    self.limits.base + if forward { k.ceil() } else { k.floor() } * s
                }
                _ => x,
            };
            // Falso tambien con lo que no es un numero.
            if !(c >= lo && c <= hi) {
                return None;
            }
            if self.limits.underflow(c) || self.limits.overflow(c) {
                x = if forward { self.limits.min? } else { self.limits.max? };
                continue;
            }
            let whole = c.round();
            if (c - whole).abs() > 1e-6 {
                x = if forward { c.floor() + 1.0 } else { c.ceil() - 1.0 };
                continue;
            }
            return Some(whole);
        }
        None
    }

    pub fn valid(&self, x: f64) -> bool {
        self.find(x, true) == Some(x)
    }

    /// El primer valor admitido de `[from, from + size)`, o `prefer` si lo es.
    fn within(&self, from: f64, size: f64, prefer: f64) -> Option<f64> {
        if self.valid(prefer) && prefer >= from && prefer < from + size {
            return Some(prefer);
        }
        self.find(from, true).filter(|v| *v < from + size)
    }

    /// Hoy, en las unidades del tipo.
    fn today(&self) -> f64 {
        let day = (self.now / DAY).floor();
        match self.ty {
            MomentType::Date => day * DAY,
            MomentType::Week => monday(day * DAY),
            MomentType::Month => {
                let (y, m, _) = sillar_formvalue::civil_from_days(day as i64);
                ((y - 1970) * 12 + i64::from(m) - 1) as f64
            }
            MomentType::Time => (self.now.rem_euclid(DAY) / 60_000.0).floor() * 60_000.0,
            MomentType::DateTime => (self.now / 60_000.0).floor() * 60_000.0,
        }
    }

    /// Donde esta el teclado: el valor, o hoy.
    pub fn cursor(&self) -> f64 {
        let (lo, hi) = self.span();
        self.value.unwrap_or_else(|| self.today()).clamp(lo, hi)
    }

    /// El mes del cursor, en meses desde enero de 1970: el que se ve si no se paso de pagina.
    pub fn month(&self) -> i64 {
        let x = self.cursor();
        match self.ty {
            MomentType::Month => x as i64,
            MomentType::Time => 0,
            _ => month_of((x / DAY).floor() as i64),
        }
    }

    /// Los meses primero y ultimo que se pueden enseñar.
    pub fn month_bounds() -> (i64, i64) {
        ((1 - 1970) * 12, (i64::from(MAX_YEAR) - 1970) * 12 + 8)
    }

    /// El valor al que lleva una tecla desde el cursor; `None` si no se mueve. `section` es la
    /// parte del selector en la que esta el teclado.
    pub fn go(&self, section: usize, m: Move) -> Option<f64> {
        if let Some(column) = section.checked_sub(usize::from(self.has_grid())) {
            return self.go_column(*self.columns().get(column)?, m);
        }
        let x = self.cursor();
        let (lo, hi) = self.range();
        // Con un valor fuera de `min` y `max`, cualquier tecla lleva al limite.
        if !self.limits.reversed() && x > hi {
            return self.find(hi, false).filter(|v| Some(*v) != self.value);
        }
        if !self.limits.reversed() && x < lo {
            return self.find(lo, true).filter(|v| Some(*v) != self.value);
        }
        let (to, forward) = match self.ty {
            MomentType::Month => (self.go_month_grid(x, m), matches!(m, Move::Right | Move::Down | Move::PageDown | Move::End)),
            MomentType::Week => {
                let to = match m {
                    Move::Left | Move::Up => x - 7.0 * DAY,
                    Move::Right | Move::Down => x + 7.0 * DAY,
                    _ => self.go_days(x, m),
                };
                // El lunes de la semana en la que cae el destino.
                (monday(to), to > x)
            }
            _ => {
                let to = match m {
                    Move::Left => x - DAY,
                    Move::Right => x + DAY,
                    Move::Up => x - 7.0 * DAY,
                    Move::Down => x + 7.0 * DAY,
                    _ => self.go_days(x, m),
                };
                (to, to > x)
            }
        };
        // Vacio y sin moverse (Inicio en el dia 1), el destino es el propio cursor.
        if self.ty == MomentType::DateTime {
            // El dia elegido, a la misma hora; si no se admite, el primero que valga en el o mas
            // alla.
            let start = (to / DAY).floor() * DAY;
            let v = self.within(start, DAY, to).or_else(|| if forward { self.find(start, true) } else { self.find(start + DAY - 1.0, false) });
            return v.filter(|v| Some(*v) != self.value && (self.value.is_none() || (*v > x) == forward));
        }
        self.find(to, forward).filter(|v| Some(*v) != self.value)
    }

    /// Re Pag y Av Pag cambian de mes, e Inicio y Fin van a sus extremos.
    fn go_days(&self, x: f64, m: Move) -> f64 {
        let day = (x / DAY).floor() as i64;
        let rest = x - day as f64 * DAY;
        let month = month_of(day);
        match m {
            Move::PageUp => self.same_day(x, month - 1),
            Move::PageDown => self.same_day(x, month + 1),
            Move::Home => month_start(month) + rest,
            Move::End => month_start(month + 1) - DAY + rest,
            _ => x,
        }
    }

    /// El dia del mes y la hora de `x` en el mes `month`, o su ultimo dia si no llega.
    fn same_day(&self, x: f64, month: i64) -> f64 {
        let day = (x / DAY).floor() as i64;
        let (_, _, d) = sillar_formvalue::civil_from_days(day);
        let (y, mo) = (1970 + month.div_euclid(12), month.rem_euclid(12) as u32 + 1);
        days_from_civil(y, mo, d.min(days_in_month(y.max(0) as u32, mo))) as f64 * DAY + (x - day as f64 * DAY)
    }

    fn go_month_grid(&self, x: f64, m: Move) -> f64 {
        let month = x as i64;
        let year = month - month.rem_euclid(12);
        (match m {
            Move::Left => month - 1,
            Move::Right => month + 1,
            Move::Up => month - 4,
            Move::Down => month + 4,
            Move::PageUp => month - 12,
            Move::PageDown => month + 12,
            Move::Home => year,
            Move::End => year + 11,
        }) as f64
    }

    /// Los cubos de una columna: desde donde, cuanto mide cada uno, cuantos hay y en cual esta
    /// el cursor.
    fn buckets(&self, part: Part) -> (f64, f64, i64, i64) {
        let x = self.cursor();
        let day = if self.ty == MomentType::Time { 0.0 } else { (x / DAY).floor() * DAY };
        let t = x - day;
        let (size, parent) = match part {
            Part::Hour if self.style.twelve => (3_600_000.0, DAY / 2.0),
            Part::Hour => (3_600_000.0, DAY),
            Part::Minute => (60_000.0, 3_600_000.0),
            Part::Second => (1000.0, 60_000.0),
            _ => (DAY / 2.0, DAY),
        };
        let start = day + (t / parent).floor() * parent;
        (start, size, (parent / size) as i64, ((x - start) / size).floor() as i64)
    }

    /// El valor admitido del cubo `at`, cuanto mas parecido al del cursor, mejor.
    fn bucket(&self, part: Part, at: i64) -> Option<f64> {
        let (start, size, count, now) = self.buckets(part);
        let from = start + at.rem_euclid(count) as f64 * size;
        self.within(from, size, self.cursor() + (at.rem_euclid(count) - now) as f64 * size)
    }

    fn go_column(&self, part: Part, m: Move) -> Option<f64> {
        let (_, _, count, now) = self.buckets(part);
        let order: Vec<i64> = match m {
            Move::Up => (1..=count).map(|k| now - k).collect(),
            Move::Down => (1..=count).map(|k| now + k).collect(),
            Move::Home => (0..count).collect(),
            Move::End => (0..count).rev().collect(),
            _ => return None,
        };
        order.into_iter().find_map(|at| self.bucket(part, at)).filter(|v| Some(*v) != self.value)
    }

    /// Las casillas de una columna alrededor del cursor: `rows` como mucho, dando la vuelta.
    pub fn column(&self, part: Part, rows: i64) -> Vec<Cell> {
        let (_, _, count, now) = self.buckets(part);
        let shown = rows.min(count);
        let first = if shown == count { 0 } else { now - shown / 2 };
        (first..first + shown)
            .map(|at| {
                let j = at.rem_euclid(count);
                let text = match part {
                    Part::Period => (if j == 0 { "AM" } else { "PM" }).to_string(),
                    Part::Hour if self.style.twelve => format!("{:02}", if j == 0 { 12 } else { j }),
                    _ => format!("{j:02}"),
                };
                Cell { text, value: self.bucket(part, at), selected: j == now, today: false, outside: false, cursor: j == now }
            })
            .collect()
    }

    /// El primer dia de la semana que abre cada fila: 0 lunes, 6 domingo. Las semanas de un
    /// campo de semana empiezan siempre en lunes.
    fn first_weekday(&self) -> i64 {
        if self.style.sunday_first && self.ty != MomentType::Week { 6 } else { 0 }
    }

    /// La cabecera de la columna de numeros de semana.
    pub fn week_header(&self) -> &'static str {
        if self.style.spanish { "Sem" } else { "Wk" }
    }

    /// Los siete nombres cortos de la cabecera de los dias.
    pub fn weekdays(&self) -> [&'static str; 7] {
        let names = if self.style.spanish { ["L", "M", "X", "J", "V", "S", "D"] } else { ["M", "T", "W", "T", "F", "S", "S"] };
        std::array::from_fn(|i| names[(i + self.first_weekday() as usize) % 7])
    }

    /// El titulo de la pagina que se ve.
    pub fn title(&self, month: i64) -> String {
        let (y, m) = (1970 + month.div_euclid(12), month.rem_euclid(12) as u32 + 1);
        match self.ty {
            MomentType::Month => y.to_string(),
            _ if self.style.spanish => format!("{} de {y}", self.style.month_name(m)),
            _ => format!("{} {y}", self.style.month_name(m)),
        }
    }

    /// Las seis semanas del calendario del mes `month`, cada una con su numero ISO.
    pub fn days(&self, month: i64) -> Vec<(u32, [Cell; 7])> {
        let (y, m) = (1970 + month.div_euclid(12), month.rem_euclid(12) as u32 + 1);
        let first = days_from_civil(y, m, 1);
        let start = first - (first + 3 - self.first_weekday()).rem_euclid(7);
        let (today, selected) = ((self.now / DAY).floor() as i64, self.value.map(|v| (v / DAY).floor() as i64));
        let (lo, hi) = (days_from_civil(1, 1, 1), days_from_civil(i64::from(MAX_YEAR), 9, 13));
        let cursor = (self.cursor() / DAY).floor() as i64;
        (0..6)
            .map(|row| {
                let monday = start + row * 7;
                // El jueves de la fila dice de que año y semana es.
                let thursday = monday - (monday + 3).rem_euclid(7) + 3;
                let (wy, _, _) = sillar_formvalue::civil_from_days(thursday);
                let week = ((thursday - days_from_civil(wy, 1, 1)) / 7 + 1).max(1) as u32;
                let cells = std::array::from_fn(|i| {
                    let day = monday + i as i64;
                    let (cy, cm, cd) = sillar_formvalue::civil_from_days(day);
                    let x = day as f64 * DAY;
                    let value = match self.ty {
                        MomentType::Week => Some(monday as f64 * DAY).filter(|w| self.valid(*w)),
                        MomentType::DateTime => self.within(x, DAY, x + self.cursor().rem_euclid(DAY)),
                        _ => Some(x).filter(|x| self.valid(*x)),
                    };
                    let in_week = |d: i64| self.ty == MomentType::Week && d >= monday && d < monday + 7;
                    Cell {
                        text: if (lo..=hi).contains(&day) && cy >= 1 { cd.to_string() } else { String::new() },
                        value,
                        selected: selected.is_some_and(|s| s == day || in_week(s)),
                        today: today == day,
                        outside: (cy, cm) != (y, m),
                        cursor: cursor == day || in_week(cursor),
                    }
                });
                (week, cells)
            })
            .collect()
    }

    /// Los doce meses del año de `month`.
    pub fn months(&self, month: i64) -> [Cell; 12] {
        let year = month - month.rem_euclid(12);
        std::array::from_fn(|i| {
            let x = (year + i as i64) as f64;
            let name = self.style.month_name(i as u32 + 1);
            Cell {
                text: name.chars().take(3).collect(),
                value: Some(x).filter(|x| self.valid(*x)),
                selected: self.value == Some(x),
                today: self.ty == MomentType::Month && x == self.today(),
                outside: false,
                cursor: self.ty == MomentType::Month && x == self.cursor(),
            }
        })
    }
}

fn month_of(day: i64) -> i64 {
    let (y, m, _) = sillar_formvalue::civil_from_days(day);
    (y - 1970) * 12 + i64::from(m) - 1
}

/// El primer instante del mes `month`, contado desde enero de 1970.
fn month_start(month: i64) -> f64 {
    days_from_civil(1970 + month.div_euclid(12), month.rem_euclid(12) as u32 + 1, 1) as f64 * DAY
}

/// El lunes a medianoche de la semana de `x`.
fn monday(x: f64) -> f64 {
    let day = (x / DAY).floor();
    (day - (day + 3.0).rem_euclid(7.0)) * DAY
}

#[cfg(test)]
mod tests;
