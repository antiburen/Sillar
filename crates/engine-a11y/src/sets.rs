//! La posicion y el tamano de los conjuntos (elementos de lista, opciones, pestanas, grupos de
//! botones de opcion...) y el nivel de lo que esta en un arbol. Se calcula sobre lo que ha entrado,
//! en una pasada.

use crate::Query;
use crate::tree::Built;
use crate::util::{html, input_type};
use crate::value::positive;
use sillar_a11y::{IntKey, Prop, Role};
use sillar_dom::NodeId;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Set<'a> {
    /// Los del mismo tipo dentro de un contenedor (su posicion entre los nodos).
    In(usize, u8),
    /// Los `<input type=radio>` de un formulario y un arbol con el mismo nombre.
    Radios(Option<NodeId>, Option<NodeId>, &'a str),
}

fn kind(role: Role) -> Option<u8> {
    use Role as R;
    Some(match role {
        R::ListItem => 0,
        R::Option => 1,
        R::MenuItem | R::MenuItemCheckbox | R::MenuItemRadio => 2,
        R::Radio => 3,
        R::Tab => 4,
        R::TreeItem => 5,
        R::Article => 6,
        _ => return None,
    })
}

impl Query<'_> {
    pub(crate) fn sets(&mut self, built: &mut Built) {
        let doc = self.src.doc;
        let mut up = vec![0usize; built.nodes.len()];
        for (i, (_, _, children)) in built.nodes.iter().enumerate() {
            for id in children {
                if let Some(&c) = built.at.get(id) {
                    up[c] = i;
                }
            }
        }
        // Cuantos `treeitem` hay por encima de cada nodo: los padres van antes que los hijos.
        let mut deep = vec![0u32; built.nodes.len()];
        let mut members: HashMap<Set, Vec<usize>> = HashMap::new();
        for i in 1..built.nodes.len() {
            let parent = up[i];
            deep[i] = deep[parent] + u32::from(built.nodes[parent].1.role == Role::TreeItem);
            let role = built.nodes[i].1.role;
            let Some(kind) = kind(role) else {
                // Lo que diga el autor, en un papel cuyo conjunto no se cuenta.
                if let Some(e) = built.origin[i].and_then(|n| doc.element(n)) {
                    let said = [(IntKey::PosInSet, "aria-posinset"), (IntKey::SetSize, "aria-setsize")];
                    let said = said.into_iter().filter_map(|(key, name)| Some(Prop::Int(key, positive(e, name)?)));
                    built.nodes[i].1.props.extend(said);
                }
                continue;
            };
            if role == Role::TreeItem && built.nodes[i].1.get_int(IntKey::Level).is_none() {
                built.nodes[i].1.props.push(Prop::Int(IntKey::Level, deep[i] + 1));
            }
            // Lo generico y las etiquetas no separan un conjunto.
            let mut holder = parent;
            while holder != 0 && matches!(built.nodes[holder].1.role, Role::Generic | Role::Label) {
                holder = up[holder];
            }
            if role == Role::Article && built.nodes[holder].1.role != Role::Feed {
                continue;
            }
            let native = built.origin[i].filter(|&n| doc.element(n).is_some_and(|e| &*html(e) == "input" && input_type(e) == "radio"));
            let set = match native.and_then(|n| Some((n, doc.attr(n, "name").filter(|v| !v.is_empty())?))) {
                Some((n, name)) => Set::Radios(sillar_editing::forms::owner(doc, n), doc.containing_shadow_root(n), name),
                None => Set::In(holder, kind),
            };
            members.entry(set).or_default().push(i);
        }
        for list in members.values() {
            let size = u32::try_from(list.len()).unwrap_or(u32::MAX);
            for (at, &i) in list.iter().enumerate() {
                let e = built.origin[i].and_then(|n| doc.element(n));
                // `aria-setsize=-1`: no se sabe cuantos son.
                let unknown = e.is_some_and(|e| e.attr("aria-setsize").is_some_and(|v| v.trim() == "-1"));
                let position = e.and_then(|e| positive(e, "aria-posinset")).unwrap_or(at as u32 + 1);
                let total = e.and_then(|e| positive(e, "aria-setsize")).or((!unknown).then_some(size));
                let data = &mut built.nodes[i].1;
                data.props.push(Prop::Int(IntKey::PosInSet, position));
                if let Some(total) = total {
                    data.props.push(Prop::Int(IntKey::SetSize, total));
                }
            }
        }
    }
}
