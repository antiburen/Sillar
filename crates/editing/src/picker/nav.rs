//! Donde esta el teclado dentro del selector y que hace cada tecla, cada boton y la rueda. El
//! orden del tabulador y lo que hacen los botones son los de Chrome.

use super::{Act, DAY, Model, Move, month_of, month_start};
use sillar_formvalue::MomentType;

/// Un sitio en el que puede estar el teclado.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Stop {
    /// El calendario, la rejilla de meses o, con la lista abierta, la lista.
    #[default]
    Grid,
    Clear,
    Today,
    Column(usize),
    /// El mes y año de la cabecera, que abre la lista de meses.
    Title,
    Prev,
    Next,
}

/// Lo que cambia mientras el selector esta abierto.
#[derive(Clone, Copy, Debug, Default)]
pub struct State {
    pub stop: Stop,
    /// Mes que se ve si se paso de pagina; sin el, el del valor.
    pub month: Option<i64>,
    /// Con la lista de meses abierta, el señalado.
    pub list: Option<i64>,
    /// Rueda acumulada.
    pub(super) wheel: f32,
}

impl State {
    /// Suma muescas de rueda; al llegar a una entera, `Some(true)` si es hacia abajo.
    pub fn notch(&mut self, notches: f32) -> Option<bool> {
        self.wheel += notches.clamp(-8.0, 8.0);
        if self.wheel.abs() < 1.0 {
            return None;
        }
        Some(std::mem::take(&mut self.wheel) < 0.0)
    }
}

/// Una tecla.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Press {
    Move(Move),
    Tab { back: bool },
    Enter,
    Space,
    Escape,
}

/// Como se cierra.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum End {
    /// Con lo que haya en el campo.
    Commit,
    /// Devolviendo el valor que tenia al abrir.
    Restore,
}

/// Lo que tiene que hacer quien maneja el selector.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Outcome {
    /// Lo que hay que escribir en el campo.
    pub set: Option<String>,
    pub end: Option<End>,
}

impl Model {
    /// El sitio del teclado; sin rejilla, se empieza en la primera columna.
    pub(super) fn stop(&self, st: &State) -> Stop {
        if st.stop == Stop::Grid && !self.has_grid() { Stop::Column(0) } else { st.stop }
    }

    /// El mes que se ve.
    pub(super) fn shown_month(&self, st: &State) -> i64 {
        st.list.or(st.month).unwrap_or_else(|| self.month())
    }

    /// El recorrido del tabulador, con lo desactivado incluido.
    fn order(&self, st: &State) -> Vec<Stop> {
        use Stop::{Clear, Grid, Next, Prev, Title, Today};
        if st.list.is_some() {
            return vec![Grid, Prev, Next];
        }
        let columns = (0..self.columns().len()).map(Stop::Column);
        match self.ty {
            MomentType::Time => columns.collect(),
            MomentType::Month => vec![Grid, Clear, Today, Prev, Next],
            _ => [Grid, Clear, Today].into_iter().chain(columns).chain([Title, Prev, Next]).collect(),
        }
    }

    /// Cuanto pasan las flechas de la cabecera: un mes, o un año en la lista y en los meses.
    pub(super) fn page_step(&self, st: &State) -> i64 {
        if st.list.is_some() || self.ty == MomentType::Month { 12 } else { 1 }
    }

    /// Los meses primero y ultimo con algo entre `min` y `max`.
    pub(super) fn page_bounds(&self) -> (i64, i64) {
        let (lo, hi) = self.range();
        if lo > hi {
            return Model::month_bounds();
        }
        match self.ty {
            MomentType::Month => (lo as i64, hi as i64),
            _ => (month_of((lo / DAY).floor() as i64), month_of((hi / DAY).floor() as i64)),
        }
    }

    /// El mes al que lleva una flecha de la cabecera desde `shown`; `None` si esta desactivada.
    pub(super) fn turn(&self, shown: i64, by: i64) -> Option<i64> {
        let (first, last) = self.page_bounds();
        let (unit, at) = (by.abs(), |m: i64| m.div_euclid(by.abs()));
        let more = if by < 0 { at(shown) > at(first) } else { at(shown) < at(last) };
        (more && unit > 0).then(|| (shown + by).clamp(first, last))
    }

    /// El valor que toca al pasar al mes `month`: el dia y la hora del cursor y, si no se admite,
    /// el mas cercano de ese mes; `None` si en el no vale ninguno.
    pub(super) fn in_month(&self, month: i64) -> Option<f64> {
        let (start, end) = (month_start(month), month_start(month + 1));
        let to = self.same_day(self.cursor(), month);
        let (to, start) = if self.ty == MomentType::Week { (super::monday(to), super::monday(start)) } else { (to, start) };
        self.find(to, true).filter(|v| *v < end).or_else(|| self.find(to, false).filter(|v| *v >= start))
    }

    /// Lo que pone «Hoy»; `None` si hoy no se admite.
    pub(super) fn today_value(&self) -> Option<f64> {
        if self.ty != MomentType::DateTime {
            return Some(self.today()).filter(|t| self.valid(*t));
        }
        let day = (self.now / DAY).floor() * DAY;
        self.within(day, DAY, day + self.cursor().rem_euclid(DAY))
    }

    fn enabled(&self, st: &State, stop: Stop) -> bool {
        match stop {
            Stop::Today => self.today_value().is_some(),
            Stop::Prev => self.turn(self.shown_month(st), -self.page_step(st)).is_some(),
            Stop::Next => self.turn(self.shown_month(st), self.page_step(st)).is_some(),
            _ => true,
        }
    }

    fn tab(&self, st: &mut State, back: bool) {
        let order = self.order(st);
        let at = order.iter().position(|s| *s == self.stop(st)).unwrap_or(0);
        let len = order.len();
        let next = (1..=len).map(|k| order[(at + if back { len - k } else { k }) % len]).find(|s| self.enabled(st, *s));
        st.stop = next.unwrap_or_default();
    }

    fn write(&self, x: Option<f64>) -> Outcome {
        Outcome { set: x.and_then(|x| self.string(x)), end: None }
    }

    /// Lo que hace un clic en algo del selector, o activar un boton con el teclado.
    pub fn act(&self, st: &mut State, act: Act) -> Outcome {
        let pick = |x: f64| {
            let mut out = self.write(Some(x));
            // Con la fecha elegida no queda nada que hacer en el calendario.
            out.end = (self.ty != MomentType::DateTime).then_some(End::Commit);
            out
        };
        match act {
            Act::Row(_) | Act::Color(_) => Outcome::default(),
            Act::Clear => Outcome { set: Some(String::new()), end: Some(End::Commit) },
            Act::Today => {
                let Some(x) = self.today_value() else { return Outcome::default() };
                (st.month, st.list) = (None, None);
                pick(x)
            }
            Act::Pick(x) => {
                (st.month, st.stop) = (None, Stop::Grid);
                pick(x)
            }
            Act::Time(column, x) => {
                st.stop = Stop::Column(column);
                self.write(Some(x))
            }
            Act::Title if st.list.is_some() => {
                (st.list, st.stop) = (None, Stop::Title);
                Outcome::default()
            }
            Act::Title => {
                let (first, last) = self.page_bounds();
                (st.list, st.stop) = (Some(self.shown_month(st).clamp(first, last)), Stop::Grid);
                Outcome::default()
            }
            Act::Month(month) => {
                let value = self.in_month(month);
                (st.list, st.month, st.stop) = (None, Some(month), Stop::Grid);
                self.write(value)
            }
            Act::Page(by) => {
                let Some(to) = self.turn(self.shown_month(st), by) else { return Outcome::default() };
                if st.list.is_some() {
                    st.list = Some(to);
                    return Outcome::default();
                }
                st.month = Some(to);
                match self.ty {
                    // En una rejilla de meses solo se pasa de pagina.
                    MomentType::Month => Outcome::default(),
                    // Como en Chrome, pasar de mes lleva consigo el valor; una semana, cuatro.
                    MomentType::Week => {
                        let x = self.cursor() + by as f64 * 28.0 * DAY;
                        self.write(self.find(x, by > 0).or_else(|| self.find(x, by < 0)))
                    }
                    _ => self.write(self.in_month(to)),
                }
            }
        }
    }

    /// Una tecla.
    pub fn press(&self, st: &mut State, press: Press) -> Outcome {
        let stop = self.stop(st);
        let button = match stop {
            Stop::Clear => Some(Act::Clear),
            Stop::Today => Some(Act::Today),
            Stop::Title => Some(Act::Title),
            Stop::Prev => Some(Act::Page(-self.page_step(st))),
            Stop::Next => Some(Act::Page(self.page_step(st))),
            Stop::Grid | Stop::Column(_) => None,
        };
        match (press, button, st.list) {
            (Press::Tab { back }, ..) => self.tab(st, back),
            (Press::Escape, _, Some(_)) => (st.list, st.stop) = (None, Stop::Grid),
            (Press::Escape, ..) => return Outcome { set: None, end: Some(End::Restore) },
            (Press::Enter | Press::Space, Some(act), _) => return self.act(st, act),
            // En la lista, Intro elige el mes y Espacio la cierra.
            (Press::Enter, None, Some(month)) => {
                return if self.in_month(month).is_some() { self.act(st, Act::Month(month)) } else { Outcome::default() };
            }
            (Press::Space, None, Some(_)) => (st.list, st.stop) = (None, Stop::Title),
            (Press::Enter, None, None) => return Outcome { set: None, end: Some(End::Commit) },
            (Press::Space, None, None) => {}
            (Press::Move(_), Some(_), _) => {}
            (Press::Move(m), None, Some(month)) => {
                let (first, last) = self.page_bounds();
                st.list = Some((self.go_month_grid(month as f64, m) as i64).clamp(first, last));
            }
            (Press::Move(m), None, None) => return self.walk(st, stop, m),
        }
        Outcome::default()
    }

    /// Las flechas en la rejilla y en las columnas.
    fn walk(&self, st: &mut State, stop: Stop, m: Move) -> Outcome {
        let first = usize::from(self.has_grid());
        let section = match stop {
            Stop::Column(i) => {
                let last = self.columns().len().saturating_sub(1);
                if matches!(m, Move::Left | Move::Right) {
                    st.stop = Stop::Column(if m == Move::Left { i.saturating_sub(1) } else { (i + 1).min(last) });
                    return Outcome::default();
                }
                first + i
            }
            _ => 0,
        };
        st.month = None;
        self.write(self.go(section, m))
    }

    /// Una muesca de la rueda, sobre la columna `column` o sobre lo demas.
    pub fn wheel(&self, st: &mut State, column: Option<usize>, down: bool) -> Outcome {
        if let Some(i) = column {
            st.stop = Stop::Column(i);
            return self.walk(st, st.stop, if down { Move::Down } else { Move::Up });
        }
        if self.has_grid()
            && let Some(to) = self.turn(self.shown_month(st), self.page_step(st) * if down { 1 } else { -1 })
        {
            match st.list {
                Some(_) => st.list = Some(to),
                None => st.month = Some(to),
            }
        }
        Outcome::default()
    }
}
