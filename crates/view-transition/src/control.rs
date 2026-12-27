//! Las fases de una transicion vistas desde el motor: que toca en cada fotograma y que se le
//! contesta al guion.

use crate::{Captured, INBOUND_TIMEOUT, MARGIN, MAX_CAPTURE_PIXELS, Named, Shot, Surface, Transition, named, place};
use sillar_css::values::PointerEvents;
use sillar_css::{PseudoElement, StyleEngine};
use sillar_dom::{Document, NodeId};
use sillar_layout::Layout;
use sillar_webapi_host::view_transition::{ViewTransitionEvent as Event, ViewTransitionRequest as Request};
use std::time::{Duration, Instant};

/// Lo que puede tardar el cambio del documento con la pantalla quieta, como en Chrome.
pub const UPDATE_TIMEOUT: Duration = Duration::from_secs(4);
/// Respuestas sin recoger, como mucho.
const MAX_EVENTS: usize = 16;

/// Que toca al grabar un fotograma.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    /// No hay transicion.
    Idle,
    /// Grabar quieto lo que hay y sacar las imagenes de antes.
    Capture,
    /// La pantalla se queda como esta.
    Frozen,
    /// El documento ya cambio: poner el arbol.
    Activate,
    /// Pintar el arbol.
    Animate,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// Con `true`, lo capturado es para el documento que viene.
    Capture(u32, bool),
    /// Capturado para otro documento: esta sigue hasta que este se oculte.
    Outbound(u32),
    Updating {
        id: u32,
        deadline: Instant,
        viewport: (f32, f32),
        old: Vec<(Named, Shot)>,
    },
    Activating {
        id: u32,
        viewport: (f32, f32),
        old: Vec<(Named, Shot)>,
    },
    Animating {
        id: u32,
        transition: Transition,
        /// Las ordenes que no son de ningun elemento capturado.
        rest: Vec<bool>,
        /// El layout con el que se calculo todo lo de arriba.
        seen: u64,
    },
}

impl State {
    fn id(&self) -> Option<u32> {
        match *self {
            State::Idle => None,
            State::Capture(id, _) | State::Outbound(id) | State::Updating { id, .. } | State::Activating { id, .. } | State::Animating { id, .. } => Some(id),
        }
    }
}

/// La transicion de un documento, si hay alguna.
#[derive(Default)]
pub struct Controller {
    /// Se quito un arbol puesto y nadie lo ha recogido (ver [`Controller::take_ended`]).
    ended: bool,
    state: State,
    events: Vec<(u32, Event)>,
    /// La que el guion retiene (`waitUntil`).
    held: Option<u32>,
    /// Lo capturado para el documento que viene y nadie ha recogido.
    captured: Option<Captured>,
    /// Lo que capturo el documento anterior, y hasta cuando espera aqui.
    inbound: Option<(Captured, Instant)>,
}

impl Controller {
    pub fn stage(&self) -> Stage {
        match self.state {
            State::Idle | State::Outbound(_) => Stage::Idle,
            State::Capture(..) => Stage::Capture,
            State::Updating { .. } => Stage::Frozen,
            State::Activating { .. } => Stage::Activate,
            State::Animating { .. } => Stage::Animate,
        }
    }

    /// Lo que pide el guion.
    pub fn request(&mut self, doc: &Document, styles: &mut StyleEngine, request: Request) {
        match request {
            Request::Start(id) | Request::Outbound(id) => {
                self.end(doc, styles);
                self.state = State::Capture(id, matches!(request, Request::Outbound(_)));
            }
            Request::Inbound(id) => self.arrive(doc, styles, id),
            Request::Updated(id) => match std::mem::take(&mut self.state) {
                State::Updating { id: own, viewport, old, .. } if own == id => self.state = State::Activating { id, viewport, old },
                other => self.state = other,
            },
            // Solo cambia lo que casa con `:active-view-transition`; de eso se ocupa el motor.
            Request::Marked => {}
            Request::Hold(id, true) => self.held = Some(id),
            Request::Hold(id, false) => self.held = self.held.filter(|held| *held != id),
            Request::Skip(id) => {
                if self.state.id() == Some(id) {
                    self.end(doc, styles);
                }
            }
        }
    }

    fn end(&mut self, doc: &Document, styles: &mut StyleEngine) {
        if matches!(std::mem::take(&mut self.state), State::Animating { .. }) {
            styles.set_transition(doc, None);
            self.ended = true;
        }
    }

    /// El arbol de una transicion dejo de existir desde la ultima vez que se pregunto.
    pub fn take_ended(&mut self) -> bool {
        std::mem::take(&mut self.ended)
    }

    fn event(&mut self, id: u32, event: Event) {
        if self.events.len() < MAX_EVENTS {
            self.events.push((id, event));
        }
    }

    /// Deja la que haya y se lo dice al guion.
    pub fn abort(&mut self, doc: &Document, styles: &mut StyleEngine, why: Event) -> bool {
        let Some(id) = self.state.id() else { return false };
        self.end(doc, styles);
        self.event(id, why);
        true
    }

    /// Deja la que ya no puede seguir: la pagina oculta o el cambio del documento que no llega.
    pub fn expire(&mut self, doc: &Document, styles: &mut StyleEngine, visible: bool, now: Instant) -> bool {
        // Oculto, la captura del anterior se suelta ya (css-view-transitions-2, «page-visibility
        // change steps»); y si no llega a ensenarse, al cumplir su plazo.
        if self.inbound.as_ref().is_some_and(|(_, at)| !visible || now >= *at) {
            self.inbound = None;
        }
        let why = if !visible {
            Event::Invalid
        } else if self.deadline().is_some_and(|at| now >= at) {
            Event::Timeout
        } else {
            return false;
        };
        self.abort(doc, styles, why)
    }

    /// Falta un fotograma, sepa o no la pantalla que algo cambio.
    pub fn wants_frame(&self, animating: bool) -> bool {
        match self.stage() {
            Stage::Capture | Stage::Activate => true,
            Stage::Animate => !animating && !self.held(),
            Stage::Idle | Stage::Frozen => false,
        }
    }

    /// El raton no llega al documento: solo a la raiz. Mientras se anima, la pagina puede dejarlo
    /// pasar con `pointer-events: none` en `::view-transition`.
    pub fn covers_input(&self, doc: &Document, styles: &StyleEngine) -> bool {
        match self.stage() {
            Stage::Idle => false,
            Stage::Capture | Stage::Frozen | Stage::Activate => true,
            Stage::Animate => {
                let tree = doc.document_element().and_then(|r| styles.matched_pseudo_style(r, PseudoElement::ViewTransition));
                tree.is_none_or(|s| s.inherited.pointer_events != PointerEvents::None)
            }
        }
    }

    /// Las respuestas pendientes para el guion.
    pub fn take_events(&mut self) -> Vec<(u32, Event)> {
        std::mem::take(&mut self.events)
    }

    pub fn has_events(&self) -> bool {
        !self.events.is_empty()
    }

    /// Hasta cuando se espera el cambio del documento.
    pub fn deadline(&self) -> Option<Instant> {
        match self.state {
            State::Updating { deadline, .. } => Some(deadline),
            _ => None,
        }
    }

    /// En [`Stage::Capture`]: los elementos a capturar. `None`: no se puede, y se deja. Para otro
    /// documento hay ademas un tope de pixeles (`px`, los del dispositivo por cada uno de CSS), que
    /// se mira antes de reservar nada.
    pub fn to_capture(&mut self, doc: &Document, styles: &mut StyleEngine, layout: &Layout, viewport: (f32, f32), px: f32) -> Option<Vec<Named>> {
        let side = |v: f32| (v + 2.0 * MARGIN) * px;
        let area = |named: &[Named]| named.iter().filter_map(|n| place(doc, layout, n.node, viewport)).map(|p| side(p.width) * side(p.height)).sum::<f32>();
        match named(doc, styles, layout) {
            Ok(found) if !matches!(self.state, State::Capture(_, true)) || area(&found) <= MAX_CAPTURE_PIXELS => Some(found),
            _ => {
                self.abort(doc, styles, Event::NoCapture);
                None
            }
        }
    }

    /// Las imagenes de antes estan sacadas: el guion puede cambiar el documento.
    pub fn captured(&mut self, viewport: (f32, f32), old: Vec<(Named, Shot)>, now: Instant) {
        let State::Capture(id, outbound) = self.state else { return };
        if outbound {
            let captured = Captured::new(viewport, old);
            if captured.bytes() > crate::MAX_CAPTURE_BYTES {
                // No hay transicion (css-view-transitions-2: la captura puede fallar).
                self.state = State::Idle;
                self.event(id, Event::NoCapture);
                return;
            }
            self.captured = Some(captured);
            self.state = State::Outbound(id);
            return;
        }
        self.state = State::Updating { id, deadline: now + UPDATE_TIMEOUT, viewport, old };
        self.event(id, Event::Update);
    }

    /// Lo capturado para el documento que viene, hecho por uno de origen `origin`.
    pub fn take_captured(&mut self, origin: String) -> Option<Captured> {
        self.captured.take().map(|c| Captured { origin, ..c })
    }

    /// Lo que capturo el documento anterior, para este, de origen `origin`. Si no son el mismo (uno
    /// opaco, `null`, no es el de ningun otro), se suelta aqui.
    pub fn set_inbound(&mut self, captured: Captured, origin: &str, now: Instant) {
        if origin != "null" && captured.origin == origin {
            self.inbound = Some((captured, now + INBOUND_TIMEOUT));
        }
    }

    /// Queda sin usar lo que capturo el documento anterior.
    pub fn arriving(&self) -> bool {
        self.inbound.is_some()
    }

    /// El documento que llega empieza la transicion `id` con lo que capturo el anterior.
    fn arrive(&mut self, doc: &Document, styles: &mut StyleEngine, id: u32) {
        self.end(doc, styles);
        match self.inbound.take() {
            Some((c, _)) => self.state = State::Activating { id, viewport: c.viewport, old: c.old },
            None => self.event(id, Event::Invalid),
        }
    }

    /// Suelta lo que capturo el documento anterior.
    pub fn drop_inbound(&mut self) {
        self.inbound = None;
    }

    /// Cuando hay que volver a mirar los plazos.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.deadline().into_iter().chain(self.inbound.as_ref().map(|i| i.1)).min()
    }

    /// El viewport cambio de tamano: la transicion no sigue.
    pub fn resized(&mut self, doc: &Document, styles: &mut StyleEngine, now: (f32, f32)) -> bool {
        let was = match &self.state {
            State::Updating { viewport, .. } | State::Activating { viewport, .. } => *viewport,
            State::Animating { transition, .. } => transition.viewport,
            _ => return false,
        };
        was != now && self.abort(doc, styles, Event::Invalid)
    }

    /// En [`Stage::Activate`], con el layout del documento ya cambiado: pone el arbol.
    pub fn activate(&mut self, doc: &Document, styles: &mut StyleEngine, layout: &Layout, generation: u64) {
        let State::Activating { id, .. } = self.state else { return };
        let Ok(new) = named(doc, styles, layout) else {
            self.abort(doc, styles, Event::NoStart);
            return;
        };
        let State::Activating { viewport, old, .. } = std::mem::take(&mut self.state) else { return };
        let mut transition = Transition::new(viewport, old);
        let rest = transition.activate(doc, layout, new);
        transition.style(doc, styles);
        self.state = State::Animating { id, transition, rest, seen: generation };
        self.event(id, Event::Ready);
    }

    /// En [`Stage::Animate`]: pone al dia lo que sigue al documento vivo si su layout cambio.
    pub fn follow(&mut self, doc: &Document, styles: &mut StyleEngine, layout: &Layout, generation: u64) {
        let State::Animating { transition, rest, seen, .. } = &mut self.state else { return };
        if std::mem::replace(seen, generation) == generation {
            return;
        }
        *rest = transition.follow(doc, layout);
        transition.style(doc, styles);
    }

    fn held(&self) -> bool {
        self.held.is_some() && self.held == self.state.id()
    }

    /// Las animaciones del arbol acabaron.
    pub fn finish(&mut self, doc: &Document, styles: &mut StyleEngine) {
        if self.stage() == Stage::Animate && !self.held() {
            self.abort(doc, styles, Event::Finished);
        }
    }

    /// Las ordenes del documento que se pintan debajo del arbol.
    pub fn rest(&self) -> Option<&[bool]> {
        match &self.state {
            State::Animating { rest, .. } => Some(rest),
            _ => None,
        }
    }

    /// Lo que mide una de las imagenes del arbol puesto.
    pub fn image_size(&self, styles: &StyleEngine, root: NodeId, pseudo: PseudoElement) -> Option<(f32, f32)> {
        match &self.state {
            State::Animating { transition, .. } => transition.image_size(styles, root, pseudo),
            _ => None,
        }
    }

    pub fn compose(&self, styles: &StyleEngine, root: NodeId, px: f32, s: &mut dyn Surface) {
        if let State::Animating { transition, .. } = &self.state {
            transition.compose(styles, root, px, s);
        }
    }
}
