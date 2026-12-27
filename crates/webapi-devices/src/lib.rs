//! Dispositivos del equipo para scripts: `navigator.geolocation` y los mandos de juego
//! (`navigator.getGamepads` y sus eventos), solo en ventanas.
//!
//! Cada API esta en JavaScript (`geolocation.js`, `gamepad.js`), con las primitivas capturadas
//! antes que la pagina, y se instala la primera vez que se toca uno de sus nombres. La pagina solo
//! dice lo que quiere ([`sillar_webapi_host::host::Host::device_send`]): quien puede tenerlo, el
//! permiso y lo que dicen los aparatos son del navegador, cuyas novedades se atienden aqui
//! ([`receive`]) en tareas.
//!
//! Interno de sillar-webapi: la fachada lo engancha y lo registra.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod location;
mod motion;
mod pads;
mod speech;
mod wake_lock;

use sillar_js::{CallInfo, Runtime, Value};
use sillar_webapi_core::bind::{call, get};
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_host::devices::{DeviceEvent, DeviceOp, PadState};
use std::collections::VecDeque;
use std::rc::Rc;

/// Novedades que se atienden por tarea.
const STEPS_PER_TASK: usize = 64;
/// Novedades sin atender como mucho: el navegador ya limita lo que envia.
const MAX_INBOX: usize = 4096;

#[derive(Default)]
struct State {
    inbox: VecDeque<DeviceEvent>,
    /// Hay una tarea encolada que atiende `inbox`.
    queued: bool,
    /// Peticiones sin acabar: el documento no se congela.
    busy: bool,
    /// Frases sin acabar: tampoco.
    speaking: bool,
    /// Se pidio la lista de voces y no ha llegado.
    listing: bool,
    used_synthesis: bool,
    /// Hay una tarea que mira que sensores siguen teniendo quien escuche.
    relisten: bool,
    /// Lo ultimo que se supo de cada puesto de mando.
    pads: [Option<PadState>; 4],
    /// Cuando dijo `getGamepads` por ultima vez que los quiere.
    asked: Option<f64>,
}

fn with<R>(cx: &Cx, f: impl FnOnce(&mut State) -> R) -> R {
    let mut slot = cx.devices.borrow_mut();
    if slot.as_ref().is_none_or(|b| !b.is::<State>()) {
        *slot = Some(Box::new(State::default()));
    }
    let mut fallback = State::default();
    let s = slot.as_mut().and_then(|b| b.downcast_mut::<State>()).unwrap_or(&mut fallback);
    f(s)
}

/// Tiene peticiones sin acabar (la cache de ida y vuelta no lo guarda).
#[doc(hidden)]
pub fn busy(cx: &Cx) -> bool {
    with(cx, |s| s.busy || s.speaking)
}

/// Los nombres globales y lo que se cuelga de `Navigator`, en las ventanas cuyo integrador da
/// acceso a los dispositivos. No evalua ni crea nada hasta que se usan.
#[doc(hidden)]
pub fn install(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    if sillar_webapi_core::worker::is_worker(cx) || !cx.host().devices() {
        return Ok(());
    }
    location::install(cx, rt)?;
    pads::install(cx, rt)?;
    motion::install(cx, rt)?;
    speech::install(cx, rt)?;
    wake_lock::install(cx, rt)
}

/// El documento se oculta: se sueltan sus `WakeLockSentinel`.
#[doc(hidden)]
pub fn release_wake_locks(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    wake_lock::release_all(cx, rt)
}

/// La pagina escucha en la ventana a `ty` (`devicemotion` o `deviceorientation*`).
#[doc(hidden)]
pub fn listen(cx: &Cx, rt: &mut Runtime, ty: &str) -> Res<()> {
    motion::listen(&cx.self_rc(), rt, ty)
}

/// La ventana perdio oyentes: en una tarea (quitar y volver a poner no cambia nada), se sueltan
/// los sensores que ya nadie escucha.
#[doc(hidden)]
pub fn unlisten(cx: &Cx) {
    if cx.page.borrow().ev.tasks.len() >= sillar_webapi_core::limits::MAX_TASKS || with(cx, |s| std::mem::replace(&mut s.relisten, true)) {
        return;
    }
    sillar_webapi_core::eventloop::queue_task(
        cx,
        Box::new(|cx, rt| {
            with(cx, |s| s.relisten = false);
            match cx.me.borrow().upgrade() {
                Some(cx) => motion::relisten(&cx, rt),
                None => Ok(()),
            }
        }),
    );
}

/// `document.createEvent` de los sucesos de movimiento y orientacion.
#[doc(hidden)]
pub fn create_event(cx: &Cx, rt: &mut Runtime, name: &str) -> Res<Option<Value>> {
    motion::create(&cx.self_rc(), rt, name)
}

type Native = fn(&Rc<Cx>, &mut Runtime, &CallInfo) -> Res<Value>;

/// Una API en JavaScript que se carga al usarse: su guion recibe las primitivas y las funciones de
/// fabrica y devuelve un objeto con las interfaces y lo que llama el navegador.
struct Lazy {
    /// Los globales que la cargan.
    names: &'static [&'static str],
    /// Donde se guarda el objeto.
    misc: &'static str,
    script: &'static str,
    url: &'static str,
    natives: &'static [(&'static str, u32, Native)],
}

impl Lazy {
    fn install(&'static self, cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
        let global = rt.global_object();
        for &name in self.names {
            let c = cx.clone();
            rt.define_lazy_property(global, name, false, move |rt, _| {
                let api = load(&c, rt, self)?;
                get(&c, rt, api, name)
            })
            .map_err(|e| cx.jerr(e))?;
        }
        Ok(())
    }
}

/// Evalua el guion (una vez) y devuelve su objeto.
fn load(cx: &Rc<Cx>, rt: &mut Runtime, lazy: &'static Lazy) -> Res<Value> {
    let done = cx.misc(rt, lazy.misc);
    if !done.is_undefined() {
        return Ok(done);
    }
    let init = rt.eval_internal(lazy.script, lazy.url).map_err(|e| cx.jerr(e))?;
    let n = rt.object();
    let keep = rt.root(n);
    for &(name, arity, f) in lazy.natives {
        let c = cx.clone();
        let v = rt.new_function(name, arity, move |rt, call| f(&c, rt, call));
        sillar_webapi_core::bind::define_native(cx, rt, n, name, v, false)?;
    }
    let originals = cx.misc(rt, "originals");
    let originals = call(cx, rt, originals, Value::UNDEFINED, &[])?;
    let api = call(cx, rt, init, Value::UNDEFINED, &[n, originals])?;
    for &name in lazy.names {
        let class = get(cx, rt, api, name)?;
        rt.shape_interface(class).map_err(|e| cx.jerr(e))?;
    }
    cx.set_misc(rt, lazy.misc, api);
    drop(keep);
    Ok(api)
}

/// `this` es el `navigator`.
fn brand_navigator(cx: &Cx, rt: &mut Runtime, this: Value) -> Res<()> {
    let navigator = cx.c().get("Navigator");
    if cx.own_data(rt, this).is_none_or(|(class, _)| class != navigator) {
        return Err(cx.type_error(rt, "Illegal invocation"));
    }
    Ok(())
}

/// Llama a `f` sin argumentos dentro de `ms` milisegundos.
fn timer(cx: &Cx, rt: &mut Runtime, ms: f64, f: Value) -> Res<()> {
    let cb = rt.root(f);
    let args = rt.array(&[]).map_err(|e| cx.jerr(e))?;
    let args = rt.root(args);
    let now = cx.now();
    cx.page.borrow_mut().ev.add_timer(now, now + ms, None, 0, cb, args);
    Ok(())
}

/// Un entero sin signo que eligio el guion, que ya lo convirtio.
fn num(v: Value) -> u32 {
    v.as_number().filter(|n| n.is_finite() && *n >= 0.0 && *n <= f64::from(u32::MAX)).map_or(0, |n| n as u32)
}

fn send(cx: &Cx, op: DeviceOp) {
    cx.with_host(|h, _| h.device_send(op));
}

/// Evento de confianza creado aqui (el guion le pone su prototipo y sus datos).
fn trusted(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let ty = sillar_webapi_core::bind::to_str(cx, rt, call.arg(0))?;
    let (ev, _) = sillar_webapi_core::events::new_trusted_event(cx, rt, "Event", &ty, false, false)?;
    Ok(ev)
}

/// Lanza en `target` un evento de `trusted`: nunca marca de confianza otro.
fn dispatch_on(cx: &Rc<Cx>, rt: &mut Runtime, target: Value, ev: Value) -> Res<Value> {
    sillar_webapi_core::events::dispatch_trusted(cx, rt, target, ev)?;
    Ok(Value::UNDEFINED)
}

/// `dispatch_on` en la ventana.
fn dispatch(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let window = rt.global_object();
    dispatch_on(cx, rt, window, call.arg(0))
}

/// Novedad del navegador.
#[doc(hidden)]
pub fn receive(cx: &Cx, ev: DeviceEvent) {
    with(cx, |s| {
        if s.inbox.len() < MAX_INBOX {
            s.inbox.push_back(ev);
        }
    });
    schedule(cx);
}

/// Encola la tarea que atiende las novedades, si hace falta.
fn schedule(cx: &Cx) {
    let go = with(cx, |s| !s.queued && !s.inbox.is_empty());
    if !go || cx.page.borrow().ev.tasks.len() >= sillar_webapi_core::limits::MAX_TASKS {
        return;
    }
    with(cx, |s| s.queued = true);
    sillar_webapi_core::eventloop::queue_task(cx, Box::new(drain));
}

fn drain(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let r = drain_inner(cx, rt);
    with(cx, |s| s.queued = false);
    schedule(cx);
    r
}

fn drain_inner(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    for _ in 0..STEPS_PER_TASK {
        let Some(ev) = with(cx, |s| s.inbox.pop_front()) else { break };
        let r = match ev {
            DeviceEvent::Pads { pads } => match cx.me.borrow().upgrade() {
                Some(cx) => pads::deliver(&cx, rt, &pads),
                None => Ok(()),
            },
            DeviceEvent::Sensed { kind, available, x, y, z, w } => match cx.me.borrow().upgrade() {
                Some(cx) => motion::deliver(&cx, rt, kind, available.then_some([x, y, z, w])),
                None => Ok(()),
            },
            ev @ (DeviceEvent::Voices { .. } | DeviceEvent::Spoke { .. } | DeviceEvent::SpeechFailed { .. }) => speech::deliver(cx, rt, ev),
            ev => location::deliver(cx, rt, ev),
        };
        settle(cx, rt, r)?;
    }
    Ok(())
}

/// Tras cada novedad: la excepcion (si la hubo) se informa y se vacian las microtareas.
fn settle(cx: &Cx, rt: &mut Runtime, r: Res<()>) -> Res<()> {
    if let Err(e) = r {
        if cx.is_term(e) {
            return Err(e);
        }
        sillar_webapi_core::events::report_exception(cx, rt, e)?;
    }
    if rt.has_pending_microtasks()
        && let Err(e) = rt.run_microtasks()
    {
        let v = cx.jerr(e);
        sillar_webapi_core::events::report_exception(cx, rt, v)?;
    }
    Ok(())
}
