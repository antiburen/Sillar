//! El orden de lectura de un contenedor con `reading-flow` (css-display-4): el recorrido con el
//! tabulador visita sus hijos en ese orden, cada uno con lo suyo junto.

use crate::page::Doc;
use sillar_css::ComputedStyle;
use sillar_css::values::*;
use sillar_dom::NodeId;
use std::collections::HashMap;

/// Un hijo del contenedor, contando los de sus `display: contents`.
struct Item {
    node: NodeId,
    /// Posiciones en `wrappers` de los `display: contents` que lo envuelven.
    inside: Vec<usize>,
    order: i32,
    reading: i32,
    out_of_flow: bool,
}

/// `display: contents` anidados que se abren; mas adentro, su contenido va como un hijo mas.
const MAX_CONTENTS: usize = 64;

impl Doc {
    pub(crate) fn is_contents(&self, n: NodeId) -> bool {
        self.view.styles.style(n).is_some_and(|s| s.layout.display == Display::Contents)
    }

    /// Si `n` es un contenedor de orden de lectura, el puesto de cada hijo (y el de cada
    /// `display: contents`, que es el de su primer hijo).
    pub(crate) fn reading_ranks(&self, n: NodeId) -> Option<HashMap<NodeId, i32>> {
        let st = self.view.styles.style(n)?;
        let flow = st.misc.reading_flow;
        if !applies(flow, st.layout.display) {
            return None;
        }
        let doc = self.dom.doc();
        let mut items: Vec<Item> = Vec::new();
        let mut wrappers: Vec<NodeId> = Vec::new();
        let mut pending: Vec<(NodeId, Vec<usize>)> = doc.flat_children(n).map(|c| (c, Vec::new())).collect();
        pending.reverse();
        while let Some((c, mut inside)) = pending.pop() {
            if doc.element(c).is_none() {
                continue;
            }
            let Some(s) = self.view.styles.style(c) else { continue };
            if s.layout.display == Display::Contents && inside.len() < MAX_CONTENTS {
                inside.push(wrappers.len());
                wrappers.push(c);
                let first = pending.len();
                pending.extend(doc.flat_children(c).map(|x| (x, inside.clone())));
                pending[first..].reverse();
                continue;
            }
            let out_of_flow = matches!(s.layout.position, Position::Absolute | Position::Fixed);
            items.push(Item { node: c, inside, order: s.flex.order.0, reading: s.misc.reading_order.0, out_of_flow });
        }
        let mut list: Vec<usize> = (0..items.len()).collect();
        if flow != ReadingFlow::SourceOrder {
            // El orden con `order`; lo posicionado va al final, en el del arbol.
            list.sort_by_key(|&i| (items[i].out_of_flow, if items[i].out_of_flow { 0 } else { items[i].order }));
            let in_flow = list.partition_point(|&i| !items[i].out_of_flow);
            match flow {
                ReadingFlow::FlexVisual => self.visual_order(&st, &items, &mut list[..in_flow]),
                ReadingFlow::GridRows | ReadingFlow::GridColumns => {
                    let cells: HashMap<NodeId, (i32, i32)> = self.view.layout.grid_cells(n).into_iter().collect();
                    list[..in_flow].sort_by_key(|&i| {
                        let (row, column) = cells.get(&items[i].node).copied().unwrap_or((i32::MAX, i32::MAX));
                        if flow == ReadingFlow::GridRows { (row, column) } else { (column, row) }
                    });
                }
                _ => {}
            }
        }
        list.sort_by_key(|&i| items[i].reading);
        let mut ranks = HashMap::new();
        for (rank, &i) in (0i32..).zip(&list) {
            ranks.insert(items[i].node, rank);
            for &w in &items[i].inside {
                ranks.entry(wrappers[w]).or_insert(rank);
            }
        }
        Some(ranks)
    }

    /// `flex-visual`: linea a linea y dentro de cada una en el sentido de lectura, asi que
    /// `*-reverse` y `wrap-reverse` dan la vuelta. `list` viene en el orden de colocacion.
    fn visual_order(&self, st: &ComputedStyle, items: &[Item], list: &mut [usize]) {
        let column = matches!(st.flex.flex_direction, FlexDirection::Column | FlexDirection::ColumnReverse);
        let reverse = matches!(st.flex.flex_direction, FlexDirection::RowReverse | FlexDirection::ColumnReverse);
        let mut lines: Vec<Vec<usize>> = Vec::new();
        if st.flex.flex_wrap == FlexWrap::Nowrap {
            lines.push(list.to_vec());
        } else {
            // Hacia donde avanza el eje principal: se empieza linea cuando se vuelve atras.
            let writing = st.text.writing_mode;
            let across = column == writing.is_vertical();
            let backwards = if column { writing == WritingMode::VerticalRl || writing == WritingMode::SidewaysRl } else { st.text.direction == Direction::Rtl };
            let sign = if backwards != reverse { -1.0 } else { 1.0 };
            let mut last = f32::NEG_INFINITY;
            for &i in list.iter() {
                let rect = self.view.layout.bounding_client_rect(items[i].node);
                let at = rect.map_or(last, |r| sign * if across { r.x + r.w / 2.0 } else { r.y + r.h / 2.0 });
                match lines.last_mut() {
                    Some(line) if at > last => line.push(i),
                    _ => lines.push(vec![i]),
                }
                last = at;
            }
        }
        if st.flex.flex_wrap == FlexWrap::WrapReverse {
            lines.reverse();
        }
        if reverse {
            lines.iter_mut().for_each(|l| l.reverse());
        }
        for (to, from) in list.iter_mut().zip(lines.into_iter().flatten()) {
            *to = from;
        }
    }
}

/// Cada valor solo vale en los contenedores de su clase.
fn applies(flow: ReadingFlow, display: Display) -> bool {
    use Display as D;
    let flex = matches!(display, D::Flex | D::InlineFlex);
    let grid = matches!(display, D::Grid | D::InlineGrid);
    match flow {
        ReadingFlow::Normal => false,
        ReadingFlow::SourceOrder => flex || grid || matches!(display, D::Block | D::InlineBlock | D::FlowRoot | D::ListItem | D::TableCell),
        ReadingFlow::FlexVisual | ReadingFlow::FlexFlow => flex,
        ReadingFlow::GridRows | ReadingFlow::GridColumns | ReadingFlow::GridOrder => grid,
    }
}
