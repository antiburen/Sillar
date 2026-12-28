//! Interaccion: raton, teclado, foco, enlaces, desplazamiento, seleccion, edicion, busqueda y
//! menu contextual.
//!
//! Cada gesto se ofrece primero a los scripts ([`crate::hooks::Scripting::dispatch`]); si no
//! lo cancelan, se ejecuta aqui su accion por defecto.
//!
//! La seleccion del documento es la de la ventana de scripts, en los dos sentidos: lo que hace
//! el usuario se le manda ([`Doc::push_selection`]) y lo que dejan los scripts se recoge tras
//! ejecutarlos. Escribir en `contenteditable` esta en [`crate::editable`].
//!
//! No soportado: arrastrar y soltar, desplazamiento automatico al seleccionar mas alla del
//! borde, `accesskey` y la busqueda dentro de los campos de formulario.

use crate::controls::{self, Bar};
use crate::forms::{self, Kind};
use crate::frames::element_target;
use crate::hooks::DomEvent;
use crate::host::*;
use crate::mediaui::Part;
use crate::page::Doc;
use crate::paint;
use crate::script;
use crate::selection::{self, Selection};
use crate::util::{collapse, trim, truncate};
use crate::view::View;
use sillar_css::values::{CursorKind, Overflow, OverscrollBehavior, UserSelect};
use sillar_dom::{Document, Namespace, NodeId};
use sillar_editing::point::Point;
use sillar_gfx::IRect;
pub(crate) use sillar_layout::Align;
use sillar_layout::{Anchor, Rect, TextPosition, into_view};
use sillar_url::Url;
use sillar_webapi::ScrollBehavior;
use std::time::{Duration, Instant};

mod dnd;
pub(crate) use dnd::Dnd;
pub(crate) mod frame;
mod framefocus;
mod ime;
pub(crate) use ime::composing_inside;
pub(crate) mod tooltip;

/// Desplazamiento de una muesca de rueda o de una flecha, en px CSS.
const WHEEL_STEP: f32 = 100.0;
const ARROW_STEP: f32 = 40.0;
/// Bytes de texto de una sola tecla o composicion en un editable.
const MAX_COMPOSITION: usize = 64 * 1024;

#[derive(Default)]
enum Drag {
    #[default]
    None,
    /// Seleccion de texto del documento.
    Select,
    /// Seleccion dentro de un editable: no sale de el.
    Editable(NodeId),
    /// Seleccion dentro de un campo.
    Field(NodeId),
    /// Deslizador, con el valor que tenia al pulsarlo.
    Range(NodeId, f64),
    /// Barra de progreso o de volumen de un elemento multimedia.
    Media(NodeId, Part),
    /// Tirador de una barra: elemento, si es la vertical, barra y punto de agarre.
    Bar(NodeId, bool, Bar, f32),
    /// Borde entre marcos de un `<frameset>`.
    Frameset(crate::frameset::Gap),
}

/// Sin mas pasos de un gesto preciso durante este tiempo, se ajusta (`scroll-snap`).
const SNAP_IDLE: Duration = Duration::from_millis(150);

#[derive(Default)]
pub(crate) struct InputState {
    /// Posicion del raton en px CSS.
    mouse: Option<(f32, f32)>,
    /// Elemento sobre el que se pulso el boton izquierdo.
    pressed: Option<NodeId>,
    /// El que tiene la captura del puntero (`setPointerCapture`), y el que la tenia al soltar.
    pub captured: Option<NodeId>,
    pub click_captured: Option<NodeId>,
    /// Deslizador soltado con otro valor: su `change` sale entre `mouseup` y `lostpointercapture`.
    pub range_done: Option<NodeId>,
    /// Ajuste pendiente de un gesto preciso: cuando, el contenedor y donde empezo.
    pub snap_after: Option<(Instant, NodeId, (f32, f32))>,
    /// Parte de los controles de un medio sobre la que se pulso.
    media: Option<(NodeId, Part)>,
    /// Tecla que se quedo el selector de fecha u hora: tampoco su `keyup` llega a la pagina.
    eaten: Option<Key>,
    /// Lo que el Espacio esta pulsando: su clic sale al soltar, si sigue con el foco.
    space_on: Option<NodeId>,
    /// Codigo de exploracion y autorrepeticion de la tecla en curso (`InputEvent::KeyDetail`).
    pub detail: (u16, bool),
    /// La tecla pulsada: su `keypress` llega despues, con el texto.
    pub down: Option<(Key, u16)>,
    /// Los botones cuya pulsacion se quedo el selector: soltarlos tampoco llega a la pagina.
    swallowed: u8,
    /// El `<details>` cuyo `<summary>` del navegador se esta activando con el teclado.
    summary_key: Option<NodeId>,
    /// El medio sobre el que se abrio el ultimo menu contextual.
    pub context_media: Option<NodeId>,
    drag: Drag,
    /// El arrastre cambio la seleccion.
    pub dragged: bool,
    /// Pulsacion del boton izquierdo: su cuenta (doble, triple...) y donde fue.
    clicks: u8,
    /// Lo que se pulso se arrastro y nadie lleva el arrastre: ni `mouseup` ni clic.
    release_taken: bool,
    /// La pagina impidio el `pointerdown`: no hay sucesos de raton hasta soltar.
    pub no_mouse: bool,
    cursor: Cursor,
    link: Option<String>,
    /// La informacion orientativa dicha al anfitrion, y lo ultimo calculado en este documento.
    tip: tooltip::Tip,
    seen: tooltip::Seen,
    /// Ultimo estado de edicion comunicado al anfitrion.
    pub text_input: Option<(Option<IRect>, sillar_editing::ime::About)>,
    /// Hay que volver a decirlo aunque no haya cambiado.
    pub text_stale: bool,
    /// Campo de autorrelleno anunciado al anfitrion.
    pub autofill: crate::autofill::State,
    /// Coincidencia de busqueda mostrada.
    find_id: u32,
    /// Teclas modificadoras y boton izquierdo del ultimo evento, para los de los scripts.
    pub mods: Modifiers,
    pub left: bool,
    /// Botones derecho (2) y central (4) pulsados, y lo que se pulso con uno de ellos, con sus
    /// clics.
    pub(crate) aux: u8,
    aux_pressed: Option<(NodeId, u8)>,
    /// Codigo virtual de la ultima tecla.
    pub vk: u16,
    /// Donde hay una composicion con IME en curso.
    pub composing: Option<NodeId>,
    /// Codigo virtual de la tecla cuyo `keydown` cancelo la pagina, hasta que se suelta o llega
    /// otra: su texto no se escribe, ni se hace la orden de edicion que venga detras.
    pub keydown_cancelled: Option<u16>,
    /// Elemento bajo el raton del que ya saben los scripts.
    pub over: Option<NodeId>,
    /// `movementX`/`movementY` del movimiento que se esta atendiendo.
    pub movement: (f32, f32),
    /// Ultima seleccion que la ventana y el motor tenian en comun.
    pub synced: Option<Selection>,
    /// Lo mismo del campo con el foco: (campo, bytes, hacia atras).
    pub field_synced: Option<(NodeId, std::ops::Range<usize>, bool)>,
    /// Columna que conserva el cursor al subir o bajar por un editable.
    pub goal_x: Option<f32>,
    /// Adonde llevo el ultimo Tab, hasta que el anfitrion lo recoge (ver `tab`).
    pub tab_step: Option<crate::host::TabStep>,
    /// El tabulador salio de un marco en blanco, hacia delante o hacia atras.
    pub tab_out: Option<bool>,
    /// El marco con documento en blanco sobre el que esta el raton.
    inside: Option<sillar_webapi::FrameStep>,
    /// Aquel en el que se pulso el boton izquierdo: recibe el raton hasta que se suelte.
    held: Option<sillar_webapi::FrameStep>,
    /// El punto del evento en curso en px del dispositivo, para el menu contextual.
    at: (i32, i32),
}

impl InputState {
    /// Los botones pulsados, como `MouseEvent.buttons`.
    pub fn buttons(&self) -> u8 {
        u8::from(self.left) | self.aux
    }
}

/// El bit en `buttons` del derecho y del central; el izquierdo va aparte.
fn aux_bit(button: MouseButton) -> u8 {
    match button {
        MouseButton::Right => 2,
        MouseButton::Middle => 4,
        MouseButton::Left | MouseButton::Other => 0,
    }
}

/// Letras de un mismo texto que un `<select>` atiende.
const AHEAD_AT_ONCE: usize = 32;

/// El control de formulario desactivado que es `n` o que lo contiene: ahi no se selecciona ni se
/// arrastra (los sucesos que no le llegan los corta el despacho).
fn disabled_control(doc: &Document, n: NodeId) -> bool {
    let control = |a: NodeId| doc.element(a).is_some_and(|e| ["button", "input", "select", "textarea"].iter().any(|t| e.is_html(t)));
    doc.flat_chain(n).any(|a| control(a) && forms::disabled(doc, a))
}

/// El elemento mas cercano que contiene a `a` y a `b` (o es uno de ellos), si los dos siguen en el
/// documento: ahi va el clic de pulsar en uno y soltar en el otro.
fn common_ancestor(doc: &Document, a: NodeId, b: NodeId) -> Option<NodeId> {
    if a == b {
        return doc.is_connected(a).then_some(a);
    }
    if !doc.is_connected(a) || !doc.is_connected(b) {
        return None;
    }
    let above: std::collections::HashSet<NodeId> = doc.flat_chain(b).collect();
    doc.flat_chain(a).find(|n| above.contains(n) && doc.element(*n).is_some())
}

/// Control al que se refiere una etiqueta.
pub(crate) fn labeled(doc: &Document, label: NodeId) -> Option<NodeId> {
    let e = doc.element(label).filter(|e| e.is_html("label"))?;
    let control = |n: &NodeId| doc.element(*n).is_some_and(|e| ["input", "select", "textarea", "button", "meter", "progress"].iter().any(|t| e.is_html(t)));
    match e.attr("for") {
        Some(id) => doc.element_by_id(id).filter(control),
        None => doc.descendants(label).take(4096).find(control),
    }
}

fn cursor_of(k: CursorKind) -> Option<Cursor> {
    use CursorKind as K;
    Some(match k {
        K::Auto => return None,
        K::Default | K::ContextMenu | K::Alias | K::Copy | K::Cell | K::ZoomIn | K::ZoomOut => Cursor::Arrow,
        K::None => Cursor::Hidden,
        K::Help => Cursor::Help,
        K::Pointer => Cursor::Hand,
        K::Progress => Cursor::Progress,
        K::Wait => Cursor::Wait,
        K::Crosshair => Cursor::Crosshair,
        K::Text | K::VerticalText => Cursor::Text,
        K::Move | K::Grab | K::Grabbing | K::AllScroll => Cursor::Move,
        K::NoDrop | K::NotAllowed => Cursor::NotAllowed,
        K::EResize | K::WResize | K::EwResize | K::ColResize => Cursor::ResizeEW,
        K::NResize | K::SResize | K::NsResize | K::RowResize => Cursor::ResizeNS,
        K::NeResize | K::SwResize | K::NeswResize => Cursor::ResizeNESW,
        K::NwResize | K::SeResize | K::NwseResize => Cursor::ResizeNWSE,
    })
}

impl Doc {
    fn css(&self, x: i32, y: i32) -> (f32, f32) {
        let s = self.view.env.px();
        (x as f32 / s, y as f32 / s)
    }

    pub(crate) fn flush(&mut self) {
        let now = self.now();
        self.view.flush(self.dom.doc(), now);
    }

    pub(crate) fn kind(&self, n: NodeId) -> Option<Kind> {
        self.view.shared.forms.borrow().kind(n)
    }

    /// Campo de texto con el foco en el que se puede escribir.
    pub(crate) fn editing(&self) -> Option<NodeId> {
        let n = self.view.ui.focus?;
        let doc = self.dom.doc();
        (self.kind(n)?.is_text() && !forms::disabled(doc, n) && doc.attr(n, "readonly").is_none()).then_some(n)
    }

    /// Enlace que contiene a un nodo, con su destino.
    fn link_of(&self, n: NodeId) -> Option<(NodeId, Url)> {
        let doc = self.dom.doc();
        let a = std::iter::once(n).chain(doc.ancestors(n)).find(|a| {
            doc.element(*a).is_some_and(|e| {
                ((e.is_html("a") || e.is_html("area")) || (e.namespace == Namespace::Svg && e.name == *"a")) && e.attributes.iter().any(|x| x.name == *"href")
            })
        })?;
        let href = doc.element(a)?.attributes.iter().find(|x| x.name == *"href").map(|x| &*x.value)?;
        Some((a, self.join_in_doc_encoding(&self.base, trim(href))?))
    }

    pub(crate) fn focusable(&self, n: NodeId) -> bool {
        let doc = self.dom.doc();
        let Some(e) = doc.element(n) else { return false };
        if let Some(k) = self.kind(n) {
            return k != Kind::Hidden && !forms::disabled(doc, n);
        }
        if doc.is_form_associated(n) && forms::disabled(doc, n) {
            return false;
        }
        let tab = e.attr("tabindex").and_then(|t| trim(t).parse::<i32>().ok());
        // De lo editable solo se enfoca la raiz: sus enlaces no, que ahi se escribe.
        match self.editing_host_of(n) {
            Some(h) if h == n && (e.attr("contenteditable").is_some() || doc.has_edit_context(n)) => return true,
            Some(h) if h != n && tab.is_none() => return false,
            _ => {}
        }
        let media = (e.is_html("audio") || e.is_html("video")) && e.attr("controls").is_some();
        tab.is_some() || media || e.is_html("summary") || ((e.is_html("a") || e.is_html("area")) && e.attr("href").is_some())
    }

    /// Elemento que desplaza `(dx, dy)` empezando por `from`, y con cuanto. Se sube por los bloques
    /// contenedores, por donde se encadena el desplazamiento: lo `fixed` o absoluto no mueve una caja
    /// de la que no depende. Un contenedor con `overscroll-behavior` (tambien sin poder moverse) no
    /// deja pasar de el ese eje; si con eso no queda nada, sale el mismo, con `(0, 0)`.
    fn scroller(&self, from: Option<NodeId>, mut dx: f32, mut dy: f32) -> Option<(NodeId, f32, f32)> {
        let doc = self.dom.doc();
        let root = doc.document_element()?;
        let mut at = from;
        while let Some(n) = at.filter(|&n| n != root) {
            // El `<body>` que dio su `overflow` al viewport no se desplaza: lo hace la raiz.
            if self.view.layout.is_scroll_container(n)
                && let Some(st) = self.view.styles.style(n)
            {
                let can = |o: Overflow| matches!(o, Overflow::Auto | Overflow::Scroll);
                let m = self.view.layout.scroll_metrics(n);
                let moves_y = dy != 0.0 && can(st.layout.overflow_y) && if dy > 0.0 { m.top < m.max_top - 0.5 } else { m.top > m.min_top + 0.5 };
                let moves_x = dx != 0.0 && can(st.layout.overflow_x) && if dx > 0.0 { m.left < m.max_left - 0.5 } else { m.left > m.min_left + 0.5 };
                if moves_x || moves_y {
                    return Some((n, dx, dy));
                }
                if st.misc.overscroll_behavior_x != OverscrollBehavior::Auto {
                    dx = 0.0;
                }
                if st.misc.overscroll_behavior_y != OverscrollBehavior::Auto {
                    dy = 0.0;
                }
                if dx == 0.0 && dy == 0.0 {
                    return Some((n, 0.0, 0.0));
                }
            }
            // Sin caja (lo de dentro de un `<svg>`), por el arbol.
            at = self.view.layout.scroll_container_of(n, root).or_else(|| doc.flat_chain(n).nth(1));
        }
        // El viewport solo se desplaza por el usuario si su `overflow` lo permite.
        let cut = |o: Overflow| matches!(o, Overflow::Hidden | Overflow::Clip);
        let (ox, oy) = self.view.layout.viewport_overflow();
        let asked = (dx, dy);
        let (dx, dy) = (if cut(ox) { 0.0 } else { dx }, if cut(oy) { 0.0 } else { dy });
        // El de un documento de dentro, solo si aun puede moverse: si no, se desplaza quien lo
        // contiene, salvo que el `overscroll-behavior` de su raiz lo impida.
        if self.in_blank_frame() {
            let m = self.view.layout.scroll_metrics(root);
            let moves_y = dy != 0.0 && if dy > 0.0 { m.top < m.max_top - 0.5 } else { m.top > m.min_top + 0.5 };
            let moves_x = dx != 0.0 && if dx > 0.0 { m.left < m.max_left - 0.5 } else { m.left > m.min_left + 0.5 };
            if moves_x || moves_y {
                return Some((root, dx, dy));
            }
            let st = self.view.styles.style(root)?;
            let stops = |d: f32, o: OverscrollBehavior| d == 0.0 || o != OverscrollBehavior::Auto;
            return (stops(asked.0, st.misc.overscroll_behavior_x) && stops(asked.1, st.misc.overscroll_behavior_y)).then_some((root, 0.0, 0.0));
        }
        (dx != 0.0 || dy != 0.0).then_some((root, dx, dy))
    }

    /// Desplaza lo que corresponda desde `from`; `false` si nada se puede.
    fn scroll_by(&mut self, from: Option<NodeId>, dx: f32, dy: f32, smooth: bool) -> bool {
        let Some((n, dx, dy)) = self.scroller(from, dx, dy) else { return false };
        // Se quedo en un contenedor que no deja pasar el gesto.
        if (dx, dy) == (0.0, 0.0) {
            return true;
        }
        let now = self.now();
        let doc = self.dom.doc();
        if smooth {
            if !self.view.glide_snapped(doc, n, dx, dy, now) {
                self.view.glide_by(doc, n, dx, dy, now);
            }
        } else {
            let m = self.view.layout.scroll_metrics(n);
            self.view.stop_glide(n);
            self.view.scroll_gesture |= self.view.scroll_to(doc, n, m.left + dx, m.top + dy);
            // Un gesto preciso (panel tactil) se ajusta al parar.
            if self.view.layout.snaps(n) {
                let from = self.input.snap_after.filter(|s| s.1 == n).map_or((m.left, m.top), |s| s.2);
                self.input.snap_after = Some((now + SNAP_IDLE, n, from));
            }
        }
        true
    }

    pub(crate) fn reveal(&mut self, n: NodeId, block: Align) {
        self.flush();
        self.view.reveal(self.dom.doc(), n, block);
    }

    pub(crate) fn focus(&mut self, n: Option<NodeId>, keyboard: bool) {
        let old = self.view.ui.focus;
        if old != n {
            self.end_composition();
            self.close_popup(true);
            // Al salir de un campo de fecha u hora, lo que quedaba a medias en su parte.
            if let Some(old) = old.filter(|o| matches!(self.kind(*o), Some(Kind::Moment(_)))) {
                self.edit_moment(old, |m, _, _| m.leave());
            }
        }
        // Con scripts, el foco y sus eventos son de la ventana; un oyente puede llevarselo.
        let n = if old != n { self.script_focus(n) } else { n };
        let visible = keyboard || n.is_some_and(|n| self.kind(n).is_some_and(|k| k.is_text() || matches!(k, Kind::Moment(_))));
        self.view.set_focus(self.dom.doc(), n, visible);
        if old != n {
            self.show_caret();
        }
    }

    pub(crate) fn show_caret(&mut self) {
        self.view.ui.caret_on = true;
        self.caret_at = self.now() + Duration::from_millis(530);
        self.view.canvas.stale = true;
        self.light_frame_caret();
    }

    // --- Raton ---

    /// Recalcula lo que hay bajo el raton tras un desplazamiento o un cambio de layout.
    pub(crate) fn rehover(&mut self, host: &mut dyn Host) {
        if let Some((x, y)) = self.input.mouse {
            // Lo que avise ahora no es de la ultima entrada.
            self.js(|w| w.new_input(false));
            // Lo pulsado dentro de un marco sigue siendo de su documento.
            if let Some((step, cx, cy)) = self.held_point(x, y)
                && self.in_frame(step, |d| d.hover(host, cx, cy, false))
            {
                return;
            }
            self.hover(host, x, y, false);
        }
    }

    /// Los eventos de tener el raton sobre `hit`; con el puntero capturado, sobre quien lo tiene.
    /// `moved`: se movio, y no solo cambio lo que hay debajo (como en Chrome, sin `mousemove`).
    fn move_events(&mut self, hit: Option<NodeId>, x: f32, y: f32, moved: bool) {
        let step = DomEvent::Mouse { kind: "pointermove", x, y, button: 0, clicks: 0 };
        let captured = match moved {
            true => self.capture(script::trusted(&step, self.input.mods, self.input.buttons()), false),
            false => self.input.captured,
        };
        self.hover_events(captured.or(hit), x, y, moved);
    }

    fn hover(&mut self, host: &mut dyn Host, x: f32, y: f32, moved: bool) {
        // Con el puntero bloqueado no hay nada "bajo el raton".
        if self.view.ui.pointer_lock.is_some() {
            return;
        }
        self.flush();
        let mut hit = self.view.hit_test(self.dom.doc(), x, y);
        // Con el puntero capturado por la pagina, o algo suyo pulsado, lo de dentro de un marco no
        // se entera.
        let dragging = self.input.left && self.input.pressed.is_some();
        // Con el raton sobre unas sugerencias la pagina tampoco lo ve.
        let held = self.popup_modal() || self.popup_covers(x, y);
        let free = !held && self.input.captured.is_none() && !dragging;
        let mut inner = if free { self.frame_under(hit, x, y) } else { None };
        self.leave_frame(inner.map(|i| i.0));
        if self.dom.scripted() && !held {
            match inner {
                // Dentro de un marco la pagina ve que entro en el `<iframe>`, no moverse.
                Some(_) => self.hover_events(hit.map(|h| h.element), x, y, false),
                // En un documento de dentro, fuera de el (algo suyo sigue pulsado) lo oye su raiz.
                None => {
                    let outside = self.dom.doc().document_element().filter(|_| self.in_blank_frame());
                    self.move_events(hit.map(|h| h.element).or(outside), x, y, moved);
                }
            }
            // Los oyentes pudieron cambiar lo que hay bajo el raton.
            self.flush();
            hit = self.view.hit_test(self.dom.doc(), x, y);
            if free {
                inner = self.frame_under(hit, x, y);
                self.leave_frame(inner.map(|i| i.0));
            }
        }
        self.media_hover(hit.map(|h| h.element));
        if self.popup_hover(x, y) {
            self.hover_tip(host, None);
            return self.set_cursor(host, Cursor::Arrow, None);
        }
        let doc = self.dom.doc();
        self.view.set_hover(doc, hit.map(|h| h.element));
        if let Some((step, cx, cy)) = inner {
            self.input.inside = Some(step);
            // El cursor y el enlace los pone el documento de dentro.
            if self.in_frame(step, |d| {
                d.input.mouse = Some((cx, cy));
                d.hover(host, cx, cy, moved);
            }) {
                return;
            }
        }
        let doc = self.dom.doc();
        let Some(h) = hit else {
            self.hover_tip(host, None);
            return self.set_cursor(host, Cursor::Arrow, None);
        };
        let link = self.link_of(h.element).map(|l| l.1);
        let st = self.view.styles.style(h.element);
        let own = st.as_ref().and_then(|s| cursor_of(s.inherited.cursor.kind));
        let text = doc.get(h.node).is_some_and(|n| n.as_text().is_some()) && st.as_ref().is_some_and(|s| s.misc.user_select != UserSelect::None);
        let cursor = if h.scrollbar || (self.kind(h.element) == Some(Kind::Area) && controls::on_field_bar(&self.view, doc, h.element, x, y)) {
            Cursor::Arrow
        } else if let Some(g) = self.frameset_gap(h.element, x, y) {
            g.cursor()
        } else {
            own.unwrap_or(if link.is_some() {
                Cursor::Hand
            } else if text {
                Cursor::Text
            } else {
                Cursor::Arrow
            })
        };
        self.set_cursor(host, cursor, link.filter(|_| !h.scrollbar).map(Url::into_string));
        // Lo ultimo: el mensaje de un control se pide a la ventana de scripts.
        self.hover_tip(host, (!h.scrollbar && !held).then_some(h.element));
    }

    fn set_cursor(&mut self, host: &mut dyn Host, c: Cursor, link: Option<String>) {
        if self.input.cursor != c {
            self.input.cursor = c;
            host.set_cursor(c);
        }
        if self.input.link != link {
            host.set_hover_link(link.as_deref().map(|l| truncate(l, 2048)));
            self.input.link = link;
        }
    }

    pub(crate) fn handle_input(&mut self, host: &mut dyn Host, event: &InputEvent) {
        if let InputEvent::KeyDetail { scancode, repeat } = *event {
            self.input.detail = (scancode, repeat);
            return;
        }
        if matches!(event, InputEvent::MouseDown { .. } | InputEvent::KeyDown { .. } | InputEvent::SystemMediaKey { .. }) {
            // Gesto del usuario: a partir de aqui la pagina puede reproducir con sonido.
            self.view.shared.media.borrow_mut().activated = true;
        }
        self.sync_popup();
        // Los sucesos de esta entrada compartiran la hora; el `keypress` del texto, la de su tecla.
        if !matches!(event, InputEvent::Text(_)) {
            let keys = matches!(event, InputEvent::KeyDown { .. } | InputEvent::KeyUp { .. } | InputEvent::SystemMediaKey { .. });
            self.js(move |w| w.new_input(keys));
        }
        match event {
            InputEvent::MouseMove { mods, left, .. } | InputEvent::MouseMotion { mods, left, .. } => (self.input.mods, self.input.left) = (*mods, *left),
            InputEvent::MouseDown { mods, button, .. } => {
                (self.input.mods, self.input.left) = (*mods, *button == MouseButton::Left || self.input.left);
                self.input.aux |= aux_bit(*button);
            }
            InputEvent::MouseUp { mods, button, .. } => {
                (self.input.mods, self.input.left) = (*mods, self.input.left && *button != MouseButton::Left);
                self.input.aux &= !aux_bit(*button);
            }
            InputEvent::Wheel { mods, .. } => self.input.mods = *mods,
            InputEvent::KeyDown { mods, vk, .. } | InputEvent::KeyUp { mods, vk, .. } | InputEvent::SystemMediaKey { mods, vk, .. } => {
                (self.input.mods, self.input.vk) = (*mods, *vk)
            }
            _ => {}
        }
        if let Some(target) = self.view.ui.pointer_lock
            && self.locked_input(host, target, event)
        {
            return;
        }
        // Puede que la pagina lo cancele: quien pidio borrar tiene que volver a saber lo que hay.
        self.input.text_stale |= matches!(event, InputEvent::ImeDelete { .. });
        if self.frame_keys(host, event) {
            return;
        }
        match event {
            // Atendido al entrar.
            InputEvent::KeyDetail { .. } => {}
            InputEvent::MouseMove { x, y, left, .. } => {
                self.input.at = (*x, *y);
                let (x, y) = self.css(*x, *y);
                self.dnd.at = (x, y);
                if !self.drag_moved(host, *left) {
                    self.mouse_moved(host, x, y, *left);
                }
            }
            InputEvent::MouseMotion { .. } => {}
            InputEvent::MouseLeave => {
                self.input.mouse = None;
                self.hover_tip(host, None);
                if matches!(self.input.drag, Drag::None) && self.input.held.is_none() {
                    self.leave_frame(None);
                    self.hover_events(self.input.captured, 0.0, 0.0, true);
                    self.view.set_hover(self.dom.doc(), None);
                    self.set_cursor(host, Cursor::Arrow, None);
                }
            }
            InputEvent::MouseDown { button, x, y, clicks, mods } => {
                self.input.at = (*x, *y);
                let (x, y) = self.css(*x, *y);
                self.dnd.at = (x, y);
                self.dnd.pressed(host.drag_enabled());
                self.mouse_down(host, *button, x, y, *clicks, *mods);
            }
            InputEvent::MouseUp { button, x, y, mods } => {
                self.input.at = (*x, *y);
                let (x, y) = self.css(*x, *y);
                self.mouse_up(host, *button, x, y, *mods);
            }
            InputEvent::Wheel { x, y, dx, dy, precise, mods } => {
                self.input.at = (*x, *y);
                let (x, y) = self.css(*x, *y);
                self.wheel(host, x, y, *dx, *dy, *precise, *mods);
                self.rehover(host);
            }
            InputEvent::KeyDown { key, mods, vk } => {
                self.input.down = Some((*key, *vk));
                self.key(host, *key, *mods, false)
            }
            InputEvent::SystemMediaKey { key, mods, .. } => self.key(host, *key, *mods, true),
            InputEvent::KeyUp { key, vk, mods } => {
                self.input.keydown_cancelled = None;
                let eaten = self.input.eaten.take_if(|k| *k == *key).is_some();
                let pressed = self.input.space_on.take_if(|_| *key == Key::Space);
                let mut go = true;
                if let Some(t) = self.key_target().filter(|_| !eaten && !self.popup_modal()) {
                    go = self.dispatch(t, DomEvent::Key { kind: "keyup", key: *key, vk: *vk });
                }
                self.input.down = None;
                if let Some(n) = pressed.filter(|&n| go && self.view.ui.focus == Some(n)) {
                    self.key_click(host, n, *mods);
                }
            }
            // Lo que se escriba con el selector abierto es suyo, y el caracter del Espacio que lo
            // cerro, tambien. El de una tecla que la pagina cancelo no se escribe (ni hay
            // `keypress`); lo compuesto con un IME llega por `ImeCommit` y no depende de ella.
            InputEvent::Text(t)
                if self.picker_open() || self.input.keydown_cancelled.is_some_and(|vk| vk != 229) || self.input.eaten == Some(Key::Space) && t == " " => {}
            InputEvent::ImePreedit { .. } | InputEvent::ImeCommit(_) | InputEvent::ImeEnd | InputEvent::ImeDelete { .. } if self.picker_open() => {}
            InputEvent::Text(t) => self.type_text(t),
            InputEvent::ImePreedit { text, cursor } => self.ime(truncate(text, 4096), *cursor, false),
            InputEvent::ImeCommit(t) => self.ime(t, None, true),
            InputEvent::ImeEnd => self.ime_end(),
            InputEvent::ImeDelete { before, after } => self.ime_delete(*before, *after),
            InputEvent::Focus(on) => {
                self.window_switched(*on);
                self.show_caret();
                if !on {
                    self.input.aux = 0;
                    (self.input.space_on, self.input.down, self.input.detail) = (None, None, (0, false));
                    self.close_popup(true);
                    self.close_frame_popups(None);
                    self.view.set_active(self.dom.doc(), None);
                }
            }
        }
        self.push_selection();
        self.push_field_selection();
    }

    pub(crate) fn mouse_moved(&mut self, host: &mut dyn Host, x: f32, y: f32, left: bool) {
        self.input.movement = self.input.mouse.map_or((0.0, 0.0), |m| self.screen_delta(m, (x, y)));
        self.input.mouse = Some((x, y));
        if !left {
            self.input.held = None;
        }
        // Lo que se pulso dentro de un marco sigue recibiendo el raton hasta que se suelte.
        if let Some((step, cx, cy)) = self.held_point(x, y)
            && self.in_frame(step, |d| {
                d.mouse_moved(host, cx, cy, true);
                // Como tras toda entrada en la pagina: lo seleccionado arrastrando en un campo.
                d.push_field_selection();
            })
        {
            self.input.movement = (0.0, 0.0);
            return;
        }
        if left && !matches!(self.input.drag, Drag::None) {
            // La pagina tambien ve moverse el raton mientras arrastra texto o un control.
            if matches!(self.input.drag, Drag::Select | Drag::Field(_) | Drag::Editable(_) | Drag::Range(..)) && self.dom.scripted() {
                self.flush();
                let hit = self.view.hit_test(self.dom.doc(), x, y).map(|h| h.element);
                self.move_events(hit, x, y, true);
            }
            self.drag(x, y);
        } else {
            self.hover(host, x, y, true);
        }
        self.input.movement = (0.0, 0.0);
    }

    fn mouse_down(&mut self, host: &mut dyn Host, button: MouseButton, x: f32, y: f32, clicks: u8, mods: Modifiers) {
        self.input.keydown_cancelled = None;
        self.input.mouse = Some((x, y));
        self.hover(host, x, y, false);
        let bit = 1u8 << button as u8;
        // Lo desplegado se queda con el clic, tambien sobre un marco.
        if self.popup_press(x, y, button == MouseButton::Left) {
            self.input.swallowed |= bit;
            (self.input.pressed, self.input.drag) = (None, Drag::None);
            return;
        }
        self.input.swallowed &= !bit;
        let under = match self.view.popup {
            Some(_) => None,
            None => {
                let hit = self.view.hit_test(self.dom.doc(), x, y);
                self.frame_under(hit, x, y)
            }
        };
        self.close_frame_popups(under.map(|u| u.0.element));
        if let Some((step, cx, cy)) = under {
            if button == MouseButton::Left {
                (self.input.held, self.input.pressed, self.input.drag) = (Some(step), None, Drag::None);
            }
            if self.in_frame(step, |d| {
                d.mouse_down(host, button, cx, cy, clicks, mods);
                d.push_field_selection();
            }) {
                return;
            }
        }
        match button {
            MouseButton::Left => self.press(x, y, clicks, mods),
            MouseButton::Right | MouseButton::Middle => self.aux_press(x, y, button, clicks, mods),
            MouseButton::Other => {}
        }
    }

    fn mouse_up(&mut self, host: &mut dyn Host, button: MouseButton, x: f32, y: f32, mods: Modifiers) {
        let bit = 1u8 << button as u8;
        if self.input.swallowed & bit != 0 {
            self.input.swallowed &= !bit;
            return;
        }
        // A quien se pulso le llega el soltar; sin pulsacion, a lo que haya debajo.
        let into = if button == MouseButton::Left && self.input.held.is_some() {
            let held = self.held_point(x, y);
            self.input.held = None;
            held
        } else if self.input.pressed.is_none() && matches!(self.input.drag, Drag::None) {
            let hit = self.view.hit_test(self.dom.doc(), x, y);
            self.frame_under(hit, x, y)
        } else {
            None
        };
        if !into.is_some_and(|(step, cx, cy)| {
            self.in_frame(step, |d| {
                d.mouse_up(host, button, cx, cy, mods);
                d.push_field_selection();
            })
        }) {
            self.release(host, button, x, y, mods);
        }
        self.hover(host, x, y, false);
    }

    /// Con el puntero bloqueado el raton no mira lo que hay debajo: todo va a `target`, con las
    /// coordenadas de cuando se bloqueo. `false` si `event` no es del raton.
    fn locked_input(&mut self, host: &mut dyn Host, target: NodeId, event: &InputEvent) -> bool {
        let (x, y) = self.input.mouse.unwrap_or_default();
        let index = |b: &MouseButton| match b {
            MouseButton::Left => Some(0),
            MouseButton::Middle => Some(1),
            MouseButton::Right => Some(2),
            MouseButton::Other => None,
        };
        match event {
            InputEvent::MouseMotion { dx, dy, .. } => {
                self.input.movement = self.css(*dx, *dy);
                self.dispatch(target, DomEvent::Mouse { kind: "mousemove", x, y, button: 0, clicks: 0 });
                self.input.movement = (0.0, 0.0);
            }
            InputEvent::MouseDown { button, clicks, .. } => {
                let Some(button) = index(button) else { return true };
                (self.input.pressed, self.input.clicks) = (Some(target), *clicks);
                self.dispatch(target, DomEvent::Mouse { kind: "mousedown", x, y, button, clicks: *clicks });
            }
            InputEvent::MouseUp { button, mods, .. } => {
                let Some(button) = index(button) else { return true };
                let clicks = self.input.clicks.max(1);
                self.dispatch(target, DomEvent::Mouse { kind: "mouseup", x, y, button, clicks });
                if self.input.pressed.take() != Some(target) {
                    return true;
                }
                if button == 2 {
                    self.dispatch(target, DomEvent::Mouse { kind: "contextmenu", x, y, button, clicks: 0 });
                }
                let kind = if button == 0 { "click" } else { "auxclick" };
                if self.dispatch(target, DomEvent::Mouse { kind, x, y, button, clicks }) && button == 0 {
                    self.activate(host, target, *mods, false);
                }
                if button == 0 && clicks == 2 {
                    self.dispatch(target, DomEvent::Mouse { kind: "dblclick", x, y, button, clicks });
                }
            }
            InputEvent::Wheel { dx, dy, precise, mods, .. } => {
                self.wheel(host, x, y, *dx, *dy, *precise, *mods);
            }
            InputEvent::MouseMove { .. } | InputEvent::MouseLeave => {}
            _ => return false,
        }
        true
    }

    /// El `click` del raton. Con `selected` (el gesto acaba de seleccionar texto arrastrando), la
    /// etiqueta que lo contenga no lo traslada a su control. `true` si queda la accion del motor.
    fn click_at(&mut self, t: NodeId, (x, y): (f32, f32), clicks: u8, selected: bool) -> bool {
        let doc = self.dom.doc();
        let held = selected && doc.flat_chain(t).any(|a| doc.element(a).is_some_and(|e| e.is_html("label")));
        if held {
            self.js(|w| w.hold_labels(true));
        }
        let go = self.dispatch(t, DomEvent::Mouse { kind: "click", x, y, button: 0, clicks });
        if held {
            self.js(|w| w.hold_labels(false));
        }
        go && !held
    }

    fn press(&mut self, x: f32, y: f32, clicks: u8, mods: Modifiers) {
        self.view.bubble = None;
        self.view.canvas.stale = true;
        (self.input.dragged, self.input.release_taken) = (false, false);
        // Con otro boton pulsado, el clic que cuente sera el de este.
        self.input.aux_pressed = None;
        self.input.drag = Drag::None;
        let hit = self.view.hit_test(self.dom.doc(), x, y);
        self.input.media = self.media_at(hit.filter(|h| !h.scrollbar).map(|h| h.element), x, y);
        self.close_captions_menus(self.input.media.map(|m| m.0));
        if let Some((n, part @ (Part::Track | Part::Volume))) = self.input.media {
            self.input.drag = Drag::Media(n, part);
            self.media_drag(n, part, x);
        }
        let Some(h) = hit else { return };
        if h.scrollbar {
            self.input.pressed = None;
            self.press_bar(h.element, x, y);
            return;
        }
        if let Some(g) = self.frameset_gap(h.element, x, y) {
            self.input.pressed = None;
            self.input.drag = Drag::Frameset(g);
            return;
        }
        self.input.pressed = Some(h.element);
        self.input.clicks = clicks;
        // La cadena de antes de avisar: un oyente puede quitar lo pulsado y el foco sigue yendo a
        // lo que lo contenia.
        let chain: Vec<NodeId> = self.dom.doc().flat_chain(h.element).collect();
        // `:active` se ve ya en los oyentes y no depende de ellos ni de estar desactivado (Chrome).
        self.view.set_active(self.dom.doc(), Some(h.element));
        if !self.dispatch(h.element, DomEvent::Mouse { kind: "mousedown", x, y, button: 0, clicks }) {
            return;
        }
        let off = disabled_control(self.dom.doc(), h.element);
        // Pulsar dentro de un marco lleva el teclado a su documento, admita algo el foco o no.
        if self.in_blank_frame() {
            self.js(|w| w.take_focus());
        }
        let target = self.focus_pressed(&chain, h.element, h.part);
        // Lo pulsado que un oyente quito ya no selecciona nada.
        if self.input.media.is_some() || off || !self.dom.doc().is_connected(h.element) {
            return;
        }
        // Arrastrar un enlace, una imagen, algo `draggable` o lo seleccionado no selecciona.
        if clicks == 1 && !mods.shift && !target.and_then(|n| self.kind(n)).is_some_and(Kind::is_text) {
            let selected = self.over_selection(x, y);
            if self.arm_drag(h.element, selected) {
                return;
            }
        }
        let doc = self.dom.doc();
        let Some(n) = target.filter(|n| *n == h.element || self.kind(*n).is_some()) else {
            self.start_selection(x, y, h.node, h.element, clicks, mods);
            return;
        };
        match self.kind(n) {
            Some(k) if k.is_text() => {
                let Some((content, st)) = controls::content_box(&self.view, n) else { return };
                let Some(f) = controls::field(&self.view, doc, n, content, &st) else { return };
                if let Some((track, thumb)) = controls::field_bar(&f, &st)
                    && track.contains(x, y)
                {
                    if let Some(b) = thumb {
                        if y >= b.thumb.y && y < b.thumb.bottom() {
                            self.input.drag = Drag::Bar(n, true, b, y - b.thumb.y);
                        } else {
                            let page = track.h * 0.875 * if y < b.thumb.y { -1.0 } else { 1.0 };
                            controls::scroll_field(&mut self.view, self.dom.doc(), n, (f.scroll.0, f.scroll.1 + page));
                        }
                    }
                    return;
                }
                let at = f.hit(x, y);
                let selected = self.view.shared.forms.borrow().get(n).is_some_and(|c| c.edit.selection().contains(&at));
                if selected && clicks == 1 && !mods.shift && k != Kind::Password && self.arm_drag(n, true) {
                    return;
                }
                if let Some(c) = self.view.shared.forms.borrow_mut().get_mut(n) {
                    match clicks {
                        2 => {
                            let w = c.edit.word_at(at);
                            c.edit.select(w);
                        }
                        3.. => {
                            let l = f.line_range(at);
                            c.edit.select(l);
                        }
                        _ => c.edit.move_to(at, mods.shift),
                    }
                }
                // Para los scripts, la seleccion del documento queda delante del campo.
                self.view.selection = Point::before(self.dom.doc(), n).map(Selection::caret);
                self.input.drag = Drag::Field(n);
                self.show_caret();
                self.suggest(n);
            }
            Some(Kind::Moment(_)) if !forms::disabled(doc, n) => {
                if let Some(part) = crate::moments::part_at(&self.view, doc, n, x) {
                    self.edit_moment(n, |m, _, parts| m.choose(part, parts.len()));
                } else if self.on_picker_icon(n, x) {
                    self.open_picker(n);
                }
            }
            Some(Kind::Range) if !forms::disabled(doc, n) => {
                self.input.drag = Drag::Range(n, self.view.shared.forms.borrow().range_value(doc, n));
                self.js(move |w| w.capture_pointer(n));
                self.drag(x, y);
            }
            Some(Kind::Select) if !forms::disabled(doc, n) => {
                if forms::rows(doc, n) > 1 {
                    self.pick_list_row(n, y, mods);
                } else {
                    self.open_list(n);
                }
            }
            Some(_) => {}
            None => self.start_selection(x, y, h.node, h.element, clicks, mods),
        }
    }

    /// Lleva el foco a lo pulsado (`chain`: ello y lo que lo contiene) y devuelve quien lo toma.
    fn focus_pressed(&mut self, chain: &[NodeId], element: NodeId, part: sillar_layout::Part) -> Option<NodeId> {
        // El foco va al primer ancestro que lo admite; una etiqueta lo cede a su control.
        // El `<summary>` que pone el navegador enfoca su `<details>`; el resto de este, no.
        let summary = (part == sillar_layout::Part::Summary).then_some(element);
        let doc = self.dom.doc();
        let mut kept = chain.iter().copied().filter(|&n| doc.is_connected(n));
        // Un `<dialog>` tambien se enfoca al pulsar en el, aunque el tabulador no se pare en el.
        let pressable = |n| summary == Some(n) && self.bare_details(n) || doc.element(n).is_some_and(|e| e.is_html("dialog"));
        let target = kept.find_map(|n| self.click_focus(n, 0).or_else(|| Some(n).filter(|&n| pressable(n))));
        self.focus(target, false);
        if target.is_none() {
            self.view.ui.tab_start = Some(element);
        }
        target
    }

    /// El boton derecho o el central: como el izquierdo, avisan y llevan el foco y el cursor, pero
    /// no arrastran, ni seleccionan, ni activan nada.
    fn aux_press(&mut self, x: f32, y: f32, button: MouseButton, clicks: u8, mods: Modifiers) {
        if self.view.popup.is_some() {
            return self.close_popup(true);
        }
        let Some(h) = self.view.hit_test(self.dom.doc(), x, y).filter(|h| !h.scrollbar) else { return };
        self.input.aux_pressed = Some((h.element, clicks));
        let chain: Vec<NodeId> = self.dom.doc().flat_chain(h.element).collect();
        self.view.set_active(self.dom.doc(), Some(h.element));
        let button = if button == MouseButton::Right { 2 } else { 1 };
        if !self.dispatch(h.element, DomEvent::Mouse { kind: "mousedown", x, y, button, clicks }) {
            return;
        }
        let doc = self.dom.doc();
        if disabled_control(doc, h.element) || !doc.is_connected(h.element) {
            return;
        }
        if self.in_blank_frame() {
            self.js(|w| w.take_focus());
        }
        let target = self.focus_pressed(&chain, h.element, h.part);
        // El cursor va donde se pulso, salvo que sea sobre lo seleccionado, que se queda.
        match target.and_then(|n| self.kind(n).map(|k| (n, k))) {
            Some((n, k)) if k.is_text() => {
                let Some((content, st)) = controls::content_box(&self.view, n) else { return };
                let Some(f) = controls::field(&self.view, self.dom.doc(), n, content, &st) else { return };
                let at = f.hit(x, y);
                if !self.view.shared.forms.borrow().get(n).is_some_and(|c| c.edit.selection().contains(&at)) {
                    self.caret_at_point(n, x, y);
                }
            }
            Some(_) => {}
            // Sobre un enlace no hay cursor ni `selectstart`.
            None if self.link_of(h.element).is_some() => {}
            None => {
                if !self.on_selection(x, y) && (mods.shift || self.dispatch(h.node, DomEvent::Simple("selectstart"))) {
                    self.caret_at_point(h.element, x, y);
                }
            }
        }
    }

    fn pick_list_row(&mut self, n: NodeId, y: f32, mods: Modifiers) {
        let doc = self.dom.doc();
        let Some((content, st)) = controls::content_box(&self.view, n) else { return };
        let list = forms::choices(doc, n);
        let row = content.h / forms::rows(doc, n).max(1) as f32;
        let top = self.view.shared.forms.borrow().get(n).map_or(0.0, |c| c.scroll.1);
        let _ = st;
        let i = ((y - content.y + top) / row.max(1.0)).floor().max(0.0) as usize;
        if list.get(i).is_none_or(|c| c.disabled) {
            return;
        }
        let picked = self.view.shared.forms.borrow_mut().list_click(doc, n, i, mods.ctrl, mods.shift);
        self.choose(n, picked);
    }

    pub(crate) fn choose(&mut self, n: NodeId, picked: Vec<usize>) {
        let doc = self.dom.doc();
        let list = forms::choices(doc, n);
        let old = self.view.shared.forms.borrow().selected(doc, n, &list);
        if old == picked {
            return;
        }
        self.view.shared.forms.borrow_mut().choose(doc, n, picked);
        self.view.control_changed(doc, n);
        for c in &list {
            self.view.control_changed(doc, c.node);
        }
        self.view.content_resized(doc, n);
        self.dispatch(n, DomEvent::Simple("input"));
        self.dispatch(n, DomEvent::Simple("change"));
    }

    fn press_bar(&mut self, n: NodeId, x: f32, y: f32) {
        let Some(rect) = self.view.scroll_box(self.dom.doc(), n) else { return };
        let now = self.now();
        let (v, h) = controls::bars(&self.view, n, rect);
        let doc = self.dom.doc();
        for (bar, vertical) in [(v, true), (h, false)] {
            let Some(b) = bar.filter(|b| b.track.contains(x, y)) else { continue };
            let (at, lo, len) = if vertical { (y, b.thumb.y, b.thumb.h) } else { (x, b.thumb.x, b.thumb.w) };
            if at >= lo && at < lo + len {
                self.view.stop_glide(n);
                self.input.drag = Drag::Bar(n, vertical, b, at - lo);
            } else {
                // Fuera del tirador: una pagina hacia ese lado.
                let client = self.view.layout.client_rect(n);
                let page = if vertical { client.h } else { client.w } * 0.875 * if at < lo { -1.0 } else { 1.0 };
                let (dx, dy) = if vertical { (0.0, page) } else { (page, 0.0) };
                if !self.view.glide_snapped(doc, n, dx, dy, now) {
                    self.view.glide_by(doc, n, dx, dy, now);
                }
            }
        }
    }

    /// Empieza una seleccion: en un editable o en el texto de la pagina.
    fn start_selection(&mut self, x: f32, y: f32, node: NodeId, element: NodeId, clicks: u8, mods: Modifiers) {
        if !mods.shift && !self.dispatch(node, DomEvent::Simple("selectstart")) {
            return;
        }
        self.flush();
        if let Some(root) = self.editing_host_of(element)
            && self.editable_press(root, Some(element), x, y, clicks, mods)
        {
            self.input.drag = if clicks > 1 { Drag::None } else { Drag::Editable(root) };
            return;
        }
        let doc = self.dom.doc();
        let Some(p) = self.view.layout.position_at(doc, x, y) else {
            self.view.selection = None;
            return;
        };
        let parent = doc.get(p.node).and_then(|n| n.parent());
        if parent.and_then(|e| self.view.styles.style(e)).is_some_and(|s| s.misc.user_select == UserSelect::None) {
            return;
        }
        let text = doc.get(p.node).and_then(|n| n.as_text()).unwrap_or("");
        let at = |byte: usize| Point::text(doc, p.node, byte);
        self.view.selection = match (clicks, self.view.selection) {
            (2, _) => {
                let w = crate::edit::word_range(text, p.offset);
                Some(Selection { anchor: at(w.start), focus: at(w.end) })
            }
            (3.., _) => Some(Selection { anchor: at(0), focus: at(text.len()) }),
            (_, Some(s)) if mods.shift => Some(Selection { focus: at(p.offset), ..s }),
            _ => Some(Selection::caret(at(p.offset))),
        };
        self.input.dragged = clicks > 1;
        self.input.drag = if clicks > 1 { Drag::None } else { Drag::Select };
    }

    /// Se esta tirando del pulgar de una barra.
    pub(crate) fn dragging_bar(&self) -> bool {
        matches!(self.input.drag, Drag::Bar(..))
    }

    fn drag(&mut self, x: f32, y: f32) {
        if let Drag::Frameset(g) = &self.input.drag {
            let g = g.clone();
            return self.frameset_drag(&g, x, y);
        }
        if let Drag::Editable(root) = self.input.drag {
            return self.editable_drag(root, x, y);
        }
        let doc = self.dom.doc();
        match self.input.drag {
            Drag::None | Drag::Frameset(_) | Drag::Editable(_) => {}
            Drag::Select => {
                if let (Some(p), Some(s)) = (self.view.layout.position_at(doc, x, y), self.view.selection)
                    && let p = Point::from_position(doc, p)
                    && p != s.focus
                {
                    self.view.selection = Some(Selection { focus: p, ..s });
                    self.input.dragged = true;
                    self.view.canvas.stale = true;
                }
            }
            Drag::Field(n) => {
                let Some((content, st)) = controls::content_box(&self.view, n) else { return };
                let Some(f) = controls::field(&self.view, doc, n, content, &st) else { return };
                let at = f.hit(x, y);
                if let Some(c) = self.view.shared.forms.borrow_mut().get_mut(n) {
                    c.edit.move_to(at, true);
                }
                self.after_edit(n, false);
            }
            Drag::Range(n, _) => {
                let Some(r) = self.view.layout.bounding_client_rect(n) else { return };
                if sillar_editing::suggest::drag_range(&mut self.view.shared.forms.borrow_mut(), doc, n, x - r.x, r.w) {
                    self.view.canvas.stale = true;
                    self.dispatch(n, DomEvent::Simple("input"));
                }
            }
            Drag::Media(n, part) => self.media_drag(n, part, x),
            Drag::Bar(n, _, bar, grab) if self.kind(n) == Some(Kind::Area) => {
                let left = self.view.shared.forms.borrow().get(n).map_or(0.0, |c| c.scroll.0);
                controls::scroll_field(&mut self.view, doc, n, (left, (y - grab - bar.track.y) * bar.ratio));
            }
            Drag::Bar(n, vertical, bar, grab) => {
                let m = self.view.layout.scroll_metrics(n);
                let (at, lo) = if vertical { (y, bar.track.y) } else { (x, bar.track.x) };
                let to = (at - grab - lo) * bar.ratio;
                if vertical {
                    self.view.scroll_to(doc, n, m.left, to + m.min_top);
                } else {
                    self.view.scroll_to(doc, n, to + m.min_left, m.top);
                }
            }
        }
    }

    fn release(&mut self, host: &mut dyn Host, button: MouseButton, x: f32, y: f32, mods: Modifiers) {
        let doc = self.dom.doc();
        let under = self.view.hit_test(self.dom.doc(), x, y);
        // Lo pulsado en un documento de dentro y soltado fuera de el lo oye su raiz. Arrastrar
        // una barra no da sucesos.
        let outside = under.is_none() && self.in_blank_frame() && !matches!(self.input.drag, Drag::Bar(..));
        let outside = doc.document_element().filter(|_| outside);
        let hit = under.filter(|h| !h.scrollbar).map(|h| h.element);
        if button == MouseButton::Left {
            if std::mem::take(&mut self.input.release_taken) {
                return;
            }
            self.disarm_drag(x, y);
        }
        let doc = self.dom.doc();
        match button {
            MouseButton::Left => {
                self.view.set_active(doc, None);
                let range = match self.input.drag {
                    Drag::Range(n, from) => Some((n, from)),
                    _ => None,
                };
                let moved = range.filter(|&(n, from)| self.view.shared.forms.borrow().range_value(doc, n) != from);
                self.input.range_done = moved.map(|r| r.0);
                let media = self.input.media.take().filter(|m| self.media_at(hit, x, y) == Some(*m));
                if let Drag::Bar(n, ..) = self.input.drag {
                    let now = self.now();
                    self.view.settle_snap(self.dom.doc(), n, None, now);
                }
                self.input.drag = Drag::None;
                let pressed = self.input.pressed.take();
                if self.view.selection.is_some_and(|s| s.is_empty()) && !self.input.dragged {
                    // Un clic sin arrastre deja el cursor, no una seleccion.
                    self.view.canvas.stale = true;
                }
                let clicks = self.input.clicks.max(1);
                let selected = self.input.dragged && clicks == 1 && self.view.selection.is_some_and(|s| !s.is_empty());
                self.input.click_captured = None;
                if let Some(h) = hit.or(self.input.captured).or(outside) {
                    self.dispatch(h, DomEvent::Mouse { kind: "mouseup", x, y, button: 0, clicks });
                }
                // Sin scripts, o sin quien oiga el `mouseup`.
                if let Some(n) = self.input.range_done.take() {
                    self.dispatch(n, DomEvent::Simple("change"));
                }
                // El clic va al antepasado comun de donde se pulso y donde se solto, tal como
                // queda el documento tras `mouseup`. Lo pulsado en un marco y soltado fuera cuenta en
                // su raiz; soltar sobre lo que se ve de un marco no es clic de este documento.
                let end = hit.or(outside).filter(|&h| !self.over_frame_content(h, x, y));
                let target = pressed.zip(end).and_then(|(p, h)| common_ancestor(self.dom.doc(), p, h));
                let target = self.input.click_captured.take().or(target);
                if let Some(t) = target {
                    // Arrastrar seleccionando el texto de una etiqueta no pulsa su control.
                    if self.click_at(t, (x, y), clicks, selected) {
                        self.activate(host, t, mods, false);
                    }
                    if clicks == 2 {
                        self.dispatch(t, DomEvent::Mouse { kind: "dblclick", x, y, button: 0, clicks });
                    }
                }
                if let Some((n, part)) = media {
                    self.media_click(host, n, part);
                }
            }
            MouseButton::Right | MouseButton::Middle => {
                self.view.set_active(doc, None);
                let right = button == MouseButton::Right;
                let button = if right { 2 } else { 1 };
                let pressed = self.input.aux_pressed.take();
                // Soltar otro boton deja sin clic a lo pulsado con el izquierdo.
                if self.input.left {
                    self.input.pressed = None;
                }
                let clicks = pressed.map_or(0, |p| p.1);
                if let Some(h) = hit.or(outside) {
                    self.dispatch(h, DomEvent::Mouse { kind: "mouseup", x, y, button, clicks });
                }
                let end = hit.or(outside).filter(|&h| !self.over_frame_content(h, x, y));
                if let Some(t) = pressed.zip(end).and_then(|((p, _), h)| common_ancestor(self.dom.doc(), p, h))
                    && self.dispatch(t, DomEvent::Mouse { kind: "auxclick", x, y, button, clicks })
                    && !right
                    && let Some((a, url)) = self.link_of(t)
                {
                    self.follow(host, a, url, Disposition::BackgroundTab, None);
                }
                // Como en Windows, el menu contextual sale al soltar.
                if right {
                    self.context_menu(host, x, y);
                }
            }
            MouseButton::Other => {}
        }
    }

    /// Un `<details>` sin `<summary>`, al que el navegador pone uno.
    pub(crate) fn bare_details(&self, n: NodeId) -> bool {
        let doc = self.dom.doc();
        let is = |n: NodeId, name: &str| doc.element(n).is_some_and(|e| e.is_html(name));
        is(n, "details") && !doc.children(n).any(|c| is(c, "summary"))
    }

    /// El clic va al `<summary>` que el navegador pone a ese `<details>`: por el raton o el teclado.
    pub(crate) fn on_default_summary(&self, details: NodeId) -> bool {
        if let Some(key) = self.input.summary_key {
            return key == details;
        }
        let Some((x, y)) = self.input.mouse else { return false };
        self.view.hit_test(self.dom.doc(), x, y).is_some_and(|h| h.element == details && h.part == sillar_layout::Part::Summary)
    }

    /// Abre o cierra un `<details>` sin scripts (con ellos, la ventana ya cambio el atributo).
    fn toggle_details(&mut self, details: NodeId) {
        let old = self.dom.doc().attr(details, "open").map(str::to_string);
        let Some(d) = self.dom.plain_mut() else { return };
        match old {
            Some(_) => d.remove_attr(details, "open"),
            None => d.set_attr(details, "open", ""),
        }
        self.view.attribute_changed(self.dom.doc(), details, "open", old.as_deref());
        self.dispatch(details, DomEvent::Simple("toggle"));
    }

    /// Accion por defecto de un clic (o de Intro o Espacio) sobre un elemento.
    fn activate(&mut self, host: &mut dyn Host, target: NodeId, mods: Modifiers, keyboard: bool) {
        let doc = self.dom.doc();
        let chain: Vec<NodeId> = std::iter::once(target).chain(doc.ancestors(target)).collect();
        for n in chain {
            let doc = self.dom.doc();
            let Some(e) = doc.element(n) else { continue };
            if let Some(k) = self.kind(n) {
                if forms::disabled(doc, n) {
                    return;
                }
                match k {
                    Kind::Check => {
                        let on = !self.view.shared.forms.borrow().checked(doc, n);
                        self.set_checked(n, on);
                    }
                    Kind::Radio => self.set_checked(n, true),
                    Kind::Color => self.open_picker(n),
                    Kind::Submit | Kind::ImageButton => {
                        if let Some(f) = forms::owner(doc, n) {
                            self.submit(host, f, Some(n));
                        }
                    }
                    Kind::Reset => {
                        if let Some(f) = forms::owner(doc, n)
                            && self.dispatch(f, DomEvent::Simple("reset"))
                        {
                            let doc = self.dom.doc();
                            let all = self.view.shared.forms.borrow_mut().reset(doc, f);
                            for c in all {
                                self.view.control_changed(doc, c);
                                self.view.content_resized(doc, c);
                            }
                        }
                    }
                    _ => {}
                }
                return;
            }
            if let Some(c) = labeled(doc, n) {
                // La etiqueta traslada el clic a su control.
                if !doc.ancestors(target).chain([target]).any(|a| a == c) {
                    if self.kind(c).is_some_and(|k| !matches!(k, Kind::Check | Kind::Radio)) || keyboard {
                        self.focus(Some(c), keyboard);
                    }
                    if self.dispatch(c, DomEvent::Mouse { kind: "click", x: 0.0, y: 0.0, button: 0, clicks: 1 }) {
                        self.activate(host, c, mods, keyboard);
                    }
                }
                return;
            }
            // Con scripts no se llega aqui: lo hace `dispatch`.
            if e.is_html("details") && (!keyboard || self.input.summary_key.is_some()) && self.on_default_summary(n) {
                self.toggle_details(n);
                return;
            }
            if e.is_html("summary") {
                let parent = doc.get(n).and_then(|x| x.parent()).filter(|p| doc.element(*p).is_some_and(|e| e.is_html("details")));
                let first = parent.is_some_and(|p| doc.children(p).find(|c| doc.element(*c).is_some_and(|e| e.is_html("summary"))) == Some(n));
                if let Some(p) = parent.filter(|_| first) {
                    self.toggle_details(p);
                    return;
                }
            }
            if let Some((a, url)) = self.link_of(n).filter(|l| l.0 == n && self.editing_host_of(l.0).is_none()) {
                let target = doc.attr(a, "target").or(self.default_target.as_deref()).map(str::to_string);
                let blank = target.as_deref().is_some_and(|t| element_target(t).eq_ignore_ascii_case("_blank"));
                let d = if mods.ctrl {
                    Disposition::BackgroundTab
                } else if mods.shift {
                    Disposition::NewWindow
                } else if blank {
                    Disposition::ForegroundTab
                } else {
                    Disposition::CurrentTab
                };
                return self.follow(host, a, url, d, target.as_deref());
            }
        }
    }

    fn set_checked(&mut self, n: NodeId, on: bool) {
        let doc = self.dom.doc();
        let changed = self.view.shared.forms.borrow_mut().check(doc, n, on);
        if changed.is_empty() {
            return;
        }
        for c in &changed {
            self.view.control_changed(doc, *c);
        }
        self.dispatch(n, DomEvent::Simple("input"));
        self.dispatch(n, DomEvent::Simple("change"));
    }

    fn follow(&mut self, host: &mut dyn Host, link: NodeId, url: Url, disposition: Disposition, target: Option<&str>) {
        // Lo de dentro de un marco (aqui llega con el boton central) lo pide su documento, para
        // que salga con sus reglas.
        if self.in_blank_frame() {
            let Some(q) = self.dom.script().map(|s| s.q.clone()) else { return };
            let before = q.borrow().blank_navigations.len();
            let u = url.into_string();
            self.js(move |w| w.open_link(&u, link));
            // Solo la que acaba de pedirse, si se pidio alguna: la abre el usuario.
            if disposition != Disposition::CurrentTab
                && let Some(n) = q.borrow_mut().blank_navigations.get_mut(before)
            {
                (n.background, n.request.user_gesture, n.request.aside) = (disposition == Disposition::BackgroundTab, true, true);
            }
            return;
        }
        let disk = url.scheme() == "file" && self.base.scheme() == "file";
        if !matches!(url.scheme(), "http" | "https") && !disk {
            if url.scheme() != "javascript" {
                host.warn("enlace con un esquema no soportado", url.scheme());
            }
            return;
        }
        self.view.set_visited(self.dom.doc(), link);
        let same = url.without_fragment().as_str() == self.url.without_fragment().as_str();
        if same && url.fragment().is_some() && disposition == Disposition::CurrentTab {
            if self.dom.scripted() {
                // Por la ventana, para que cambien `location` y llegue `hashchange`.
                let u = url.as_str().to_string();
                self.js(move |w| w.fragment_navigated(&u, link));
                return;
            }
            if url != self.url {
                let update = sillar_webapi::HistoryUpdate { url: url.as_str().into(), ..Default::default() };
                self.note_same_document(host, &update);
                self.url = url.clone();
            }
            self.go_to_fragment(&url);
            return;
        }
        // `navigate`: la pagina puede cancelarlo o hacerlo ella.
        if disposition == Disposition::CurrentTab && own_target(target) && self.dom.scripted() {
            let u = url.as_str().to_string();
            if self.js(move |w| w.navigating(&u, link, None)) == Some(false) {
                return;
            }
        }
        let referrer_policy = self.navigation_policy(Some(link));
        let opener = !self.opened_aside() && self.keeps_opener(Some(link), target.unwrap_or_default());
        self.go(
            host,
            target,
            NavigationRequest {
                referrer_policy,
                opener,
                url: url.into_string(),
                method: "GET",
                body: None,
                files: Vec::new(),
                content_type: None,
                disposition,
                user_gesture: true,
                replace: false,
                form: false,
            },
        );
    }

    pub(crate) fn go_to_fragment(&mut self, url: &Url) {
        self.flush();
        let now = self.now();
        self.view.go_to_fragment(self.dom.doc(), url.fragment().unwrap_or(""), now);
    }

    fn submit(&mut self, host: &mut dyn Host, form: NodeId, submitter: Option<NodeId>) {
        let doc = self.dom.doc();
        // Con scripts valida la ventana, que dispara `invalid` y pide el aviso.
        let skip = self.dom.scripted() || doc.attr(form, "novalidate").is_some() || submitter.is_some_and(|s| doc.attr(s, "formnovalidate").is_some());
        if !skip {
            let bad = self.view.shared.forms.borrow_mut().check_form(doc, form);
            if let Some((n, why)) = bad {
                let all: Vec<NodeId> = doc.descendants(form).collect();
                for c in all {
                    if self.kind(c).is_some() {
                        self.view.control_changed(self.dom.doc(), c);
                    }
                }
                self.focus(Some(n), true);
                self.reveal(n, Align::Nearest);
                self.view.bubble = Some((n, why));
                self.view.canvas.stale = true;
                return;
            }
        }
        // Con scripts envia la ventana, como al pulsar el boton: ella tiene lo que anadan.
        if self.dom.scripted() {
            self.js(move |w| w.submit_implicitly(form, submitter));
            return;
        }
        if !self.dispatch(form, DomEvent::Simple("submit")) {
            return;
        }
        let encoding = self.doc_encoding();
        let doc = self.dom.doc();
        // Separador impredecible sin criptografia propia: las claves del `HashMap` del sistema.
        let seed = {
            use std::hash::{BuildHasher, Hasher};
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_usize(doc.len());
            h.finish()
        };
        let boundary = format!("----SillarFormBoundary{seed:016x}");
        let Some(s) = self.view.shared.forms.borrow().submission_encoded(doc, &self.base, form, submitter, &boundary, encoding) else { return };
        if !Url::parse(&s.url).is_ok_and(|u| matches!(u.scheme(), "http" | "https")) {
            return;
        }
        if self.view.env.forms_blocked {
            return host.warn("envio de formulario bloqueado: documento aislado sin allow-forms", "");
        }
        // CSP `form-action` (sin respaldo de `default-src`), tambien sin JS: negada, no se envia.
        if Url::parse(&s.url).is_ok_and(|u| !self.csp_allows(host, "form-action", crate::page::FORM_ACTION, &u, "")) {
            return;
        }
        self.report_submission(host, form);
        let target = s.target.clone().or(self.default_target.clone());
        if own_target(target.as_deref()) && self.dom.scripted() {
            let (u, post) = (s.url.clone(), (s.method == "POST").then_some(submitter));
            if self.js(move |w| w.navigating(&u, form, post)) == Some(false) {
                return;
            }
        }
        let blank = target.as_deref().is_some_and(|t| element_target(t).eq_ignore_ascii_case("_blank"));
        let req = NavigationRequest {
            referrer_policy: self.navigation_policy(Some(form)),
            opener: !self.opened_aside() && self.keeps_opener(Some(form), target.as_deref().unwrap_or_default()),
            url: s.url,
            method: s.method,
            body: s.body,
            files: Vec::new(),
            content_type: s.content_type,
            disposition: if blank { Disposition::ForegroundTab } else { Disposition::CurrentTab },
            user_gesture: true,
            replace: false,
            form: true,
        };
        self.go(host, target.as_deref(), req);
    }

    fn wheel_event(&mut self, x: f32, y: f32, dx: f32, dy: f32, hit: Option<NodeId>) -> bool {
        match hit.or(self.dom.doc().document_element()) {
            Some(t) => self.dispatch(t, DomEvent::Wheel { x, y, dx, dy }),
            None => true,
        }
    }

    /// La rueda ya la atendio el compositor: solo falta que la vean los scripts.
    pub(crate) fn wheel_seen(&mut self, event: &InputEvent) {
        let InputEvent::Wheel { x, y, dx, dy, mods, .. } = event else { return };
        if self.picker_open() {
            return;
        }
        self.input.mods = *mods;
        if self.dom.script().is_some_and(|s| s.window.listens_to(&["wheel", "mousewheel"])) {
            let (x, y) = self.css(*x, *y);
            self.wheel_notify(x, y, -dx * WHEEL_STEP, -dy * WHEEL_STEP);
        } else if !self.view.frames.is_empty() {
            // Puede escucharla el documento de un marco.
            let (x, y) = self.css(*x, *y);
            self.wheel_notify(x, y, -dx * WHEEL_STEP, -dy * WHEEL_STEP);
        }
    }

    /// El aviso de la rueda en `(x, y)`, en el documento que haya ahi.
    fn wheel_notify(&mut self, x: f32, y: f32, dx: f32, dy: f32) {
        self.flush();
        let hit = self.view.hit_test(self.dom.doc(), x, y);
        if let Some((step, cx, cy)) = self.frame_under(hit, x, y)
            && self.in_frame(step, |d| d.wheel_notify(cx, cy, dx, dy))
        {
            return;
        }
        self.wheel_event(x, y, dx, dy, hit.map(|h| h.element));
    }

    #[allow(clippy::too_many_arguments)]
    /// `false` si nada de este documento ni de los de dentro la uso.
    fn wheel(&mut self, host: &mut dyn Host, x: f32, y: f32, dx: f32, dy: f32, precise: bool, mods: Modifiers) -> bool {
        // El zoom sigue valiendo, pero la rueda sobre el selector no la ve la pagina.
        if mods.ctrl && self.picker_open() {
            if !precise && dy != 0.0 {
                host.wheel_zoom(dy > 0.0);
            }
            return true;
        }
        if !mods.ctrl && self.popup_wheel(x, y, dy) {
            return true;
        }
        // Sobre un marco con documento en blanco la rueda es de ese documento; lo que no use
        // desplaza a quien lo contiene, desde el marco y sin otro aviso.
        let mut unused = None;
        if self.view.popup.is_none() && self.view.ui.pointer_lock.is_none() {
            let hit = self.view.hit_test(self.dom.doc(), x, y);
            if let Some((step, cx, cy)) = self.frame_under(hit, x, y) {
                let mut used = false;
                if self.in_frame(step, |d| used = d.wheel(host, cx, cy, dx, dy, precise, mods)) {
                    // Un oyente pudo quitar el marco: entonces no queda nada que desplazar.
                    if used || !self.dom.doc().is_connected(step.element) {
                        return true;
                    }
                    unused = Some(step.element);
                }
            }
        }
        let notches = dy;
        let (mut dx, mut dy) = (-dx * WHEEL_STEP, -dy * WHEEL_STEP);
        if mods.ctrl {
            // Zoom: la pagina lo ve antes y puede quedarselo; el paso lo da el navegador.
            let hit = self.view.ui.pointer_lock.or_else(|| self.view.hit_test(self.dom.doc(), x, y).map(|h| h.element));
            if self.wheel_event(x, y, dx, dy, hit) && !precise && notches != 0.0 {
                host.wheel_zoom(notches > 0.0);
            }
            return true;
        }
        if mods.shift && dx == 0.0 {
            (dx, dy) = (dy, 0.0);
        }
        if let Some(frame) = unused {
            return self.scroll_by(Some(frame), dx, dy, !precise);
        }
        let hit = self.view.ui.pointer_lock.or_else(|| self.view.hit_test(self.dom.doc(), x, y).map(|h| h.element));
        if !self.wheel_event(x, y, dx, dy, hit) {
            return true;
        }
        // La rueda sobre el `number` con el foco le da un paso en vez de desplazar.
        if let Some(n) = hit.filter(|&n| dy != 0.0 && self.view.ui.focus == Some(n))
            && self.step_number(n, dy < 0.0, false)
        {
            return true;
        }
        let doc = self.dom.doc();
        // Un area de texto o una lista desplazan su propio contenido.
        if let Some(n) = hit.filter(|n| self.kind(*n) == Some(Kind::Area))
            && controls::wheel_field(&mut self.view, doc, n, dx, dy)
        {
            return true;
        }
        if let Some(n) = hit.filter(|n| self.kind(*n) == Some(Kind::Select))
            && let Some((content, _)) = controls::content_box(&self.view, n)
        {
            let rows = forms::rows(doc, n).max(1) as f32;
            let max = (forms::choices(doc, n).len() as f32 - rows).max(0.0) * content.h / rows;
            let moved = self.view.shared.forms.borrow_mut().get_mut(n).is_some_and(|c| {
                let to = (c.scroll.1 + dy * 0.4).clamp(0.0, max);
                std::mem::replace(&mut c.scroll.1, to) != to
            });
            if moved {
                self.view.box_scrolled(doc, n);
                return true;
            }
        }
        self.scroll_by(hit, dx, dy, !precise)
    }

    fn context_menu(&mut self, host: &mut dyn Host, x: f32, y: f32) {
        let Some(h) = self.view.hit_test(self.dom.doc(), x, y) else { return };
        if !self.dispatch(h.element, DomEvent::Mouse { kind: "contextmenu", x, y, button: 2, clicks: 0 }) {
            return;
        }
        let doc2 = self.dom.doc();
        let s = self.view.env.px();
        let link = self.link_of(h.element).filter(|l| matches!(l.1.scheme(), "http" | "https"));
        let image = std::iter::once(h.element)
            .chain(doc2.ancestors(h.element))
            .take(4)
            .find_map(|n| self.view.shared.nodes.borrow().get(&n).map(|i| crate::images::key_request(&i.key).0.to_string()));
        let field = Some(h.element).filter(|n| self.kind(*n).is_some_and(Kind::is_text));
        let media = self.media_context(h.element);
        let doc2 = self.dom.doc();
        let mut menu = ContextMenu {
            x: (x * s) as i32,
            y: (y * s) as i32,
            link_text: link.as_ref().map(|l| truncate(&collapse(&doc2.text_content(l.0)), 1024).to_string()).unwrap_or_default(),
            link_url: link.map(|l| l.1.into_string()),
            // El `poster` de un video no hace de el una imagen.
            image_url: image.filter(|u| media.is_none() && (!u.starts_with("data:") || u.len() < 65_536)),
            selection: truncate(&self.selected_text(), 65_536).to_string(),
            editable: false,
            flags: EditFlags { select_all: true, ..EditFlags::default() },
            media,
        };
        // El de dentro de un marco se abre donde esta el raton en la pagina.
        if self.in_blank_frame() {
            (menu.x, menu.y) = self.input.at;
        }
        if let Some(n) = field {
            let forms = self.view.shared.forms.borrow();
            if let Some(c) = forms.get(n) {
                let writable = !forms::disabled(doc2, n) && doc2.attr(n, "readonly").is_none();
                let sel = !c.edit.selection().is_empty();
                let visible = c.kind != Kind::Password;
                menu.editable = writable;
                menu.selection = if visible { truncate(c.edit.selected(), 65_536).to_string() } else { String::new() };
                menu.flags = EditFlags {
                    undo: writable && c.edit.can_undo(),
                    redo: writable && c.edit.can_redo(),
                    cut: writable && sel && visible,
                    copy: sel && visible,
                    paste: writable,
                    delete: writable && sel,
                    select_all: true,
                };
            }
        } else if let Some(root) =
            self.editing_host_of(h.element).filter(|_| !doc2.element(h.element).is_some_and(|e| e.is_html("input") || e.is_html("textarea")))
        {
            // Sin seleccion, el boton derecho pone el cursor donde se pulsa.
            if self.editing_root() != Some(root) || self.view.selection.is_none_or(|s| s.is_empty()) {
                self.focus(Some(root), false);
                self.editable_press(root, Some(h.element), x, y, 1, Modifiers::default());
                self.push_selection();
            }
            let sel = self.view.selection.is_some_and(|s| !s.is_empty());
            menu.editable = true;
            menu.selection = truncate(&self.selected_text(), 65_536).to_string();
            menu.flags = EditFlags { undo: true, redo: true, cut: sel, copy: sel, paste: true, delete: sel, select_all: true };
        } else {
            menu.flags.copy = !menu.selection.is_empty();
        }
        host.context_menu(menu);
    }

    // --- Teclado ---

    /// `delivered`: es una tecla multimedia cuya accion ya entrega el sistema.
    fn key(&mut self, host: &mut dyn Host, key: Key, mods: Modifiers, delivered: bool) {
        self.view.bubble = None;
        self.input.keydown_cancelled = None;
        let media = (0xB0..=0xB3).contains(&self.input.vk);
        // El selector y las sugerencias van antes que la pagina.
        if !media && !self.list_open() && self.popup_key(key, mods) {
            self.input.eaten = Some(key);
            return;
        }
        let focus = self.view.ui.focus;
        // Con la lista de un `<select>` abierta las teclas son suyas.
        if !self.popup_modal()
            && let Some(t) = self.key_target()
            && !self.dispatch(t, DomEvent::Key { kind: "keydown", key, vk: self.input.vk })
        {
            // Ni su texto ni, con Ctrl, la orden (copiar, pegar, deshacer...) que manda el
            // navegador detras de la tecla.
            self.input.keydown_cancelled = Some(self.input.vk);
            return;
        }
        if media && (delivered || self.hardware_media_key(host, self.input.vk)) {
            return;
        }
        // Un oyente de la tecla pudo abrir el selector con `showPicker()`, o la abre ella.
        if self.picker_open() || self.picker_shortcut(key, mods) {
            self.input.eaten = Some(key);
            return;
        }
        if self.list_open() {
            self.popup_key(key, mods);
            return;
        }
        // Intro se anuncia con `keypress` en lo que tenga el foco tras `keydown`, y de ello es lo que
        // sigue; en un enlace no hay `keypress`.
        let focus = if key == Key::Enter { self.view.ui.focus } else { focus };
        if key == Key::Enter
            && !mods.alt
            && !mods.meta
            && !focus.is_some_and(|n| self.link_of(n).is_some())
            && let Some(t) = self.key_target()
        {
            let go = self.dispatch(t, DomEvent::KeyPress(if mods.ctrl { '\n' } else { '\r' }));
            // Con Control, fuera de un enlace, no hace nada mas que anunciarse.
            if !go || mods.ctrl {
                return;
            }
        }
        if let Some(n) = focus
            && !mods.ctrl
            && !mods.alt
            && !mods.meta
            && self.moment_key(n, key, mods.shift)
        {
            return;
        }
        if key == Key::Tab && !mods.ctrl && !mods.alt {
            self.close_captions_menus(None);
            return self.tab(!mods.shift);
        }
        if !mods.ctrl
            && !mods.alt
            && !mods.meta
            && self.editing().is_none()
            && self.editing_root().is_none()
            && self.edit_context_host().is_none()
            && self.media_key(host, key, self.input.vk)
        {
            return;
        }
        if self.editable_key(key, mods) {
            return;
        }
        if let Some(n) = focus {
            // Las flechas abren las sugerencias de un campo.
            if matches!(key, Key::Up | Key::Down) && !(mods.ctrl || mods.meta || mods.shift) && self.suggest(n) {
                return;
            }
            if matches!(key, Key::Up | Key::Down) && !(mods.ctrl || mods.alt || mods.meta || mods.shift) && self.step_number(n, key == Key::Up, true) {
                return;
            }
            if self.editing() == Some(n) && self.edit_key(host, n, key, mods) {
                return;
            }
            let doc = self.dom.doc();
            let kind = self.kind(n);
            match (kind, key) {
                // El clic del Espacio sale al soltar la tecla, como en Chrome.
                (Some(Kind::Check | Kind::Radio | Kind::Submit | Kind::Reset | Kind::Button | Kind::ImageButton | Kind::File | Kind::Color), Key::Space) => {
                    self.input.space_on = Some(n);
                    return;
                }
                (Some(Kind::Submit | Kind::Reset | Kind::Button | Kind::ImageButton | Kind::File | Kind::Color), Key::Enter) => {
                    if self.dispatch(n, DomEvent::Mouse { kind: "click", x: 0.0, y: 0.0, button: 0, clicks: 0 }) {
                        self.activate(host, n, mods, true);
                    }
                    return;
                }
                (Some(Kind::Check | Kind::Radio | Kind::Range | Kind::Text | Kind::Password | Kind::Moment(_)), Key::Enter) => {
                    // Donde se escribe, Intro pide ademas partir la linea, que se puede impedir.
                    if matches!(kind, Some(Kind::Text | Kind::Password))
                        && !self.fixed_field(n)
                        && !self.dispatch(n, DomEvent::BeforeInput(String::new(), "insertLineBreak"))
                    {
                        return;
                    }
                    // El `change` de lo escrito va delante del envio implicito.
                    self.js(move |w| w.commit_value(n));
                    let doc = self.dom.doc();
                    if let Some(f) = forms::owner(doc, n) {
                        let (button, go) = self.view.shared.forms.borrow().default_button(doc, f);
                        // El envio implicito es un clic del teclado en el boton por defecto, y el envio, su
                        // activacion; sin boton se envia tal cual.
                        match button {
                            _ if !go => {}
                            Some(b) => {
                                if self.dispatch(b, DomEvent::Mouse { kind: "click", x: 0.0, y: 0.0, button: 0, clicks: 0 }) {
                                    self.activate(host, b, mods, true);
                                }
                            }
                            None => self.submit(host, f, None),
                        }
                    }
                    // El de un campo de busqueda, detras del envio.
                    self.js(move |w| w.search(n));
                    return;
                }
                (Some(Kind::Radio), Key::Up | Key::Down | Key::Left | Key::Right) => {
                    let group: Vec<NodeId> = self.view.shared.forms.borrow().group(doc, n).into_iter().filter(|o| !forms::disabled(doc, *o)).collect();
                    if let Some(at) = group.iter().position(|o| *o == n) {
                        let next = if matches!(key, Key::Down | Key::Right) { (at + 1) % group.len() } else { (at + group.len() - 1) % group.len() };
                        let next = group[next];
                        self.focus(Some(next), true);
                        // Como Chrome, un `click` en el nuevo: quien lo marca es la activacion. La pagina
                        // pudo quitarlo o desactivarlo en `focus`.
                        let doc = self.dom.doc();
                        if doc.is_connected(next)
                            && !forms::disabled(doc, next)
                            && self.dispatch(next, DomEvent::Mouse { kind: "click", x: 0.0, y: 0.0, button: 0, clicks: 0 })
                        {
                            self.activate(host, next, mods, true);
                        }
                    }
                    return;
                }
                (Some(Kind::Select), Key::Up | Key::Down) => {
                    let picked = self.view.shared.forms.borrow_mut().list_arrow(doc, n, key == Key::Down, mods.shift);
                    if let Some(picked) = picked {
                        self.choose(n, picked);
                    }
                    return;
                }
                (Some(Kind::Select), Key::Space | Key::Enter | Key::F4) if forms::rows(doc, n) == 1 => return self.open_list(n),
                // Como Chrome, Escape vacia un campo de busqueda con texto.
                (Some(Kind::Text), Key::Escape)
                    if doc.attr(n, "type").is_some_and(|t| t.eq_ignore_ascii_case("search"))
                        && !self.view.shared.forms.borrow().value(doc, n).is_empty()
                        && !self.fixed_field(n) =>
                {
                    let cleared = self.view.shared.forms.borrow_mut().get_mut(n).map(|c| c.edit.set(String::new())).is_some();
                    self.after_edit_as(n, cleared, DomEvent::Input(""));
                    self.close_popup(false);
                    self.js(move |w| w.search(n));
                    return;
                }
                (Some(Kind::Range), Key::Left | Key::Right | Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End) => {
                    let (min, max) = forms::range_limits(doc, n);
                    let step = doc.attr(n, "step").and_then(|s| s.trim().parse::<f64>().ok()).filter(|s| *s > 0.0);
                    // Como Chrome: sin `step`, de uno en uno; con `any`, una centesima.
                    let any = doc.attr(n, "step").is_some_and(|s| s.trim().eq_ignore_ascii_case("any"));
                    let step = step.unwrap_or(if any { (max - min) / 100.0 } else { 1.0 });
                    let at = self.view.shared.forms.borrow().range_value(doc, n);
                    // Las paginas mueven un decimo del recorrido, como en Chrome.
                    let page = ((max - min) / 10.0).max(step);
                    let v = match key {
                        Key::Home => min,
                        Key::End => max,
                        Key::Left | Key::Down => at - step,
                        Key::PageUp => at + page,
                        Key::PageDown => at - page,
                        _ => at + step,
                    };
                    if self.view.shared.forms.borrow_mut().set_range(doc, n, v) {
                        self.view.canvas.stale = true;
                        self.dispatch(n, DomEvent::Simple("input"));
                        self.dispatch(n, DomEvent::Simple("change"));
                    }
                    return;
                }
                (None, Key::Enter) | (None, Key::Space)
                    if doc.element(n).is_some_and(|e| e.is_html("summary")) || self.bare_details(n) || (key == Key::Enter && self.link_of(n).is_some()) =>
                {
                    if key == Key::Space {
                        self.input.space_on = Some(n);
                    } else {
                        self.key_click(host, n, mods);
                    }
                    return;
                }
                _ => {}
            }
            if self.editing() == Some(n) {
                return;
            }
        }
        // Mayus y las flechas mueven el extremo de la seleccion de la pagina.
        if mods.shift
            && matches!(key, Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End)
            && let Some(s) = self.view.selection
        {
            let doc = self.dom.doc();
            if let Some(body) = doc.descendants(doc.root()).take(64).find(|n| doc.element(*n).is_some_and(|e| e.is_html("body"))) {
                return self.editable_move(body, s, key, mods);
            }
        }
        if mods.alt || mods.ctrl && !matches!(key, Key::Home | Key::End) {
            return;
        }
        let (_, vh) = self.view.env.css_size();
        let page = (vh * 0.875).max(ARROW_STEP);
        let now = self.now();
        let doc = self.dom.doc();
        let Some(root) = doc.document_element() else { return };
        let from = focus.or(self.view.ui.hover.first().copied());
        match key {
            Key::Down => _ = self.scroll_by(from, 0.0, ARROW_STEP, true),
            Key::Up => _ = self.scroll_by(from, 0.0, -ARROW_STEP, true),
            Key::Right => _ = self.scroll_by(from, ARROW_STEP, 0.0, true),
            Key::Left => _ = self.scroll_by(from, -ARROW_STEP, 0.0, true),
            Key::PageDown => _ = self.scroll_by(from, 0.0, page, true),
            Key::PageUp => _ = self.scroll_by(from, 0.0, -page, true),
            Key::Space => _ = self.scroll_by(from, 0.0, if mods.shift { -page } else { page }, true),
            Key::Home | Key::End if !matches!(self.view.layout.viewport_overflow().1, Overflow::Hidden | Overflow::Clip) => {
                let m = self.view.layout.scroll_metrics(root);
                let to = if key == Key::Home { m.min_top } else { m.max_top };
                self.view.glide_to(doc, root, m.left, to, now, Duration::from_millis(250));
            }
            Key::Escape if self.editing_root().is_none() && self.view.selection.take().is_some() => self.view.canvas.stale = true,
            _ => {}
        }
    }

    /// El clic de una tecla sobre `n`, con su activacion.
    fn key_click(&mut self, host: &mut dyn Host, n: NodeId, mods: Modifiers) {
        self.input.summary_key = self.bare_details(n).then_some(n);
        if self.dispatch(n, DomEvent::Mouse { kind: "click", x: 0.0, y: 0.0, button: 0, clicks: 0 }) {
            self.activate(host, n, mods, true);
        }
        self.input.summary_key = None;
    }

    /// A quien van las teclas: lo enfocado o, sin nada, `body` (como en Chrome).
    fn key_target(&self) -> Option<NodeId> {
        let doc = self.dom.doc();
        self.view.ui.focus.or_else(|| {
            let root = doc.document_element()?;
            Some(doc.children(root).find(|&n| doc.element(n).is_some_and(|e| e.is_html("body"))).unwrap_or(root))
        })
    }

    // --- Edicion ---

    /// Tecla en un campo de texto. `false` si no la usa.
    fn edit_key(&mut self, host: &mut dyn Host, n: NodeId, key: Key, mods: Modifiers) -> bool {
        if matches!(key, Key::Backspace | Key::Delete) {
            let input_type = self.view.shared.forms.borrow().get(n).map(|c| c.edit.delete_type(key == Key::Backspace, mods.ctrl));
            if let Some(t) = input_type {
                self.field_change(n, t);
            }
            return true;
        }
        let doc = self.dom.doc();
        let area = self.kind(n) == Some(Kind::Area);
        let Some((content, st)) = controls::content_box(&self.view, n) else { return false };
        let Some(f) = controls::field(&self.view, doc, n, content, &st) else { return false };
        {
            let mut forms = self.view.shared.forms.borrow_mut();
            let Some(c) = forms.get_mut(n) else { return false };
            let e = &mut c.edit;
            let (shift, word) = (mods.shift, mods.ctrl);
            match key {
                Key::Left => e.left(shift, word),
                Key::Right => e.right(shift, word),
                Key::Home | Key::End => {
                    let l = if word { 0..e.text().len() } else { f.line_range(e.caret) };
                    e.move_to(if key == Key::Home { l.start } else { l.end }, shift);
                }
                Key::Up | Key::Down if area => {
                    let x = e.goal_x.unwrap_or_else(|| f.caret(e.caret).x);
                    let to = f.vertical(e.caret, x, key == Key::Down).unwrap_or(if key == Key::Down { e.text().len() } else { 0 });
                    e.move_to(to, shift);
                    e.goal_x = Some(x);
                }
                Key::Up => e.move_to(0, shift),
                Key::Down => e.move_to(usize::MAX, shift),
                Key::PageUp | Key::PageDown if area => {
                    let x = f.caret(e.caret).x;
                    let mut at = e.caret;
                    for _ in 0..((content.h / f.text.line_height) as usize).max(1) {
                        match f.vertical(at, x, key == Key::PageDown) {
                            Some(p) => at = p,
                            None => break,
                        }
                    }
                    e.move_to(at, shift);
                }
                Key::Enter if area => {}
                _ => return false,
            }
        }
        if key == Key::Enter {
            self.insert_as(n, "\n", "insertLineBreak");
            return true;
        }
        let _ = host;
        self.after_edit(n, false);
        true
    }

    fn type_text(&mut self, text: &str) {
        if let Some(n) = self.view.ui.focus.filter(|&n| self.kind(n) == Some(Kind::Select)) {
            return self.type_in_select(n, text);
        }
        if let Some(n) = self.view.ui.focus
            && matches!(self.kind(n), Some(Kind::Moment(_)))
        {
            for c in text.chars().filter(|c| !c.is_control()) {
                if self.dispatch(n, DomEvent::KeyPress(c)) && !self.fixed_field(n) {
                    self.edit_moment(n, |m, style, parts| m.type_char(c, style, parts));
                }
            }
            return;
        }
        let field = self.editing();
        let painted = field.is_none() && self.edit_context_host().is_some();
        let Some(n) = field.or_else(|| self.view.ui.focus.filter(|_| painted || self.editing_root().is_some()).or_else(|| self.editing_root())) else {
            // Fuera de un campo cada caracter tambien se anuncia, en lo que tenga el foco (Chrome).
            let mut it = text.chars().filter(|c| !c.is_control());
            if let (Some(c), None) = (it.next(), it.next())
                && let Some(t) = self.key_target()
            {
                self.dispatch(t, DomEvent::KeyPress(c));
            }
            return;
        };
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        // Cada caracter se anuncia con `keypress`; si lo cancelan, no se escribe.
        let mut it = clean.chars();
        if let (Some(c), None) = (it.next(), it.next())
            && !self.dispatch(n, DomEvent::KeyPress(c))
        {
            return;
        }
        if clean.is_empty() {
            return;
        }
        if field.is_some() {
            if self.editing() == Some(n) {
                self.insert(n, &clean);
            }
        } else if self.editing_root().is_some() || self.edit_context_host().is_some() {
            self.user_edit("insertText", Some(truncate(&clean, MAX_COMPOSITION).to_string()), None, None);
        }
    }

    /// Teclear en un `<select>` elige; con la lista abierta, solo la recorre.
    fn type_in_select(&mut self, n: NodeId, text: &str) {
        // Cada letra recorre las opciones: de un texto largo (un IME) solo cuentan las primeras.
        for c in text.chars().filter(|c| !c.is_control()).take(AHEAD_AT_ONCE) {
            if !self.list_open() && !self.dispatch(n, DomEvent::KeyPress(c)) || self.fixed_field(n) {
                continue;
            }
            let (doc, now) = (self.dom.doc(), self.now());
            let mut forms = self.view.shared.forms.borrow_mut();
            let list = forms::choices(doc, n);
            let from = match self.view.popup.as_ref().and_then(|p| p.list()) {
                Some(open) => open.hover,
                None => forms.selected(doc, n, &list).first().copied(),
            };
            let Some(i) = forms.type_ahead(n, &list, from, c, now) else { continue };
            drop(forms);
            match self.view.popup.as_mut().and_then(|p| p.list_mut()) {
                Some(open) => open.key_to(i),
                None => self.choose(n, vec![i]),
            }
            self.view.canvas.stale = true;
        }
    }

    /// No admite cambios del usuario.
    fn fixed_field(&self, n: NodeId) -> bool {
        let doc = self.dom.doc();
        forms::disabled(doc, n) || doc.attr(n, "readonly").is_some()
    }

    /// Las flechas y la rueda en un `number`: un paso, con sus avisos. Las flechas lo confirman con
    /// `change`; la rueda lo deja para cuando el campo pierda el foco (Chrome). `false` si `n` no es
    /// un `number` que se pueda mover.
    fn step_number(&mut self, n: NodeId, up: bool, commit: bool) -> bool {
        if self.fixed_field(n) {
            return false;
        }
        let step = self.view.shared.forms.borrow().number_step(self.dom.doc(), n, up);
        let Some(next) = step else { return false };
        if let Some(next) = next
            && self.dispatch(n, DomEvent::BeforeInput(next.clone(), "insertText"))
        {
            let set = self.view.shared.forms.borrow_mut().get_mut(n).map(|c| c.edit.set(next)).is_some();
            self.after_edit_as(n, set, DomEvent::Input(""));
            if commit {
                self.js(move |w| w.commit_value(n));
            }
        }
        true
    }

    /// Tecla en un campo de fecha u hora. `false` si no la usa.
    fn moment_key(&mut self, n: NodeId, key: Key, shift: bool) -> bool {
        let doc = self.dom.doc();
        let Some((m, ty, seconds)) = self.view.shared.forms.borrow().moment(doc, n) else { return false };
        let count = crate::moment::Moment::parts(ty, &self.view.shared.forms.borrow().moment_style(), seconds).len();
        let fixed = self.fixed_field(n);
        match key {
            // El tabulador recorre las partes antes de salir del campo.
            Key::Tab if shift && m.active > 0 => self.edit_moment(n, |m, _, _| m.choose(m.active - 1, count)),
            Key::Tab if !shift && m.active + 1 < count => self.edit_moment(n, |m, _, _| m.choose(m.active + 1, count)),
            Key::Left => self.edit_moment(n, |m, _, _| m.choose(m.active.saturating_sub(1), count)),
            Key::Right => self.edit_moment(n, |m, _, _| m.choose(m.active + 1, count)),
            Key::Up | Key::Down if !fixed => {
                let arrows = self.arrows(n, ty);
                self.edit_moment(n, |m, style, parts| m.step(key == Key::Up, style, parts, &arrows));
            }
            Key::Backspace | Key::Delete if !fixed => self.edit_moment(n, |m, _, parts| m.clear(parts)),
            Key::Up | Key::Down => {}
            _ => return false,
        }
        true
    }

    /// Por donde pasan las flechas de un campo de fecha u hora.
    fn arrows(&self, n: NodeId, ty: crate::moment::MomentType) -> crate::moment::Arrows {
        let limits = forms::limits(self.dom.doc(), n, sillar_editing::moment::Kind::Moment(ty));
        // El año de hoy, para una flecha sobre un año sin escribir.
        let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let year = 1970 + (seconds as f64 / 31_556_952.0) as u32;
        crate::moment::Arrows { limits, year }
    }

    /// Cambia las partes de un campo de fecha u hora; si con ello cambia su valor, lo avisa como
    /// Chrome.
    pub(crate) fn edit_moment(&mut self, n: NodeId, change: impl FnOnce(&mut crate::moment::Moment, &crate::moment::Style, &[crate::moment::Part])) {
        let doc = self.dom.doc();
        let (was_bad, changed, bad) = {
            let mut forms = self.view.shared.forms.borrow_mut();
            let was_bad = forms.bad_input(doc, n);
            let changed = forms.edit_moment(doc, n, change);
            (was_bad, changed, forms.bad_input(doc, n))
        };
        self.view.canvas.stale = true;
        if changed {
            self.after_edit_as(n, true, DomEvent::Simple("input"));
            self.dispatch(n, DomEvent::Simple("change"));
        } else if bad != was_bad {
            // Sin cambiar el valor, el campo quedo a medias (o dejo de estarlo).
            self.view.control_changed(self.dom.doc(), n);
            if self.dom.scripted() {
                self.js(move |w| w.set_bad_input(n, bad));
            }
        }
    }

    fn insert(&mut self, n: NodeId, text: &str) {
        self.insert_as(n, text, "insertText");
    }

    /// Como [`Doc::insert`], con el `inputType` de los eventos.
    pub(crate) fn insert_as(&mut self, n: NodeId, text: &str, input_type: &'static str) {
        if !self.dispatch(n, DomEvent::BeforeInput(text.to_string(), input_type)) {
            return;
        }
        // Lo tecleado se anuncia ademas con `textInput`, que tambien puede impedirlo.
        let typed = input_type == "insertText" || input_type == "insertLineBreak" && self.kind(n) == Some(Kind::Area);
        if typed && !self.dispatch(n, DomEvent::TextInput(text.to_string())) {
            return;
        }
        if input_type == "insertText" && !self.view.shared.forms.borrow().accepts(n, text) {
            return;
        }
        let doc = self.dom.doc();
        let single = self.kind(n) != Some(Kind::Area);
        let text = if single { text.replace(['\r', '\n'], " ") } else { text.replace("\r\n", "\n").replace('\r', "\n") };
        let max = forms::max_length(doc, n);
        let changed = self.view.shared.forms.borrow_mut().get_mut(n).is_some_and(|c| c.edit.insert(&text, max));
        self.after_edit_as(n, changed, DomEvent::Inserted(text, input_type));
    }

    /// Un cambio de un campo que no mete texto: `beforeinput`, que puede impedirlo, el cambio e
    /// `input`. Sin nada que cambiar queda el `beforeinput` (Chrome).
    pub(crate) fn field_change(&mut self, n: NodeId, input_type: &'static str) {
        if !self.dispatch(n, DomEvent::BeforeInput(String::new(), input_type)) {
            return;
        }
        let changed = self.view.shared.forms.borrow_mut().get_mut(n).is_some_and(|c| c.edit.apply(input_type));
        self.after_edit_as(n, changed, DomEvent::Input(input_type));
    }

    /// Tras mover el cursor o cambiar el texto de un campo.
    fn after_edit(&mut self, n: NodeId, changed: bool) {
        self.after_edit_as(n, changed, DomEvent::Simple("input"));
    }

    /// Como [`Doc::after_edit`], avisando del cambio con `event`.
    pub(crate) fn after_edit_as(&mut self, n: NodeId, changed: bool, event: DomEvent) {
        let doc = self.dom.doc();
        if changed {
            self.view.shared.forms.borrow_mut().edited(doc, n);
            self.view.control_changed(doc, n);
        }
        if let Some((content, st)) = controls::content_box(&self.view, n)
            && let Some(f) = controls::field(&self.view, doc, n, content, &st)
        {
            let moved = self.view.shared.forms.borrow_mut().get_mut(n).is_some_and(|c| {
                let to = f.reveal(c.edit.caret);
                std::mem::replace(&mut c.scroll, to) != to
            });
            if moved {
                self.view.box_scrolled(doc, n);
            }
        }
        self.show_caret();
        if changed {
            self.dispatch(n, event);
            self.suggest(n);
        }
    }

    pub(crate) fn selected_text(&self) -> String {
        let doc = self.dom.doc();
        if let Some(n) = self.view.ui.focus
            && let Some(c) = self.view.shared.forms.borrow().get(n).filter(|c| c.kind.is_text())
        {
            return if c.kind == Kind::Password { String::new() } else { c.edit.selected().to_string() };
        }
        self.view.selection.map_or(String::new(), |s| s.text(doc, &self.view.styles))
    }

    pub(crate) fn edit(&mut self, host: &mut dyn Host, command: EditCommand, command_id: u32, data: Option<&Clipboard>) {
        if let Some(step) = self.view.ui.focus.and_then(|n| self.blank_frame(n))
            && self.in_frame(step, |d| d.edit(host, command, command_id, data))
        {
            return;
        }
        // La pagina cancelo la tecla que pedia esta orden. Las ordenes de un menu llegan tras
        // una pulsacion del raton, que lo olvida.
        let keys: &[u8] = match command {
            EditCommand::Copy => b"C",
            EditCommand::Cut => b"X",
            EditCommand::Paste => b"V",
            EditCommand::SelectAll => b"A",
            EditCommand::Undo => b"Z",
            EditCommand::Redo => b"YZ",
            EditCommand::Delete | EditCommand::Unselect => b"",
        };
        if self.input.keydown_cancelled.is_some_and(|vk| keys.iter().any(|k| u16::from(*k) == vk)) {
            self.input.keydown_cancelled = None;
            return;
        }
        let field = self.view.ui.focus.filter(|n| self.kind(*n).is_some_and(Kind::is_text));
        let writable = self.editing();
        let editable = self.editing_root();
        match command {
            EditCommand::Copy | EditCommand::Cut | EditCommand::Paste => self.clipboard_command(host, command, command_id, data),
            EditCommand::Delete => {
                if let Some(n) = writable {
                    if self.view.shared.forms.borrow().get(n).is_some_and(|c| !c.edit.selection().is_empty()) {
                        self.field_change(n, "deleteContentBackward");
                    }
                } else if let (Some(_), Some(s)) = (editable, self.view.selection)
                    && !s.is_empty()
                {
                    let target = s.ordered(self.dom.doc());
                    self.user_edit("deleteContentBackward", None, None, Some(target));
                }
            }
            EditCommand::Undo | EditCommand::Redo => {
                if let Some(n) = writable {
                    let input_type = self.view.shared.forms.borrow().get(n).and_then(|c| c.edit.history_type(command == EditCommand::Undo));
                    if let Some(t) = input_type {
                        self.field_change(n, t);
                    }
                } else if editable.is_some() || self.edit_context_host().is_some() {
                    self.user_edit(if command == EditCommand::Undo { "historyUndo" } else { "historyRedo" }, None, None, None);
                }
            }
            EditCommand::SelectAll => match field {
                Some(n) => {
                    if let Some(c) = self.view.shared.forms.borrow_mut().get_mut(n) {
                        c.edit.select_all();
                    }
                    self.view.canvas.stale = true;
                }
                None => {
                    let target = editable.or_else(|| self.dom.doc().document_element());
                    if target.is_some_and(|t| !self.dispatch(t, DomEvent::Simple("selectstart"))) {
                        return;
                    }
                    match editable {
                        Some(root) => self.editable_select_all(root),
                        None => {
                            let doc = self.dom.doc();
                            let (a, z) = (selection::edge(doc, &self.view.styles, false), selection::edge(doc, &self.view.styles, true));
                            self.view.selection =
                                a.zip(z).map(|(a, z)| Selection { anchor: Point::from_position(doc, a), focus: Point::from_position(doc, z) });
                            self.view.canvas.stale = true;
                        }
                    }
                }
            },
            EditCommand::Unselect => {
                self.view.selection = None;
                self.view.canvas.stale = true;
            }
        }
        self.push_selection();
        self.push_field_selection();
    }

    // --- Busqueda ---

    pub(crate) fn find(&mut self, host: &mut dyn Host, id: u32, text: &str, forward: bool, case: bool, next: bool) {
        self.flush();
        let doc = self.dom.doc();
        self.input.find_id = id;
        let fresh = !next || !self.view.find.same(text, case);
        if fresh {
            let v = &mut *self.view;
            v.find.search(doc, &v.styles, text, case);
            // Empieza por la primera coincidencia a la vista o por debajo.
            let first = (0..self.view.find.count().min(2000)).find(|i| {
                let r = self.view.find.get(*i).and_then(|m| m.first()).and_then(|(n, r)| self.view.layout.range_rects(*n, r.clone()).into_iter().next());
                r.is_some_and(|r| r.bottom() > 0.0)
            });
            self.view.find.active = (self.view.find.count() > 0).then(|| first.unwrap_or(0));
        } else if let Some(a) = self.view.find.active {
            let n = self.view.find.count();
            self.view.find.active = Some(if forward { (a + 1) % n } else { (a + n - 1) % n });
        }
        self.view.canvas.stale = true;
        if let Some((node, range)) = self.view.find.active.and_then(|a| self.view.find.get(a)).and_then(|m| m.first().cloned()) {
            self.reveal_text(node, range.start);
        }
        host.find_result(id, self.view.find.count() as u32, self.view.find.active.map_or(0, |a| a as u32 + 1));
    }

    fn reveal_text(&mut self, node: NodeId, offset: usize) {
        let doc = self.dom.doc();
        if let Some(parent) = doc.get(node).and_then(|n| n.parent()) {
            // Primero los contenedores con desplazamiento propio; despues, el documento.
            let shown = self.view.layout.caret_rect(TextPosition { node, offset });
            let (_, vh) = self.view.env.css_size();
            if shown.is_none_or(|r| r.y < 0.0 || r.bottom() > vh) {
                self.reveal(parent, Align::Nearest);
            }
        }
        let doc = self.dom.doc();
        let Some(root) = doc.document_element() else { return };
        let (_, vh) = self.view.env.css_size();
        if let Some(r) = self.view.layout.caret_rect(TextPosition { node, offset })
            && (r.y < 0.0 || r.bottom() > vh)
        {
            let m = self.view.layout.scroll_metrics(root);
            self.view.stop_glide(root);
            self.view.scroll_to(doc, root, m.left, m.top + r.y - vh / 3.0);
        }
    }

    pub(crate) fn stop_find(&mut self, action: StopFind) {
        if action != StopFind::Clear
            && let Some(m) = self.view.find.active.and_then(|a| self.view.find.get(a))
            && let (Some(a), Some(z)) = (m.first(), m.last())
        {
            let doc = self.dom.doc();
            self.view.selection = Some(Selection { anchor: Point::text(doc, a.0, a.1.start), focus: Point::text(doc, z.0, z.1.end) });
        }
        self.view.find.clear();
        self.view.canvas.stale = true;
        self.push_selection();
    }
}

impl View {
    /// Caja de relleno con sus barras, para localizar las barras de desplazamiento.
    pub(crate) fn scroll_box(&self, doc: &Document, n: NodeId) -> Option<Rect> {
        if doc.document_element() == Some(n) {
            let (w, h) = self.env.css_size();
            return Some(Rect::new(0.0, 0.0, w, h));
        }
        let r = self.layout.bounding_client_rect(n)?;
        Some(paint::padding_box(&*self.styles.style(n)?, r))
    }

    /// Muestra `n` al momento, como hace la propia interfaz. Con estilos y layout al dia.
    pub(crate) fn reveal(&mut self, doc: &Document, n: NodeId, block: Align) {
        let inline = if block == Align::CenterIfNeeded { block } else { Align::Nearest };
        self.reveal_as(doc, n, (block, inline), None);
    }

    /// Desplaza lo necesario, en cada contenedor de `n` (por sus bloques contenedores), para verlo
    /// (CSSOM View, "scroll a target into view"). `how`: el `behavior` de un script y la hora; sin
    /// el, al momento.
    pub(crate) fn reveal_as(&mut self, doc: &Document, n: NodeId, to: (Align, Align), how: Option<(ScrollBehavior, Instant)>) {
        let Some(root) = doc.document_element() else { return };
        // Lo fijo respecto a la ventana no se mueve al desplazar el documento.
        let fixed = matches!(self.layout.anchor_of(n), Some(Anchor::Fixed));
        // Lo que los de dentro aun no han recorrido (el desplazamiento suave).
        let mut pending = (0.0, 0.0);
        let mut at = n;
        loop {
            if at != root {
                let Some(next) = self.layout.scroll_container_of(at, root).or_else(|| doc.flat_chain(at).nth(1)) else { return };
                at = next;
                if at != root && !self.layout.is_scroll_container(at) {
                    continue;
                }
            }
            let (Some(port), Some(r), false) = (self.scroll_box(doc, at), self.layout.bounding_client_rect(n), fixed && at == root) else { return };
            let client = self.layout.client_rect(at);
            let port = Rect::new(port.x, port.y, client.w, client.h);
            let r = Rect::new(r.x - pending.0, r.y - pending.1, r.w, r.h);
            // La direccion del documento sale del `<body>` si lo hay.
            let writing = (at == root).then(|| doc.children(root).find(|&c| doc.element(c).is_some_and(|e| e.is_html("body")))).flatten().unwrap_or(at);
            let style = |n| self.styles.style(n);
            let (dx, dy) = into_view(port, r, style(at).as_deref(), style(writing).as_deref(), style(n).as_deref(), to);
            if dx != 0.0 || dy != 0.0 {
                let m = self.layout.scroll_metrics(at);
                let goal = self.layout.snap_scroll(at, None, (m.left + dx, m.top + dy));
                let moved = match how {
                    Some((behavior, now)) => self.scroll_as(doc, at, goal, behavior, now),
                    None => self.scroll_to(doc, at, goal.0, goal.1),
                };
                if how.is_some_and(|h| self.smooth(at, h.0)) {
                    pending.0 += goal.0.clamp(m.min_left, m.max_left) - m.left;
                    pending.1 += goal.1.clamp(m.min_top, m.max_top) - m.top;
                }
                self.root_scripted |= moved && at == root;
            }
            if at == root {
                return;
            }
        }
    }

    /// Marca y muestra el destino del fragmento de `url`.
    pub(crate) fn go_to_fragment(&mut self, doc: &Document, raw: &str, now: Instant) {
        let Some(root) = doc.document_element() else { return };
        let target = indicated(doc, raw);
        self.set_target(doc, target);
        self.ui.tab_start = target.or(self.ui.tab_start);
        match target {
            Some(t) => self.reveal_as(doc, t, (Align::Start, Align::Nearest), Some((ScrollBehavior::Auto, now))),
            None if raw.is_empty() || raw.eq_ignore_ascii_case("top") => {
                self.scroll_as(doc, root, (0.0, 0.0), ScrollBehavior::Auto, now);
            }
            None => {}
        }
    }
}

/// El destino es la propia ventana (`navigate` es de la ventana que navega).
fn own_target(target: Option<&str>) -> bool {
    target.is_none_or(|t| t.is_empty() || t.eq_ignore_ascii_case("_self"))
}

/// La parte del documento que nombra un fragmento (HTML, "select the indicated part"): el primer
/// elemento con ese id o el `<a name>`, tambien con el fragmento descodificado. `None`, el
/// principio del documento o nada.
pub(crate) fn indicated(doc: &Document, raw: &str) -> Option<NodeId> {
    if raw.is_empty() {
        return None;
    }
    let by = |id: &str| {
        doc.element_by_id(id).or_else(|| doc.descendants(doc.root()).find(|n| doc.element(*n).is_some_and(|e| e.is_html("a") && e.attr("name") == Some(id))))
    };
    by(raw).or_else(|| by(&sillar_url::percent::percent_decode_str(raw)))
}
