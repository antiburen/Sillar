//! `AudioWorklet`. El JavaScript de los procesadores corre en un hilo y un motor propios por
//! contexto (un worker de otro tipo, ver `sillar-webapi-core`), que ademas calcula el grafo que suena
//! de un `AudioContext`: asi un `process` lento o en bucle solo calla a su contexto. El grafo no
//! llama a nadie: se detiene en cada nodo con procesador (`Graph::step`), se suelta y se llama.
//!
//! En un `OfflineAudioContext` el grafo sigue en el hilo de los scripts y al worklet solo viaja lo
//! que entra en cada procesador; el calculo continua cuando vuelve lo que escribio.
//!
//! Este modulo tiene los dos lados: las primitivas de `audio.js` en la pagina y las de
//! `worklet.js` en el hilo del worklet.

use crate::audio::{Prim, State, state_of, with, with_room};
use crate::bind::{call, list_from, to_num, to_str};
use crate::cx::{Cx, Res};
use crate::live::{self, Device, Live};
use sillar_js::{Rooted, Runtime, Value};
use sillar_webapi_core::worker::{self, Payload};
use sillar_webaudio::{NodeId, QUANTUM, WorkletJob, WorkletParam};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Tiempo de CPU de una llamada a un procesador en tiempo real, como mucho (o el presupuesto por
/// tarea de la pagina, si es menor). Sin conexion no hay tope, como en Chrome.
const MAX_PROCESS: Duration = Duration::from_secs(10);
/// Contextos con worklet por ventana.
const MAX_WORKLETS: usize = 16;
/// Procesadores (nodos) por contexto.
const MAX_PROCESSORS: usize = 1024;
/// Parametros por procesador.
const MAX_PARAMS: usize = 1024;

/// Lo que el hilo del worklet necesita para arrancar.
struct Start {
    /// El grafo que suena, en tiempo real.
    live: Option<Arc<Live>>,
    rate: f32,
    /// Lo calcula a su ritmo; sin hilo de audio (`Host::audio_thread`), cuando la pagina se lo pide.
    threaded: bool,
    limit: Duration,
}

/// De la pagina al worklet.
enum ToWorklet {
    Module {
        n: u32,
        url: String,
        credentials: String,
        /// Lo de una URL `blob:` o `data:`, leido en la pagina.
        local: Option<Option<Vec<u8>>>,
    },
    Construct {
        node: NodeId,
        name: String,
    },
    /// Calcula hasta el instante `now` del reloj de la pagina (sin hilo de audio).
    Drive {
        now: f64,
    },
    /// Sin conexion: el cuanto de un procesador.
    Process(Box<WorkletJob>),
}

/// Lo que dio un procesador en un cuanto.
pub enum Processed {
    Done {
        outputs: Vec<Vec<Vec<f32>>>,
        keep: bool,
    },
    /// Aun no esta construido.
    Silent,
    /// Lanzo una excepcion o se paso de tiempo: no se le vuelve a llamar.
    Failed,
}

/// Del worklet a la pagina.
enum ToPage {
    Registered { name: String, params: Vec<(String, WorkletParam)> },
    Module { n: u32, failed: Option<(String, String)> },
    Processed { node: NodeId, result: Processed },
    Error { node: NodeId, message: String, file: String, line: u32, col: u32 },
    Samples(Vec<f32>),
}

/// El worklet de un contexto, visto desde la pagina.
pub(crate) struct Page {
    pub(crate) id: u32,
    /// La funcion de `audio.js` que recibe lo que manda.
    hook: Rooted,
    processors: usize,
}

// ---- lado de la pagina ----

fn num(v: Value) -> f64 {
    v.as_number().unwrap_or(f64::NAN)
}
fn u(v: Value) -> u32 {
    let n = num(v);
    if n.is_finite() && n >= 0.0 { n.min(f64::from(u32::MAX)) as u32 } else { 0 }
}

/// El `NodeKind` de un `AudioWorkletNode`: `shape` es [canales por salida, parametros en plano
/// (defecto, minimo, maximo, a-rate)].
pub(crate) fn kind(cx: &Cx, rt: &mut Runtime, inputs: Value, outputs: Value, shape: Value) -> Res<sillar_webaudio::NodeKind> {
    let parts = list_from(cx, rt, shape, 2)?;
    let mut lists = [Vec::new(), Vec::new()];
    for (to, v) in lists.iter_mut().zip(parts) {
        for x in list_from(cx, rt, v, 4 * MAX_PARAMS)? {
            to.push(to_num(cx, rt, x)?);
        }
    }
    let [channels, flat] = lists;
    Ok(sillar_webaudio::NodeKind::Worklet {
        inputs: u(inputs),
        outputs: u(outputs),
        channels: channels.into_iter().map(|c| c as u32).collect(),
        params: flat
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| WorkletParam { default: p[0] as f32, min: p[1] as f32, max: p[2] as f32, a_rate: p[3] != 0.0 })
            .collect(),
    })
}

/// Arranca el worklet del contexto `ctx` si no lo tiene. Falso si no se puede.
fn start(cx: &Rc<Cx>, rt: &mut Runtime, st: &RefCell<State>, ctx: u32, hook: Value) -> bool {
    if st.borrow().worklets.contains_key(&ctx) {
        return true;
    }
    if st.borrow().worklets.len() >= MAX_WORKLETS {
        return false;
    }
    let payload = {
        let s = st.borrow();
        let Some(c) = s.ctxs.get(&ctx) else { return false };
        Start {
            live: c.live.as_ref().map(|r| r.sound.clone()),
            rate: c.graph.sample_rate(),
            threaded: c.live.as_ref().is_some_and(|r| r.threaded()),
            limit: cx.wk.task_limit().min(MAX_PROCESS),
        }
    };
    let live = payload.live.clone();
    let hook = rt.root(hook);
    let Some(id) = worker::start_worklet(cx, rt, Box::new(payload)) else { return false };
    if let Some(live) = live {
        live.take_over(worker::worklet_waker(cx, id));
    }
    let mut s = st.borrow_mut();
    if let Some(r) = s.ctxs.get_mut(&ctx).and_then(|c| c.live.as_mut()) {
        r.worklet = Some(id);
    }
    s.worklets.insert(ctx, Page { id, hook, processors: 0 });
    true
}

fn send(cx: &Cx, st: &RefCell<State>, ctx: Value, msg: ToWorklet, items: Vec<worker::Item>) {
    let Some(id) = st.borrow().worklets.get(&u(ctx)).map(|w| w.id) else { return };
    worker::worklet_send(cx, id, Box::new(msg), items);
}

/// El reloj de la pagina llego a `now`: que calcule su worklet (sin hilo de audio).
pub(crate) fn drive(cx: &Cx, id: u32, now: f64) {
    worker::worklet_send(cx, id, Box::new(ToWorklet::Drive { now }), Vec::new());
}

/// Cierra el worklet del contexto `ctx`.
pub(crate) fn stop(cx: &Cx, s: &mut State, ctx: u32) {
    if let Some(w) = s.worklets.remove(&ctx) {
        worker::stop_worklet(cx, w.id);
    }
}

/// Manda al worklet `id` lo que pide el procesador del cuanto detenido.
pub(crate) fn offline_process(cx: &Cx, id: u32, job: WorkletJob) {
    worker::worklet_send(cx, id, Box::new(ToWorklet::Process(Box::new(job))), Vec::new());
}

pub(crate) fn prims() -> Vec<(&'static str, u32, Prim)> {
    vec![
        ("wstart", 2, Box::new(|cx, rt, c, st| Ok(Value::boolean(start(cx, rt, st, u(c.arg(0)), c.arg(1)))))),
        (
            "wmodule",
            4,
            Box::new(|cx, rt, c, st| {
                let (url, credentials) = (to_str(cx, rt, c.arg(2))?, to_str(cx, rt, c.arg(3))?);
                let local = sillar_webapi_core::modules::worklet_local(cx, rt, &url)?;
                send(cx, st, c.arg(0), ToWorklet::Module { n: u(c.arg(1)), url: url.into(), credentials: credentials.into(), local }, Vec::new());
                Ok(Value::UNDEFINED)
            }),
        ),
        (
            // `options` y `port` viajan clonados; el puerto, transferido. Falso si el contexto ya
            // tiene demasiados procesadores. Lo que no se pueda clonar lanza aqui.
            "wconstruct",
            5,
            Box::new(|cx, rt, c, st| {
                let full = st.borrow().worklets.get(&u(c.arg(0))).is_none_or(|w| w.processors >= MAX_PROCESSORS);
                if full {
                    return Ok(Value::FALSE);
                }
                let pair = rt.array(&[c.arg(3), c.arg(4)])?;
                let pair = rt.root(pair);
                let transfer = rt.array(&[c.arg(4)])?;
                let transfer = rt.root(transfer);
                let value = pair.get(rt);
                let items = worker::serialize(cx, rt, value, transfer.get(rt))?;
                let msg = ToWorklet::Construct { node: u(c.arg(1)), name: to_str(cx, rt, c.arg(2))?.into() };
                if let Some(w) = st.borrow_mut().worklets.get_mut(&u(c.arg(0))) {
                    w.processors += 1;
                }
                send(cx, st, c.arg(0), msg, items);
                Ok(Value::TRUE)
            }),
        ),
        (
            // La URL resuelta contra la base del documento; `undefined` si no es valida.
            "wresolve",
            1,
            Box::new(|cx, rt, c, _| {
                let input = to_str(cx, rt, c.arg(0))?;
                match sillar_webapi_core::modules::worklet_url(cx, &input) {
                    Some(url) => Ok(rt.string(&url)?),
                    None => Ok(Value::UNDEFINED),
                }
            }),
        ),
        ("wsecure", 0, Box::new(|cx, _, _, _| Ok(Value::boolean(sillar_webapi_core::page::secure_context(cx))))),
        (
            // El procesador del nodo no se llamara.
            "wfail",
            2,
            Box::new(|_, _, c, st| {
                let node = u(c.arg(1));
                with_room(st, c.arg(0), |x| x.fail_processor(node));
                Ok(Value::UNDEFINED)
            }),
        ),
        (
            // Cuales de los nodos tienen alguna conexion.
            "wired",
            2,
            Box::new(|cx, rt, c, st| {
                let mut ids = Vec::new();
                for v in list_from(cx, rt, c.arg(1), 1 << 16)? {
                    ids.push(u(v));
                }
                let wired = with(st, c.arg(0), |x| x.graph.wired(&ids)).unwrap_or_default();
                let list: Vec<Value> = wired.into_iter().map(Value::boolean).collect();
                Ok(rt.array(&list)?)
            }),
        ),
        (
            "errorevent",
            5,
            Box::new(|cx, rt, c, _| {
                // Un `ErrorEvent` `processorerror` de confianza, creado aqui.
                let (message, file) = (to_str(cx, rt, c.arg(0))?, to_str(cx, rt, c.arg(1))?);
                let (ev, d) = sillar_webapi_core::events::new_trusted_event(cx, rt, "ErrorEvent", "processorerror", false, false)?;
                sillar_webapi_core::events::with_event(cx, d, |e| {
                    e.set_str("message", Some(message.as_str().into()));
                    e.set_str("filename", Some(file.as_str().into()));
                    e.set_num("lineno", num(c.arg(2)));
                    e.set_num("colno", num(c.arg(3)));
                });
                cx.slot_set(rt, ev, "error", Value::NULL)?;
                Ok(ev)
            }),
        ),
        (
            "wstop",
            1,
            Box::new(|cx, _, c, st| {
                stop(cx, &mut st.borrow_mut(), u(c.arg(0)));
                Ok(Value::UNDEFINED)
            }),
        ),
    ]
}

/// Lo que llega del worklet `id` (`None`: su hilo acabo). Se atiende en una tarea, en orden con los
/// mensajes de sus puertos.
#[doc(hidden)] // interno de sillar-webapi
pub fn up(cx: &Cx, id: u32, msg: Option<Payload>) {
    let Some(st) = state_of(cx) else { return };
    if !st.borrow().worklets.values().any(|w| w.id == id) {
        return;
    }
    let st = st.clone();
    let cell = Cell::new(msg);
    sillar_webapi_core::eventloop::queue_task(
        cx,
        Box::new(move |cx, rt| {
            let msg = cell.take().and_then(|m| m.downcast::<ToPage>().ok());
            receive(cx, rt, &st, id, msg.map(|m| *m))
        }),
    );
}

fn receive(cx: &Cx, rt: &mut Runtime, st: &RefCell<State>, id: u32, msg: Option<ToPage>) -> Res<()> {
    let found = st.borrow().worklets.iter().find(|(_, w)| w.id == id).map(|(&ctx, w)| (ctx, w.hook.get(rt)));
    let Some((ctx, hook)) = found else { return Ok(()) };
    let keep = rt.root(hook);
    let n = |x: u32| Value::number(f64::from(x));
    let args: Vec<Value> = match msg {
        // El hilo acabo sin que se le pidiera (se quedo sin memoria): nada espera ya de el.
        None => {
            let mut s = st.borrow_mut();
            s.worklets.remove(&ctx);
            if let Some(c) = s.ctxs.get_mut(&ctx) {
                c.awaiting = false;
            }
            drop(s);
            vec![rt.string("gone")?]
        }
        Some(ToPage::Registered { name, params }) => {
            let flat = rt.array(&[])?;
            let flat = rt.root(flat);
            for (k, (pname, p)) in params.iter().enumerate() {
                let s = rt.string(pname)?;
                let v = [s, Value::number(f64::from(p.default)), Value::number(f64::from(p.min)), Value::number(f64::from(p.max)), Value::boolean(p.a_rate)];
                for (j, v) in v.into_iter().enumerate() {
                    let list = flat.get(rt);
                    rt.define_property(list, &(k * 5 + j).to_string(), v, true).map_err(|e| cx.jerr(e))?;
                }
            }
            let name = rt.string(&name)?;
            let name = rt.root(name);
            vec![rt.string("registered")?, name.get(rt), flat.get(rt), n(params.len() as u32)]
        }
        Some(ToPage::Module { n: request, failed }) => {
            let (ename, emsg) = failed.unwrap_or_default();
            let ename = rt.string(&ename)?;
            let ename = rt.root(ename);
            let emsg = rt.string(&emsg)?;
            let emsg = rt.root(emsg);
            vec![rt.string("module")?, n(request), ename.get(rt), emsg.get(rt)]
        }
        Some(ToPage::Processed { node, result }) => {
            let mut s = st.borrow_mut();
            let Some(c) = s.ctxs.get_mut(&ctx) else { return Ok(()) };
            c.awaiting = false;
            match result {
                Processed::Done { outputs, keep } => c.graph.worklet_done(node, &outputs, keep),
                Processed::Silent => {}
                Processed::Failed => c.graph.worklet_fail(node),
            }
            drop(s);
            vec![rt.string("continue")?]
        }
        Some(ToPage::Error { node, message, file, line, col }) => {
            // Un procesador con error no se vuelve a llamar, tampoco el que no llego a construirse.
            if let Some(c) = st.borrow_mut().ctxs.get_mut(&ctx) {
                c.graph.worklet_fail(node);
            }
            let message = rt.string(&message)?;
            let message = rt.root(message);
            let file = rt.string(&file)?;
            let file = rt.root(file);
            vec![rt.string("error")?, n(node), message.get(rt), file.get(rt), n(line), n(col)]
        }
        Some(ToPage::Samples(samples)) => {
            let out = st.borrow().ctxs.get(&ctx).and_then(|c| c.live.as_ref()).and_then(|r| r.output());
            if let Some(out) = out {
                cx.with_host(|h, _| h.audio_write(out, &samples));
            }
            return Ok(());
        }
    };
    let f = keep.get(rt);
    cx.invoke(rt, f, Value::UNDEFINED, &args)?;
    Ok(())
}

// ---- lado del worklet ----

/// Las funciones que `worklet.js` da a Rust.
struct Hooks {
    create: Rooted,
    run: Rooted,
    drop: Rooted,
}

/// El estado del hilo del worklet (en su `cx.audio`).
#[derive(Default)]
struct Side {
    hooks: Option<Hooks>,
    /// El grafo que suena, en tiempo real.
    live: Option<Arc<Live>>,
    /// Hay una llamada a un procesador en curso.
    running: bool,
    /// Primera trama del cuanto en curso.
    frame: u64,
    rate: f32,
    job: Option<WorkletJob>,
    outputs: Vec<Vec<Vec<f32>>>,
    /// Procesadores fallidos por soltar antes de la proxima llamada.
    gone: Vec<NodeId>,
}

type SideCell = Rc<RefCell<Side>>;

fn side(cx: &Cx) -> Option<SideCell> {
    cx.audio.get().and_then(|b| b.downcast_ref::<SideCell>()).cloned()
}

/// Lo que el global de un worklet necesita de su contexto.
pub struct Scope {
    rate: f32,
    live: Option<Arc<Live>>,
}

/// Pone en el global de un worklet, antes de cualquier modulo, lo que define (`worklet.js`).
pub fn install(cx: &Rc<Cx>, rt: &mut Runtime, scope: Scope) -> Res<()> {
    let st: SideCell = Rc::new(RefCell::new(Side { rate: scope.rate, live: scope.live, ..Side::default() }));
    let _ = cx.audio.set(Box::new(st.clone()));
    let init = rt.eval_internal(include_str!("worklet.js"), "sillar:worklet").map_err(|e| cx.jerr(e))?;
    let init = rt.root(init);
    let n = rt.object();
    let n = rt.root(n);
    for (name, arity, f) in side_prims() {
        let (c, s) = (cx.clone(), st.clone());
        let v = rt.new_function(name, arity, move |rt, call| f(&c, rt, call, &s));
        let o = n.get(rt);
        sillar_webapi_core::bind::define_native(cx, rt, o, name, v, false)?;
    }
    let (f, o) = (init.get(rt), n.get(rt));
    let api = call(cx, rt, f, Value::UNDEFINED, &[o])?;
    let api = rt.root(api);
    let hook = |rt: &mut Runtime, name: &str| -> Res<Rooted> {
        let o = api.get(rt);
        let v = rt.get_property(o, name).map_err(|e| cx.jerr(e))?;
        Ok(rt.root(v))
    };
    let hooks = Hooks { create: hook(rt, "create")?, run: hook(rt, "run")?, drop: hook(rt, "drop")? };
    st.borrow_mut().hooks = Some(hooks);
    Ok(())
}

/// Lo que el bucle del hilo del worklet guarda.
pub struct Thread {
    start: Start,
    /// Instante hasta el que calcular, pedido por la pagina (sin hilo de audio).
    drive: Rc<Cell<Option<f64>>>,
}

impl Thread {
    /// `None` si `payload` no es de este modulo.
    pub fn new(payload: Payload) -> Option<Thread> {
        payload.downcast::<Start>().ok().map(|start| Thread { start: *start, drive: Rc::default() })
    }

    /// Para [`install`].
    pub fn scope(&self) -> Scope {
        Scope { rate: self.start.rate, live: self.start.live.clone() }
    }

    /// Lo que suena un cuanto: el plazo de sus procesadores.
    pub fn quantum(&self) -> Duration {
        Duration::from_secs_f64(QUANTUM as f64 / f64::from(self.start.rate))
    }

    /// Presupuesto de CPU de cada llamada al motor de este hilo.
    pub fn time_budget(&self) -> Option<Duration> {
        self.start.live.is_some().then_some(self.start.limit)
    }

    /// Un mensaje de la pagina, con lo serializado que lo acompana. Va en una tarea, en orden con
    /// los mensajes de los puertos.
    pub fn message(&self, cx: &Cx, payload: Payload, items: Vec<worker::Item>) {
        let Ok(msg) = payload.downcast::<ToWorklet>() else { return };
        let drive = self.drive.clone();
        let cell = RefCell::new(Some((*msg, items)));
        sillar_webapi_core::eventloop::queue_task(
            cx,
            Box::new(move |cx, rt| {
                let Some((msg, items)) = cell.borrow_mut().take() else { return Ok(()) };
                match msg {
                    ToWorklet::Module { n, url, credentials, local } => {
                        let local = local.as_ref().map(|l| l.as_deref());
                        sillar_webapi_core::modules::start_worklet_module(cx, rt, &url, &credentials, local, n)
                    }
                    ToWorklet::Construct { node, name } => construct(cx, rt, node, &name, items)?,
                    ToWorklet::Drive { now } => drive.set(Some(now)),
                    ToWorklet::Process(job) => {
                        let node = job.node;
                        let result = process(cx, rt, *job);
                        worker::worklet_up(cx, Box::new(ToPage::Processed { node, result }));
                    }
                }
                Ok(())
            }),
        );
    }

    /// Calcula lo que toque del grafo que suena, llamando a cada procesador con `run` (una tarea
    /// por llamada). Devuelve cuanto puede dormir el hilo, si hay que volver a mirar, y lo que hay
    /// que mandar a la pagina (las muestras, sin hilo de audio).
    pub fn render(&self, run: &mut dyn FnMut(WorkletJob) -> Option<Processed>) -> (Option<Duration>, Option<Payload>) {
        let Some(live) = self.start.live.as_ref() else { return (None, None) };
        let began = Instant::now();
        if !self.start.threaded {
            let Some(now) = self.drive.take() else { return (None, None) };
            let mut sink = Sink::default();
            live.drive_with(now, &mut sink, run);
            let samples = (!sink.0.is_empty()).then(|| Box::new(ToPage::Samples(sink.0)) as Payload);
            return (None, samples);
        }
        // Como mucho cuatro quintos de un nucleo: duerme al menos la cuarta parte de lo que tardo.
        (live.tick_with(run).then(|| live::TICK.max(began.elapsed() / 4)), None)
    }
}

/// Las muestras de un calculo sin hilo de audio, que la pagina entrega a su salida.
#[derive(Default)]
struct Sink(Vec<f32>);

impl Device for Sink {
    fn write(&mut self, samples: &[f32]) -> usize {
        self.0.extend_from_slice(samples);
        samples.len()
    }
    fn position(&mut self) -> Option<f64> {
        None
    }
}

/// Informa de una excepcion de un procesador: a la consola y como `processorerror` de su nodo.
fn report(cx: &Cx, node: NodeId, message: String, file: String, line: u32, col: u32) {
    cx.console(crate::host::ConsoleLevel::Error, &message);
    worker::worklet_up(cx, Box::new(ToPage::Error { node, message, file, line, col }));
}

fn thrown(cx: &Cx, rt: &mut Runtime, node: NodeId, v: Value) {
    let (message, file, line, col) = sillar_webapi_core::events::describe(cx, rt, v);
    let message = if message.starts_with("Uncaught") { message } else { format!("Uncaught {message}") };
    report(cx, node, message, file, line, col);
}

/// Construye el procesador del nodo `node` con lo que mando la pagina: [opciones, puerto].
fn construct(cx: &Cx, rt: &mut Runtime, node: NodeId, name: &str, items: Vec<worker::Item>) -> Res<()> {
    let Some(st) = side(cx) else { return Ok(()) };
    let got = worker::deserialize_ports(cx, rt, items);
    let value = match got {
        Ok((v, _)) => v,
        Err(e) if cx.is_term(e) => return Err(e),
        Err(e) => {
            thrown(cx, rt, node, e);
            return Ok(());
        }
    };
    let value = rt.root(value);
    let pair = value.get(rt);
    let options = rt.get_index(pair, 0).map_err(|e| cx.jerr(e))?;
    let options = rt.root(options);
    let pair = value.get(rt);
    let port = rt.get_index(pair, 1).map_err(|e| cx.jerr(e))?;
    let port = rt.root(port);
    let name = rt.string(name)?;
    let name = rt.root(name);
    let Some(create) = st.borrow().hooks.as_ref().map(|h| h.create.get(rt)) else { return Ok(()) };
    let args = [Value::number(f64::from(node)), name.get(rt), options.get(rt), port.get(rt)];
    match rt.call_raw(create, Value::UNDEFINED, &args) {
        Ok(_) => Ok(()),
        Err(e) if cx.is_term(e) => {
            cx.terminated.set(true);
            report(cx, node, "An AudioWorkletProcessor constructor exceeded the time limit.".into(), String::new(), 0, 0);
            Err(e)
        }
        Err(e) => {
            thrown(cx, rt, node, e);
            Ok(())
        }
    }
}

/// Llama al procesador con lo de un cuanto.
pub fn process(cx: &Cx, rt: &mut Runtime, job: WorkletJob) -> Processed {
    let Some(st) = side(cx) else { return Processed::Silent };
    let node = job.node;
    let gone = std::mem::take(&mut st.borrow_mut().gone);
    for id in gone {
        let f = st.borrow().hooks.as_ref().map(|h| h.drop.get(rt));
        if let Some(f) = f {
            let _ = rt.call_raw(f, Value::UNDEFINED, &[Value::number(f64::from(id))]);
        }
    }
    let run = {
        let mut s = st.borrow_mut();
        s.frame = job.frame;
        s.outputs = job.outputs.iter().map(|&n| vec![vec![0.0; QUANTUM]; n]).collect();
        s.job = Some(job);
        s.hooks.as_ref().map(|h| h.run.get(rt))
    };
    let Some(run) = run else { return Processed::Silent };
    st.borrow_mut().running = true;
    let r = rt.call_raw(run, Value::UNDEFINED, &[Value::number(f64::from(node))]);
    // Sin conexion, entre cuantos (los mensajes de los puertos) `currentFrame` es ya el del
    // siguiente, como en Chrome.
    let mut s = st.borrow_mut();
    s.running = false;
    s.frame += QUANTUM as u64;
    drop(s);
    let outputs = std::mem::take(&mut st.borrow_mut().outputs);
    match r {
        Ok(v) => match v.as_number() {
            Some(x) if x >= 1.0 => Processed::Done { outputs, keep: x < 2.0 },
            _ => Processed::Silent,
        },
        Err(e) => {
            st.borrow_mut().gone.push(node);
            if !cx.is_term(e) {
                thrown(cx, rt, node, e);
            } else if !worker::closing(cx) {
                // Lo corto el presupuesto: se avisa y la interrupcion se gasta aqui.
                cx.terminated.set(true);
                report(cx, node, "An AudioWorkletProcessor exceeded the time limit and was stopped.".into(), String::new(), 0, 0);
            }
            Processed::Failed
        }
    }
}

/// Los `addModule` que ya tienen su grafo: se ejecutan y la pagina sabe como acabaron.
pub fn modules(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    for (n, failed) in sillar_webapi_core::modules::run_worklet_modules(cx, rt)? {
        worker::worklet_up(cx, Box::new(ToPage::Module { n, failed }));
    }
    Ok(())
}

type SidePrim = Box<dyn Fn(&Rc<Cx>, &mut Runtime, &sillar_js::CallInfo, &RefCell<Side>) -> Res<Value>>;

/// Copia `data` en el `Float32Array` `v`.
fn fill(rt: &mut Runtime, v: Value, data: &[f32]) {
    if let Some(b) = rt.buffer_bytes_mut(v) {
        for (d, x) in b.as_chunks_mut::<4>().0.iter_mut().zip(data) {
            *d = x.to_le_bytes();
        }
    }
}

fn side_prims() -> Vec<(&'static str, u32, SidePrim)> {
    vec![
        ("rate", 0, Box::new(|_, _, _, st| Ok(Value::number(f64::from(st.borrow().rate))))),
        (
            // Fuera de una llamada a un procesador, el del contexto que suena, haya o no quien se llame.
            "frame",
            0,
            Box::new(|_, _, _, st| {
                let s = st.borrow();
                let frame = match &s.live {
                    Some(live) if !s.running => live.frame(),
                    _ => s.frame,
                };
                Ok(Value::number(frame as f64))
            }),
        ),
        (
            "dom",
            2,
            Box::new(|cx, rt, c, _| {
                let (name, message) = (to_str(cx, rt, c.arg(0))?, to_str(cx, rt, c.arg(1))?);
                // Se devuelve en vez de lanzarse: lo lanza quien lo pide.
                Ok(sillar_webapi_core::exc::dom_err(cx, rt, &name, &message))
            }),
        ),
        (
            "register",
            3,
            Box::new(|cx, rt, c, _| {
                let name = to_str(cx, rt, c.arg(0))?;
                let flat = c.arg(1);
                let count = (u(c.arg(2)) as usize / 5).min(MAX_PARAMS);
                let mut params = Vec::with_capacity(count);
                for k in 0..count {
                    let mut at = |j: usize| -> Res<Value> { rt.get_index(flat, (k * 5 + j) as u32).map_err(|e| cx.jerr(e)) };
                    let (pname, d, min, max, a) = (at(0)?, at(1)?, at(2)?, at(3)?, at(4)?);
                    let p = WorkletParam { default: num(d) as f32, min: num(min) as f32, max: num(max) as f32, a_rate: a == Value::TRUE };
                    params.push((to_str(cx, rt, pname)?.into(), p));
                }
                worker::worklet_up(cx, Box::new(ToPage::Registered { name: name.into(), params }));
                Ok(Value::UNDEFINED)
            }),
        ),
        (
            "layout",
            1,
            Box::new(|_, rt, c, st| {
                // [entradas, canales..., salidas, canales..., parametros, tramas...].
                let s = st.borrow();
                let Some(job) = &s.job else { return Ok(Value::number(0.0)) };
                let mut list: Vec<i32> = Vec::new();
                list.push(job.inputs.len() as i32);
                list.extend(job.inputs.iter().map(|i| i.len() as i32));
                list.push(job.outputs.len() as i32);
                list.extend(job.outputs.iter().map(|&n| n as i32));
                list.push(job.params.len() as i32);
                list.extend(job.params.iter().map(|p| p.len() as i32));
                if let Some(b) = rt.buffer_bytes_mut(c.arg(0)) {
                    for (d, x) in b.as_chunks_mut::<4>().0.iter_mut().zip(&list) {
                        *d = x.to_le_bytes();
                    }
                }
                Ok(Value::number(list.len() as f64))
            }),
        ),
        (
            // Copia lo que entra y los parametros en los arrays, y deja las salidas a cero.
            "load",
            2,
            Box::new(|cx, rt, c, st| {
                let s = st.borrow();
                let Some(job) = &s.job else { return Ok(Value::UNDEFINED) };
                let flat = c.arg(0);
                let data = job.inputs.iter().flatten().chain(&job.params);
                for (k, d) in data.enumerate() {
                    let a = rt.get_index(flat, k as u32).map_err(|e| cx.jerr(e))?;
                    fill(rt, a, d);
                }
                let outs = c.arg(1);
                let n: usize = job.outputs.iter().sum();
                for k in 0..n {
                    let a = rt.get_index(outs, k as u32).map_err(|e| cx.jerr(e))?;
                    fill(rt, a, &[0.0; QUANTUM]);
                }
                Ok(Value::UNDEFINED)
            }),
        ),
        (
            "store",
            1,
            Box::new(|cx, rt, c, st| {
                let flat = c.arg(0);
                let mut s = st.borrow_mut();
                for (k, out) in s.outputs.iter_mut().flatten().enumerate() {
                    let a = rt.get_index(flat, k as u32).map_err(|e| cx.jerr(e))?;
                    if let Some(b) = rt.buffer_bytes(a) {
                        for (d, x) in out.iter_mut().zip(b.as_chunks::<4>().0) {
                            *d = f32::from_le_bytes(*x);
                        }
                    }
                }
                Ok(Value::UNDEFINED)
            }),
        ),
    ]
}
