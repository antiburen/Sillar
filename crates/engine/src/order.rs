//! El orden de lo que piden los documentos de un agente.
//!
//! Cada documento apunta en su propia cola lo que sus scripts piden, y la cola se atiende cuando
//! le toca a su pagina. Con un solo runtime, el codigo de un documento llama al de otro: atendida
//! cada cola por su lado, lo del segundo salia despues de lo que el primero pidio mas tarde, y
//! hasta despues de la respuesta a ello. Aqui, cuando pide algo un documento distinto del ultimo
//! que pidio, lo que este tenia pendiente se aparta a una lista comun del agente, en su turno; el
//! integrador la atiende al acabar lo que estuviera atendiendo. Un documento solo no paga nada.

use crate::clipboard::ClipboardOp;
use crate::host::ConsoleLevel;
use crate::script::{Outgoing, Queue};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

/// Lo que un documento del agente pidio antes de que otro pidiera algo, o lo que quedaba al acabar
/// el turno. Se atiende con [`crate::Page::serve_emitted`].
pub struct Emitted {
    page: u32,
    /// La cola de su documento, que dice si sigue siendo el de la pagina.
    pub(crate) from: Rc<RefCell<Queue>>,
    pub(crate) what: Held,
}

/// Lo apartado. Casi siempre son solo mensajes o solo la consola, y alternando de documento en
/// documento hay uno en cada turno: no se guarda ni se atiende para cada uno una cola entera.
pub(crate) enum Held {
    Messages(Vec<Outgoing>),
    Console(Vec<(ConsoleLevel, String, String, u32)>, u32),
    Other(Box<Queue>),
}

impl Emitted {
    /// La pagina del documento que lo pidio.
    pub fn page(&self) -> u32 {
        self.page
    }

    /// Atenderlo puede ejecutar codigo del documento: hay que prestarle el runtime. Mandar mensajes
    /// no, que es lo que se alterna en un bucle.
    pub fn needs_agent(&self) -> bool {
        match &self.what {
            Held::Messages(m) => m.iter().any(|m| matches!(m, Outgoing::Focus(_))),
            Held::Console(..) => false,
            Held::Other(_) => true,
        }
    }
}

/// Cuanto lleva apartado el agente en este turno de lo que tiene tope por cola: se cuenta como si
/// siguiera en ella, o alternar de documento en documento no tendria tope.
macro_rules! used {
    ($($field:ident),*) => {
        #[derive(Clone, Copy, Default)]
        pub(crate) struct Used {
            $(pub $field: usize,)*
            pub clipboard_bytes: usize,
        }

        impl Used {
            fn add(&mut self, q: &Queue) {
                $(self.$field += q.$field.len();)*
                self.clipboard_bytes += q.clipboard.iter().map(ClipboardOp::bytes).sum::<usize>();
            }
        }
    };
}
used! {
    console, fetches, aborts, ws, navigations, blank_navigations, window_navs, history, history_commands, go, stops,
    devices, credentials, capture, fullscreen, pointer_lock, frames_removed, frame_exits, clipboard
}

#[derive(Default)]
struct State {
    used: Used,
    /// El ultimo documento que pidio algo: (pagina, su cola).
    last: Option<(u32, Rc<RefCell<Queue>>)>,
    held: VecDeque<Emitted>,
}

impl State {
    fn set_aside(&mut self, page: u32, q: Rc<RefCell<Queue>>) {
        let what = q
            .try_borrow_mut()
            .ok()
            .and_then(|mut q| {
                self.used.add(&q);
                q.take_emitted()
            })
            .map(|mut out| {
                let messages = std::mem::take(&mut out.messages);
                let (console, dropped) = (std::mem::take(&mut out.console), std::mem::take(&mut out.console_dropped));
                if out.is_idle() && console.is_empty() && dropped == 0 {
                    return Held::Messages(messages);
                }
                if out.is_idle() && messages.is_empty() {
                    return Held::Console(console, dropped);
                }
                (out.messages, out.console, out.console_dropped) = (messages, console, dropped);
                Held::Other(Box::new(out))
            });
        if let Some(what) = what {
            self.held.push_back(Emitted { page, from: q, what });
        }
    }
}

/// La lista comun de un agente. Las copias son la misma lista.
#[derive(Clone, Default)]
pub struct AgentOrder(Rc<RefCell<State>>);

impl AgentOrder {
    /// `window.stop()` del documento de la cola `q`: tampoco sale lo que ya estaba apartado.
    pub(crate) fn stop(&self, q: &Rc<RefCell<Queue>>) {
        let held = &mut self.0.borrow_mut().held;
        held.iter_mut().filter(|h| Rc::ptr_eq(&h.from, q)).for_each(|h| {
            if let Held::Other(out) = &mut h.what {
                out.drop_navigations()
            }
        });
    }

    /// El documento de `page`, con la cola `q`, va a pedir algo. Devuelve lo que ya cuenta para los
    /// topes de este turno.
    pub(crate) fn turn(&self, page: u32, q: &Rc<RefCell<Queue>>) -> Used {
        let mut s = self.0.borrow_mut();
        if !s.last.as_ref().is_some_and(|(_, last)| Rc::ptr_eq(last, q))
            && let Some((page, last)) = s.last.replace((page, q.clone()))
        {
            s.set_aside(page, last);
        }
        s.used
    }

    /// Hay algo apartado: las colas no se atienden hasta que salga.
    pub(crate) fn waiting(&self) -> bool {
        !self.0.borrow().held.is_empty()
    }

    /// Al acabar de atender algo de `current`: lo que falta por atender, en el orden en que se
    /// pidio. Vacio si solo pidio `current`, cuya cola ya se atiende como siempre.
    pub fn take(&self, current: u32) -> VecDeque<Emitted> {
        let mut s = self.0.borrow_mut();
        if let Some((page, last)) = s.last.take()
            && (page != current || !s.held.is_empty())
        {
            s.set_aside(page, last);
        }
        s.used = Used::default();
        std::mem::take(&mut s.held)
    }
}

/// Lo que un documento sabe de su agente: la lista comun y su pagina en el.
pub(crate) type Seat = Rc<RefCell<Option<(AgentOrder, u32)>>>;

impl Queue {
    pub(crate) fn drop_navigations(&mut self) {
        self.navigations.clear();
        self.blank_navigations.clear();
        self.navigations_first = None;
        self.submitted.clear();
        self.reload = false;
    }

    /// Saca lo que va al navegador (o a otro) y deja lo que es del propio motor. `None` si no hay.
    pub(crate) fn take_emitted(&mut self) -> Option<Queue> {
        use std::mem::take;
        let out = Queue {
            console: take(&mut self.console),
            console_dropped: take(&mut self.console_dropped),
            fetches: take(&mut self.fetches),
            aborts: take(&mut self.aborts),
            reads: take(&mut self.reads),
            ws: take(&mut self.ws),
            navigations: take(&mut self.navigations),
            blank_navigations: take(&mut self.blank_navigations),
            navigations_first: take(&mut self.navigations_first),
            reload: take(&mut self.reload),
            history: take(&mut self.history),
            history_titles: take(&mut self.history_titles),
            history_commands: take(&mut self.history_commands),
            stops: take(&mut self.stops),
            go: take(&mut self.go),
            messages: take(&mut self.messages),
            idb: take(&mut self.idb),
            cache: take(&mut self.cache),
            coord: take(&mut self.coord),
            credentials: take(&mut self.credentials),
            capture: take(&mut self.capture),
            devices: take(&mut self.devices),
            codecs: take(&mut self.codecs),
            window_navs: take(&mut self.window_navs),
            title: take(&mut self.title),
            fullscreen: take(&mut self.fullscreen),
            frame_exits: take(&mut self.frame_exits),
            frames_removed: take(&mut self.frames_removed),
            pointer_lock: take(&mut self.pointer_lock),
            clipboard: take(&mut self.clipboard),
            ..Queue::default()
        };
        (!out.is_idle()).then_some(out)
    }
}
