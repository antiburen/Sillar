//! Estado de elemento personalizado (custom elements) de cada elemento.
//!
//! Lo escribe quien ejecuta los scripts y lo leen el estilo (`:defined`) y la
//! serializacion. Los elementos sin estado guardado lo deducen de su nombre.

use crate::{Document, Namespace, NodeId};

/// "custom element state" del estandar HTML.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CustomState {
    Undefined,
    Failed,
    Uncustomized,
    Precustomized,
    Custom,
}

const RESERVED: &[&str] =
    &["annotation-xml", "color-profile", "font-face", "font-face-src", "font-face-uri", "font-face-format", "font-face-name", "missing-glyph"];

fn pcen_char(c: char) -> bool {
    matches!(c, '-' | '.' | '0'..='9' | '_' | 'a'..='z' | '\u{B7}' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}'
        | '\u{200C}'..='\u{200D}' | '\u{203F}'..='\u{2040}' | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}' | '\u{F900}'..='\u{FDCF}'
        | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
}

/// "valid custom element name": empieza por minuscula ASCII, lleva un guion y no esta reservado.
pub fn is_valid_custom_element_name(name: &str) -> bool {
    let mut chars = name.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_lowercase()) || !name.contains('-') || RESERVED.contains(&name) {
        return false;
    }
    chars.all(pcen_char)
}

impl Document {
    /// Estado de elemento personalizado. Sin estado guardado: `Undefined` para los elementos
    /// HTML con nombre de elemento personalizado y `Uncustomized` para el resto.
    pub fn custom_state(&self, id: NodeId) -> CustomState {
        if !self.custom.is_empty()
            && let Some(s) = self.custom.get(&id)
        {
            return *s;
        }
        match self.element(id) {
            Some(e)
                if e.namespace == Namespace::Html && {
                    let n = e.name.as_str();
                    n.contains('-') && is_valid_custom_element_name(&n)
                } =>
            {
                CustomState::Undefined
            }
            _ => CustomState::Uncustomized,
        }
    }

    pub fn set_custom_state(&mut self, id: NodeId, state: CustomState) {
        if self.get(id).is_some() {
            self.version += 1;
            self.custom.insert(id, state);
            // Uno de formulario entra o sale de `form.elements` y compania.
            if self.is_form_associated(id) {
                self.mark_subtree(id);
            }
        }
    }

    /// Elemento personalizado de formulario (`static formAssociated`).
    pub fn is_form_associated(&self, id: NodeId) -> bool {
        !self.form_associated.is_empty() && self.form_associated.contains(&id)
    }

    pub fn set_form_associated(&mut self, id: NodeId, on: bool) {
        if on && self.get(id).is_some() {
            self.form_associated.insert(id);
        } else {
            self.form_associated.remove(&id);
        }
        self.version += 1;
        self.mark_subtree(id);
    }

    /// Los elementos de formulario personalizados que hay, sin orden.
    pub fn form_associated_elements(&self) -> Vec<NodeId> {
        self.form_associated.iter().copied().collect()
    }

    /// Tiene un `EditContext` (su `editContext`): es un editable aunque no diga `contenteditable`.
    pub fn has_edit_context(&self, id: NodeId) -> bool {
        !self.edit_contexts.is_empty() && self.edit_contexts.contains_key(&id)
    }

    pub fn set_edit_context(&mut self, id: NodeId, on: bool) {
        if self.get(id).is_none() || on == self.has_edit_context(id) {
            return;
        }
        if on {
            self.edit_contexts.insert(id, [0.0; 4]);
        } else {
            self.edit_contexts.remove(&id);
        }
        // `:read-write` cambia en el y en lo de dentro.
        self.version += 1;
        self.mark_subtree(id);
    }

    /// Donde esta lo que se escribe, segun la pagina; `None` si no lo ha dicho.
    pub fn edit_area(&self, id: NodeId) -> Option<[f32; 4]> {
        self.edit_contexts.get(&id).copied().filter(|a| *a != [0.0; 4])
    }

    pub fn set_edit_area(&mut self, id: NodeId, area: [f32; 4]) {
        if let Some(a) = self.edit_contexts.get_mut(&id) {
            *a = area;
        }
    }

    /// `name` esta en el `CustomStateSet` del elemento (`:state()`).
    pub fn has_state(&self, id: NodeId, name: &str) -> bool {
        !self.states.is_empty() && self.states.get(&id).is_some_and(|s| s.contains(name))
    }

    pub fn add_state(&mut self, id: NodeId, name: &str) {
        if self.get(id).is_some() {
            self.states.entry(id).or_default().insert(name.into());
        }
    }

    pub fn remove_state(&mut self, id: NodeId, name: &str) {
        if let Some(s) = self.states.get_mut(&id) {
            s.remove(name);
        }
    }

    pub fn clear_states(&mut self, id: NodeId) {
        self.states.remove(&id);
    }

    /// Los tipos de la transicion de vista en curso, si hay alguna.
    pub fn view_transition_types(&self) -> Option<&[Box<str>]> {
        self.view_transition.as_deref()
    }

    /// Pone, sin tipos, o quita la transicion de vista en curso. No cambia el arbol: quien
    /// calcula estilos se entera aparte.
    pub fn set_view_transition(&mut self, active: bool) {
        self.view_transition = active.then(Vec::new);
    }

    /// Anade o quita un tipo de la transicion en curso y dice si algo cambio. Se guardan hasta
    /// 1024: los de mas no casan.
    pub fn set_view_transition_type(&mut self, name: &str, on: bool) -> bool {
        let Some(types) = &mut self.view_transition else { return false };
        match (types.iter().position(|t| &**t == name), on) {
            (None, true) if types.len() < 1024 => types.push(name.into()),
            (Some(i), false) => {
                types.remove(i);
            }
            _ => return false,
        }
        true
    }

    /// `:defined`: el elemento no es personalizado o ya se construyo.
    pub fn is_defined(&self, id: NodeId) -> bool {
        matches!(self.custom_state(id), CustomState::Uncustomized | CustomState::Custom)
    }

    /// Numero de huecos de la arena (vivos y libres). Con [`Document::node_at`] permite
    /// recorrer los nodos creados desde un momento dado.
    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    /// Nodo vivo en el hueco `index`.
    pub fn node_at(&self, index: usize) -> Option<NodeId> {
        let slot = self.slots.get(index)?;
        slot.node.as_ref()?;
        Some(NodeId { index: index as u32, generation: slot.generation })
    }
}
