//! La configuracion de un `Sanitizer`, en su forma canonica, y lo que cambia cada metodo.

use crate::defaults;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const HTML_NS: &str = "http://www.w3.org/1999/xhtml";
pub(crate) const SVG_NS: &str = "http://www.w3.org/2000/svg";
pub(crate) const MATHML_NS: &str = "http://www.w3.org/1998/Math/MathML";
pub(crate) const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

/// Nombres que como mucho guarda cada lista.
pub(crate) const MAX_ENTRIES: usize = 10_000;

/// Espacio de nombres (ninguno va primero) y nombre local: el orden en que los da `get()`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Name {
    pub ns: Option<Box<str>>,
    pub local: Box<str>,
}

impl Name {
    pub fn new(ns: Option<&str>, local: &str) -> Name {
        Name { ns: ns.map(Into::into), local: local.into() }
    }

    /// Un atributo `data-*`.
    pub fn is_data(&self) -> bool {
        self.ns.is_none() && self.local.starts_with("data-")
    }

    /// `html`, `svg` y `math`: los que no se pueden sustituir por sus hijos.
    fn is_root(&self) -> bool {
        matches!((self.ns.as_deref(), &*self.local), (Some(HTML_NS), "html") | (Some(SVG_NS), "svg") | (Some(MATHML_NS), "math"))
    }
}

/// Lo que una lista de elementos admitidos dice de los atributos de uno.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Lists {
    pub attributes: Option<BTreeSet<Name>>,
    pub remove_attributes: Option<BTreeSet<Name>>,
}

/// De cada par de listas (admitir o quitar) hay como mucho una.
#[derive(Clone, Default)]
pub(crate) struct Config {
    pub elements: Option<BTreeMap<Name, Lists>>,
    pub remove_elements: Option<BTreeSet<Name>>,
    pub replace: Option<BTreeSet<Name>>,
    pub attributes: Option<BTreeSet<Name>>,
    pub remove_attributes: Option<BTreeSet<Name>>,
    pub instructions: Option<BTreeSet<Box<str>>>,
    pub remove_instructions: Option<BTreeSet<Box<str>>>,
    pub comments: bool,
    /// Solo cuenta con una lista `attributes`.
    pub data_attributes: bool,
    pub javascript_urls: bool,
}

/// Los `on<nombre>` de los manejadores, en minusculas y sin repetir.
pub(crate) fn handler_names() -> BTreeSet<Name> {
    sillar_webapi_core::events::handler_suffixes().map(|s| Name::new(None, &format!("on{}", s.to_ascii_lowercase()))).collect()
}

fn insert<T: Ord>(set: &mut BTreeSet<T>, v: T) -> bool {
    set.len() < MAX_ENTRIES && set.insert(v)
}

fn words(ns: Option<&str>, text: &str) -> BTreeSet<Name> {
    text.split_whitespace().map(|w| Name::new(ns, w)).collect()
}

impl Config {
    /// La configuracion segura por omision.
    pub fn safe_default() -> Config {
        let tables = [(HTML_NS, defaults::HTML_ELEMENTS), (SVG_NS, defaults::SVG_ELEMENTS), (MATHML_NS, defaults::MATHML_ELEMENTS)];
        let mut elements = BTreeMap::new();
        for (ns, table) in tables {
            for item in table.split(';') {
                let (name, own) = item.split_once('=').unwrap_or((item, ""));
                elements.insert(Name::new(Some(ns), name.trim()), Lists { attributes: Some(words(None, own)), remove_attributes: None });
            }
        }
        Config { elements: Some(elements), attributes: Some(words(None, defaults::ATTRIBUTES)), instructions: Some(BTreeSet::new()), ..Config::default() }
    }

    /// Completa lo que un diccionario no dice; `permissive` es `false` para el que se pasa a
    /// `setHTML`.
    pub fn complete(&mut self, comments: Option<bool>, data: Option<bool>, urls: Option<bool>, permissive: bool) {
        if self.elements.is_none() && self.remove_elements.is_none() {
            self.remove_elements = Some(BTreeSet::new());
        }
        if self.attributes.is_none() && self.remove_attributes.is_none() {
            self.remove_attributes = Some(BTreeSet::new());
        }
        if self.instructions.is_none() && self.remove_instructions.is_none() {
            self.remove_instructions = Some(BTreeSet::new());
        }
        self.comments = comments.unwrap_or(permissive);
        self.data_attributes = self.attributes.is_some() && data.unwrap_or(permissive);
        self.javascript_urls = urls.unwrap_or(permissive);
        let by_attributes = self.attributes.is_some();
        for lists in self.elements.iter_mut().flat_map(BTreeMap::values_mut) {
            if lists.remove_attributes.is_none() && (lists.attributes.is_none() || by_attributes) {
                lists.remove_attributes = Some(BTreeSet::new());
            }
        }
    }

    /// Lo que la norma exige de una configuracion canonica (los repetidos se miran al leerla).
    /// `data`: lo que decia `dataAttributes`, si decia algo.
    pub fn valid(&self, data: Option<bool>) -> bool {
        if self.elements.is_some() && self.remove_elements.is_some()
            || self.attributes.is_some() && self.remove_attributes.is_some()
            || self.instructions.is_some() && self.remove_instructions.is_some()
            || data.is_some() && self.attributes.is_none()
        {
            return false;
        }
        let taken = |n: &Name| self.remove_elements.as_ref().is_some_and(|s| s.contains(n)) || self.elements.as_ref().is_some_and(|m| m.contains_key(n));
        if self.replace.iter().flatten().any(|n| n.is_root() || taken(n)) {
            return false;
        }
        let data_listed = |s: &BTreeSet<Name>| self.data_attributes && s.iter().any(Name::is_data);
        if self.attributes.as_ref().is_some_and(data_listed) {
            return false;
        }
        self.elements.iter().flat_map(BTreeMap::values).all(|lists| {
            let own = lists.attributes.iter().flatten();
            let removed = lists.remove_attributes.iter().flatten();
            match (&self.attributes, &self.remove_attributes) {
                (Some(global), _) => {
                    own.clone().all(|a| !global.contains(a))
                        && removed.clone().all(|a| global.contains(a))
                        && !lists.attributes.as_ref().is_some_and(data_listed)
                }
                (None, global) => {
                    let global = |a: &Name| global.as_ref().is_some_and(|s| s.contains(a));
                    !(lists.attributes.is_some() && lists.remove_attributes.is_some()) && own.chain(removed).all(|a| !global(a))
                }
            }
        })
    }

    pub fn allow_element(&mut self, name: Name, mut lists: Lists) -> bool {
        if let Some(elements) = &mut self.elements {
            let modified = self.replace.as_mut().is_some_and(|s| s.remove(&name));
            if let Some(global) = &self.attributes {
                let data = self.data_attributes;
                if let Some(own) = &mut lists.attributes {
                    own.retain(|a| !global.contains(a) && !(data && a.is_data()));
                }
                let mut removed = lists.remove_attributes.take().unwrap_or_default();
                removed.retain(|a| global.contains(a));
                lists.remove_attributes = (lists.attributes.is_none() || !removed.is_empty()).then_some(removed);
            } else {
                let global = self.remove_attributes.as_ref();
                let removed = lists.remove_attributes.take().unwrap_or_default();
                if let Some(own) = &mut lists.attributes {
                    own.retain(|a| !removed.contains(a) && !global.is_some_and(|g| g.contains(a)));
                } else {
                    lists.remove_attributes = Some(removed.into_iter().filter(|a| !global.is_some_and(|g| g.contains(a))).collect());
                }
            }
            if elements.get(&name) == Some(&lists) {
                return modified;
            }
            if elements.len() >= MAX_ENTRIES && !elements.contains_key(&name) {
                return modified;
            }
            elements.insert(name, lists);
            return true;
        }
        // Una lista de quitados no sabe de los atributos de un elemento.
        if lists.attributes.is_some() || lists.remove_attributes.as_ref().is_some_and(|s| !s.is_empty()) {
            return false;
        }
        let modified = self.replace.as_mut().is_some_and(|s| s.remove(&name));
        self.remove_elements.as_mut().is_some_and(|s| s.remove(&name)) || modified
    }

    pub fn remove_element(&mut self, name: Name) -> bool {
        let modified = self.replace.as_mut().is_some_and(|s| s.remove(&name));
        match (&mut self.elements, &mut self.remove_elements) {
            (Some(elements), _) => elements.remove(&name).is_some() || modified,
            (None, Some(removed)) => insert(removed, name) || modified,
            (None, None) => modified,
        }
    }

    pub fn replace_element(&mut self, name: Name) -> bool {
        if name.is_root() || self.replace.as_ref().is_some_and(|s| s.contains(&name)) {
            return false;
        }
        if let Some(elements) = &mut self.elements {
            elements.remove(&name);
        }
        if let Some(removed) = &mut self.remove_elements {
            removed.remove(&name);
        }
        insert(self.replace.get_or_insert_default(), name)
    }

    pub fn allow_attribute(&mut self, name: Name) -> bool {
        let Some(global) = &mut self.attributes else {
            return self.remove_attributes.as_mut().is_some_and(|s| s.remove(&name));
        };
        if self.data_attributes && name.is_data() || !insert(global, name.clone()) {
            return false;
        }
        for own in self.elements.iter_mut().flat_map(BTreeMap::values_mut).filter_map(|l| l.attributes.as_mut()) {
            own.remove(&name);
        }
        true
    }

    pub fn remove_attribute(&mut self, name: Name) -> bool {
        let mut modified = false;
        if self.attributes.is_none() && self.remove_attributes.as_ref().is_some_and(|s| s.contains(&name)) {
            return false;
        }
        for lists in self.elements.iter_mut().flat_map(BTreeMap::values_mut) {
            modified |= lists.attributes.as_mut().is_some_and(|s| s.remove(&name));
            if let Some(removed) = &mut lists.remove_attributes {
                removed.remove(&name);
            }
        }
        match (&mut self.attributes, &mut self.remove_attributes) {
            (Some(global), _) => global.remove(&name) || modified,
            (None, Some(removed)) => insert(removed, name),
            (None, None) => modified,
        }
    }

    pub fn set_data_attributes(&mut self, allow: bool) -> bool {
        if self.attributes.is_none() || self.data_attributes == allow {
            return false;
        }
        self.data_attributes = allow;
        if allow {
            let lists = self.elements.iter_mut().flat_map(BTreeMap::values_mut).filter_map(|l| l.attributes.as_mut());
            for own in self.attributes.iter_mut().chain(lists) {
                own.retain(|a| !a.is_data());
            }
        }
        true
    }

    pub fn allow_instruction(&mut self, target: Box<str>) -> bool {
        match &mut self.instructions {
            Some(allowed) => insert(allowed, target),
            None => self.remove_instructions.as_mut().is_some_and(|s| s.remove(&target)),
        }
    }

    pub fn remove_instruction(&mut self, target: Box<str>) -> bool {
        match &mut self.instructions {
            Some(allowed) => allowed.remove(&target),
            None => self.remove_instructions.as_mut().is_some_and(|s| insert(s, target)),
        }
    }

    /// Quita lo que ejecuta codigo. Como Chrome, la respuesta no cuenta las URL `javascript:`.
    pub fn remove_unsafe(&mut self) -> bool {
        let mut modified = false;
        for (ns, names) in [(HTML_NS, defaults::UNSAFE_HTML), (SVG_NS, defaults::UNSAFE_SVG)] {
            for n in names {
                modified |= self.remove_element(Name::new(Some(ns), n));
            }
        }
        for name in handler_names() {
            modified |= self.remove_attribute(name);
        }
        self.javascript_urls = false;
        modified
    }

    /// Si un elemento de HTML llamado `local` puede quedar.
    pub fn keeps_html(&self, local: &str) -> bool {
        let name = Name::new(Some(HTML_NS), local);
        !self.remove_elements.as_ref().is_some_and(|s| s.contains(&name))
            && !self.replace.as_ref().is_some_and(|s| s.contains(&name))
            && self.elements.as_ref().is_none_or(|m| m.contains_key(&name))
    }
}
