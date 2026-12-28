//! De que es cabecera cada `<th>` (HTML, «forming relationships»), con las celdas colocadas como
//! en el modelo de tablas. Cada tabla se recorre una vez y con topes.

use crate::util::{html, words};
use sillar_dom::{Document, NodeId};
use std::collections::HashMap;

const MAX_COLUMNS: usize = 1000;
const MAX_ROWSPAN: u32 = 65534;
const MAX_CELLS: usize = 200_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Header {
    Column,
    Row,
    Neither,
}

/// Tramos sin solaparse y en orden.
#[derive(Default)]
struct Spans(Vec<(u32, u32)>);

impl Spans {
    fn merge(mut v: Vec<(u32, u32)>) -> Spans {
        v.sort_unstable();
        let mut out: Vec<(u32, u32)> = Vec::new();
        for (a, b) in v {
            match out.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => out.push((a, b)),
            }
        }
        Spans(out)
    }

    fn touches(&self, a: u32, b: u32) -> bool {
        let i = self.0.partition_point(|s| s.0 < b);
        i > 0 && self.0[i - 1].1 > a
    }
}

#[derive(Default)]
struct Grid {
    /// (columna, fila, ancho, alto) de cada `<th>`.
    headers: HashMap<NodeId, (u32, u32, u32, u32)>,
    data_rows: Spans,
    data_columns: Spans,
}

impl Grid {
    fn new(doc: &Document, table: NodeId) -> Grid {
        let mut grid = Grid::default();
        let (mut rows, mut columns) = (Vec::new(), Vec::new());
        let tag = |n: NodeId| doc.element(n).map_or_else(|| "".into(), html);
        // Las filas, por grupos: un `rowspan` no sale del suyo.
        let mut groups: Vec<Vec<NodeId>> = vec![Vec::new()];
        for c in doc.children(table) {
            match &*tag(c) {
                "tr" => groups.last_mut().into_iter().for_each(|g| g.push(c)),
                "thead" | "tbody" | "tfoot" => {
                    groups.push(doc.children(c).filter(|&r| &*tag(r) == "tr").collect());
                    groups.push(Vec::new());
                }
                _ => {}
            }
        }
        let (mut y, mut cells) = (0u32, 0);
        for group in groups {
            // Hasta que fila esta ocupada cada columna por una celda de mas arriba.
            let mut busy: Vec<u32> = Vec::new();
            let end = y.saturating_add(group.len() as u32);
            for row in group {
                let mut x = 0u32;
                for cell in doc.children(row) {
                    let Some(e) = doc.element(cell).filter(|e| matches!(&*html(e), "td" | "th")) else { continue };
                    cells += 1;
                    if cells > MAX_CELLS {
                        break;
                    }
                    while busy.get(x as usize).is_some_and(|&until| until > y) {
                        x += 1;
                    }
                    let span = |a: &str| e.attr(a).and_then(|v| words(v).next()?.parse::<u32>().ok());
                    let w = span("colspan").unwrap_or(1).clamp(1, MAX_COLUMNS as u32);
                    let h = match span("rowspan") {
                        Some(0) => end - y,
                        Some(h) => h.min(MAX_ROWSPAN),
                        None => 1,
                    };
                    if h > 1 {
                        let to = (x as usize + w as usize).min(MAX_COLUMNS);
                        if busy.len() < to {
                            busy.resize(to, 0);
                        }
                        for slot in busy.iter_mut().take(to).skip(x as usize) {
                            *slot = (*slot).max(y.saturating_add(h));
                        }
                    }
                    if &*html(e) == "th" {
                        grid.headers.insert(cell, (x, y, w, h));
                    } else {
                        rows.push((y, y.saturating_add(h)));
                        columns.push((x, x.saturating_add(w)));
                    }
                    x = x.saturating_add(w);
                }
                y = y.saturating_add(1);
            }
        }
        (grid.data_rows, grid.data_columns) = (Spans::merge(rows), Spans::merge(columns));
        grid
    }
}

#[derive(Default)]
pub(crate) struct Tables(HashMap<NodeId, Grid>);

impl Tables {
    /// De que es cabecera `th`, de la tabla `table`.
    pub fn header(&mut self, doc: &Document, table: NodeId, th: NodeId) -> Header {
        if let Some(scope) = doc.attr(th, "scope") {
            match &*scope.to_ascii_lowercase() {
                "col" | "colgroup" => return Header::Column,
                "row" | "rowgroup" => return Header::Row,
                _ => {}
            }
        }
        let grid = self.0.entry(table).or_insert_with(|| Grid::new(doc, table));
        let Some(&(x, y, w, h)) = grid.headers.get(&th) else { return Header::Neither };
        if !grid.data_rows.touches(y, y.saturating_add(h)) {
            Header::Column
        } else if !grid.data_columns.touches(x, x.saturating_add(w)) {
            Header::Row
        } else {
            Header::Neither
        }
    }
}
