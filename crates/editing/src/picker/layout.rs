//! Donde va el selector en el viewport y donde va cada casilla dentro de el, en px CSS. Sirve
//! igual para pintarlo y para saber que hay bajo el raton.

use super::{Cell, Model};
use rsm_formvalue::MomentType;
use rsm_layout::Rect;

const PAD: f32 = 8.0;
const HEAD: f32 = 28.0;
const NAMES: f32 = 20.0;
const ROW: f32 = 26.0;
const DAY: f32 = 30.0;
const MONTH: (f32, f32) = (52.0, 34.0);
const COLUMN: f32 = 44.0;
const TIMES: i64 = 7;

/// Lo que hace un clic en una casilla.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    /// Pasar tantos meses de pagina.
    Page(i64),
    /// Elegir un dia, una semana o un mes.
    Pick(f64),
    /// Elegir un numero de la columna de esa seccion.
    Time(usize, f64),
}

/// Algo que se pinta: una casilla, un rotulo o una flecha.
#[derive(Default)]
pub struct Item {
    pub rect: Rect,
    pub text: String,
    pub act: Option<Act>,
    pub selected: bool,
    pub today: bool,
    pub muted: bool,
}

/// Lo que se ve de un selector abierto.
pub struct Shown {
    pub rect: Rect,
    pub items: Vec<Item>,
    /// La parte en la que esta el teclado, si hay mas de una.
    pub section: Option<Rect>,
}

impl Shown {
    /// La casilla en `(x, y)` sobre la que un clic hace algo, y que hace.
    pub fn at(&self, x: f32, y: f32) -> Option<(usize, Act)> {
        self.items.iter().enumerate().find(|(_, i)| i.rect.contains(x, y)).and_then(|(n, i)| Some((n, i.act?)))
    }

    /// La seccion de la columna de hora que pasa por `x`.
    pub fn column(&self, x: f32) -> Option<usize> {
        self.items.iter().find_map(|i| match i.act {
            Some(Act::Time(section, _)) if i.rect.x <= x && x < i.rect.right() => Some(section),
            _ => None,
        })
    }
}

impl Model {
    /// Ancho de la rejilla y alto que ocupa con su cabecera.
    fn grid_size(&self) -> (f32, f32) {
        match self.ty {
            MomentType::Time => (0.0, 0.0),
            MomentType::Month => (4.0 * MONTH.0, HEAD + 3.0 * MONTH.1),
            ty => (if ty == MomentType::Week { 8.0 } else { 7.0 } * DAY, HEAD + NAMES + 6.0 * ROW),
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
        let ((w, h), (vw, vh)) = (self.size(), viewport);
        if w > vw || h > vh {
            return None;
        }
        let y = if field.bottom() + h <= vh || field.y < h { field.bottom() } else { field.y - h };
        Some(Rect::new(field.x.min(vw - w).max(0.0), y.min(vh - h).max(0.0), w, h))
    }

    /// Lo que se ve puesto en `rect`, con la pagina del mes `month` (el del valor si no se paso)
    /// y el teclado en la seccion `section`.
    pub fn show(&self, rect: Rect, month: Option<i64>, section: usize) -> Shown {
        let mut items = Vec::new();
        let month = month.unwrap_or_else(|| self.month());
        let (gw, gh) = self.grid_size();
        let (x0, y0) = (rect.x + PAD, rect.y + PAD);
        let label = |rect: Rect, text: String| Item { rect, text, muted: true, ..Item::default() };
        let cell =
            |rect: Rect, c: Cell, act: Option<Act>| Item { rect, act, selected: c.selected, today: c.today, muted: c.outside || act.is_none(), text: c.text };
        if self.has_grid() {
            let (lo, hi) = Model::month_bounds();
            let step = if self.ty == MomentType::Month { 12 } else { 1 };
            items.push(Item { rect: Rect::new(x0, y0, gw - 2.0 * HEAD, HEAD), text: self.title(month), ..Item::default() });
            let arrows = [(-step, "‹", month - step >= lo - lo.rem_euclid(12)), (step, "›", month + step <= hi)];
            for (i, (by, name, on)) in arrows.into_iter().enumerate() {
                let rect = Rect::new(x0 + gw - (2.0 - i as f32) * HEAD, y0, HEAD, HEAD);
                items.push(Item { rect, text: name.to_string(), act: on.then_some(Act::Page(by)), muted: !on, ..Item::default() });
            }
        }
        let top = y0 + HEAD;
        match self.ty {
            MomentType::Time => {}
            MomentType::Month => {
                for (i, c) in self.months(month).into_iter().enumerate() {
                    let rect = Rect::new(x0 + (i % 4) as f32 * MONTH.0, top + (i / 4) as f32 * MONTH.1, MONTH.0, MONTH.1);
                    let act = c.value.map(Act::Pick);
                    items.push(cell(rect, c, act));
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
                    }
                    for (i, c) in days.into_iter().enumerate() {
                        let act = c.value.map(Act::Pick);
                        items.push(cell(Rect::new(x0 + weeks + i as f32 * DAY, y, DAY, ROW), c, act));
                    }
                }
            }
        }
        let first = usize::from(self.has_grid());
        let tall = TIMES as f32 * ROW;
        let column_top = rect.y + ((rect.h - tall) / 2.0).floor();
        for (i, part) in self.columns().into_iter().enumerate() {
            let cells = self.column(part, TIMES);
            let mut y = column_top + ((tall - cells.len() as f32 * ROW) / 2.0).floor();
            for c in cells {
                let act = c.value.map(|v| Act::Time(first + i, v));
                items.push(cell(Rect::new(x0 + gw + i as f32 * COLUMN, y, COLUMN, ROW), c, act));
                y += ROW;
            }
        }
        let focus = (self.sections() > 1).then(|| match section.checked_sub(first) {
            None => Rect::new(x0, top, gw, gh - HEAD),
            Some(i) => Rect::new(x0 + gw + i as f32 * COLUMN, column_top, COLUMN, tall),
        });
        Shown { rect, items, section: focus }
    }
}
