//! El modelo de arrastre de un documento: que elemento es el destino y que sucesos recibe cada
//! uno, en el orden de la norma, sobre el destino que elige Chrome.

use crate::effect::{Allowed, Effect, Mods, suggested};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Enter,
    Over,
    Leave,
    Drop,
}

impl Event {
    pub fn name(self) -> &'static str {
        ["dragenter", "dragover", "dragleave", "drop"][self as usize]
    }
}

/// Los elementos, que pone el motor.
pub trait Tree {
    type Node: Clone + PartialEq;
    /// Lanza el suceso: si lo cancelaron y el `dropEffect` con el que queda.
    fn fire(&mut self, event: Event, node: &Self::Node, related: Option<&Self::Node>, effect: Effect) -> (bool, Effect);
    /// Si sin que la pagina haga nada admite el texto que se suelte.
    fn takes_text(&mut self, node: &Self::Node) -> bool;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Context {
    pub allowed: Allowed,
    pub mods: Mods,
    pub movable: bool,
    pub has_text: bool,
}

/// Lo que dejo un `drop`.
#[derive(Debug, PartialEq, Eq)]
pub struct Dropped<N> {
    pub effect: Effect,
    /// El campo o editable en el que hay que escribir el texto: la pagina no lo cancelo.
    pub insert: Option<N>,
}

#[derive(Debug)]
pub struct Target<N> {
    current: Option<N>,
    effect: Effect,
}

impl<N> Default for Target<N> {
    fn default() -> Target<N> {
        Target { current: None, effect: Effect::None }
    }
}

impl<N: Clone + PartialEq> Target<N> {
    pub fn current(&self) -> Option<&N> {
        self.current.as_ref()
    }

    /// Un paso con `hit` bajo el raton. Devuelve lo que se haria al soltar. Como Chrome (y no
    /// como la norma), el destino es lo que hay debajo aunque no cancele `dragenter`.
    pub fn over<T: Tree<Node = N>>(&mut self, tree: &mut T, hit: Option<N>, cx: &Context) -> Effect {
        let start = suggested(cx.allowed, cx.mods, cx.movable);
        if hit != self.current {
            let old = std::mem::replace(&mut self.current, hit.clone());
            if let Some(n) = &hit {
                tree.fire(Event::Enter, n, old.as_ref(), start);
            }
            if let Some(o) = &old {
                tree.fire(Event::Leave, o, hit.as_ref(), Effect::None);
            }
        }
        self.effect = Effect::None;
        if let Some(n) = self.current.clone() {
            let (cancelled, effect) = tree.fire(Event::Over, &n, None, start);
            self.effect = if cancelled {
                cx.allowed.chosen(effect)
            } else if cx.has_text && tree.takes_text(&n) {
                let wanted = if cx.movable && !cx.mods.ctrl { Effect::Move } else { Effect::Copy };
                cx.allowed.chosen(wanted)
            } else {
                Effect::None
            };
        }
        self.effect
    }

    /// El arrastre sale del documento o se cancela.
    pub fn leave<T: Tree<Node = N>>(&mut self, tree: &mut T) {
        if let Some(o) = self.current.take() {
            tree.fire(Event::Leave, &o, None, Effect::None);
        }
        *self = Target::default();
    }

    /// Se suelta. Sin efecto no hay `drop`: el destino ve salir el arrastre.
    pub fn drop<T: Tree<Node = N>>(&mut self, tree: &mut T, cx: &Context) -> Dropped<N> {
        let nothing = Dropped { effect: Effect::None, insert: None };
        let Some(n) = self.current.clone().filter(|_| self.effect != Effect::None) else {
            self.leave(tree);
            return nothing;
        };
        let effect = self.effect;
        *self = Target::default();
        let (cancelled, set) = tree.fire(Event::Drop, &n, None, effect);
        if cancelled {
            Dropped { effect: cx.allowed.chosen(set), insert: None }
        } else if cx.has_text && tree.takes_text(&n) {
            Dropped { effect, insert: Some(n) }
        } else {
            // Como Chrome, `dragend` ve lo acordado aunque nadie cancele `drop`. Menos al mover
            // texto escrito: nadie lo ha escrito en otro sitio y el origen lo borraria.
            Dropped { effect: if cx.movable && effect == Effect::Move { Effect::None } else { effect }, insert: None }
        }
    }
}
