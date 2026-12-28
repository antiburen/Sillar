//! Los pseudoelementos `::view-transition*` de una transicion de vista en curso: cuelgan del
//! elemento raiz, y su estilo sale de las reglas de autor y de una hoja del agente de usuario
//! que describe la transicion. Sin transicion no se calcula ni se prueba nada de ellos.

use super::*;

/// La declaracion de mas de un pseudoelemento.
type Extra = (PseudoElement, Vec<Applied>);

/// Uno de los nombres que se capturaron, en orden de pintado.
pub struct TransitionName {
    pub name: Rc<str>,
    /// Los de `view-transition-class`.
    pub classes: Vec<Rc<str>>,
    /// Con `match-element`: `name` no lo ve la pagina, que solo lee `match-element`.
    pub auto: bool,
    /// Si habia un elemento con el nombre antes del cambio y si lo hay despues.
    pub old: bool,
    pub new: bool,
}

/// Donde se anaden sus estilos: los de los pseudoelementos del elemento raiz.
pub(super) struct PseudoStyles<'s> {
    pub styles: &'s mut Vec<PseudoStyle>,
    pub base: &'s mut Vec<PseudoStyle>,
    pub var_refs: &'s mut crate::custom::VarRefs,
}

pub(super) struct TransitionTree {
    names: Vec<TransitionName>,
    /// Las reglas y los `@keyframes` que genera la transicion.
    pub(super) stylist: Stylist,
}

/// Los pseudoelementos con nombre que forman el arbol, con su texto.
fn named(i: u16) -> [PseudoElement; 4] {
    use PseudoElement as E;
    [E::ViewTransitionGroup(i), E::ViewTransitionImagePair(i), E::ViewTransitionOld(i), E::ViewTransitionNew(i)]
}

impl StyleEngine {
    /// Pone o quita el arbol de pseudoelementos de una transicion de vista: sus nombres y la hoja
    /// del agente de usuario que la describe. No pasa de 65535 nombres.
    pub fn set_transition(&mut self, doc: &Document, tree: Option<(Vec<TransitionName>, &str)>) {
        self.transition = tree.map(|(mut names, css)| {
            names.truncate(usize::from(u16::MAX));
            let sheet = Rc::new(StyleSheet::parse(css, ParseOptions::default()));
            let stylist = Stylist::build(&[(sheet, Origin::UserAgent)], &self.device);
            Rc::new(TransitionTree { names, stylist })
        });
        if self.transition.is_none() {
            self.animated_pseudo.retain(|k, _| !k.1.of_transition());
        }
        if let Some(root) = doc.document_element() {
            self.mark(root, false);
        }
    }

    /// `::view-transition-new(nombre)`: como lo dicen los sucesos de sus animaciones.
    pub fn transition_pseudo_text(&self, pseudo: PseudoElement) -> Option<String> {
        use PseudoElement as E;
        let index = match pseudo {
            E::ViewTransition => return Some("::view-transition".into()),
            E::ViewTransitionGroup(i) | E::ViewTransitionImagePair(i) | E::ViewTransitionOld(i) | E::ViewTransitionNew(i) => i,
            _ => return None,
        };
        let entry = self.transition.as_ref()?.names.get(usize::from(index))?;
        let name = if entry.auto { "match-element" } else { &*entry.name };
        let mut out = format!("::{}(", pseudo.name());
        sillar_css_syntax::util::write_ident(name, &mut out);
        out.push(')');
        Some(out)
    }

    /// El pseudoelemento de la transicion en curso que escribe `text` (`animate()`,
    /// `getComputedStyle`).
    pub fn transition_pseudo(&self, text: &str) -> Option<PseudoElement> {
        let text = text.strip_prefix("::").unwrap_or(text);
        if text == "view-transition" {
            return self.transition.as_ref().map(|_| PseudoElement::ViewTransition);
        }
        let (kind, name) = text.strip_suffix(')')?.split_once('(')?;
        let names = &self.transition.as_ref()?.names;
        let i = u16::try_from(names.iter().position(|n| !n.auto && *n.name == *name.trim())?).ok()?;
        named(i).into_iter().find(|p| p.name() == kind)
    }
}

impl<'a> Pass<'a> {
    /// Los estilos del arbol de la transicion, hijos del elemento raiz `node`, que se anaden a
    /// sus pseudoelementos. `parent` es su estilo y el mismo sin animaciones.
    pub(super) fn transition_pseudos(
        &mut self,
        tree: &'a TransitionTree,
        data: &FastMap<NodeId, ElementData>,
        (node, e): (NodeId, &Element),
        (parent, extra, plain): ((Rc<ComputedStyle>, Rc<ComputedStyle>), Option<&Extra>, bool),
        out: &mut PseudoStyles<'_>,
    ) {
        use PseudoElement as E;
        self.matched.clear();
        for stylist in [self.stylist, &tree.stylist] {
            self.match_set(data, node, e, false, Scope { stylist, shadow: None, depth: 0, set: RuleSet::Transition, tree: RuleTree::Own });
        }
        let own = (extra, plain);
        let root = self.transition_pseudo(data, (node, E::ViewTransition), None, &parent, own, out);
        let alone = tree.names.len() == 1;
        for (i, name) in (0u16..).zip(tree.names.iter()) {
            let [group, pair, old, new] = named(i);
            let group = self.transition_pseudo(data, (node, group), Some((name, alone)), &root, own, out);
            let pair = self.transition_pseudo(data, (node, pair), Some((name, true)), &group, own, out);
            if name.old {
                self.transition_pseudo(data, (node, old), Some((name, !name.new)), &pair, own, out);
            }
            if name.new {
                self.transition_pseudo(data, (node, new), Some((name, !name.old)), &pair, own, out);
            }
        }
    }

    /// Calcula uno, hijo de `parent`; `name` es el suyo y si es el unico hijo del padre.
    fn transition_pseudo(
        &mut self,
        data: &FastMap<NodeId, ElementData>,
        (node, pseudo): (NodeId, PseudoElement),
        name: Option<(&TransitionName, bool)>,
        parent: &(Rc<ComputedStyle>, Rc<ComputedStyle>),
        (extra, plain): (Option<&Extra>, bool),
        out: &mut PseudoStyles<'_>,
    ) -> (Rc<ComputedStyle>, Rc<ComputedStyle>) {
        // Con una declaracion de mas (un fotograma clave que se resuelve), sin sus valores animados.
        let mut list = extra.filter(|x| x.0 == pseudo).map_or_else(Vec::new, |x| x.1.clone());
        for &(p, i, stylist, depth, proximity, tree) in &self.matched {
            let rule = &stylist.rules[i as usize];
            if p.is_none_or(|p| std::mem::discriminant(&p) != std::mem::discriminant(&pseudo)) {
                continue;
            }
            if let Some(arg) = &rule.selector().transition
                && !name.is_some_and(|(n, only)| arg.matches(&n.name, &n.classes) && (only || !arg.only_child))
            {
                continue;
            }
            Self::apply(&mut list, rule, depth, proximity, tree);
        }
        Applied::sort(&mut list);
        let running = if plain { None } else { self.animated_pseudo.get(&(node, pseudo)).cloned() };
        let root_font = self.root_font.clone();
        let mut input = ElementInput {
            parent: Some(&parent.0),
            root_font: root_font.as_ref(),
            container: (None, None),
            animated: running.as_ref().and_then(|a| a.values.as_deref()),
            animated_custom: running.as_ref().and_then(|a| a.custom.as_deref()),
            above: &[],
            pseudo: true,
            no_contents: false,
            svg: false,
        };
        let style = self.style_from(data, &list, &input, false);
        *out.var_refs = out.var_refs.union(&self.scratch.var_refs);
        let base = if running.is_some() || !Rc::ptr_eq(&parent.0, &parent.1) {
            input.parent = Some(&parent.1);
            input.animated = None;
            input.animated_custom = None;
            let base = self.style_from(data, &list, &input, false);
            out.base.push((pseudo, base.clone()));
            base
        } else {
            style.clone()
        };
        out.styles.push((pseudo, style.clone()));
        (style, base)
    }
}
