//! El arbol como texto, una linea por nodo, para las pruebas y el modo de prueba. Lleva lo que hay
//! en la pagina: no se escribe en ningun registro.

use std::fmt::Write;

use crate::node::{IntKey, Relation, StrKey};
use crate::{Content, DocTree, Node, NodeId, NodeRef, TabTree};

#[derive(Clone, Copy, Debug, Default)]
pub struct DumpOptions {
    /// El id de cada nodo delante.
    pub ids: bool,
    /// Su rectangulo, tal como llego.
    pub rects: bool,
}

/// `role "nombre" clave=valor estados contenido focused`
fn line(out: &mut String, depth: usize, id: NodeId, node: &Node, focused: bool, o: DumpOptions) {
    (0..depth).for_each(|_| out.push_str("  "));
    if o.ids {
        let _ = write!(out, "#{} ", id.0);
    }
    let data = node.data();
    out.push_str(data.role.name());
    if let Some(name) = data.get_str(StrKey::Name) {
        let _ = write!(out, " {name:?}");
    }
    if let Content::Text(t) = &data.content {
        let _ = write!(out, " {:?}", &*t.text);
    }
    for &key in &StrKey::ALL[1..] {
        if let Some(v) = data.get_str(key) {
            let _ = write!(out, " {}={v:?}", key.name());
        }
    }
    for &key in IntKey::ALL {
        if let Some(v) = data.get_int(key) {
            let _ = write!(out, " {}={v}", key.name());
        }
    }
    for &key in Relation::ALL {
        let to = data.get_related(key);
        if !to.is_empty() {
            let _ = write!(out, " {}=", key.name());
            for (i, id) in to.iter().enumerate() {
                let _ = write!(out, "{}#{}", if i > 0 { "," } else { "" }, id.0);
            }
        }
    }
    data.states.words(out);
    match &data.content {
        Content::Element { value, range, .. } => {
            if let Some(v) = value {
                let _ = write!(out, " value={:?}", &**v);
            }
            if let Some(r) = range {
                for (key, v) in [("now", r.now), ("min", r.min), ("max", r.max), ("step", r.step)] {
                    if let Some(v) = v {
                        let _ = write!(out, " {key}={v}");
                    }
                }
            }
        }
        Content::Secret { chars } => {
            let _ = write!(out, " secret({chars})");
        }
        Content::Text(_) => {}
    }
    if o.rects {
        let r = data.rect;
        let _ = write!(out, " [{},{} {}x{}]", r.x, r.y, r.width, r.height);
    }
    if focused {
        out.push_str(" focused");
    }
    out.push('\n');
}

impl DocTree {
    pub fn dump(&self, options: DumpOptions) -> String {
        let mut out = String::new();
        let mut stack = vec![NodeId::ROOT];
        while let Some(id) = stack.pop() {
            let Some(node) = self.node(id) else { continue };
            line(&mut out, node.depth(), id, node, self.focus() == Some(id), options);
            stack.extend(node.children().iter().rev());
        }
        out
    }
}

impl TabTree {
    /// El subarbol de `from`, con los marcos cosidos.
    pub fn dump(&self, from: NodeRef, options: DumpOptions) -> String {
        let mut out = String::new();
        let focus = self.focus();
        let mut stack = vec![(from, 0)];
        while let Some((r, depth)) = stack.pop() {
            let Some(node) = self.node(r) else { continue };
            line(&mut out, depth, r.node, node, focus == Some(r), options);
            stack.extend(self.children(r).rev().map(|c| (c, depth + 1)));
        }
        out
    }
}
