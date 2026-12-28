//! Lo que un nodo hereda de sus antepasados: si esta oculto o inerte, y el contexto del que
//! dependen algunos papeles. Se calcula de arriba abajo y se recuerda: cada nodo, una vez.

use crate::Query;
use crate::role::Resolved;
use crate::util::{html, is_true};
use sillar_a11y::Role;
use sillar_css::values::{ContentVisibility, Display, Visibility};
use sillar_dom::{NodeData, NodeId};
use std::collections::HashMap;

#[derive(Clone, Copy, Default)]
pub(crate) struct Place {
    /// No se pinta o esta bajo `aria-hidden`: ni el ni lo que cuelga de el.
    pub gone: bool,
    /// `visibility`: no esta, aunque pueden estar sus hijos.
    pub invisible: bool,
    pub inert: bool,
    /// Bajo un `article`, `aside`, `nav` o `section`.
    pub sectioning: bool,
    /// Bajo lo que deja a `header` y `footer` sin ser de toda la pagina.
    pub scoped: bool,
    /// Un `<li>` aqui es un elemento de lista.
    pub list: bool,
    /// La tabla mas cercana.
    pub table: Option<NodeId>,
    /// Bajo un `aria-disabled=true`.
    pub aria_disabled: bool,
    /// El elemento mas cercano, el incluido, con `lang`.
    pub lang: Option<NodeId>,
}

impl Place {
    pub fn hidden(&self) -> bool {
        self.gone || self.invisible
    }
}

impl Query<'_> {
    pub fn place(&mut self, n: NodeId) -> Place {
        if let Some(&p) = self.places.at.get(&n) {
            return p;
        }
        let doc = self.src.doc;
        let mut chain = vec![n];
        let mut at = n;
        while let Some(up) = self.index.parent_of(doc, at).filter(|&up| up != doc.root()) {
            if self.places.at.contains_key(&up) {
                break;
            }
            chain.push(up);
            at = up;
        }
        let mut last = Place::default();
        while let Some(x) = chain.pop() {
            let parent = self.index.parent_of(doc, x).filter(|&up| up != doc.root());
            last = self.below(parent, x);
            self.places.at.insert(x, last);
        }
        last
    }

    /// El sitio de `n`, hijo de `parent` (cuyo sitio ya esta calculado).
    fn below(&mut self, parent: Option<NodeId>, n: NodeId) -> Place {
        let doc = self.src.doc;
        let up = parent.and_then(|p| self.places.at.get(&p).copied());
        let mut here = up.unwrap_or(Place { inert: self.src.modal.is_some(), ..Place::default() });
        if let Some((p, pe)) = parent.and_then(|p| Some((p, doc.element(p)?))) {
            let role = self.role_at(p, here).role;
            let tag = &*html(pe);
            let sectioning = matches!(tag, "article" | "aside" | "nav" | "section");
            here.sectioning |= sectioning;
            here.scoped |= sectioning || tag == "main" || matches!(role, Role::Article | Role::Complementary | Role::Main | Role::Navigation | Role::Region);
            here.list = match role {
                Role::List => true,
                // Lo que no es nada deja pasar la lista de arriba; una lista que se niega, no.
                Role::Generic | Role::None => here.list && !matches!(tag, "ul" | "ol" | "menu"),
                _ => false,
            };
            here.aria_disabled |= is_true(pe, "aria-disabled");
            if tag == "table" || matches!(role, Role::Table | Role::Grid | Role::TreeGrid) {
                here.table = Some(p);
            }
            if self.src.styles.style(p).is_some_and(|s| s.layout.content_visibility == ContentVisibility::Hidden) {
                here.gone = true;
            }
        }
        match doc.get(n).map(|x| &x.data) {
            Some(NodeData::Element(e)) => {
                if e.attr("lang").is_some() {
                    here.lang = Some(n);
                }
                here.inert = e.attr("inert").is_some() || (self.src.modal != Some(n) && here.inert);
                // Un `<area>` no tiene caja: esta donde su imagen.
                if &*html(e) == "area" {
                    here.gone |= !self.index.owner.contains_key(&n);
                } else {
                    match self.src.styles.style(n) {
                        Some(s) => {
                            here.gone |= s.layout.display == Display::None;
                            here.invisible = s.inherited.visibility != Visibility::Visible;
                        }
                        None => here.gone = true,
                    }
                }
                // Ni la raiz ni `body` ni lo que tiene el foco se pueden esconder a un lector.
                if is_true(e, "aria-hidden") && parent.is_some() && &*html(e) != "body" && !self.focus_chain.contains(&n) {
                    here.gone = true;
                }
            }
            Some(NodeData::Text(_)) => {
                let details = parent.and_then(|p| doc.element(p)).is_some_and(|p| p.is_html("details") && p.attr("open").is_none());
                here.gone |= details;
            }
            _ => {}
        }
        // Fuera del arbol aplanado (sin `slot`): no se pinta.
        if parent.is_some() && !self.index.owner.contains_key(&n) && doc.flat_parent(n).is_none() {
            here.gone = true;
        }
        here
    }
}

#[derive(Default)]
pub(crate) struct Places {
    at: HashMap<NodeId, Place>,
    /// El papel de cada elemento ya visto: se pregunta por el de un padre una vez por hijo.
    pub roles: HashMap<NodeId, Resolved>,
    /// El primer `<summary>` de cada `<details>` ya mirado.
    pub summaries: HashMap<NodeId, Option<NodeId>>,
}
