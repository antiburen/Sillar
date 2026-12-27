//! La entrada sobre los documentos en blanco de los marcos.
//!
//! La atienden las mismas funciones que la de la pagina: mientras, el [`Doc`] tiene puestos la
//! vista, el arbol y el [`InputState`] del documento de dentro ([`Doc::in_frame`]) y guarda los
//! de quien lo contiene. Antes de ejecutar un script se vuelve a poner lo de arriba, porque los
//! scripts ven siempre la vista de la pagina, y despues se baja otra vez (ver `Doc::js`). Si
//! entre tanto el marco dejo de mostrar ese documento, lo que quede por hacer cae en un
//! sustituto vacio.

use super::InputState;
use crate::page::Doc;
use crate::paint::blankframe::frame_point;
use crate::view::{FRAME_SHAPE_CACHE, View};
use sillar_dom::NodeId;
use sillar_layout::Hit;
use sillar_webapi::{FrameStep, Tree};
use std::time::Instant;

/// Hay algo desplegado en el documento de esta vista o en alguno de dentro.
fn popup_inside(v: &View) -> bool {
    v.popup.is_some() || v.frames.values().any(|f| popup_inside(&f.1))
}

/// Lo que se guarda de quien contiene al documento que se esta atendiendo.
pub(crate) struct Level {
    step: FrameStep,
    /// El marco ya no muestra ese documento: lo puesto es un sustituto.
    gone: bool,
    view: Box<View>,
    tree: Tree,
    input: InputState,
}

impl InputState {
    /// Toma de `from` lo que es del usuario y no de un documento: teclas, boton, movimiento y lo
    /// que se le dijo al anfitrion del cursor, del enlace y de la informacion orientativa.
    fn take_over(&mut self, from: &mut InputState) {
        (self.mods, self.left, self.aux, self.vk, self.movement, self.at) = (from.mods, from.left, from.aux, from.vk, from.movement, from.at);
        (self.detail, self.down) = (from.detail, from.down);
        // Lo cancelado lo esta vaya donde vaya lo que sigue a la tecla.
        std::mem::swap(&mut self.keydown_cancelled, &mut from.keydown_cancelled);
        std::mem::swap(&mut self.tab_out, &mut from.tab_out);
        std::mem::swap(&mut self.cursor, &mut from.cursor);
        std::mem::swap(&mut self.link, &mut from.link);
        std::mem::swap(&mut self.tip, &mut from.tip);
    }
}

impl Doc {
    /// Se esta atendiendo el documento en blanco de un marco.
    pub(crate) fn in_blank_frame(&self) -> bool {
        !self.levels.is_empty()
    }

    /// Donde esta el raton en la pantalla, en DIP. El punto del suceso (`at`) es el de la pagina
    /// tambien dentro de sus marcos en blanco, y el origen lo da el integrador: `None` sin el.
    pub(crate) fn screen_point(&self) -> Option<(f64, f64)> {
        let top: &View = match self.levels.first() {
            Some(l) => &l.view,
            None => &self.view,
        };
        let env = &top.env;
        let view = env.screen?.view;
        let scale = f64::from(env.scale);
        Some(((view.x + f64::from(self.input.at.0)) / scale, (view.y + f64::from(self.input.at.1)) / scale))
    }

    /// `movementX`/`movementY` entre dos puntos del documento, como Chrome: la diferencia de sus
    /// posiciones en la pantalla, en DIP enteros.
    pub(crate) fn screen_delta(&self, from: (f32, f32), to: (f32, f32)) -> (f32, f32) {
        let top: &View = match self.levels.first() {
            Some(l) => &l.view,
            None => &self.view,
        };
        let (scale, zoom) = (f64::from(top.env.scale), f64::from(top.env.zoom));
        let origin = top.env.screen.map_or((0.0, 0.0), |s| (s.view.x / scale, s.view.y / scale));
        let step = |o: f64, a: f32, b: f32| ((o + f64::from(b) * zoom).floor() - (o + f64::from(a) * zoom).floor()) as f32;
        (step(origin.0, from.0, to.0), step(origin.1, from.1, to.1))
    }

    /// El cursor de un marco lo pinta la pagina: tambien se enciende el suyo.
    pub(crate) fn light_frame_caret(&mut self) {
        if let Some(l) = self.levels.first_mut() {
            (l.view.ui.caret_on, l.view.canvas.stale) = (true, true);
        }
    }

    /// Atiende `f` en el documento del marco `step`. `false` si ya no se muestra.
    pub(crate) fn in_frame(&mut self, step: FrameStep, f: impl FnOnce(&mut Doc)) -> bool {
        if !self.dive(step) {
            return false;
        }
        f(self);
        self.rise();
        true
    }

    /// Pone lo del documento del marco `step` del que se esta atendiendo. `false`, sin cambiar
    /// nada, si ya no se muestra.
    fn dive(&mut self, step: FrameStep) -> bool {
        if self.view.frames.get(&step.element).is_none_or(|c| c.0 != step.document) {
            return false;
        }
        let path: Vec<_> = self.levels.iter().map(|l| l.step).chain([step]).map(|s| (s.element, s.document)).collect();
        let (mut tree, mut state) = (Tree::empty(), None);
        let swapped = self.dom.script_mut().is_some_and(|s| {
            state = s.window.frame_state(&path);
            s.window.swap_frame_tree(&path, &mut tree)
        });
        if !swapped {
            return false;
        }
        let Some((_, mut view)) = self.view.frames.remove(&step.element) else { return false };
        let input = view.frame_input.take().map_or_else(InputState::default, |i| *i);
        self.enter(step, false, view, tree, input);
        if let Some(state) = state {
            self.frame_state(state);
        }
        true
    }

    fn enter(&mut self, step: FrameStep, gone: bool, view: Box<View>, tree: Tree, mut input: InputState) {
        input.take_over(&mut self.input);
        let view = self.view.replace(view);
        let tree = self.dom.replace_tree(tree);
        let input = std::mem::replace(&mut self.input, input);
        self.levels.push(Level { step, gone, view, tree, input });
    }

    /// Vuelve a lo de quien contiene al documento que se atendia.
    fn rise(&mut self) {
        let Some(mut level) = self.levels.pop() else { return };
        level.input.take_over(&mut self.input);
        let mut view = self.view.replace(level.view);
        let mut tree = self.dom.replace_tree(level.tree);
        let input = std::mem::replace(&mut self.input, level.input);
        if level.gone {
            return;
        }
        let path: Vec<_> = self.levels.iter().map(|l| l.step).chain([level.step]).map(|s| (s.element, s.document)).collect();
        if let Some(s) = self.dom.script_mut() {
            s.window.swap_frame_tree(&path, &mut tree);
        }
        view.frame_input = Some(Box::new(input));
        // Puede verse distinto (`:hover`, `:active`).
        self.view.blank.changed();
        self.view.frames.insert(level.step.element, (level.step.document, view));
    }

    /// Los documentos de dentro que se estan desplazando avanzan. `true` si alguno se movio.
    pub(crate) fn advance_frame_glides(&mut self, now: Instant) -> bool {
        let mut moved = false;
        for step in self.frame_steps(View::gliding) {
            self.in_frame(step, |d| {
                let seen = d.clock.snap(now);
                moved |= !d.view.advance_glides(d.dom.doc(), seen).is_empty();
                moved |= d.advance_frame_glides(now);
            });
        }
        moved
    }

    /// Se pulsa fuera del marco `keep`: lo que otros documentos en blanco tengan desplegado se
    /// cierra, como al pulsar fuera de ello en la pagina.
    pub(crate) fn close_frame_popups(&mut self, keep: Option<NodeId>) {
        for step in self.frame_steps(popup_inside) {
            if Some(step.element) != keep {
                self.in_frame(step, |d| {
                    d.popup_press(-1.0, -1.0, true);
                    d.close_frame_popups(None);
                });
            }
        }
    }

    /// Los marcos con documento en blanco cuya vista cumple `wanted`.
    pub(crate) fn frame_steps(&self, wanted: impl Fn(&View) -> bool) -> Vec<FrameStep> {
        let wanted = self.view.frames.iter().filter(|f| wanted(&f.1.1));
        wanted.map(|(n, f)| FrameStep { element: *n, document: f.0 }).collect()
    }

    /// El marco en blanco cuyo documento se esta atendiendo.
    pub(crate) fn frame_in(&self) -> Option<NodeId> {
        self.levels.last().map(|l| l.step.element)
    }

    /// Los marcos por los que se ha bajado.
    pub(crate) fn frame_path(&self) -> Vec<FrameStep> {
        self.levels.iter().map(|l| l.step).collect()
    }

    /// Vuelve a la pagina, para ejecutar un script. Devuelve por donde se iba.
    pub(crate) fn surface(&mut self) -> Vec<FrameStep> {
        let path = self.frame_path();
        while self.in_blank_frame() {
            self.rise();
        }
        path
    }

    /// Vuelve a bajar por `path` tras un script.
    pub(crate) fn sink(&mut self, path: &[FrameStep]) {
        for (i, step) in path.iter().enumerate() {
            if !self.dive(*step) {
                // Tantos sustitutos como niveles faltan: quien bajo sube los mismos.
                for step in &path[i..] {
                    let view = View::with_shape_cache(self.view.env.clone(), &self.view.shared.base(), FRAME_SHAPE_CACHE);
                    self.enter(*step, true, Box::new(view), Tree::empty(), InputState::default());
                }
                return;
            }
        }
    }

    /// Si `hit`, lo que la prueba de impacto da en `(x, y)`, es un marco que muestra un documento
    /// en blanco: el marco, con el punto dentro de el.
    pub(crate) fn frame_under(&mut self, hit: Option<Hit>, x: f32, y: f32) -> Option<(FrameStep, f32, f32)> {
        if !self.dom.scripted() {
            return None;
        }
        let n = hit.filter(|h| !h.scrollbar)?.element;
        let step = self.blank_frame(n)?;
        let (cx, cy) = frame_point(&self.view, n, x, y, true)?;
        Some((step, cx, cy))
    }

    /// `(x, y)` cae sobre el contenido del marco `n`, que es de otro documento.
    pub(crate) fn over_frame_content(&self, n: NodeId, x: f32, y: f32) -> bool {
        let frame = self.dom.doc().element(n).is_some_and(|e| e.is_html("iframe") || e.is_html("frame"));
        frame && frame_point(&self.view, n, x, y, true).is_some()
    }

    /// El punto de `(x, y)` en el documento en el que se pulso y aun no se ha soltado, aunque
    /// caiga fuera de su hueco.
    pub(crate) fn held_point(&self, x: f32, y: f32) -> Option<(FrameStep, f32, f32)> {
        let step = self.input.held?;
        let (cx, cy) = frame_point(&self.view, step.element, x, y, false)?;
        Some((step, cx, cy))
    }

    /// El raton ya no esta sobre el marco en el que estaba, si no es `next`: su documento lo ve
    /// salir.
    pub(crate) fn leave_frame(&mut self, next: Option<FrameStep>) {
        if self.input.inside == next {
            return;
        }
        let Some(step) = self.input.inside.take() else { return };
        self.in_frame(step, |d| {
            d.input.mouse = None;
            d.leave_frame(None);
            d.flush();
            d.hover_events(None, 0.0, 0.0, true);
            d.view.set_hover(d.dom.doc(), None);
        });
    }
}
