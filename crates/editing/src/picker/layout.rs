//! Donde va el selector en el viewport y donde va cada casilla dentro de el, en px CSS. Sirve
//! igual para pintarlo y para saber que hay bajo el raton.

use super::{Cell, Model, State, Stop};
use sillar_formvalue::MomentType;
use sillar_layout::Rect;

const PAD: f32 = 8.0;
const HEAD: f32 = 28.0;
const NAMES: f32 = 20.0;
const ROW: f32 = 26.0;
const DAY: f32 = 30.0;
const MONTH: (f32, f32) = (52.0, 34.0);
const COLUMN: f32 = 44.0;
const TIMES: i64 = 7;
/// Alto de la fila de «Borrar» y «Hoy» y ancho de cada boton.
const FOOT: f32 = 30.0;
const BUTTON: f32 = 84.0;

/// Lo que hace un clic en una casilla.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    /// Pasar tantos meses de pagina.
    Page(i64),
    /// Elegir un dia, una semana o un mes.
    Pick(f64),
    /// Elegir un numero de la columna.
    Time(usize, f64),
    /// Abrir o cerrar la lista de meses.
    Title,
    /// Ir a un mes de la lista.
    Month(i64),
    Clear,
    Today,
    /// Elegir la fila de una lista ([`crate::listbox`]).
    Row(usize),
    /// Una parte del selector de color.
    Color(super::color::Zone),
}

/// Algo que se pinta: una casilla, un rotulo o una flecha.
#[derive(Default)]
pub struct Item {
    pub rect: Rect,
    pub text: String,
    /// Un segundo texto, apagado, a la derecha.
    pub detail: String,
    pub act: Option<Act>,
    pub selected: bool,
    pub today: bool,
    pub muted: bool,
    /// En una fila de lista, el margen del texto; sin el, va centrado.
    pub left: Option<f32>,
}

/// Lo que se ve de un selector abierto.
pub struct Shown {
    pub rect: Rect,
    pub items: Vec<Item>,
    /// Donde esta el teclado, para el anillo.
    pub focus: Option<Rect>,
    /// La barra de una lista que no cabe: filas a la vista, total y primera.
    pub bar: Option<[f32; 3]>,
}

impl Shown {
    /// La casilla en `(x, y)` sobre la que un clic hace algo, y que hace.
    pub fn at(&self, x: f32, y: f32) -> Option<(usize, Act)> {
        self.items.iter().enumerate().find(|(_, i)| i.rect.contains(x, y)).and_then(|(n, i)| Some((n, i.act?)))
    }

    /// La columna de hora que pasa por `x`.
    pub fn column(&self, x: f32) -> Option<usize> {
        self.items.iter().find_map(|i| match i.act {
            Some(Act::Time(column, _)) if i.rect.x <= x && x < i.rect.right() => Some(column),
            _ => None,
        })
    }
}

/// Donde va un selector de `(w, h)` junto a `field`: debajo, encima si no cabe y, si no, donde
/// quepa; `None` si no cabe entero en el viewport.
pub fn place((w, h): (f32, f32), field: Rect, (vw, vh): (f32, f32)) -> Option<Rect> {
    if w > vw || h > vh {
        return None;
    }
    let y = if field.bottom() + h <= vh || field.y < h { field.bottom() } else { field.y - h };
    Some(Rect::new(field.x.min(vw - w).max(0.0), y.min(vh - h).max(0.0), w, h))
}

impl Model {
    /// Ancho de la rejilla y alto que ocupa con su cabecera.
    fn grid_size(&self) -> (f32, f32) {
        match self.ty {
            MomentType::Time => (0.0, 0.0),
            MomentType::Month => (4.0 * MONTH.0, HEAD + 3.0 * MONTH.1 + FOOT),
            ty => (if ty == MomentType::Week { 8.0 } else { 7.0 } * DAY, HEAD + NAMES + 6.0 * ROW + FOOT),
        }
    }

    pub fn size(&self) -> (f32, f32) {
        let (w, h) = self.grid_size();
        let columns = self.columns().len() as f32;
        (w + columns * COLUMN + 2.0 * PAD, h.max(if columns > 0.0 { TIMES as f32 * ROW } else { 0.0 }) + 2.0 * PAD)
    }

    /// Debajo del campo, encima si no cabe y, si no, donde quepa. En un viewport en el que no
    /// cabe entero no hay selector: el campo se sigue escribiendo.
    pub fn place(&self, field: Rect, viewport: (f32, f32)) -> Option<Rect> {
        place(self.size(), field, viewport)
    }

    /// Lo que se ve puesto en `rect` con el selector como esta en `st`.
    pub fn show(&self, rect: Rect, st: &State) -> Shown {
        let mut items = Vec::new();
        let (month, stop) = (self.shown_month(st), self.stop(st));
        let (gw, gh) = self.grid_size();
        let (x0, y0) = (rect.x + PAD, rect.y + PAD);
        let top = y0 + HEAD;
        // Sin casilla en la que esten las flechas (otra pagina), el anillo rodea la rejilla.
        let mut focus = Rect::new(x0, top, gw, (gh - HEAD - FOOT).max(0.0));
        let mut ring = |on: bool, at: Rect| {
            if on {
                focus = at;
            }
        };
        let label = |rect: Rect, text: String| Item { rect, text, muted: true, ..Item::default() };
        let cell = |rect: Rect, c: &Cell, act: Option<Act>| Item {
            rect,
            act,
            selected: c.selected,
            today: c.today,
            muted: c.outside || act.is_none(),
            text: c.text.clone(),
            ..Item::default()
        };
        let button = |rect: Rect, text: &str, act: Act, on: bool| Item { rect, text: text.to_string(), act: on.then_some(act), muted: !on, ..Item::default() };
        if self.has_grid() {
            let title = Rect::new(x0, y0, gw - 2.0 * HEAD, HEAD);
            let text = if st.list.is_some() { (1970 + month.div_euclid(12)).to_string() } else { self.title(month) };
            let act = (self.ty != MomentType::Month).then_some(Act::Title);
            items.push(Item { rect: title, text, act, ..Item::default() });
            ring(stop == Stop::Title, title);
            let step = self.page_step(st);
            for (i, (by, name, at)) in [(-step, "‹", Stop::Prev), (step, "›", Stop::Next)].into_iter().enumerate() {
                let rect = Rect::new(x0 + gw - (2.0 - i as f32) * HEAD, y0, HEAD, HEAD);
                items.push(button(rect, name, Act::Page(by), self.turn(month, by).is_some()));
                ring(stop == at, rect);
            }
        }
        let months = |i: usize| Rect::new(x0 + (i % 4) as f32 * MONTH.0, top + (i / 4) as f32 * MONTH.1, MONTH.0, MONTH.1);
        match self.ty {
            MomentType::Time => {}
            // La lista: solo los doce meses del año que se ve.
            _ if st.list.is_some() => {
                let year = month - month.rem_euclid(12);
                let (first, last) = self.page_bounds();
                for i in 0..12 {
                    let at = year + i as i64;
                    let on = (first..=last).contains(&at) && self.in_month(at).is_some();
                    let name = self.style.month_name(i as u32 + 1).chars().take(3).collect::<String>();
                    items.push(Item { selected: at == month, ..button(months(i), &name, Act::Month(at), on) });
                    ring(stop == Stop::Grid && at == month, months(i));
                }
            }
            MomentType::Month => {
                for (i, c) in self.months(month).iter().enumerate() {
                    items.push(cell(months(i), c, c.value.map(Act::Pick)));
                    ring(stop == Stop::Grid && c.cursor, months(i));
                }
            }
            ty => {
                let weeks = if ty == MomentType::Week { DAY } else { 0.0 };
                if weeks > 0.0 {
                    items.push(label(Rect::new(x0, top, DAY, NAMES), self.week_header().to_string()));
                }
                for (i, name) in self.weekdays().into_iter().enumerate() {
                    items.push(label(Rect::new(x0 + weeks + i as f32 * DAY, top, DAY, NAMES), name.to_string()));
                }
                for (row, (week, days)) in self.days(month).into_iter().enumerate() {
                    let y = top + NAMES + row as f32 * ROW;
                    if weeks > 0.0 {
                        let mut number = label(Rect::new(x0, y, DAY, ROW), week.to_string());
                        number.act = days[0].value.map(Act::Pick);
                        items.push(number);
                        // En una semana, la fila entera.
                        ring(stop == Stop::Grid && days[0].cursor, Rect::new(x0 + weeks, y, 7.0 * DAY, ROW));
                    }
                    for (i, c) in days.iter().enumerate() {
                        let at = Rect::new(x0 + weeks + i as f32 * DAY, y, DAY, ROW);
                        items.push(cell(at, c, c.value.map(Act::Pick)));
                        ring(stop == Stop::Grid && c.cursor && !c.outside && weeks == 0.0, at);
                    }
                }
            }
        }
        if self.has_grid() && st.list.is_none() {
            let (clear, today) = match (self.style.spanish, self.ty) {
                (true, MomentType::Week) => ("Borrar", "Esta semana"),
                (true, MomentType::Month) => ("Borrar", "Este mes"),
                (true, _) => ("Borrar", "Hoy"),
                (false, MomentType::Week) => ("Clear", "This week"),
                (false, MomentType::Month) => ("Clear", "This month"),
                (false, _) => ("Clear", "Today"),
            };
            let y = y0 + gh - FOOT + 2.0;
            let buttons = [(x0, clear, Act::Clear, Stop::Clear, true), (x0 + gw - BUTTON, today, Act::Today, Stop::Today, self.today_value().is_some())];
            for (x, text, act, at, on) in buttons {
                let rect = Rect::new(x, y, BUTTON, FOOT - 4.0);
                items.push(button(rect, text, act, on));
                ring(stop == at, rect);
            }
        }
        let tall = TIMES as f32 * ROW;
        let column_top = rect.y + ((rect.h - tall) / 2.0).floor();
        for (i, part) in self.columns().into_iter().enumerate() {
            let cells = self.column(part, TIMES);
            let mut y = column_top + ((tall - cells.len() as f32 * ROW) / 2.0).floor();
            for c in &cells {
                let at = Rect::new(x0 + gw + i as f32 * COLUMN, y, COLUMN, ROW);
                items.push(cell(at, c, c.value.map(|v| Act::Time(i, v))));
                ring(stop == Stop::Column(i) && c.cursor, at);
                y += ROW;
            }
        }
        Shown { rect, items, focus: Some(focus), bar: None }
    }
}
