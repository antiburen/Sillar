//! `AudioWorklet`: el modulo corre en el hilo de su contexto, el sonido pasa por sus procesadores,
//! los errores llegan como en Chrome 159 y ni un bucle infinito ni un documento que se va dejan
//! nada atras. Nada suena: la salida es un sumidero nulo.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const GAIN: &str = "
class Gain extends AudioWorkletProcessor {
  static get parameterDescriptors() { return [{ name: 'g', defaultValue: 1, minValue: 0, maxValue: 4 }]; }
  constructor(options) {
    super();
    this.port.onmessage = e => this.port.postMessage([e.data, options.processorOptions.a, options.numberOfInputs, options.numberOfOutputs, options.parameterData.g, currentFrame % 128, sampleRate, renderQuantumSize].join());
  }
  process(inputs, outputs, parameters) {
    const i = inputs[0], o = outputs[0], g = parameters.g;
    for (let c = 0; c < o.length; c++) for (let k = 0; k < 128; k++) o[c][k] = (i[c] ? i[c][k] : 0) * g[g.length === 1 ? 0 : k];
    return true;
  }
}
registerProcessor('gain', Gain);
";

/// Cuenta sus llamadas y avisa cada veinte.
const TICK: &str = "
registerProcessor('tick', class extends AudioWorkletProcessor {
  constructor() { super(); this.n = 0; }
  process() { if (++this.n % 20 === 0) this.port.postMessage(this.n); return true; }
});
";

type Net = HashMap<&'static str, String>;

fn net() -> Net {
    let mut net = Net::new();
    net.insert("gain.js", GAIN.into());
    net.insert("tick.js", TICK.into());
    net
}

/// Atiende la red y las tareas, adelantando el reloj, hasta que `done` (JS) sea cierto. Las rutas
/// `lento` no responden y las que no estan fallan. El plazo solo corta un cuelgue.
fn until(w: &mut Window, sh: &Shared, net: &Net, served: &mut usize, done: &str) {
    let end = Instant::now() + Duration::from_secs(180);
    loop {
        w.run_tasks(1000);
        let requests: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow()[*served..].to_vec();
        *served += requests.len();
        for (id, r) in requests {
            let name = r.url.rsplit('/').next().unwrap_or("");
            match net.get(name) {
                Some(body) => {
                    let head = ResponseHead {
                        url: r.url.clone(),
                        status: 200,
                        status_text: "OK".into(),
                        headers: vec![("Content-Type".into(), "text/javascript".into())],
                        response_type: "basic".into(),
                        redirected: false,
                    };
                    w.fetch_response(id, &head);
                    w.fetch_data(id, body.as_bytes());
                    w.fetch_finished(id, true);
                }
                None if name == "lento" => {}
                None => w.fetch_finished(id, false),
            }
        }
        if js(w, done) == "true" {
            return;
        }
        assert!(Instant::now() < end, "no se cumplio {done}; consola: {:?}", sh.console.borrow());
        sh.now.set(sh.now.get() + 2.0);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn click(w: &mut Window) {
    let root = w.document().root();
    let ev = TrustedEvent::Mouse { kind: "click".into(), data: MouseData { client_x: 1.0, client_y: 1.0, detail: 1, ..Default::default() } };
    w.dispatch_event(Some(root), ev);
}

#[test]
fn offline_sound_goes_through_the_processor() {
    let (mut w, sh) = window();
    let mut served = 0;
    js(
        &mut w,
        "var fin = null, reply = null, node; (async () => {
           const c = new OfflineAudioContext(1, 512, 48000);
           await c.audioWorklet.addModule('gain.js');
           const s = c.createConstantSource(); s.offset.value = 0.5; s.start();
           node = new AudioWorkletNode(c, 'gain', { parameterData: { g: 0.5, otro: 1 }, processorOptions: { a: 7 } });
           s.connect(node).connect(c.destination);
           node.port.onmessage = e => { reply = e.data; };
           node.port.postMessage('hola');
           const b = await c.startRendering(), d = b.getChannelData(0);
           const p = node.parameters;
           fin = [d.every(x => x === 0.25), p.size, p.has('g'), [...p.keys()].join(), p.get('g').value, p.get('g').maxValue,
             [...p].length, node.numberOfInputs, node.numberOfOutputs, node.channelCountMode, node.context === c].join();
         })().catch(e => { fin = 'error ' + e; }); 0",
    );
    until(&mut w, &sh, &net(), &mut served, "fin !== null && reply !== null");
    assert_eq!(js(&mut w, "fin"), "true,1,true,g,0.5,4,1,1,1,max,true");
    assert_eq!(js(&mut w, "reply"), "hola,7,1,1,0.5,0,48000,128");
    // Acabado el calculo, su hilo se cierra.
    until(&mut w, &sh, &net(), &mut served, "true");
    let end = Instant::now() + Duration::from_secs(60);
    while w.worker_threads() > 0 {
        assert!(Instant::now() < end);
        w.run_tasks(100);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_running_context_goes_through_the_processor() {
    for threaded in [false, true] {
        let (mut w, sh) = window();
        sh.audio_sink.set(true);
        sh.audio_threaded.set(threaded);
        click(&mut w);
        let mut served = 0;
        js(
            &mut w,
            "var c = new AudioContext(), a = c.createAnalyser(), d = new Float32Array(a.fftSize), up = false;
             c.audioWorklet.addModule('gain.js').then(() => {
               const s = c.createConstantSource(); s.offset.value = 0.5; s.start();
               const node = new AudioWorkletNode(c, 'gain', { parameterData: { g: 0.5 } });
               s.connect(node).connect(a).connect(c.destination);
               up = true;
             }); 0",
        );
        until(&mut w, &sh, &net(), &mut served, "up && (a.getFloatTimeDomainData(d), d.some(x => x === 0.25))");
        if !threaded {
            // Sin hilo de audio, las muestras las entrega la pagina a su salida.
            until(&mut w, &sh, &net(), &mut served, "c.currentTime > 0.2");
            // El analizador lee el grafo en cuanto el hilo del worklet lo calcula; las muestras
            // llegan a la salida despues, en una tarea de la pagina: se espera a que lleguen.
            let end = Instant::now() + Duration::from_secs(180);
            while sh.audio_peak.get() < 0.25 {
                assert!(Instant::now() < end, "no llega a la salida: {}", sh.audio_peak.get());
                sh.now.set(sh.now.get() + 2.0);
                until(&mut w, &sh, &net(), &mut served, "(a.getFloatTimeDomainData(d), true)");
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(sh.audio_peak.get(), 0.25);
        }
        // El reloj sigue y, al cerrar, el hilo acaba y lo pendiente falla.
        js(&mut w, "var at = c.currentTime; 0");
        until(&mut w, &sh, &net(), &mut served, "c.currentTime > at + 0.05");
        js(
            &mut w,
            "var late = [], m = u => c.audioWorklet.addModule(u).then(() => late.push('ok'), e => late.push(e.name)); m('lento'); c.close(); m('gain.js'); 0",
        );
        until(&mut w, &sh, &net(), &mut served, "late.length === 2");
        assert_eq!(js(&mut w, "late.join()"), "AbortError,AbortError");
        let end = Instant::now() + Duration::from_secs(60);
        while w.worker_threads() > 0 {
            assert!(Instant::now() < end, "el hilo sigue");
            w.run_tasks(100);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// Lo que hace un sintetizador o una grabadora: parametros automatizados (a-rate y k-rate),
/// bufers transferidos a la pagina, el reloj cuanto a cuanto y un modulo de WebAssembly que llega
/// en las opciones.
#[test]
fn parameters_transfers_and_the_clock_work_inside_process() {
    let (mut w, sh) = window();
    let mut served = 0;
    let mut files = net();
    files.insert(
        "graba.js",
        "registerProcessor('graba', class extends AudioWorkletProcessor {
           static get parameterDescriptors() { return [{ name: 'a' }, { name: 'k', defaultValue: 2, automationRate: 'k-rate' }]; }
           constructor(o) { super(); this.f = new WebAssembly.Instance(o.processorOptions.module).exports.f; this.frames = []; }
           process(inputs, outputs, p) {
             const copy = inputs[0][0].slice();
             this.frames.push(currentFrame);
             this.port.postMessage({ copy, frames: this.frames.join(), a: [p.a.length, p.a[0], p.a[127]].join(), k: [p.k.length, p.k[0]].join(), f: this.f(), frozen: Object.isFrozen(inputs) && Object.isFrozen(outputs[0]) && Object.isFrozen(p) }, [copy.buffer]);
             return true;
           }
         });"
            .into(),
    );
    js(
        &mut w,
        "var got = [], fin = false; (async () => {
           const c = new OfflineAudioContext(1, 384, 48000);
           await c.audioWorklet.addModule('graba.js');
           const module = new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0,1,5,1,96,0,1,127,3,2,1,0,7,5,1,1,102,0,0,10,6,1,4,0,65,42,11]));
           const s = c.createConstantSource(); s.offset.value = 0.25; s.start();
           const n = new AudioWorkletNode(c, 'graba', { numberOfOutputs: 1, processorOptions: { module } });
           const a = n.parameters.get('a');
           a.setValueAtTime(0, 0); a.linearRampToValueAtTime(1, 384 / 48000);
           n.port.onmessage = e => got.push(e.data);
           s.connect(n).connect(c.destination);
           await c.startRendering(); fin = true;
         })().catch(e => { fin = 'error ' + e; }); 0",
    );
    until(&mut w, &sh, &files, &mut served, "fin !== false && (got.length === 3 || fin !== true)");
    assert_eq!(js(&mut w, "fin"), "true");
    assert_eq!(
        js(&mut w, "got.map(m => [m.copy.length, m.copy[127], m.f, m.frozen, m.k].join()).join('|')"),
        "128,0.25,42,true,1,2|128,0.25,42,true,1,2|128,0.25,42,true,1,2"
    );
    assert_eq!(js(&mut w, "got[2].frames"), "0,128,256");
    // La rampa: 128 valores por cuanto, de un tercio en un tercio.
    assert_eq!(js(&mut w, "got.map(m => m.a.split(',').map(x => Math.round(x * 384)).join()).join('|')"), "49152,0,127|49152,128,255|49152,256,383");
}

#[test]
fn add_module_and_the_node_constructor_fail_like_chrome() {
    let (mut w, sh) = window();
    let mut served = 0;
    let mut files = net();
    files.insert("sintaxis.js", "let = ;".into());
    files.insert("desnudo.js", "import 'algo';".into());
    files.insert("lanza.js", "throw new Error('al evaluar');".into());
    files.insert(
        "registro.js",
        "const out = [];
         const t = f => { try { f(); out.push('ok'); } catch (e) { out.push(e.name); } };
         class P extends AudioWorkletProcessor { process() {} }
         t(() => registerProcessor('p', P));
         t(() => registerProcessor('p', P));
         t(() => registerProcessor('', P));
         t(() => registerProcessor('q', 5));
         t(() => registerProcessor('q', () => 0));
         t(() => registerProcessor('q'));
         t(() => registerProcessor('q', class { static get parameterDescriptors() { return [{ name: 'a' }, { name: 'a' }]; } }));
         t(() => registerProcessor('q', class { static get parameterDescriptors() { return [{ name: 'a', defaultValue: 2, maxValue: 1 }]; } }));
         t(() => registerProcessor('q', class { static get parameterDescriptors() { return [{ name: 'a', automationRate: 'x' }]; } }));
         t(() => new AudioWorkletProcessor());
         registerProcessor('informe', class extends AudioWorkletProcessor {
           constructor() { super(); this.port.postMessage(out.join()); }
           process() {}
         });"
        .into(),
    );
    js(
        &mut w,
        "var fin = null, informe = null; (async () => {
           const out = [];
           const t = async f => { try { await f(); out.push('ok'); } catch (e) { out.push(e.name); } };
           const c = new OfflineAudioContext(1, 128, 48000), m = u => c.audioWorklet.addModule(u);
           await t(() => new AudioWorkletNode(c, 'p'));
           await t(() => m('no-existe.js'));
           await t(() => m('sintaxis.js'));
           await t(() => m('desnudo.js'));
           await t(() => m('http://['));
           await t(() => m('gain.js'));
           await t(() => m('lanza.js'));
           await t(() => m('registro.js'));
           await t(() => c.audioWorklet.addModule('gain.js', { credentials: 'x' }));
           await t(() => new AudioWorkletNode(c, 'zz'));
           const n = o => () => new AudioWorkletNode(c, 'p', o);
           await t(n({ numberOfInputs: 0, numberOfOutputs: 0 }));
           await t(n({ outputChannelCount: [1, 1] }));
           await t(n({ outputChannelCount: [0] }));
           await t(n({ processorOptions: 5 }));
           await t(n({ processorOptions: { f() {} } }));
           await t(n());
           new AudioWorkletNode(c, 'informe').port.onmessage = e => { informe = e.data; };
           fin = out.join();
         })().catch(e => { fin = 'error ' + e; }); 0",
    );
    until(&mut w, &sh, &files, &mut served, "fin !== null && informe !== null");
    assert_eq!(
        js(&mut w, "fin"),
        "InvalidStateError,AbortError,SyntaxError,TypeError,SyntaxError,ok,ok,ok,TypeError,InvalidStateError,NotSupportedError,IndexSizeError,NotSupportedError,TypeError,DataCloneError,ok"
    );
    assert_eq!(
        js(&mut w, "informe"),
        "ok,NotSupportedError,NotSupportedError,TypeError,TypeError,TypeError,NotSupportedError,InvalidStateError,TypeError,TypeError"
    );
    assert!(sh.console.borrow().iter().any(|m| m.1.contains("al evaluar")), "{:?}", sh.console.borrow());
}

/// El global de un worklet es una lista cerrada: nada de la pagina, de la red ni del navegador.
#[test]
fn the_worklet_global_is_closed() {
    let (mut w, sh) = window();
    let mut served = 0;
    let mut files = net();
    files.insert(
        "mira.js",
        "registerProcessor('mira', class extends AudioWorkletProcessor {
           constructor() {
             super();
             const hidden = ['window', 'self', 'document', 'location', 'navigator', 'fetch', 'XMLHttpRequest', 'WebSocket', 'setTimeout', 'setInterval',
               'queueMicrotask', 'importScripts', 'postMessage', 'performance', 'crypto', 'indexedDB', 'caches', 'Worker', 'SharedWorker',
               'MessageChannel', 'BroadcastChannel', 'TextDecoder', 'URL', 'atob', 'structuredClone', 'close'];
             const there = hidden.filter(n => n in globalThis);
             // Lo que no es del lenguaje.
             const es = ('AggregateError Array ArrayBuffer AsyncDisposableStack Atomics BigInt BigInt64Array BigUint64Array Boolean DataView Date DisposableStack Error EvalError FinalizationRegistry ' +
               'Float16Array Float32Array Float64Array Function Infinity Int16Array Int32Array Int8Array Intl Iterator JSON Map Math NaN Number Object Promise Proxy RangeError ReferenceError ' +
               'Reflect RegExp Set String SuppressedError Symbol SyntaxError Temporal TypeError URIError Uint16Array Uint32Array Uint8Array Uint8ClampedArray WeakMap WeakRef WeakSet decodeURI ' +
               'decodeURIComponent encodeURI encodeURIComponent eval escape unescape globalThis isFinite isNaN parseFloat parseInt undefined').split(' ');
             this.port.postMessage(Object.getOwnPropertyNames(globalThis).filter(n => !es.includes(n)).sort().join(' '));
             import('./gain.js').then(() => {}, e => { this.port.postMessage([there.join(' '), e.name, typeof registerProcessor, Object.prototype.toString.call(globalThis),
               Object.getPrototypeOf(Object.getPrototypeOf(globalThis)) === WorkletGlobalScope.prototype, typeof WebAssembly, typeof console.log].join('|')); });
           }
           process() {}
         });"
            .into(),
    );
    js(
        &mut w,
        "var got = [], c = new OfflineAudioContext(1, 128, 48000); c.audioWorklet.addModule('mira.js').then(() => { new AudioWorkletNode(c, 'mira').port.onmessage = e => { got.push(e.data); }; }); 0",
    );
    until(&mut w, &sh, &files, &mut served, "got.length === 2");
    // Como Chrome 159 sin `UserActivation`.
    assert_eq!(
        js(&mut w, "got[0]"),
        "AudioWorkletGlobalScope AudioWorkletProcessor ByteLengthQueuingStrategy CountQueuingStrategy Event EventTarget MessageEvent MessagePort QuotaExceededError \
         ReadableByteStreamController ReadableStream ReadableStreamBYOBReader ReadableStreamBYOBRequest ReadableStreamDefaultController ReadableStreamDefaultReader \
         TransformStream TransformStreamDefaultController WebAssembly WorkletGlobalScope WritableStream WritableStreamDefaultController WritableStreamDefaultWriter \
         console currentFrame currentTime registerProcessor renderQuantumSize sampleRate"
    );
    js(&mut w, "var info = got[1]; 0");
    assert_eq!(js(&mut w, "info"), "|TypeError|function|[object AudioWorkletGlobalScope]|true|object|function");
    assert!(!sh.fetches.borrow().iter().skip(1).any(|f| f.1.url.ends_with("gain.js")), "import() llego a la red");
}

#[test]
fn processor_failures_reach_processorerror_and_the_rest_keeps_going() {
    let (mut w, sh) = window();
    let mut served = 0;
    let mut files = net();
    files.insert(
        "fallan.js",
        "registerProcessor('boom', class extends AudioWorkletProcessor { process() { throw new Error('boom'); } });
         registerProcessor('malo', class extends AudioWorkletProcessor { constructor() { super(); throw new RangeError('no'); } process() {} });
         registerProcessor('sinfn', class extends AudioWorkletProcessor { get process() { return 5; } });"
            .into(),
    );
    js(
        &mut w,
        "var errors = [], fin = null; (async () => {
           const c = new OfflineAudioContext(1, 1024, 48000);
           await c.audioWorklet.addModule('gain.js'); await c.audioWorklet.addModule('fallan.js');
           const s = c.createConstantSource(); s.offset.value = 0.5; s.start();
           const good = new AudioWorkletNode(c, 'gain');
           s.connect(good).connect(c.destination);
           for (const name of ['boom', 'malo', 'sinfn']) {
             const n = new AudioWorkletNode(c, name);
             n.onprocessorerror = e => errors.push([name, e.constructor.name, e.type, e.isTrusted, e.message, e.filename.endsWith('fallan.js') || e.filename === ''].join(':'));
             s.connect(n).connect(c.destination);
           }
           const b = await c.startRendering();
           fin = b.getChannelData(0).every(x => x === 0.5);
         })().catch(e => { fin = 'error ' + e; }); 0",
    );
    until(&mut w, &sh, &files, &mut served, "fin !== null && errors.length >= 3");
    assert_eq!(js(&mut w, "fin"), "true");
    let errors = js(&mut w, "errors.sort().join('\\n')");
    let lines: Vec<&str> = errors.lines().collect();
    assert_eq!(lines.len(), 3, "{errors}");
    assert_eq!(lines[0], "boom:ErrorEvent:processorerror:true:Uncaught Error: boom:true");
    assert_eq!(lines[1], "malo:ErrorEvent:processorerror:true:Uncaught RangeError: no:true");
    assert!(lines[2].starts_with("sinfn:ErrorEvent:processorerror:true:Uncaught TypeError:"), "{errors}");
}

/// Un `process` que no vuelve se corta: calla ese procesador; los demas del contexto y los otros
/// contextos siguen.
#[test]
fn a_hung_processor_only_silences_itself() {
    let opts = WindowOptions { url: "https://example.test/".into(), task_time_limit: Duration::from_secs(1), ..Default::default() };
    let (mut w, sh) = window_with("<!DOCTYPE html><body></body>", opts);
    sh.audio_sink.set(true);
    sh.audio_threaded.set(true);
    click(&mut w);
    let mut served = 0;
    let mut files = net();
    files.insert("bucle.js", "registerProcessor('bucle', class extends AudioWorkletProcessor { process() { for (;;) {} } });".into());
    js(
        &mut w,
        "var errors = 0, a = 0, b = 0, c = new AudioContext(), other = new AudioContext(); (async () => {
           await c.audioWorklet.addModule('tick.js'); await other.audioWorklet.addModule('tick.js');
           const t = new AudioWorkletNode(c, 'tick'); t.port.onmessage = e => { a = e.data; }; t.connect(c.destination);
           const o = new AudioWorkletNode(other, 'tick'); o.port.onmessage = e => { b = e.data; }; o.connect(other.destination);
           await c.audioWorklet.addModule('bucle.js');
           const l = new AudioWorkletNode(c, 'bucle'); l.onprocessorerror = () => { errors++; }; l.connect(c.destination);
         })(); 0",
    );
    until(&mut w, &sh, &files, &mut served, "errors === 1");
    js(&mut w, "var at = a, bt = b; 0");
    until(&mut w, &sh, &files, &mut served, "a > at + 100 && b > bt + 100");
    assert_eq!(js(&mut w, "errors"), "1");
    assert!(sh.console.borrow().iter().any(|m| m.1.contains("time limit")), "{:?}", sh.console.borrow());
}

/// Sin conexion no hay tope de tiempo: cerrar la pagina corta el bucle y su hilo acaba.
#[test]
fn closing_the_page_ends_a_hung_worklet() {
    let (mut w, sh) = window();
    let mut served = 0;
    let mut files = net();
    files.insert("bucle.js", "registerProcessor('bucle', class extends AudioWorkletProcessor { process() { this.port.postMessage(1); for (;;) {} } });".into());
    js(
        &mut w,
        "var inside = false, c = new OfflineAudioContext(1, 128, 48000); c.audioWorklet.addModule('bucle.js').then(() => {
           const n = new AudioWorkletNode(c, 'bucle'); n.port.onmessage = () => { inside = true; }; n.connect(c.destination); c.startRendering();
         }); 0",
    );
    until(&mut w, &sh, &files, &mut served, "inside");
    assert!(Arc::strong_count(&sh.threads) > 1);
    let t = Instant::now();
    drop(w);
    while Arc::strong_count(&sh.threads) > 1 {
        assert!(t.elapsed() < Duration::from_secs(60), "los hilos siguen vivos");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Los avisos que un contexto de audio guarda (los de un `ScriptProcessor`) no sostienen un marco
/// quitado. En un marco en blanco no hay hilos (tampoco workers): `addModule` rechaza y tampoco
/// retiene.
#[test]
fn a_removed_frame_is_released() {
    let (mut w, sh) = window();
    let mut served = 0;
    w.runtime().take_released_realms();
    js(
        &mut w,
        "var f = document.createElement('iframe'); document.body.appendChild(f);
         f.contentWindow.eval(`var failed = '', c = new AudioContext(), o = new OfflineAudioContext(1, 128, 48000);
           const sp = c.createScriptProcessor(256, 1, 1); sp.onaudioprocess = () => window; sp.connect(c.destination);
           o.audioWorklet.addModule('/gain.js').then(() => window, e => { failed = e.name; });`); 0",
    );
    until(&mut w, &sh, &net(), &mut served, "f.contentWindow.failed !== ''");
    assert_eq!(js(&mut w, "f.contentWindow.failed"), "AbortError");
    js(&mut w, "f.remove(); f = null; 0");
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        w.run_tasks(1000);
        w.collect_garbage();
        if !w.runtime().take_released_realms().is_empty() {
            break;
        }
        assert!(Instant::now() < end, "el realm del marco sigue sujeto");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Con la pagina sin leer, lo que manda el procesador se guarda hasta un tope de bytes y lo demas
/// se descarta con un aviso, sin que el hilo del sonido espere.
#[test]
fn port_messages_the_page_does_not_read_are_bounded() {
    let (mut w, sh) = window();
    let mut served = 0;
    let mut files = net();
    files.insert(
        "montones.js",
        "registerProcessor('montones', class extends AudioWorkletProcessor {
           constructor() { super(); this.port.onmessage = () => { for (let i = 0; i < 90; i++) this.port.postMessage(new Uint8Array(1 << 20)); this.port.postMessage('fin'); }; }
           process() {}
         });"
            .into(),
    );
    js(
        &mut w,
        "var got = 0, node, c = new OfflineAudioContext(1, 128, 48000); c.audioWorklet.addModule('montones.js').then(() => {
           node = new AudioWorkletNode(c, 'montones'); node.port.onmessage = e => { got++; }; }); 0",
    );
    until(&mut w, &sh, &files, &mut served, "node !== undefined");
    let before = sh.threads.wakes.load(Ordering::Relaxed);
    js(&mut w, "node.port.postMessage(1); 0");
    // Sin atender tareas: el procesador manda todo (cada mensaje que entra despierta a la pagina,
    // y el aviso tambien).
    let end = Instant::now() + Duration::from_secs(120);
    while sh.threads.wakes.load(Ordering::Relaxed) < before + 64 {
        assert!(Instant::now() < end, "el procesador no mando nada");
        std::thread::sleep(Duration::from_millis(1));
    }
    until(&mut w, &sh, &files, &mut served, "got >= 63");
    let got: u32 = js(&mut w, "got").parse().unwrap();
    assert!(got <= 64, "{got}");
    assert!(sh.console.borrow().iter().any(|m| m.1.contains("were dropped")), "{:?}", sh.console.borrow());
}

/// Un `ScriptProcessor` desconectado suelta sus bloques, y uno suelto que nadie guarda se recoge.
#[test]
fn script_processors_release_their_blocks_and_nodes() {
    let (mut w, _sh) = window();
    let made = js(
        &mut w,
        "var c = new OfflineAudioContext(1, 128, 48000), made = 0;
         for (let i = 0; i < 200; i++) { const s = c.createScriptProcessor(16384, 32, 32); s.connect(c.destination); s.disconnect(); made++; }
         made",
    );
    assert_eq!(made, "200");
    js(
        &mut w,
        "var c2 = new OfflineAudioContext(1, 4096, 48000), calls = 0;
         var loose = new WeakRef(c2.createScriptProcessor(256, 1, 1));
         var was = c2.createScriptProcessor(256, 1, 1); was.connect(c2.destination); was.disconnect(); var gone = new WeakRef(was); was = null;
         var kept = (() => { const s = c2.createScriptProcessor(256, 1, 1); s.onaudioprocess = () => calls++; s.connect(c2.destination); return new WeakRef(s); })(); 0",
    );
    w.collect_garbage();
    js(&mut w, "0");
    w.collect_garbage();
    assert_eq!(js(&mut w, "[loose.deref() === undefined, gone.deref() === undefined, kept.deref() !== undefined].join()"), "true,true,true");
    js(&mut w, "var done = false; c2.startRendering().then(() => { done = true; }); 0");
    let mut served = 0;
    until(&mut w, &_sh, &Net::new(), &mut served, "done");
    assert_eq!(js(&mut w, "calls"), "16");
}

/// Lo que el modulo o la pagina cambien en los globales y prototipos no llega a los guiones
/// internos de ninguno de los dos lados.
#[test]
fn tampering_does_not_reach_the_worklet_internals() {
    let (mut w, sh) = window();
    let mut served = 0;
    let mut files = net();
    files.insert(
        "rompe.js",
        "const boom = () => { throw new Error('tocado'); };
         registerProcessor('fijo', class extends AudioWorkletProcessor { process(inputs, outputs) { outputs[0][0].fill(0.25); return true; } });
         Object.defineProperty(Object.getPrototypeOf(Float32Array.prototype), 'length', { get: boom });
         Map.prototype.get = Map.prototype.set = WeakMap.prototype.get = WeakMap.prototype.set = boom;
         Float32Array.prototype.set = Function.prototype.call = Function.prototype.apply = boom;
         Object.freeze = Object.defineProperty = Object.setPrototypeOf = Reflect.apply = Reflect.construct = boom;
         Object.defineProperty = boom; globalThis.Float32Array = globalThis.Int32Array = globalThis.Map = boom;
         Array.prototype[Symbol.iterator] = boom;"
            .into(),
    );
    js(
        &mut w,
        "var fin = null; (async () => {
           const c = new OfflineAudioContext(1, 256, 48000);
           await c.audioWorklet.addModule('rompe.js');
           const boom = () => { throw new Error('tocado'); };
           const map = Map, wm = WeakMap, set = map.prototype.set, get = map.prototype.get, wset = wm.prototype.set;
           const realSet = Object.getOwnPropertyDescriptor(MessageChannel.prototype, 'port1');
           Object.defineProperty(MessageChannel.prototype, 'port1', { get: boom, configurable: true });
           globalThis.MessageChannel = boom; globalThis.WeakRef.prototype.deref = boom; globalThis.WeakRef = boom;
           map.prototype.set = map.prototype.get = map.prototype.has = map.prototype.forEach = boom;
           Object.defineProperty(Object.prototype, 'channelCount', { set: boom, configurable: true });
           Object.defineProperty(Array.prototype, '0', { set: boom, configurable: true });
           const n = new AudioWorkletNode(c, 'fijo');
           n.connect(c.destination);
           n.disconnect(); n.connect(c.destination);
           const size = n.parameters.size;
           const b = await c.startRendering();
           fin = [size, b.getChannelData(0).every(x => x === 0.25)].join();
         })().catch(e => { fin = 'error ' + e + ' ' + e.stack; }); 0",
    );
    until(&mut w, &sh, &files, &mut served, "fin !== null");
    assert_eq!(js(&mut w, "fin"), "0,true");
}

/// Un modulo de una URL `blob:` o `data:`, como los que arma una libreria en la propia pagina.
#[test]
fn modules_from_blob_and_data_urls_load() {
    let (mut w, sh) = window();
    let mut served = 0;
    js(
        &mut w,
        "var fin = null; (async () => {
           const source = name => `registerProcessor('${name}', class extends AudioWorkletProcessor { process(i, o) { o[0][0].fill(0.25); return true; } });`;
           const c = new OfflineAudioContext(1, 128, 48000);
           const url = URL.createObjectURL(new Blob([source('uno')], { type: 'text/javascript' }));
           await c.audioWorklet.addModule(url);
           await c.audioWorklet.addModule('data:text/javascript,' + encodeURIComponent(source('dos')));
           // Otra vez el mismo: ya esta, aunque la URL se haya soltado.
           URL.revokeObjectURL(url);
           await c.audioWorklet.addModule(url);
           new AudioWorkletNode(c, 'dos');
           new AudioWorkletNode(c, 'uno').connect(c.destination);
           const b = await c.startRendering();
           const gone = await c.audioWorklet.addModule('blob:https://example.com/nada').then(() => 'loaded', e => e.name);
           fin = [b.getChannelData(0).every(x => x === 0.25), gone].join();
         })().catch(e => { fin = 'error ' + e; }); 0",
    );
    until(&mut w, &sh, &net(), &mut served, "fin !== null");
    assert_eq!(js(&mut w, "fin"), "true,AbortError");
    assert_eq!(served, 0, "no van por la red");
}

/// Entre cuantos, como en Chrome, `currentFrame` es el del cuanto que viene: el del contexto parado.
#[test]
fn between_quanta_current_frame_is_the_context_time() {
    let (mut w, sh) = window();
    let mut served = 0;
    let mut files = net();
    files.insert(
        "hora.js",
        "registerProcessor('hora', class extends AudioWorkletProcessor {
           constructor() { super(); this.port.onmessage = () => this.port.postMessage(currentFrame); }
           process() { return true; }
         });"
        .into(),
    );
    js(
        &mut w,
        "var fin = null; (async () => {
           const c = new OfflineAudioContext(1, 512, 48000);
           await c.audioWorklet.addModule('hora.js');
           const n = new AudioWorkletNode(c, 'hora');
           n.connect(c.destination);
           const seen = [];
           for (const at of [128, 256]) c.suspend(at / 48000).then(() => {
             n.port.onmessage = e => { seen.push(e.data, c.currentTime * 48000); c.resume(); };
             n.port.postMessage(0);
           });
           await c.startRendering();
           fin = seen.join();
         })().catch(e => { fin = 'error ' + e; }); 0",
    );
    until(&mut w, &sh, &files, &mut served, "fin !== null");
    assert_eq!(js(&mut w, "fin"), "128,128,256,256");
}

/// Un nodo sin salidas conectadas (un medidor, una grabadora) se llama tambien, y las promesas que
/// resuelve `process` se atienden antes del cuanto siguiente.
#[test]
fn an_unconnected_processor_runs_and_its_promises_between_quanta() {
    for threaded in [false, true] {
        let (mut w, sh) = window();
        sh.audio_sink.set(true);
        sh.audio_threaded.set(threaded);
        click(&mut w);
        let mut served = 0;
        let mut files = net();
        files.insert(
            "promesa.js",
            "let n = 0, calls = 0;
             registerProcessor('promesa', class extends AudioWorkletProcessor {
               process() {
                 if (calls !== n) { this.port.postMessage('tarde ' + calls + ' ' + n); return false; }
                 calls++;
                 Promise.resolve().then(() => { if (++n === 50) this.port.postMessage('ok'); });
                 return true;
               }
             });"
            .into(),
        );
        js(
            &mut w,
            "var c = new AudioContext(), said = null;
             c.audioWorklet.addModule('promesa.js').then(() => { new AudioWorkletNode(c, 'promesa').port.onmessage = e => { said = e.data; }; }); 0",
        );
        until(&mut w, &sh, &files, &mut served, "said !== null");
        assert_eq!(js(&mut w, "said"), "ok", "con hilo de audio: {threaded}");
    }
}

/// En un contexto en pausa, sin nadie a quien llamar, el reloj del worklet es el del contexto.
#[test]
fn the_clock_of_a_running_context_needs_no_processor() {
    for threaded in [false, true] {
        let (mut w, sh) = window();
        sh.audio_sink.set(true);
        sh.audio_threaded.set(threaded);
        click(&mut w);
        let mut served = 0;
        let mut files = net();
        files.insert(
            "hora.js",
            "registerProcessor('hora', class extends AudioWorkletProcessor {
               constructor() { super(); this.port.postMessage(currentFrame); }
               process() { return false; }
             });"
            .into(),
        );
        js(&mut w, "var c = new AudioContext(), fin = null; 0");
        until(&mut w, &sh, &files, &mut served, "c.currentTime > 0.1");
        js(
            &mut w,
            "(async () => {
               await c.suspend();
               await c.audioWorklet.addModule('hora.js');
               new AudioWorkletNode(c, 'hora').port.onmessage = e => { fin = [e.data % 128, e.data >= Math.floor(c.currentTime * c.sampleRate)].join(); };
             })().catch(e => { fin = 'error ' + e; }); 0",
        );
        until(&mut w, &sh, &files, &mut served, "fin !== null");
        assert_eq!(js(&mut w, "fin"), "0,true", "con hilo de audio: {threaded}");
    }
}

/// Espera a que las vueltas de los hilos de sonido dejen de crecer: dormidos. El plazo solo corta
/// un cuelgue.
fn until_asleep(w: &mut Window) {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let before = w.worklet_turns();
        w.run_tasks(100);
        std::thread::sleep(Duration::from_millis(250));
        if w.worklet_turns() == before {
            return;
        }
        assert!(Instant::now() < end, "el hilo del worklet no se duerme");
    }
}

/// Espera a que den `more` vueltas mas.
fn until_turning(w: &mut Window, more: usize) {
    let (from, end) = (w.worklet_turns(), Instant::now() + Duration::from_secs(60));
    while w.worklet_turns() < from + more {
        assert!(Instant::now() < end, "el hilo del worklet no corre");
        w.run_tasks(100);
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Como el hilo de audio comun: en marcha calcula tambien con la pestana oculta, suspendido
/// duerme, y cerrado el contexto (o descartada la pagina) su hilo acaba y no retiene nada del
/// grafo. Con el hilo vivo la pagina no entra en la cache de ida y vuelta, como con un worker.
#[test]
fn a_worklet_sleeps_when_it_does_not_sound_and_ends_with_its_context() {
    for discard in [false, true] {
        let (mut w, sh) = window();
        sh.audio_sink.set(true);
        sh.audio_threaded.set(true);
        click(&mut w);
        let mut served = 0;
        js(
            &mut w,
            "var on = false, c = new AudioContext(); c.audioWorklet.addModule('tick.js').then(() => {
               const n = new AudioWorkletNode(c, 'tick'); n.port.onmessage = () => { on = true; }; n.connect(c.destination);
             }); 0",
        );
        until(&mut w, &sh, &net(), &mut served, "on");
        until_turning(&mut w, 20);
        w.set_hidden(true);
        until_turning(&mut w, 20);
        js(&mut w, "var done = false; c.suspend().then(() => { done = true; }); 0");
        until(&mut w, &sh, &net(), &mut served, "done");
        until_asleep(&mut w);
        assert!(w.blocks_back_forward_cache());
        js(&mut w, "done = false; c.resume().then(() => { done = true; }); 0");
        until(&mut w, &sh, &net(), &mut served, "done");
        until_turning(&mut w, 20);
        // El hilo cuenta como terminado cuando ya ha soltado su motor y su parte del grafo.
        if discard {
            w.unload(Duration::from_secs(1), true);
            drop(w);
            let end = Instant::now() + Duration::from_secs(60);
            while Arc::strong_count(&sh.threads) > 1 {
                assert!(Instant::now() < end, "los hilos siguen vivos");
                std::thread::sleep(Duration::from_millis(10));
            }
        } else {
            js(&mut w, "done = false; c.close().then(() => { done = true; }); 0");
            until(&mut w, &sh, &net(), &mut served, "done");
            let end = Instant::now() + Duration::from_secs(60);
            while w.worker_threads() > 0 {
                assert!(Instant::now() < end, "el hilo sigue vivo");
                w.run_tasks(100);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(!w.blocks_back_forward_cache());
        }
    }
}

/// El modulo de `addModule` y sus `import` se piden como `audioworklet` (`Sec-Fetch-Dest`).
#[test]
fn add_module_fetches_as_an_audio_worklet() {
    let (mut w, sh) = window();
    let mut served = 0;
    let mut files = net();
    files.insert("con.js", "import './tick.js';".into());
    js(&mut w, "var done = false; new OfflineAudioContext(1, 128, 48000).audioWorklet.addModule('con.js').then(() => { done = true; }); 0");
    until(&mut w, &sh, &files, &mut served, "done");
    let got: Vec<(String, Destination)> =
        sh.fetches.borrow().iter().map(|(_, r)| (r.url.rsplit('/').next().unwrap_or("").to_string(), r.destination)).collect();
    assert_eq!(got, [("con.js".to_string(), Destination::AudioWorklet), ("tick.js".to_string(), Destination::AudioWorklet)]);
}

/// Como en Chrome, `AudioWorklet`, `AudioWorkletNode` y `audioWorklet` son solo de contextos
/// seguros: en una pagina `http` no existen, ni antes ni despues de usar el resto de Web Audio, ni en
/// sus marcos.
#[test]
fn an_insecure_document_has_no_audio_worklet() {
    const HAS: &str = "[typeof AudioWorklet, typeof AudioWorkletNode, 'AudioWorklet' in window, 'audioWorklet' in AudioContext.prototype].join()";
    for (url, want) in [("http://example.test/", "undefined,undefined,false,false"), ("https://example.test/", "function,function,true,true")] {
        let options = WindowOptions { url: url.into(), ..Default::default() };
        let (mut w, _) = window_with_shared("<!DOCTYPE html><body></body>", options, Default::default());
        js(&mut w, "var f = document.createElement('iframe'); document.body.append(f); 0");
        assert_eq!(js(&mut w, HAS), want, "{url}");
        // Con `audio.js` ya evaluado, lo mismo.
        js(&mut w, "new OfflineAudioContext(1, 128, 48000).createGain(); f.contentWindow.eval('new OfflineAudioContext(1, 128, 48000)'); 0");
        assert_eq!(js(&mut w, HAS), want, "{url}");
        assert_eq!(js(&mut w, &format!("f.contentWindow.eval(\"{HAS}\")")), want, "{url} (marco)");
    }
}

/// Con todo lo de fabrica del global del worklet envuelto en chivatos (`traps.js`), construir un
/// procesador y llamarlo no llama a nada de lo que un modulo puede cambiar.
#[test]
fn the_worklet_script_uses_nothing_the_module_changed() {
    let (mut w, sh) = window();
    let mut served = 0;
    let mut files = net();
    let traps = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/common/traps.js")).unwrap();
    let module = format!(
        "globalThis.window = globalThis;
         {traps}
         registerProcessor('chivato', class extends AudioWorkletProcessor {{
           static get parameterDescriptors() {{ return [{{ name: 'gain', defaultValue: 0.5 }}]; }}
           process(inputs, outputs, parameters) {{
             this.vueltas = this.hasOwnProperty('vueltas') ? this.vueltas + 1 : 1;
             if (this.vueltas === 2) {{ on = false; this.port.postMessage(seen.join(' ')); }}
             return true;
           }}
         }});
         spy();"
    );
    files.insert("chivato.js", module);
    js(
        &mut w,
        "var said = null; (async () => {
           const c = new OfflineAudioContext(1, 384, 48000);
           await c.audioWorklet.addModule('chivato.js');
           const n = new AudioWorkletNode(c, 'chivato', { processorOptions: { a: [1] } });
           n.port.onmessage = e => { said = 'seen: ' + e.data; };
           n.connect(c.destination);
           await c.startRendering();
         })().catch(e => { said = 'error ' + e; }); 0",
    );
    until(&mut w, &sh, &files, &mut served, "said !== null");
    assert_eq!(js(&mut w, "said"), "seen: ");
}
