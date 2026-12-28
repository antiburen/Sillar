//! Filas, columnas y celdas de cada tabla que ha entrado, y las cabeceras de cada celda (HTML,
//! «forming relationships between data cells and header cells», que vale tambien para las
//! tablas de ARIA con sus papeles). Cada tabla se recorre una vez y con topes.

use crate::Query;
use crate::tree::Built;
use crate::util::{blank, html, words};
use crate::value::positive;
use sillar_a11y::{IntKey, NodeId as Id, Prop, Relation, Role};
use sillar_css::values::BorderStyle;
use sillar_dom::{Element, NodeId};
use std::collections::HashMap;

const MAX_COLUMNS: u32 = 1000;
const MAX_ROWSPAN: u32 = 65534;
/// Huecos que ocupan las celdas de una tabla; con mas, no se buscan cabeceras.
const MAX_SLOTS: usize = 1 << 20;
/// Cabeceras de una celda en cada direccion.
const MAX_HEADERS: usize = 32;
/// Cabeceras nombradas en todo el documento.
const MAX_NAMED: usize = 1 << 19;

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Column,
    Row,
    ColumnGroup,
    RowGroup,
    Neither,
}

struct Cell {
    at: usize,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    /// `None` si es de datos.
    header: Option<Scope>,
    /// El grupo de filas.
    group: usize,
    empty: bool,
    columns: Vec<usize>,
    rows: Vec<usize>,
}

fn table_role(role: Role) -> bool {
    matches!(role, Role::Table | Role::Grid | Role::TreeGrid)
}

fn cell_role(role: Role) -> bool {
    matches!(role, Role::Cell | Role::GridCell | Role::ColumnHeader | Role::RowHeader)
}

/// `colspan`/`rowspan` de HTML o, si no es una celda de HTML, los de ARIA.
fn span(e: Option<&Element>, name: &str, aria: &str) -> Option<u32> {
    let e = e?;
    if matches!(&*html(e), "td" | "th") { e.attr(name).and_then(|v| words(v).next()?.parse().ok()) } else { positive(e, aria) }
}

/// El algoritmo de HTML sobre las celdas de una fila o una columna, en orden: a cada una, las
/// cabeceras que tiene delante. Los datos seguidos se guardan como uno solo.
fn scan(cells: &mut [Cell], line: &[usize], column: bool, work: &mut usize) {
    let wanted = if column { Scope::Column } else { Scope::Row };
    let key = |c: &Cell| if column { (c.x, c.w) } else { (c.y, c.h) };
    let mut before: Vec<Option<usize>> = Vec::new();
    for &i in line {
        let principal = &cells[i];
        let mut block: Vec<(u32, u32)> = principal.header.map(|_| key(principal)).into_iter().collect();
        let mut in_block = principal.header.is_some();
        let mut opaque: Vec<(u32, u32)> = Vec::new();
        let mut found = Vec::new();
        for &item in before.iter().rev() {
            if *work == 0 || found.len() >= MAX_HEADERS {
                break;
            }
            *work -= 1;
            match item {
                Some(h) => {
                    let k = key(&cells[h]);
                    in_block = true;
                    block.push(k);
                    if cells[h].header == Some(wanted) && !opaque.contains(&k) && !cells[h].empty {
                        found.push(h);
                    }
                }
                None if in_block => {
                    in_block = false;
                    opaque.append(&mut block);
                    opaque.truncate(MAX_HEADERS);
                }
                None => {}
            }
        }
        let list = if column { &mut cells[i].columns } else { &mut cells[i].rows };
        for h in found {
            if h != i && list.len() < MAX_HEADERS && !list.contains(&h) {
                list.push(h);
            }
        }
        let item = cells[i].header.map(|_| i);
        // Lo que no aporta nada nuevo no alarga el recorrido.
        let same = match (before.last(), item) {
            (Some(None), None) => true,
            (Some(&Some(a)), Some(b)) => cells[a].header != Some(wanted) && cells[b].header != Some(wanted) && key(&cells[a]) == key(&cells[b]),
            _ => false,
        };
        if !same {
            before.push(item);
        }
    }
}

impl Query<'_> {
    pub(crate) fn grids(&mut self, built: &mut Built) {
        let mut named = 0;
        for t in 0..built.nodes.len() {
            if table_role(built.nodes[t].1.role) {
                self.grid(built, t, &mut named);
            }
        }
    }

    /// Lo que hay bajo `at` con un papel que cumple `wanted`, sin entrar en otra tabla ni en lo
    /// encontrado.
    fn under(built: &Built, at: usize, wanted: impl Fn(Role) -> bool) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack: Vec<Id> = built.nodes[at].2.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            let Some(&i) = built.at.get(&id) else { continue };
            let role = built.nodes[i].1.role;
            if wanted(role) {
                out.push(i);
            } else if !table_role(role) && !cell_role(role) {
                stack.extend(built.nodes[i].2.iter().rev().copied());
            }
        }
        out
    }

    fn grid(&mut self, built: &mut Built, t: usize, named: &mut usize) {
        let doc = self.src.doc;
        let element = |built: &Built, i: usize| built.origin[i].and_then(|n| doc.element(n));
        let parent = |n: NodeId| doc.get(n).and_then(|x| x.parent());
        let mut rows = Self::under(built, t, |r| r == Role::Row);
        // Las filas de `tfoot` van al final, esten donde esten.
        rows.sort_by_key(|&r| built.origin[r].and_then(parent).and_then(|p| doc.element(p)).is_some_and(|p| p.is_html("tfoot")));
        let group_of = |built: &Built, r: usize| built.origin[r].and_then(parent);
        let mut ends = vec![rows.len(); rows.len()];
        for y in (0..rows.len().saturating_sub(1)).rev() {
            ends[y] = if group_of(built, rows[y]) == group_of(built, rows[y + 1]) { ends[y + 1] } else { y + 1 };
        }
        let mut cells: Vec<Cell> = Vec::new();
        // Hasta que fila esta ocupada cada columna por una celda de mas arriba.
        let mut busy: Vec<u32> = Vec::new();
        let (mut columns, mut slots, mut group, mut grouped) = (0u32, 0usize, 0, false);
        let mut row_index = 0u32;
        for (y, &r) in rows.iter().enumerate() {
            if y > 0 && ends[y - 1] == y {
                group = y;
                busy.clear();
            }
            let row = element(built, r);
            row_index = row.and_then(|e| positive(e, "aria-rowindex")).unwrap_or(row_index.saturating_add(1));
            built.nodes[r].1.props.push(Prop::Int(IntKey::RowIndex, row_index));
            let y = y as u32;
            let mut x = 0u32;
            // Lo que `aria-colindex` separa la columna dicha de la que se cuenta.
            let mut shift = row.and_then(|e| positive(e, "aria-colindex")).map_or(1, i64::from);
            for c in Self::under(built, r, cell_role) {
                while busy.get(x as usize).is_some_and(|&until| until > y) {
                    x += 1;
                }
                let e = element(built, c);
                let w = span(e, "colspan", "aria-colspan").unwrap_or(1).clamp(1, MAX_COLUMNS);
                let rest = ends[y as usize] as u32 - y;
                let h = match span(e, "rowspan", "aria-rowspan") {
                    Some(0) => rest,
                    Some(h) => h.min(MAX_ROWSPAN).min(rest),
                    None => 1,
                };
                if h > 1 && x < MAX_COLUMNS {
                    let to = (x + w).min(MAX_COLUMNS) as usize;
                    if busy.len() < to {
                        busy.resize(to, 0);
                    }
                    busy[x as usize..to].iter_mut().for_each(|b| *b = (*b).max(y + h));
                }
                if let Some(said) = e.and_then(|e| positive(e, "aria-colindex")) {
                    shift = i64::from(said) - i64::from(x);
                }
                let column = u32::try_from(i64::from(x) + shift).unwrap_or(1).max(1);
                let said_row = e.and_then(|e| positive(e, "aria-rowindex"));
                let data = &mut built.nodes[c].1;
                data.props.push(Prop::Int(IntKey::RowIndex, said_row.unwrap_or(row_index)));
                data.props.push(Prop::Int(IntKey::ColumnIndex, column));
                for (key, v) in [(IntKey::RowSpan, h), (IntKey::ColumnSpan, w)] {
                    if v > 1 {
                        data.props.push(Prop::Int(key, v));
                    }
                }
                let th = e.is_some_and(|e| e.is_html("th"));
                let scope = e.filter(|_| th).and_then(|e| e.attr("scope")).map(str::to_ascii_lowercase);
                let header = match (data.role, scope.as_deref()) {
                    (_, Some("colgroup")) => Some(Scope::ColumnGroup),
                    (_, Some("rowgroup")) => Some(Scope::RowGroup),
                    (Role::ColumnHeader, _) => Some(Scope::Column),
                    (Role::RowHeader, _) => Some(Scope::Row),
                    _ => th.then_some(Scope::Neither),
                };
                grouped |= matches!(header, Some(Scope::ColumnGroup | Scope::RowGroup));
                let empty = header.is_some()
                    && built.origin[c]
                        .is_some_and(|n| doc.children(n).all(|k| doc.element(k).is_none() && doc.get(k).and_then(|x| x.as_text()).is_none_or(blank)));
                slots = slots.saturating_add(w as usize * h as usize);
                cells.push(Cell { at: c, x, y, w, h, header, group, empty, columns: Vec::new(), rows: Vec::new() });
                x = x.saturating_add(w);
                columns = columns.max(x);
            }
        }
        let count = |name: &str, counted: u32| {
            let e = element(built, t);
            // `-1`: no se sabe cuantas son.
            if e.is_some_and(|e| e.attr(name).is_some_and(|v| v.trim() == "-1")) { None } else { e.and_then(|e| positive(e, name)).or(Some(counted)) }
        };
        let totals = [(IntKey::RowCount, count("aria-rowcount", rows.len() as u32)), (IntKey::ColumnCount, count("aria-colcount", columns))];
        built.nodes[t].1.props.extend(totals.into_iter().filter_map(|(k, v)| Some(Prop::Int(k, v?))));
        if slots > MAX_SLOTS || cells.iter().all(|c| c.header.is_none() && element(built, c.at).is_none_or(|e| e.attr("headers").is_none())) {
            return;
        }
        let mut work = 4 * slots + 200_000;
        for column in [true, false] {
            let mut lines: HashMap<u32, Vec<usize>> = HashMap::new();
            for (i, c) in cells.iter().enumerate() {
                let range = if column { c.x..c.x.saturating_add(c.w) } else { c.y..c.y + c.h };
                for at in range {
                    lines.entry(at).or_default().push(i);
                }
            }
            let mut keys: Vec<u32> = lines.keys().copied().collect();
            keys.sort_unstable();
            for k in keys {
                let mut line = lines.remove(&k).unwrap_or_default();
                line.sort_by_key(|&i| if column { cells[i].y } else { cells[i].x });
                scan(&mut cells, &line, column, &mut work);
            }
        }
        if grouped {
            self.group_headers(built, t, &mut cells, &mut work);
        }
        // En el orden de la tabla: de fuera adentro.
        for c in &mut cells {
            c.columns.sort_unstable();
            c.rows.sort_unstable();
        }
        // `headers` manda sobre lo deducido.
        let ids: HashMap<&str, usize> = cells.iter().enumerate().rev().filter_map(|(i, c)| Some((element(built, c.at)?.id()?, i))).collect();
        for i in 0..cells.len() {
            let Some(said) = element(built, cells[i].at).and_then(|e| e.attr("headers")) else { continue };
            let (mut columns, mut rows) = (Vec::new(), Vec::new());
            for h in words(said).take(MAX_HEADERS).filter_map(|id| ids.get(id).copied()).filter(|&h| h != i && !cells[h].empty) {
                let list = if cells[h].header == Some(Scope::Row) || cells[h].header == Some(Scope::RowGroup) { &mut rows } else { &mut columns };
                if !list.contains(&h) {
                    list.push(h);
                }
            }
            (cells[i].columns, cells[i].rows) = (columns, rows);
        }
        for i in 0..cells.len() {
            for (key, list) in [(Relation::ColumnHeaders, &cells[i].columns), (Relation::RowHeaders, &cells[i].rows)] {
                if !list.is_empty() && *named + list.len() <= MAX_NAMED {
                    *named += list.len();
                    let to: Box<[Id]> = list.iter().map(|&h| built.nodes[cells[h].at].0).collect();
                    built.nodes[cells[i].at].1.props.push(Prop::Related(key, to));
                }
            }
        }
    }

    /// Las cabeceras de grupo (`scope=rowgroup` y `colgroup`): las del grupo de la celda que no
    /// quedan ni a su derecha ni debajo.
    fn group_headers(&mut self, built: &Built, t: usize, cells: &mut [Cell], work: &mut usize) {
        let doc = self.src.doc;
        // El `<colgroup>` de cada columna.
        let mut groups: Vec<usize> = Vec::new();
        for (g, c) in built.origin[t].into_iter().flat_map(|n| doc.children(n)).enumerate() {
            let Some(e) = doc.element(c).filter(|e| e.is_html("colgroup")) else { continue };
            let size = |e: &Element| e.attr("span").and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(1).clamp(1, MAX_COLUMNS);
            let cols: u32 = doc.children(c).filter_map(|k| doc.element(k).filter(|k| k.is_html("col"))).map(size).take(1000).sum();
            let n = if cols > 0 { cols } else { size(e) };
            groups.extend(std::iter::repeat_n(g, (n as usize).min(MAX_COLUMNS as usize - groups.len())));
        }
        let headers: Vec<usize> =
            (0..cells.len()).filter(|&i| matches!(cells[i].header, Some(Scope::ColumnGroup | Scope::RowGroup)) && !cells[i].empty).collect();
        for i in 0..cells.len() {
            for &h in &headers {
                if *work == 0 {
                    return;
                }
                *work -= 1;
                let (c, head) = (&cells[i], &cells[h]);
                if h == i || head.x >= c.x + c.w || head.y >= c.y + c.h {
                    continue;
                }
                let column = head.header == Some(Scope::ColumnGroup);
                let same =
                    if column { groups.get(c.x as usize).is_some() && groups.get(c.x as usize) == groups.get(head.x as usize) } else { c.group == head.group };
                let list = if column { &mut cells[i].columns } else { &mut cells[i].rows };
                if same && list.len() < MAX_HEADERS && !list.contains(&h) {
                    list.push(h);
                }
            }
        }
    }

    /// Si una `<table>` sin papel dicho solo sirve para maquetar: nada en ella habla de datos y
    /// tiene una sola fila o columna, u otras tablas dentro.
    pub(crate) fn layout_table(&self, n: NodeId, e: &Element) -> bool {
        const TELLING: [&str; 6] = ["role", "summary", "aria-label", "aria-labelledby", "title", "tabindex"];
        if TELLING.iter().any(|a| e.attr(a).is_some()) || crate::role::global_aria(e) || e.attr("border").is_some_and(|b| b != "0") {
            return false;
        }
        let doc = self.src.doc;
        let tag = |n: NodeId| doc.element(n).map_or_else(|| "".into(), html);
        let (mut rows, mut columns, mut nested, mut seen) = (0u32, 0u32, false, 0u32);
        let mut stack: Vec<NodeId> = doc.children(n).collect();
        while let Some(c) = stack.pop() {
            seen += 1;
            // Una tabla grande se da por buena.
            if seen > 200 {
                return false;
            }
            match &*tag(c) {
                "caption" | "thead" | "tfoot" | "colgroup" | "col" | "th" => return false,
                // Lo que el autor nombra o describe en ella es de una tabla de datos.
                "tbody" | "tr" | "td" if doc.element(c).is_some_and(|k| TELLING.iter().any(|a| k.attr(a).is_some()) || crate::role::global_aria(k)) => {
                    return false;
                }
                "tbody" => stack.extend(doc.children(c)),
                "tr" => {
                    rows += 1;
                    columns = columns.max(doc.children(c).filter(|&k| &*tag(k) == "td").take(2).count() as u32);
                    stack.extend(doc.children(c));
                }
                "td" => {
                    if ["headers", "scope", "abbr"].iter().any(|a| doc.attr(c, a).is_some()) {
                        return false;
                    }
                    let bordered = self.src.styles.style(c).is_some_and(|s| !matches!(s.surround.border_top_style, BorderStyle::None | BorderStyle::Hidden));
                    if bordered {
                        return false;
                    }
                    nested |= doc.children(c).take(32).any(|k| &*tag(k) == "table");
                }
                _ => {}
            }
        }
        nested || rows > 0 && (rows == 1 || columns == 1)
    }
}
