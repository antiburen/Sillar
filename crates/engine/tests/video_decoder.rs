//! `VideoDecoder` con el resto del motor y un decodificador de mentira en el anfitrion: la
//! configuracion, el orden de sus avisos, parar a medias, sus errores, la ventana de trozos y el
//! freno de quien no cierra los fotogramas. Los textos y el orden son los de Chrome 159, anotados
//! con paginas propias. El decodificador de verdad se prueba con el navegador entero.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::codecs::{CodecEvent, CodecFail, CodecOp, Picture};
use std::collections::{HashMap, VecDeque};

const HELPERS: &str = "
self.assert = (c, m) => { if (!c) throw new Error(m === undefined ? 'assert' : String(m)); };
self.eq = (a, b, m) => { if (a !== b) throw new Error((m || 'eq') + ': ' + String(a).slice(0, 300) + ' != ' + String(b).slice(0, 300)); };
self.failure = p => p.then(v => { throw new Error('no fallo'); }, e => e.name + ': ' + e.message);
self.caught = f => { try { f(); } catch (e) { return e.name + ': ' + e.message; } return 'no lanzo'; };
self.bytes = list => new Uint8Array(list);
self.idr = [0, 0, 0, 1, 0x65, 9];
self.slice = [0, 0, 0, 1, 0x41, 9];
self.chunk = (timestamp, type, data, duration) => new EncodedVideoChunk({ type, timestamp, duration, data: bytes(data || (type === 'key' ? idr : slice)) });
self.base = { codec: 'avc1.42001e', codedWidth: 320, codedHeight: 240 };
self.log = [];
self.failed = null;
self.make = (output, name = '') => new VideoDecoder({
    output: f => { log.push(name + 'out ' + f.timestamp); if (output) output(f); else f.close(); },
    error: e => { failed = e; log.push(name + 'error ' + e.name); },
});
";

/// Lo que la pagina de prueba supone que hay: dos huecos, como al empezar el de verdad.
const SLOTS: usize = 2;

#[derive(Default)]
struct Session {
    generation: u32,
    /// Fotogramas por dar (numero) y vaciados pedidos (`None`), en orden.
    queue: VecDeque<Option<u32>>,
    busy: [bool; SLOTS],
}

/// El decodificador de mentira: admite cada trozo en cuanto llega y da su fotograma en cuanto
/// tiene hueco.
struct Decoder {
    sessions: HashMap<u32, Session>,
    size: (u32, u32),
    /// Todo lo recibido, en palabras.
    ops: Vec<String>,
    /// No admite trozos ni contesta a los vaciados.
    silent: bool,
}

impl Decoder {
    fn new() -> Decoder {
        Decoder { sessions: HashMap::new(), size: (320, 240), ops: Vec::new(), silent: false }
    }

    /// Atiende lo pedido y contesta. `true` si hizo algo.
    fn serve(&mut self, t: &mut Test) -> bool {
        let mut events = Vec::new();
        for (id, op) in std::mem::take(&mut t.host.codecs) {
            match op {
                CodecOp::Open { width, height, config } => {
                    self.ops.push(format!("open {width}x{height} {}", config.len()));
                    self.sessions.insert(id, Session::default());
                }
                CodecOp::Chunk { number, key, data } => {
                    self.ops.push(format!("chunk {number} {key} {}", data.len()));
                    if !self.silent
                        && let Some(s) = self.sessions.get_mut(&id)
                    {
                        s.queue.push_back(Some(number));
                        events.push((id, CodecEvent::Taken { generation: s.generation, number }));
                    }
                }
                CodecOp::Free { slot, .. } => {
                    self.ops.push("free".into());
                    if let Some(s) = self.sessions.get_mut(&id) {
                        assert!(std::mem::replace(&mut s.busy[slot as usize], false), "devuelve un hueco que no tiene");
                    }
                }
                CodecOp::Flush => {
                    self.ops.push("flush".into());
                    if !self.silent
                        && let Some(s) = self.sessions.get_mut(&id)
                    {
                        s.queue.push_back(None);
                    }
                }
                CodecOp::Reset { generation } => {
                    self.ops.push(format!("reset {generation}"));
                    if let Some(s) = self.sessions.get_mut(&id) {
                        s.generation = generation;
                        s.queue.clear();
                    }
                }
                CodecOp::Close => {
                    self.ops.push("close".into());
                    self.sessions.remove(&id);
                }
            }
        }
        for (&id, s) in &mut self.sessions {
            while let Some(&next) = s.queue.front() {
                match next {
                    None => events.push((id, CodecEvent::Flushed { generation: s.generation })),
                    Some(number) => {
                        let Some(slot) = s.busy.iter().position(|b| !b) else { break };
                        s.busy[slot] = true;
                        let (width, height) = self.size;
                        // Los ultimos 8 y 4 pixeles no se ven, como el relleno de 1920x1088.
                        let visible = (0, 0, width - 8, height - 4);
                        let data = vec![number as u8; (width * height * 3 / 2) as usize];
                        let picture = Picture {
                            generation: s.generation,
                            number,
                            memory: 1,
                            slot: slot as u32,
                            width,
                            height,
                            visible,
                            matrix: 1,
                            full_range: false,
                            data,
                        };
                        events.push((id, CodecEvent::Picture(picture)));
                    }
                }
                s.queue.pop_front();
            }
        }
        let any = !events.is_empty();
        for (id, ev) in events {
            t.page.codec_event(&mut t.host, id, ev);
        }
        any
    }
}

fn page() -> Test {
    let mut t = Test::scripted();
    t.services.borrow_mut().video = true;
    t.load("<!DOCTYPE html>");
    t.page.set_media_formats(sillar_media::mime::Formats::new(vec![sillar_media::mime::codec::H264.to_string()]));
    t.js(HELPERS);
    t
}

/// Corre `body` como funcion asincrona, con `d` contestando, hasta que acabe.
fn later(t: &mut Test, d: &mut Decoder, body: &str) {
    t.js(&format!("window.done = ''; (async () => {{ {body}\n }})().then(() => done = 'ok', e => done = e + ' ' + e.stack); ''"));
    t.wait_until(|t| {
        d.serve(t);
        !t.js("done").is_empty()
    });
    assert_eq!(t.js("done"), "ok", "{:?} {:?}", t.host.console, d.ops);
    d.serve(t);
}

#[test]
fn the_interface_and_its_errors_are_chromes() {
    let mut t = page();
    let mut d = Decoder::new();
    later(
        &mut t,
        &mut d,
        r#"
        eq(VideoDecoder.length, 1);
        eq(VideoDecoder.isConfigSupported.length, 1);
        eq(Object.getPrototypeOf(VideoDecoder.prototype), EventTarget.prototype);
        eq(Object.getOwnPropertyNames(VideoDecoder.prototype).sort().join(),
           'close,configure,constructor,decode,decodeQueueSize,flush,ondequeue,reset,state');
        const C = "TypeError: Failed to construct 'VideoDecoder': ";
        eq(caught(() => new VideoDecoder()), C + '1 argument required, but only 0 present.');
        eq(caught(() => new VideoDecoder(1)), C + "The provided value is not of type 'VideoDecoderInit'.");
        eq(caught(() => new VideoDecoder({})), C + "Failed to read the 'error' property from 'VideoDecoderInit': Required member is undefined.");
        eq(caught(() => new VideoDecoder({ error() {}, output: 1 })), C + "Failed to read the 'output' property from 'VideoDecoderInit': The given value is not a function.");
        const v = make();
        eq([v.state, v.decodeQueueSize, v.ondequeue].join(), 'unconfigured,0,');
        const F = "TypeError: Failed to execute 'configure' on 'VideoDecoder': ";
        const bad = [
            [undefined, "Failed to read the 'codec' property from 'VideoDecoderConfig': Required member is undefined."],
            [1, "The provided value is not of type 'VideoDecoderConfig'."],
            [{ codec: ' ' }, 'Invalid codec; codec is required.'],
            [{ ...base, codedHeight: undefined }, 'Invalid config, codedWidth specified without codedHeight.'],
            [{ codec: 'x', codedHeight: 1 }, 'Invalid config, codedHeight specified without codedWidth.'],
            [{ ...base, codedWidth: 0, codedHeight: 0 }, 'Invalid coded size (0, 0).'],
            [{ ...base, displayAspectWidth: 1 }, 'Invalid config, displayAspectWidth specified without displayAspectHeight.'],
            [{ ...base, displayAspectWidth: 0, displayAspectHeight: 0 }, 'Invalid display aspect (0, 0).'],
            [{ ...base, hardwareAcceleration: 'x' }, "Failed to read the 'hardwareAcceleration' property from 'VideoDecoderConfig': The provided value 'x' is not a valid enum value of type HardwarePreference."],
            [{ ...base, description: 3 }, "Failed to read the 'description' property from 'VideoDecoderConfig': The provided value is not of type '([AllowShared] ArrayBuffer or [AllowShared] ArrayBufferView)'."],
            [{ ...base, codedWidth: -1 }, "Failed to read the 'codedWidth' property from 'VideoDecoderConfig': Value is outside the 'unsigned long' value range."],
        ];
        for (const [config, message] of bad) {
            eq(caught(() => v.configure(config)), F + message, JSON.stringify(config));
            eq(await failure(VideoDecoder.isConfigSupported(config)), F.replace('configure', 'isConfigSupported') + message);
        }
        eq(v.state, 'unconfigured');
        eq(caught(() => v.configure()), F + '1 argument required, but only 0 present.');
        const D = "Failed to execute 'decode' on 'VideoDecoder': ";
        eq(caught(() => v.decode(chunk(0, 'key'))), 'InvalidStateError: ' + D + "Cannot call 'decode' on an unconfigured codec.");
        eq(caught(() => v.decode(1)), 'TypeError: ' + D + "parameter 1 is not of type 'EncodedVideoChunk'.");
        eq(await failure(v.flush()), "InvalidStateError: Failed to execute 'flush' on 'VideoDecoder': Cannot call 'flush' on an unconfigured codec.");
        v.reset();
        v.close();
        eq(v.state, 'closed');
        for (const m of ['reset', 'close']) {
            eq(caught(() => v[m]()), `InvalidStateError: Failed to execute '${m}' on 'VideoDecoder': Cannot call '${m}' on a closed codec.`);
        }
        eq(caught(() => v.configure(base)), "InvalidStateError: Failed to execute 'configure' on 'VideoDecoder': Cannot call 'configure' on a closed codec.");
        eq(await failure(v.flush()), "InvalidStateError: Failed to execute 'flush' on 'VideoDecoder': Cannot call 'flush' on a closed codec.");

        // Lo que se admite, y la copia que se devuelve.
        const supported = async c => (await VideoDecoder.isConfigSupported(c)).supported;
        for (const codec of ['avc1.42001E', 'avc3.4d001f', 'avc1.640034', 'avc1.64000b']) assert(await supported({ codec }), codec);
        for (const codec of ['foo', 'AVC1.64000B', 'avc1', 'avc1.6E0028', 'vp8', 'vp09.00.10.08']) assert(!await supported({ codec }), codec);
        assert(!await supported({ ...base, codedWidth: 100000, codedHeight: 100000 }));
        assert(await supported({ ...base, codedWidth: 7680, codedHeight: 4320 }));
        assert(!await supported({ ...base, hardwareAcceleration: 'prefer-hardware' }));
        assert(await supported({ ...base, hardwareAcceleration: 'prefer-software' }));
        eq(JSON.stringify((await VideoDecoder.isConfigSupported({ codec: 'avc1.42001e', other: 1 })).config),
           '{"codec":"avc1.42001e","flip":false,"hardwareAcceleration":"no-preference","rotation":0}');
        const description = bytes([1, 2, 3]);
        const full = (await VideoDecoder.isConfigSupported({ ...base, rotation: 45, optimizeForLatency: 1, description,
            displayAspectWidth: 4, displayAspectHeight: 3, colorSpace: { primaries: 'bt709' } })).config;
        eq(Object.keys(full).join(), 'codec,codedHeight,codedWidth,colorSpace,description,displayAspectHeight,displayAspectWidth,flip,hardwareAcceleration,optimizeForLatency,rotation');
        eq(JSON.stringify(full.colorSpace), '{"fullRange":null,"matrix":null,"primaries":"bt709","transfer":null}');
        eq(full.rotation, 45);
        assert(full.description !== description.buffer && new Uint8Array(full.description).join() === '1,2,3');
        "#,
    );
    // Nada de lo anterior abrio un decodificador.
    assert!(d.ops.is_empty(), "{:?}", d.ops);
}

#[test]
fn frames_come_out_with_their_chunk_and_the_events_in_order() {
    let mut t = page();
    let mut d = Decoder::new();
    later(
        &mut t,
        &mut d,
        r#"
        let first;
        const v = make(f => { if (!first) first = f; else f.close(); });
        v.ondequeue = () => log.push('dequeue ' + v.decodeQueueSize);
        v.configure(base);
        eq(v.state, 'configured');
        v.decode(chunk(70, 'key', null, 5));
        v.decode(chunk(-30, 'delta'));
        eq(v.decodeQueueSize, 2);
        const a = v.flush().then(() => log.push('flush a'));
        v.decode(chunk(10, 'key'));
        const b = v.flush().then(() => log.push('flush b'));
        await Promise.all([a, b]);
        eq(v.decodeQueueSize, 0);
        eq(log.filter(x => !x.startsWith('dequeue')).join(), 'out 70,out -30,flush a,out 10,flush b');
        assert(log.indexOf('dequeue 0') >= 0 && log[0].startsWith('dequeue'), log.join());
        eq([first.format, first.codedWidth, first.codedHeight, first.displayWidth, first.displayHeight, first.timestamp, first.duration].join(' '),
           // El tamano codificado entero, con lo que se ve dentro.
           'NV12 320 240 312 236 70 5');
        eq(JSON.stringify(first.colorSpace), '{"fullRange":false,"matrix":"bt709","primaries":"bt709","transfer":"bt709"}');
        eq(JSON.stringify(first.visibleRect.toJSON()), JSON.stringify({ x: 0, y: 0, width: 312, height: 236, top: 0, right: 312, bottom: 236, left: 0 }));
        const data = new Uint8Array(first.allocationSize());
        await first.copyTo(data);
        eq([data.length, data[0], data[data.length - 1]].join(), [312 * 236 * 3 / 2, 1, 1].join());
        first.close();
        "#,
    );
    assert_eq!(d.ops[..4], ["open 320x240 0", "chunk 1 true 6", "chunk 2 false 6", "flush"], "{:?}", d.ops);
    assert_eq!(d.ops.iter().filter(|o| *o == "free").count(), 3, "{:?}", d.ops);
}

/// Lo que dice la configuracion manda sobre lo que dice el flujo.
#[test]
fn the_configuration_shapes_the_frames() {
    let mut t = page();
    let mut d = Decoder::new();
    later(
        &mut t,
        &mut d,
        r#"
        const shown = async config => {
            let got;
            const v = make(f => { got = f; });
            v.configure({ ...base, ...config });
            v.decode(chunk(0, 'key'));
            await v.flush();
            v.close();
            const out = [got.displayWidth, got.displayHeight, got.rotation, got.flip, got.colorSpace.matrix, got.colorSpace.fullRange, got.colorSpace.primaries].join(' ');
            got.close();
            return out;
        };
        eq(await shown({}), '312 236 0 false bt709 false bt709');
        eq(await shown({ rotation: 90, flip: true }), '236 312 90 true bt709 false bt709');
        eq(await shown({ rotation: 134 }), '236 312 90 false bt709 false bt709');
        eq(await shown({ displayAspectWidth: 2, displayAspectHeight: 1 }), '472 236 0 false bt709 false bt709');
        eq(await shown({ colorSpace: { matrix: 'smpte170m', fullRange: true } }), '312 236 0 false smpte170m true ');
        eq(await shown({ colorSpace: {} }), '312 236 0 false   ');
        "#,
    );
}

#[test]
fn a_key_frame_is_required_and_looked_at() {
    let mut t = page();
    let mut d = Decoder::new();
    later(
        &mut t,
        &mut d,
        r#"
        const E = "DataError: Failed to execute 'decode' on 'VideoDecoder': ";
        const plain = 'A key frame is required after configure() or flush().';
        const hint = " If you're using AVC formatted H.264 you must fill out the description field in the VideoDecoderConfig.";
        const lied = 'An EncodedVideoChunk was marked as type `key` but wasn\'t a key frame. ';
        const v = make();
        v.configure(base);
        eq(caught(() => v.decode(chunk(0, 'delta'))), E + plain);
        eq(caught(() => v.decode(chunk(0, 'key', slice))), E + plain + hint);
        v.decode(chunk(0, 'key'));
        v.decode(chunk(1, 'delta'));
        const flushed = v.flush();
        eq(caught(() => v.decode(chunk(2, 'delta'))), E + plain);
        await flushed;
        const description = bytes([1, 0x42, 0, 0x1e, 0xff, 0xe1, 0, 2, 0x67, 0x42, 1, 0, 1, 0x68]);
        v.configure({ ...base, description });
        eq(caught(() => v.decode(chunk(3, 'key', [0, 0, 0, 2, 0x41, 1]))), E + lied + plain);
        v.decode(chunk(4, 'key', [0, 0, 0, 2, 0x65, 1]));
        await v.flush();
        eq(log.join(), 'out 0,out 1,out 4');
        v.close();
        "#,
    );
    // La segunda configuracion decodifica otra cosa: otro decodificador.
    let shape: Vec<&str> = d.ops.iter().filter(|o| o.starts_with("open") || *o == "close").map(String::as_str).collect();
    assert_eq!(shape, ["open 320x240 0", "close", "open 320x240 14", "close"], "{:?}", d.ops);
}

#[test]
fn reset_and_close_stop_at_once_and_reset_keeps_the_decoder() {
    let mut t = page();
    let mut d = Decoder::new();
    later(
        &mut t,
        &mut d,
        r#"
        for (const [method, why] of [['reset', 'Aborted due to reset()'], ['close', 'Aborted due to close()']]) {
            log.length = 0;
            let v = make();
            v.ondequeue = () => log.push('dequeue ' + v.decodeQueueSize);
            v.configure(base);
            v.decode(chunk(0, 'key'));
            v.decode(chunk(1, 'delta'));
            const flushed = failure(v.flush()).then(e => log.push(e));
            v[method]();
            eq([v.state, v.decodeQueueSize].join(), method === 'reset' ? 'unconfigured,0' : 'closed,0');
            await flushed;
            await new Promise(r => setTimeout(r, 0));
            eq(log.join(), `AbortError: ${why},dequeue 0`);
        }
        // Dentro de `output`.
        log.length = 0;
        let v, flushed;
        v = make(f => { f.close(); v.reset(); });
        v.configure(base);
        v.decode(chunk(5, 'key'));
        v.decode(chunk(6, 'delta'));
        flushed = await failure(v.flush());
        eq(flushed, 'AbortError: Aborted due to reset()');
        eq(log.join(), 'out 5');
        // La misma configuracion reutiliza el decodificador, y lo de antes no sale.
        v = make();
        v.configure(base);
        v.decode(chunk(7, 'key'));
        await v.flush();
        v.decode(chunk(8, 'key'));
        await new Promise(r => v.ondequeue = r);
        v.reset();
        v.configure(base);
        log.length = 0;
        v.decode(chunk(9, 'key'));
        await v.flush();
        eq(log.join(), 'out 9');
        v.close();
        "#,
    );
    let last: Vec<&str> = d.ops.iter().rev().take_while(|o| !o.starts_with("open")).map(String::as_str).collect();
    assert_eq!(last.iter().filter(|o| o.starts_with("reset")).count(), 1, "{:?}", d.ops);
    assert_eq!(last[0], "close", "{:?}", d.ops);
}

/// Muchos `reset` seguidos sin nada enviado no mandan nada.
#[test]
fn a_reset_loop_sends_one_message() {
    let mut t = page();
    let mut d = Decoder::new();
    later(
        &mut t,
        &mut d,
        r#"
        const v = make();
        v.configure(base);
        v.decode(chunk(0, 'key'));
        await v.flush();
        for (let i = 0; i < 1000; i++) { v.configure(base); v.reset(); }
        v.close();
        "#,
    );
    assert_eq!(d.ops.iter().filter(|o| o.starts_with("reset")).count(), 1, "{:?}", d.ops.len());
}

#[test]
fn errors_close_the_decoder_and_reject_the_flushes() {
    let mut t = page();
    let mut d = Decoder::new();
    later(
        &mut t,
        &mut d,
        r#"
        for (const [codec, message] of [['foo', 'Unknown or ambiguous codec name.'], ['avc1.6E0028', 'Unsupported configuration. Check isConfigSupported() prior to calling configure().']]) {
            log.length = 0;
            const v = make();
            v.configure({ codec });
            eq(v.state, 'configured');
            v.decode(chunk(0, 'key'));
            eq(await failure(v.flush()), 'NotSupportedError: ' + message);
            eq([v.state, v.decodeQueueSize, failed.message].join(), 'closed,0,' + message);
            eq(log.join(), 'error NotSupportedError');
            eq(caught(() => v.decode(chunk(0, 'key'))), "InvalidStateError: Failed to execute 'decode' on 'VideoDecoder': Cannot call 'decode' on a closed codec.");
        }
        const v = make();
        v.configure({ ...base, description: bytes([1, 66, 0]) });
        eq(await failure(v.flush()), 'NotSupportedError: Failed to parse avcC.');
        // Lo anterior a la configuracion mala sale antes del error.
        log.length = 0;
        const w = make();
        w.configure(base);
        w.decode(chunk(3, 'key'));
        w.configure({ codec: 'foo' });
        eq(await failure(w.flush()), 'NotSupportedError: Unknown or ambiguous codec name.');
        eq(log.join(), 'out 3,error NotSupportedError');
        "#,
    );
    // Solo la ultima abrio un decodificador, y se cerro.
    assert_eq!(d.ops.iter().filter(|o| o.starts_with("open")).count(), 1, "{:?}", d.ops);
    assert_eq!(d.ops.last().map(String::as_str), Some("close"), "{:?}", d.ops);
    // Lo que diga el integrador.
    for (fail, name, message) in [
        (CodecFail::Data, "EncodingError", "Decoder error."),
        (CodecFail::Unsupported, "NotSupportedError", "The configuration is not supported."),
        (CodecFail::Resources, "QuotaExceededError", "There are not enough resources for the decoder."),
    ] {
        let mut d = Decoder::new();
        d.silent = true;
        later(&mut t, &mut d, "self.v = make(); v.configure(base); v.decode(chunk(0, 'key')); self.p = failure(v.flush());");
        t.wait_until(|t| {
            d.serve(t);
            !d.sessions.is_empty()
        });
        let id = *d.sessions.keys().next().unwrap();
        t.page.codec_event(&mut t.host, id, CodecEvent::Failed(fail));
        later(&mut t, &mut d, &format!("eq(await p, '{name}: {message}'); eq(v.state, 'closed'); eq(failed.name, '{name}');"));
    }
}

/// No se mandan mas de 8 trozos sin admitir, y los demas esperan.
#[test]
fn only_a_window_of_chunks_is_sent() {
    let mut t = page();
    let mut d = Decoder::new();
    d.silent = true;
    later(&mut t, &mut d, "self.v = make(); v.configure(base); v.decode(chunk(0, 'key')); for (let i = 1; i < 30; i++) v.decode(chunk(i, 'delta'));");
    t.wait_until(|t| {
        d.serve(t);
        d.ops.iter().filter(|o| o.starts_with("chunk")).count() >= 8
    });
    for _ in 0..20 {
        t.js("0");
        d.serve(&mut t);
    }
    assert_eq!(d.ops.iter().filter(|o| o.starts_with("chunk")).count(), 8, "{:?}", d.ops);
    assert_eq!(t.js("v.decodeQueueSize"), "30");
    let id = *d.sessions.keys().next().unwrap();
    t.page.codec_event(&mut t.host, id, CodecEvent::Taken { generation: 0, number: 3 });
    t.wait_until(|t| {
        d.serve(t);
        d.ops.iter().filter(|o| o.starts_with("chunk")).count() >= 11
    });
    assert_eq!(t.js("v.decodeQueueSize"), "27");
}

/// Quien no cierra sus fotogramas llena el tope de memoria del documento: su decodificador deja de
/// devolver huecos (y el integrador, de dar fotogramas) hasta que cierre alguno.
#[test]
fn a_page_that_keeps_its_frames_stops_its_decoder() {
    let mut t = page();
    let mut d = Decoder::new();
    d.size = (4096, 4096);
    later(
        &mut t,
        &mut d,
        r#"
        self.frames = [];
        self.v = make(f => frames.push(f));
        v.configure(base);
        v.decode(chunk(0, 'key'));
        for (let i = 1; i < 40; i++) v.decode(chunk(i, 'delta'));
        "#,
    );
    let out = |t: &mut Test| t.js("frames.length").parse::<usize>().unwrap();
    let mut idle = 0;
    t.wait_until(|t| {
        idle = if d.serve(t) { 0 } else { idle + 1 };
        t.js("0");
        idle > 20
    });
    let held = out(&mut t);
    assert!((15..30).contains(&held), "{held} fotogramas de 24 MiB con un tope de 512 MiB");
    let frees = d.ops.iter().filter(|o| *o == "free").count();
    assert_eq!(frees, held);
    // Al cerrarlos, sigue hasta el final.
    t.wait_until(|t| {
        d.serve(t);
        t.js("for (const f of frames) if (f.format) { f.close(); } frames.length") == "40"
    });
}

#[test]
fn without_a_decoder_or_outside_a_secure_context_it_does_not_exist() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html>");
    assert_eq!(t.js("typeof VideoDecoder + ' ' + typeof AudioDecoder"), "undefined function");
    let mut t = Test::scripted();
    t.services.borrow_mut().video = true;
    t.load_as("http://example.com/", "text/html", b"<!DOCTYPE html>");
    assert_eq!(t.js("typeof VideoDecoder + ' ' + typeof VideoFrame"), "undefined function");
}

/// Un marco en blanco lo tiene como su ventana, pero en el no se decodifica.
#[test]
fn a_blank_frame_has_it_and_does_not_decode() {
    let mut t = page();
    let mut d = Decoder::new();
    later(
        &mut t,
        &mut d,
        r#"
        const f = document.createElement('iframe'); document.body.append(f);
        eq(typeof f.contentWindow.VideoDecoder, 'function', 'en un marco en blanco');
        eq((await f.contentWindow.VideoDecoder.isConfigSupported(base)).supported, false, 'sin decodificar');
        "#,
    );
    assert!(d.ops.is_empty(), "{:?}", d.ops);
}

/// Un worker con los mismos ayudantes que la pagina y, despues, `body`.
const WORKER: &str = "
self.run = (helpers, body) => {
    const src = helpers + 'onmessage = async e => { try { ' + body + ' } catch (error) { postMessage(String(error) + error.stack); } };';
    return new Worker(URL.createObjectURL(new Blob([src], { type: 'text/javascript' })));
};
self.answer = w => new Promise(done => { w.onmessage = e => done(e.data); });
";

#[test]
fn a_dedicated_worker_decodes_beside_the_window() {
    let mut t = page();
    t.js(WORKER);
    let mut d = Decoder::new();
    later(
        &mut t,
        &mut d,
        &format!(
            r#"
        const w = run({helpers:?}, `
            const v = make();
            v.configure(base);
            v.decode(chunk(100, 'key'));
            v.decode(chunk(101, 'delta'));
            await v.flush();
            let kept;
            const other = make(f => {{ kept = f; }});
            other.configure(base);
            other.decode(chunk(102, 'key'));
            await other.flush();
            postMessage([log.join(), (await VideoDecoder.isConfigSupported(base)).supported, kept], [kept]);
        `);
        // La ventana decodifica a la vez, con sus propios numeros.
        const mine = make(null, 'window ');
        mine.configure(base);
        mine.decode(chunk(7, 'key'));
        const asked = answer(w);
        w.postMessage(0);
        await mine.flush();
        const [seen, supported, frame] = await asked;
        eq(seen, 'out 100,out 101,out 102');
        eq(supported, true);
        eq([frame.timestamp, frame.format, frame.codedWidth].join(), '102,NV12,320');
        frame.close();
        eq(log.join(), 'window out 7');
        "#,
            helpers = HELPERS,
        ),
    );
    assert_eq!(d.ops.iter().filter(|o| o.starts_with("open")).count(), 3, "{:?}", d.ops);
    assert_eq!(d.ops.iter().filter(|o| *o == "free").count(), 4, "{:?}", d.ops);
}

#[test]
fn a_worker_that_ends_leaves_no_decoder_open() {
    let mut t = page();
    t.js(WORKER);
    let mut d = Decoder::new();
    for end in ["w.terminate()", "w.postMessage(1)"] {
        later(
            &mut t,
            &mut d,
            &format!(
                r#"
            const w = run({helpers:?}, `
                if (e.data) {{ self.close(); return; }}
                const v = make();
                v.configure(base);
                v.decode(chunk(0, 'key'));
                await v.flush();
                postMessage('open');
            `);
            const asked = answer(w);
            w.postMessage(0);
            eq(await asked, 'open');
            {end};
            "#,
                helpers = HELPERS,
            ),
        );
        t.wait_until(|t| {
            d.serve(t);
            d.sessions.is_empty()
        });
        assert!(d.sessions.is_empty(), "{end}: {:?}", d.ops);
    }
    assert_eq!(d.ops.iter().filter(|o| *o == "close").count(), 2, "{:?}", d.ops);
}

/// Como el marco en blanco, el worker que crea lo tiene y no decodifica.
#[test]
fn the_worker_of_a_blank_frame_has_it_and_does_not_decode() {
    let mut t = page();
    t.js(WORKER);
    let mut d = Decoder::new();
    later(
        &mut t,
        &mut d,
        r#"
        const f = document.createElement('iframe'); document.body.append(f);
        const src = `
            const v = new VideoDecoder({ output() {}, error: e => postMessage(e.name) });
            VideoDecoder.isConfigSupported({ codec: 'avc1.42001e' }).then(s => { postMessage(String(s.supported)); v.configure({ codec: 'avc1.42001e' }); });
        `;
        const w = new f.contentWindow.Worker(f.contentWindow.URL.createObjectURL(new f.contentWindow.Blob([src], { type: 'text/javascript' })));
        const seen = [];
        await new Promise(done => { w.onmessage = e => { if (seen.push(e.data) === 2) done(); }; });
        eq(seen.join(), 'false,NotSupportedError');
        "#,
    );
    assert!(d.ops.is_empty(), "{:?}", d.ops);
}

/// Con un decodificador abierto la pagina no entra en la cache de ida y vuelta.
#[test]
fn an_open_decoder_keeps_the_page_out_of_the_back_forward_cache() {
    let mut t = page();
    let mut d = Decoder::new();
    later(&mut t, &mut d, "self.v = make(); v.configure(base); v.decode(chunk(0, 'key')); await v.flush();");
    assert!(!t.page.freeze(&mut t.host));
    later(&mut t, &mut d, "v.close();");
    assert!(t.page.freeze(&mut t.host));
}
