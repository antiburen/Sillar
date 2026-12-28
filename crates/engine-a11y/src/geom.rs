//! El rectangulo de cada nodo y los trozos de linea de cada texto, respecto al antepasado que
//! desplaza mas cercano (sin contar su desplazamiento) o a la vista.

use crate::Query;
use crate::tree::Built;
use crate::util::is_space;
use sillar_a11y::{Change, Content, NodeId as Id, Rect, States, TextLine};
use sillar_css::values::{TextTransform, WhiteSpaceCollapse};
use sillar_dom::NodeId;
use sillar_layout::Part;

fn union(a: Option<Rect>, b: Rect) -> Rect {
    a.map_or(b, |a| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Rect::new(x, y, (a.x + a.width).max(b.x + b.width) - x, (a.y + a.height).max(b.y + b.height) - y)
    })
}

fn finite(r: Rect) -> Rect {
    let fit = |v: f32| if v.is_finite() { v.clamp(-1e9, 1e9) } else { 0.0 };
    Rect::new(fit(r.x), fit(r.y), fit(r.width).max(0.0), fit(r.height).max(0.0))
}

impl Query<'_> {
    /// Donde cae en el texto que sale cada byte de `at` (en orden) del texto del DOM: con los
    /// blancos juntados y las letras cambiadas como se ven.
    fn shown_offsets(&self, n: NodeId, at: &[usize]) -> Vec<usize> {
        let doc = self.src.doc;
        let text = doc.get(n).and_then(|x| x.as_text()).unwrap_or("");
        let style = doc.flat_parent(n).and_then(|p| self.src.styles.style(p));
        let collapses = style.as_ref().is_none_or(|s| s.text.white_space_collapse == WhiteSpaceCollapse::Collapse);
        let mask = style.as_ref().and_then(|s| s.rare.webkit_text_security.mask());
        let transform = style.as_ref().map(|s| s.text.text_transform);
        let (mut shown, mut space, mut start) = (0, false, true);
        let mut chars = text.char_indices().peekable();
        at.iter()
            .map(|&want| {
                while let Some((_, c)) = chars.next_if(|&(i, _)| i < want) {
                    let blank = is_space(c);
                    shown += match (mask, transform) {
                        _ if blank && collapses => usize::from(!space),
                        _ if blank => c.len_utf8(),
                        (Some(dot), _) => dot.len_utf8(),
                        (None, Some(TextTransform::Uppercase)) => c.to_uppercase().map(char::len_utf8).sum(),
                        (None, Some(TextTransform::Lowercase)) => c.to_lowercase().map(char::len_utf8).sum(),
                        (None, Some(TextTransform::Capitalize)) if start && c.is_alphabetic() => c.to_uppercase().map(char::len_utf8).sum(),
                        _ => c.len_utf8(),
                    };
                    space = blank;
                    start = blank || c == '\u{a0}';
                }
                shown
            })
            .collect()
    }

    /// Pone los rectangulos; devuelve los desplazamientos.
    pub(crate) fn place_on_screen(&mut self, built: &mut Built) -> Vec<Change> {
        let areas = self.src.layout.areas();
        let ((vw, vh), root_scroll) = self.src.layout.view();
        let area = |key: &Option<(NodeId, Part)>| key.and_then(|k| areas.get(&k));
        let count = built.nodes.len();
        let mut on_view: Vec<Option<Rect>> = built.key.iter().map(|k| area(k).map(|a| Rect::new(a.rect.x, a.rect.y, a.rect.w, a.rect.h))).collect();
        let mut up = vec![0usize; count];
        for (i, (_, _, children)) in built.nodes.iter().enumerate() {
            for id in children {
                if let Some(&c) = built.at.get(id) {
                    up[c] = i;
                }
            }
        }
        // Lo que no tiene caja ocupa lo que los suyos.
        for i in (1..count).rev() {
            let p = up[i];
            if let Some(r) = on_view[i]
                && area(&built.key[p]).is_none()
            {
                on_view[p] = Some(union(on_view[p], r));
            }
        }
        let mut out = vec![Change::Scroll { node: Id::ROOT, x: root_scroll.0, y: root_scroll.1 }];
        // Para los hijos de cada nodo: el origen del que desplaza y lo desplazado.
        let mut base: Vec<(f32, f32)> = vec![(-root_scroll.0, -root_scroll.1); count];
        built.nodes[0].1.rect = finite(Rect::new(0.0, 0.0, vw, vh));
        built.nodes[0].1.states |= States::SCROLLS;
        for i in 1..count {
            base[i] = base[up[i]];
            let a = area(&built.key[i]);
            let Some(r) = on_view[i] else { continue };
            let fixed = a.is_some_and(|a| a.fixed);
            let from = if fixed { (0.0, 0.0) } else { base[up[i]] };
            let (id, data, _) = &mut built.nodes[i];
            data.rect = finite(Rect::new(r.x - from.0, r.y - from.1, r.width, r.height));
            if fixed {
                data.states |= States::FIXED;
                base[i] = (0.0, 0.0);
            }
            if let Some((x, y)) = a.and_then(|a| a.scroll) {
                data.states |= States::SCROLLS;
                base[i] = (r.x - x, r.y - y);
                out.push(Change::Scroll { node: *id, x, y });
            }
            let Some(a) = a.filter(|a| !a.pieces.is_empty()) else { continue };
            let from = if fixed { (0.0, 0.0) } else { from };
            let Content::Text(run) = &mut data.content else { continue };
            let Some((node, part)) = built.key[i] else { continue };
            let mut pieces: Vec<_> = a.pieces.iter().collect();
            pieces.sort_by_key(|p| p.text.start);
            // Cada trozo llega hasta donde empieza el siguiente.
            let starts: Vec<usize> = pieces.iter().skip(1).map(|p| p.text.start).collect();
            let shown = if part == Part::Text { self.shown_offsets(node, &starts) } else { starts };
            let mut lines: Vec<TextLine> = Vec::new();
            let mut start = 0;
            for (k, p) in pieces.iter().enumerate() {
                let mut end = shown.get(k).map_or(run.text.len(), |&e| e.min(run.text.len())).max(start);
                while !run.text.is_char_boundary(end) {
                    end -= 1;
                }
                let rect = finite(Rect::new(p.rect.x - from.0, p.rect.y - from.1, p.rect.w, p.rect.h));
                // Dos tramos de una misma linea (negrita aparte, bidi) son un trozo.
                match lines.last_mut() {
                    Some(last) if !p.new_line => (last.end, last.rect) = (end as u32, union(Some(last.rect), rect)),
                    last if end > start || last.is_none() => lines.push(TextLine { start: start as u32, end: end as u32, new_line: p.new_line, rect }),
                    _ => {}
                }
                start = end;
            }
            lines.truncate(run.text.len() + 1);
            run.lines = lines.into();
        }
        out
    }
}
