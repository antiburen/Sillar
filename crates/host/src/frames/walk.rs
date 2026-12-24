//! El recorrido con Tab entre los documentos de una pestana. Cada uno solo dice adonde sigue desde
//! el (`ToBrowser::TabDone`), y el navegador elige el siguiente con su arbol y le manda entrar
//! (`ToRenderer::TabEnter`): un renderer no puede nombrar a otro documento. Lo tecleado mientras
//! tanto se retiene y va a quien acabe con el foco; si no llega a saberse (no contesta a tiempo,
//! muere, o el usuario pulsa en otro sitio) se descarta: nunca llega al documento de antes.

use crate::host::{PageEvent, Processes};
use rsm_protocol::{DocumentId, EditCommand, InputEvent, PageId, TabEntry, TabStep, ToRenderer};
use rsm_sys::window::clipboard::Contents;
use std::time::Instant;

/// Entradas retenidas como mucho; las que pasen se pierden.
const MAX_HELD: usize = 128;

/// Un Tab pendiente de que un documento diga adonde lleva.
pub(crate) struct Walk {
    /// El documento del que se espera la respuesta.
    page: PageId,
    doc: DocumentId,
    /// Quien tenia el teclado: si un script lo mueve entretanto, manda el.
    holder: PageId,
    forward: bool,
    /// Se le mando entrar, desde su marco o desde un extremo; `None` si se le dio la tecla.
    entering: Option<Option<u32>>,
    since: Instant,
    /// Documentos preguntados: un renderer que mienta no hace dar vueltas sin fin.
    hops: usize,
    held: Vec<Held>,
}

enum Held {
    Input(InputEvent),
    Edit(EditCommand, Option<Contents>),
}

impl Processes {
    /// El recorrido pendiente de la pestana `top`, si aun puede acabar. El que ya no puede se
    /// olvida con lo que retenia.
    fn walking(&mut self, top: PageId) -> Option<&mut Walk> {
        let walk = self.pages.get(&top)?.tree.focus.walk.as_ref()?;
        let alive = walk.since.elapsed() < self.cfg.tab_wait
            && self.top_of(walk.page) == top
            && self.pages.get(&walk.page).is_some_and(|p| p.doc == walk.doc && p.sees_current());
        let tab = &mut self.pages.get_mut(&top)?.tree.focus;
        if !alive {
            tab.walk = None;
        }
        tab.walk.as_deref_mut()
    }

    fn set_walk(&mut self, top: PageId, walk: Walk) {
        if let Some(t) = self.pages.get_mut(&top) {
            t.tree.focus.walk = Some(Box::new(walk));
        }
    }

    /// Lo que se hace ya con `event`; `None` si se retiene hasta saber adonde lleva un Tab.
    pub(crate) fn hold_for_tab(&mut self, page: PageId, event: InputEvent) -> Option<InputEvent> {
        let top = self.top_of(page);
        let Some(walk) = self.walking(top) else { return Some(event) };
        match event {
            // Pulsar en otro sitio deja el recorrido.
            InputEvent::MouseDown { .. } => {
                if let Some(t) = self.pages.get_mut(&top) {
                    t.tree.focus.walk = None;
                }
                Some(event)
            }
            InputEvent::Key { .. }
            | InputEvent::Text { .. }
            | InputEvent::ImeStart {}
            | InputEvent::ImePreedit { .. }
            | InputEvent::ImeCommit { .. }
            | InputEvent::ImeEnd {} => {
                if walk.held.len() < MAX_HELD {
                    walk.held.push(Held::Input(event));
                }
                None
            }
            _ => Some(event),
        }
    }

    /// Como [`Processes::hold_for_tab`] para una orden de edicion, que va detras de su tecla.
    pub(crate) fn edit_for_tab(&mut self, page: PageId, command: EditCommand, contents: Option<Contents>) -> Option<Option<Contents>> {
        let top = self.top_of(page);
        let Some(walk) = self.walking(top) else { return Some(contents) };
        if walk.held.len() < MAX_HELD {
            walk.held.push(Held::Edit(command, contents));
        }
        None
    }

    /// Se le acaba de dar un Tab al documento con el foco: se espera a saber adonde lleva.
    pub(crate) fn walk_from(&mut self, page: PageId, forward: bool) {
        let top = self.top_of(page);
        let holder = self.focus_page(top);
        let Some(p) = self.pages.get(&holder).filter(|p| p.ctx.is_some() && p.sees_current()) else { return };
        let walk = Walk { page: holder, doc: p.doc, holder, forward, entering: None, since: Instant::now(), hops: 0, held: Vec::new() };
        self.set_walk(top, walk);
    }

    /// El recorrido entra en la pestana desde la barra del navegador: por el principio o, hacia
    /// atras, por el final. Solo por una tecla del usuario.
    pub fn tab_into(&mut self, page: PageId, forward: bool) {
        let top = self.top_of(page);
        let holder = self.focus_page(top);
        let Some(p) = self.pages.get(&top).filter(|p| p.ctx.is_some() && p.sees_current()) else { return };
        let walk = Walk { page: top, doc: p.doc, holder, forward, entering: None, since: Instant::now(), hops: 0, held: Vec::new() };
        self.ask_enter(top, walk, top, None);
    }

    /// Pregunta al documento de `to` que hay entrando desde su marco `after`, o desde un extremo.
    fn ask_enter(&mut self, top: PageId, mut walk: Walk, to: PageId, after: Option<u32>) {
        walk.hops += 1;
        let doc = self.pages.get(&to).filter(|p| p.ctx.is_some()).map(|p| p.doc);
        let Some(doc) = doc.filter(|_| walk.hops <= 2 * self.tab_pages(top).len() + 4) else { return self.release(top, walk.held) };
        (walk.page, walk.doc, walk.entering) = (to, doc, Some(after));
        let entry = TabEntry { after, forward: walk.forward, commit: false };
        self.send_page(to, ToRenderer::TabEnter { page: to, doc, entry });
        self.set_walk(top, walk);
    }

    /// Un documento dice adonde sigue el recorrido. Solo cuenta el que se esta esperando.
    pub(crate) fn tab_done(&mut self, page: PageId, doc: DocumentId, step: TabStep, out: &mut Vec<PageEvent>) {
        let top = self.top_of(page);
        if !self.walking(top).is_some_and(|w| w.page == page && w.doc == doc) {
            return;
        }
        let Some(walk) = self.pages.get_mut(&top).and_then(|t| t.tree.focus.walk.take()) else { return };
        let walk = *walk;
        if self.focus_page(top) != walk.holder {
            return self.release(top, walk.held);
        }
        match step {
            TabStep::Stayed {} => {
                // Hay donde entrar: el foco pasa (sin la regla de los scripts: es una tecla del
                // usuario) y despues el documento enfoca.
                if let Some(after) = walk.entering {
                    self.move_focus(top, page, out);
                    if let Some(t) = self.pages.get_mut(&top) {
                        t.tree.focus.used = Some(page);
                    }
                    let entry = TabEntry { after, forward: walk.forward, commit: true };
                    self.send_page(page, ToRenderer::TabEnter { page, doc, entry });
                }
                self.release(top, walk.held);
            }
            TabStep::Child { frame } => {
                // Solo un marco suyo; en blanco o sin documento, se salta.
                let child = self.child_frame(page, frame).and_then(|f| self.frames.get(&f)?.page);
                match child.filter(|c| self.pages.get(c).is_some_and(|p| p.ctx.is_some())) {
                    Some(child) => self.ask_enter(top, walk, child, None),
                    None => self.ask_enter(top, walk, page, Some(frame)),
                }
            }
            TabStep::Out {} => {
                if let Some((_, f)) = self.frame_of(page) {
                    let (parent, key) = (f.parent, f.key);
                    return self.ask_enter(top, walk, parent, Some(key));
                }
                self.move_focus(top, top, out);
                let typed = walk.held.into_iter().filter_map(|h| match h {
                    Held::Input(event) => Some(event),
                    Held::Edit(..) => None,
                });
                out.push(PageEvent::TabOut { page: top, forward: walk.forward, typed: typed.collect() });
            }
        }
    }

    /// Lo retenido, a quien tenga ahora el foco; un Tab de entre ello empieza otro recorrido.
    fn release(&mut self, top: PageId, held: Vec<Held>) {
        for h in held {
            match h {
                Held::Input(event) => self.input(top, event),
                Held::Edit(command, contents) => self.edit(top, command, contents),
            }
        }
    }
}
