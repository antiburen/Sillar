//! Las listas desplegables: la de un `<select>` y la de sugerencias de un `<input list>`. Que
//! filas se ven, donde y que hacen las teclas. Lo pinta y lo maneja sillar-engine, como el
//! selector de fechas ([`crate::picker`]), y solo se construyen las filas que se ven.

use crate::forms::{self, Choice, Forms};
use crate::picker::{Act, Item, Move, Open, Press, Shown};
use crate::suggest;
use sillar_dom::{Document, NodeId};
use sillar_layout::Rect;

/// Filas que se ven como mucho.
pub const PAGE: usize = 20;
/// Sugerencias que se miden para el ancho.
const MEASURED: usize = 200;

/// Las sugerencias de ahora y con que se buscaron.
pub struct Matches {
    typed: String,
    version: u64,
    pub nodes: Vec<NodeId>,
}

/// Una lista abierta.
#[derive(Default)]
pub struct List {
    /// Las sugerencias; `None` en la lista de un `<select>`, cuyas filas son sus opciones.
    pub suggest: Option<Matches>,
    /// La fila señalada.
    pub hover: Option<usize>,
    /// En la de un `<select>`, a la que llego el teclado: la que se queda al cerrarla con Escape,
    /// con el tabulador o pulsando fuera. Pasar el raton no elige.
    pub keyed: Option<usize>,
    /// La primera que se ve.
    pub top: usize,
}

/// Lo que hace una tecla en la lista.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Step {
    /// La fila que se elige.
    pub choose: Option<usize>,
    /// La lista se cierra.
    pub close: bool,
    /// La tecla sigue su camino a la pagina.
    pub pass: bool,
}

impl Step {
    /// La lista se la queda y sigue abierta.
    pub const STAY: Step = Step { choose: None, close: false, pass: false };
    pub const CLOSE: Step = Step { close: true, ..Step::STAY };
    pub const PASS: Step = Step { pass: true, ..Step::STAY };
    pub const PASS_AND_CLOSE: Step = Step { close: true, ..Step::PASS };

    /// Elegir `row` y cerrar; `pass`, si ademas la tecla sigue (el tabulador de una sugerencia).
    fn choose(row: Option<usize>, pass: bool) -> Step {
        let kept = if row.is_none() && pass { Step::PASS_AND_CLOSE } else { Step::CLOSE };
        Step { choose: row, pass, ..kept }
    }
}

impl List {
    /// La de un `<select>` cuya fila elegida es `on`.
    pub fn select(on: Option<usize>) -> List {
        List { suggest: None, hover: on, keyed: None, top: on.unwrap_or(0).saturating_sub(PAGE - 1) }
    }

    /// La del `<select>` `n`, con su fila elegida señalada.
    pub fn open(forms: &Forms, doc: &Document, n: NodeId) -> List {
        List::select(forms.selected(doc, n, &forms::choices(doc, n)).first().copied())
    }

    /// El raton esta sobre la fila `i`. `true` si no estaba ya señalada.
    pub fn point_at(&mut self, i: usize) -> bool {
        self.hover.replace(i) != Some(i)
    }

    /// La de las sugerencias del campo `n` para lo escrito; `None` si no hay ninguna.
    pub fn suggestions(doc: &Document, n: NodeId, typed: &str) -> Option<List> {
        let mut list = List { suggest: Some(Matches { typed: String::new(), version: 0, nodes: Vec::new() }), ..List::default() };
        list.refresh(doc, n, typed).then_some(list)
    }

    /// Vuelve a buscar si cambio lo escrito o el documento. `false` si ya no queda ninguna.
    pub fn refresh(&mut self, doc: &Document, n: NodeId, typed: &str) -> bool {
        let Some(m) = &mut self.suggest else { return true };
        if m.typed != typed || m.version != doc.version() {
            if m.typed != typed {
                (self.hover, self.top) = (None, 0);
            }
            (m.typed, m.version) = (typed.to_string(), doc.version());
            m.nodes = suggest::matches(doc, n, typed);
            self.hover = self.hover.filter(|h| *h < m.nodes.len());
            self.top = self.top.min(m.nodes.len().saturating_sub(1));
        }
        !m.nodes.is_empty()
    }

    /// El nodo de la opcion de la fila `i`.
    pub fn option(&self, doc: &Document, n: NodeId, i: usize) -> Option<NodeId> {
        match &self.suggest {
            Some(m) => m.nodes.get(i).copied(),
            None => forms::choices(doc, n).get(i).map(|c| c.node),
        }
    }

    fn choices(&self, doc: &Document, n: NodeId) -> Vec<Choice> {
        if self.suggest.is_none() { forms::choices(doc, n) } else { Vec::new() }
    }

    fn len(&self, choices: &[Choice]) -> usize {
        self.suggest.as_ref().map_or(choices.len(), |m| m.nodes.len())
    }

    /// Cuantas filas de alto `row` se ven junto a `field`, y en que `y`: debajo si caben y, si
    /// no, donde haya mas sitio. Una de sugerencias se acorta para no salirse.
    fn window(&self, len: usize, field: Rect, height: f32, row: f32) -> (usize, f32) {
        let rows = len.clamp(1, PAGE);
        let tall = |rows: usize| rows as f32 * row + 2.0;
        let (below, above) = (height - field.bottom(), field.y);
        if self.suggest.is_none() {
            let y = if tall(rows) <= below || above < tall(rows) { field.bottom() } else { field.y - tall(rows) };
            return (rows, y);
        }
        let down = tall(rows) <= below || below >= above;
        let fit = (((if down { below } else { above }) - 2.0) / row.max(1.0)).floor().max(0.0) as usize;
        let rows = rows.min(fit);
        (rows, if down { field.bottom() } else { field.y - tall(rows) })
    }

    /// Lo que se ve de la lista junto a `field`; `None` si no cabe ni una fila. `measure` es el
    /// ancho de un texto.
    pub fn show(&self, doc: &Document, n: NodeId, field: Rect, (vw, vh, row): (f32, f32, f32), forms: &Forms, measure: &dyn Fn(&str) -> f32) -> Option<Shown> {
        let choices = self.choices(doc, n);
        // La fila elegida de un `<select>`, señalada mientras no se señale otra.
        let picked = self.suggest.is_none().then(|| forms.selected(doc, n, &choices).first().copied()).flatten();
        let len = self.len(&choices);
        let (rows, y) = self.window(len, field, vh, row);
        if rows == 0 {
            return None;
        }
        let widest = match &self.suggest {
            None => choices.iter().take(2000).map(|c| measure(&c.label) + if c.nested { 16.0 } else { 0.0 }).fold(0.0, f32::max),
            Some(m) => m
                .nodes
                .iter()
                .take(MEASURED)
                .map(|&o| measure(&suggest::value(doc, o)) + Some(suggest::label(doc, o)).filter(|l| !l.is_empty()).map_or(0.0, |l| measure(&l) + 24.0))
                .fold(0.0, f32::max),
        };
        let w = field.w.max(widest + 24.0).min(vw);
        let rect = Rect::new(field.x.min(vw - w).max(0.0), y, w, rows as f32 * row + 2.0);
        let top = self.top.min(len.saturating_sub(rows));
        let items = (top..len.min(top + rows))
            .map(|i| {
                let at = Rect::new(rect.x + 1.0, rect.y + 1.0 + (i - top) as f32 * row, rect.w - 2.0, row);
                let mut item = Item { rect: at, left: Some(4.0), ..Item::default() };
                let off = match &self.suggest {
                    Some(m) => {
                        (item.text, item.detail) = (suggest::value(doc, m.nodes[i]), suggest::label(doc, m.nodes[i]));
                        false
                    }
                    None => {
                        let c = &choices[i];
                        (item.text, item.muted) = (c.label.clone(), c.disabled && !c.header);
                        item.left = Some(if c.nested { 19.0 } else { 4.0 });
                        c.disabled
                    }
                };
                item.selected = self.hover.map_or(picked == Some(i), |h| h == i) && !off;
                item.act = (!off).then_some(Act::Row(i));
                item
            })
            .collect();
        let bar = (len > rows).then_some([rows as f32, len as f32, top as f32]);
        Some(Shown { rect, items, focus: None, bar })
    }

    /// Señala `to` y la deja a la vista.
    fn point(&mut self, to: usize, rows: usize) {
        self.hover = Some(to);
        self.top = self.top.clamp((to + 1).saturating_sub(rows.max(1)), to);
    }

    /// El teclado llega a la fila `i`: una letra, en un `<select>`.
    pub fn key_to(&mut self, i: usize) {
        self.keyed = Some(i);
        self.point(i, PAGE);
    }

    /// Una tecla (`None`, una que no dice nada a un desplegable); `rows` son las filas a la vista.
    pub fn press(&mut self, doc: &Document, n: NodeId, press: Option<Press>, rows: usize) -> Step {
        let choices = self.choices(doc, n);
        let len = self.len(&choices);
        let enabled = |i: usize| choices.get(i).is_none_or(|c| !c.disabled);
        let wrap = self.suggest.is_some();
        let next = |from: Option<usize>, down: bool| {
            let start = match from {
                None => return (0..len).find(|&i| enabled(i)).filter(|_| down || !wrap).or_else(|| (0..len).rev().find(|&i| enabled(i))),
                Some(i) => i,
            };
            let after = (1..len).map(|k| if down { start + k } else { start + len - k });
            after.take_while(|&i| wrap || (down && i < len) || (!down && i >= len)).map(|i| i % len).find(|&i| enabled(i)).or(from)
        };
        let to = match press {
            Some(Press::Move(m @ (Move::Up | Move::Down))) => next(self.hover, m == Move::Down),
            Some(Press::Move(Move::PageUp)) if wrap => next(None, true),
            Some(Press::Move(Move::PageDown)) if wrap => next(None, false),
            Some(Press::Enter) if wrap => return Step::choose(self.hover, self.hover.is_none()),
            Some(Press::Tab { .. }) if wrap => return Step::choose(self.hover, true),
            Some(Press::Enter | Press::Space) if !wrap => return Step::choose(self.hover, false),
            Some(Press::Tab { .. } | Press::Escape) if !wrap => return Step::choose(self.keyed, false),
            Some(Press::Escape) => return Step::CLOSE,
            _ => return if wrap { Step::PASS } else { Step::CLOSE },
        };
        if let Some(to) = to {
            self.point(to, rows);
            if !wrap {
                self.keyed = Some(to);
            }
        }
        Step::STAY
    }

    /// La rueda sobre la lista.
    pub fn wheel(&mut self, doc: &Document, n: NodeId, down: bool, rows: usize) {
        let max = self.len(&self.choices(doc, n)).saturating_sub(rows);
        self.top = (self.top.min(max) as i64 + if down { 3 } else { -3 }).clamp(0, max as i64) as usize;
    }
}

/// Lo desplegado de un control.
pub struct Popup {
    pub node: NodeId,
    pub content: Content,
}

pub enum Content {
    List(List),
    Picker(Open),
}

impl Popup {
    /// Sigue valiendo con el foco en `focus`: una lista, mientras sea de su campo, que el clic
    /// que la abre se lo da.
    pub fn kept(&self, focus: Option<NodeId>) -> bool {
        match &self.content {
            Content::Picker(o) => o.focus == focus,
            Content::List(_) => focus == Some(self.node),
        }
    }

    /// Las sugerencias no impiden que la pagina vea el raton fuera de ellas.
    pub fn modal(&self) -> bool {
        !matches!(&self.content, Content::List(l) if l.suggest.is_some())
    }

    /// Es un selector de fecha, hora o color.
    pub fn picker(&self) -> bool {
        matches!(self.content, Content::Picker(_))
    }

    pub fn list(&self) -> Option<&List> {
        match &self.content {
            Content::List(l) => Some(l),
            Content::Picker(_) => None,
        }
    }

    pub fn list_mut(&mut self) -> Option<&mut List> {
        match &mut self.content {
            Content::List(l) => Some(l),
            Content::Picker(_) => None,
        }
    }
}

#[cfg(test)]
mod tests;
