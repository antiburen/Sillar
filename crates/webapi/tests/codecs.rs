//! WebCodecs, datos: `VideoFrame`, `AudioData`, los trozos codificados y `VideoColorSpace`. Los
//! valores que se comparan son los de Chrome 159 sin ventana, salvo donde se dice. Lo que necesita
//! pintar de verdad (lienzo, WebGL, workers) esta en las pruebas de sillar-engine.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::Window;
use sillar_webapi_host::canvas_api::{CanvasDone, CanvasWork};
use std::sync::{Mutex, MutexGuard};

/// Las pruebas que llenan la memoria van de una en una: el tope del proceso es de todas.
static HEAVY: Mutex<()> = Mutex::new(());

fn heavy() -> MutexGuard<'static, ()> {
    HEAVY.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Atajos: `rgba(w, h)` son bytes distinguibles y `frame(formato, w, h, extra)` un fotograma de ellos.
/// `run` apunta en `log` como acaba una promesa.
const PRELUDE: &str = "
self.rgba = (w, h) => { const a = new Uint8Array(w * h * 4); for (let i = 0; i < a.length; i++) a[i] = (i * 7) & 255; return a; };
self.frame = (format, w, h, extra) => new VideoFrame(rgba(w, h), Object.assign({ format, codedWidth: w, codedHeight: h, timestamp: 5 }, extra));
self.log = [];
self.run = (p, f) => p.then(v => log.push(f ? f(v) : 'ok'), e => log.push(e.name + ': ' + e.message));
self.r = x => x && [x.x, x.y, x.width, x.height].join(',');
";

fn page() -> Window {
    let (mut w, _) = window();
    js(&mut w, PRELUDE);
    w
}

fn log(w: &mut Window) -> String {
    w.run_tasks(100);
    js(w, "{ const out = log.join('|'); log.length = 0; out }")
}

#[test]
fn constructors_that_need_an_argument_say_so_in_their_length() {
    let mut w = page();
    check(
        &mut w,
        "eq([VideoFrame, AudioData, EncodedVideoChunk, EncodedAudioChunk, ImageDecoder, AudioDecoder, VideoColorSpace].map(c => c.length).join(), '1,1,1,1,1,1,0');",
    );
}

#[test]
fn video_frame_from_a_buffer() {
    let mut w = page();
    check(
        &mut w,
        r#"
        const f = frame('RGBA', 4, 2);
        eq(Object.prototype.toString.call(f), '[object VideoFrame]');
        eq([f.format, f.codedWidth, f.codedHeight, f.displayWidth, f.displayHeight, f.timestamp, f.duration, f.rotation, f.flip].join(), 'RGBA,4,2,4,2,5,,0,false');
        eq(r(f.codedRect), '0,0,4,2'); eq(r(f.visibleRect), '0,0,4,2');
        assert(f.visibleRect instanceof DOMRectReadOnly && f.colorSpace instanceof VideoColorSpace);
        assert(f.colorSpace === f.colorSpace);
        eq(JSON.stringify(f.colorSpace), '{"fullRange":true,"matrix":"rgb","primaries":"bt709","transfer":"iec61966-2-1"}');
        eq(JSON.stringify(frame('NV12', 4, 2).colorSpace), '{"fullRange":false,"matrix":"bt709","primaries":"bt709","transfer":"bt709"}');
        eq(JSON.stringify(frame('I420', 4, 2, { colorSpace: { matrix: 'bt709' } }).colorSpace), '{"fullRange":null,"matrix":"bt709","primaries":null,"transfer":null}');
        eq(JSON.stringify(f.metadata()), '{}');

        // El tamano codificado es el visible, alineado a las muestras.
        const odd = frame('I420', 3, 3);
        eq([odd.codedWidth, odd.codedHeight, r(odd.visibleRect), odd.displayWidth].join(' '), '4 4 0,0,3,3 3');
        const cut = frame('RGBA', 8, 8, { visibleRect: { x: 1, y: 3, width: 3, height: 2 }, duration: 7 });
        eq([cut.codedWidth, cut.codedHeight, r(cut.visibleRect), cut.duration].join(' '), '3 2 0,0,3,2 7');
        const turned = frame('RGBA', 8, 4, { rotation: 100, flip: true });
        eq([turned.rotation, turned.flip, turned.displayWidth, turned.displayHeight].join(), '90,true,4,8');
        eq(frame('RGBA', 8, 8, { displayWidth: 16, displayHeight: 4 }).displayWidth, 16);

        // De otro fotograma.
        const big = frame('RGBA', 8, 8, { duration: 3 });
        const part = new VideoFrame(big, { timestamp: 9, visibleRect: { x: 2, y: 2, width: 4, height: 4 } });
        eq([part.codedWidth, r(part.visibleRect), part.displayWidth, part.displayHeight, part.timestamp, part.duration].join(' '), '8 2,2,4,4 4 4 9 3');
        eq(new VideoFrame(big, { alpha: 'discard' }).format, 'RGBX');
        eq(new VideoFrame(big, { rotation: 90, flip: true }).rotation, 90);

        const c = f.clone();
        f.close(); f.close();
        eq([f.format, f.codedWidth, f.codedHeight, f.codedRect, f.visibleRect, f.displayWidth, f.timestamp, f.duration].join(), ',0,0,,,0,5,');
        eq(f.colorSpace.matrix, null);
        eq(c.codedWidth, 4);
        for (const g of [() => f.clone(), () => f.allocationSize(), () => new VideoFrame(f), () => f.metadata()]) throws(g, 'InvalidStateError');
        "#,
    );
    js(&mut w, "const gone = frame('RGBA', 2, 2); gone.close(); run(gone.copyTo(new Uint8Array(16)));");
    assert_eq!(log(&mut w), "InvalidStateError: Failed to execute 'copyTo' on 'VideoFrame': Cannot copy closed VideoFrame.");
}

#[test]
fn video_frame_refuses_bad_input() {
    let mut w = page();
    check(
        &mut w,
        r#"
        const init = extra => Object.assign({ format: 'RGBA', codedWidth: 4, codedHeight: 4, timestamp: 0 }, extra);
        const bad = (extra, data) => throws(() => new VideoFrame(data || rgba(4, 4), init(extra)), 'TypeError', JSON.stringify(extra));
        for (const name of ['format', 'codedWidth', 'codedHeight', 'timestamp']) bad({ [name]: undefined });
        bad({}, new Uint8Array(63));
        bad({ codedWidth: 0 }); bad({ codedHeight: -1 }); bad({ timestamp: NaN }); bad({ codedWidth: 2 ** 32 });
        bad({ codedWidth: 32768, codedHeight: 1 }); bad({ codedWidth: 16384, codedHeight: 16384 }); bad({ format: 'XYZ' });
        bad({ displayWidth: 4 }); bad({ displayWidth: 0, displayHeight: 0 });
        bad({ visibleRect: { x: 0, y: 0, width: 8, height: 4 } }); bad({ visibleRect: { x: 0, y: 0, width: 0, height: 4 } });
        bad({ format: 'I420', visibleRect: { x: 1, y: 0, width: 2, height: 2 } });
        bad({ layout: [] }); bad({ layout: [{ offset: 0, stride: 8 }] }); bad({ layout: [{ offset: 4294967295, stride: 16 }] });
        bad({ layout: [{ offset: 0 }] }); bad({ colorSpace: { matrix: 'zzz' } });
        throws(() => new VideoFrame(), 'TypeError'); throws(() => new VideoFrame(rgba(4, 4)), 'TypeError');
        throws(() => new VideoFrame('x', init()), 'TypeError'); throws(() => VideoFrame(rgba(4, 4), init()), 'TypeError');
        throws(() => Object.getOwnPropertyDescriptor(VideoFrame.prototype, 'format').get.call({}), 'TypeError');
        throws(() => VideoFrame.prototype.close.call(new VideoColorSpace()), 'TypeError');

        // `transfer` separa; no vale lo que no es un ArrayBuffer ni uno repetido.
        const data = rgba(2, 2);
        new VideoFrame(data, { format: 'RGBA', codedWidth: 2, codedHeight: 2, timestamp: 0, transfer: [data.buffer] });
        eq(data.length, 0);
        bad({ transfer: [rgba(1, 1)] });
        const twice = new ArrayBuffer(4);
        throws(() => new VideoFrame(rgba(4, 4), init({ transfer: [twice, twice] })), 'DataCloneError');
        eq(twice.byteLength, 4);

        // Un getter o un `valueOf` que separa los datos despues de leerlos: no llegan.
        const gone = rgba(4, 4);
        throws(() => new VideoFrame(gone, { format: 'RGBA', codedWidth: 4, codedHeight: 4, get timestamp() { gone.buffer.transfer(); return 0; } }), 'TypeError');
        const small = new ArrayBuffer(64, { maxByteLength: 64 });
        const view = new Uint8Array(small);
        throws(() => new VideoFrame(view, { format: 'RGBA', codedWidth: 4, codedHeight: 4, timestamp: { valueOf() { small.resize(8); return 0; } } }), 'TypeError');
        "#,
    );
}

#[test]
fn video_frame_copies_its_pixels() {
    let mut w = page();
    check(
        &mut w,
        r#"
        eq(frame('I420', 4, 2).allocationSize(), 12);
        eq(frame('NV12', 5, 3).allocationSize(), 27);
        eq(frame('RGBA', 4, 2).allocationSize({ format: 'BGRX' }), 32);
        eq(frame('I420', 4, 2).allocationSize({ format: 'RGBA' }), 32);
        eq(frame('I420', 8, 8).allocationSize({ rect: { x: 0, y: 0, width: 3, height: 3 } }), 17);
        eq(frame('I420', 4, 2).allocationSize({ layout: [{ offset: 20, stride: 8 }, { offset: 0, stride: 4 }, { offset: 10, stride: 4 }] }), 36);
        const f = frame('RGBA', 4, 2);
        throws(() => f.allocationSize({ format: 'I420' }), 'NotSupportedError');
        for (const o of [
            { rect: { x: 0, y: 0, width: 8, height: 2 } }, { rect: { x: 0, y: 0, width: 0, height: 2 } }, { rect: { x: -1, width: 2, height: 2 } },
            { layout: [] }, { layout: [{ offset: 0, stride: 8 }] }, { layout: [{ offset: 4294967295, stride: 16 }] },
            { layout: [{ offset: 0, stride: 4294967295 }] }, { format: 'zz' }, { colorSpace: 'zz' },
        ]) throws(() => f.allocationSize(o), 'TypeError', JSON.stringify(o));
        throws(() => frame('I420', 8, 8).allocationSize({ rect: { x: 1, y: 0, width: 2, height: 2 } }), 'TypeError');
        throws(() => frame('I420', 4, 4).allocationSize({ layout: [{ offset: 0, stride: 4 }, { offset: 0, stride: 2 }, { offset: 20, stride: 2 }] }), 'TypeError');
        "#,
    );
    js(
        &mut w,
        r#"
        const yuv = (y, u, v, extra) => new VideoFrame(new Uint8Array([y, y, y, y, u, v]), Object.assign({ format: 'I420', codedWidth: 2, codedHeight: 2, timestamp: 0 }, extra));
        const to = (f, o) => { const d = new Uint8Array(f.allocationSize(o)); run(f.copyTo(d, o), l => JSON.stringify(l) + ' ' + d.slice(0, 8).join()); };
        to(frame('I420', 5, 3));
        to(frame('RGBA', 4, 2), { rect: { x: 1, y: 1, width: 2, height: 1 } });
        to(frame('RGBA', 4, 2), { format: 'BGRX' });
        to(frame('RGBX', 4, 2), { format: 'RGBA' });
        to(yuv(81, 90, 240), { format: 'RGBA' });
        to(yuv(81, 90, 240, { colorSpace: { matrix: 'smpte170m', fullRange: true } }), { format: 'BGRA' });
        to(frame('RGBA', 2, 1), { layout: [{ offset: 4, stride: 12 }] });
        to(new VideoFrame(frame('RGBA', 2, 1, { colorSpace: {} }), { alpha: 'discard' }), { format: 'RGBA' });
        "#,
    );
    assert_eq!(
        log(&mut w),
        [
            r#"[{"offset":0,"stride":5},{"offset":15,"stride":3},{"offset":21,"stride":3}] 0,7,14,21,28,35,42,49"#,
            r#"[{"offset":0,"stride":8}] 140,147,154,161,168,175,182,189"#,
            r#"[{"offset":0,"stride":16}] 14,7,0,255,42,35,28,255"#,
            // Chrome toma aqui el cuarto byte como alfa; la norma dice que un X es opaco.
            r#"[{"offset":0,"stride":16}] 0,7,14,255,28,35,42,255"#,
            r#"[{"offset":0,"stride":8}] 255,24,0,255,255,24,0,255"#,
            r#"[{"offset":0,"stride":8}] 14,14,238,255,14,14,238,255"#,
            r#"[{"offset":4,"stride":12}] 0,0,0,0,0,7,14,21"#,
            r#"[{"offset":0,"stride":8}] 0,7,14,255,28,35,42,255"#,
        ]
        .join("|")
    );
}

/// Las opciones de `copyTo` se leen antes de tocar el destino: un `valueOf` que lo separa, lo
/// encoge o cierra el fotograma no escribe fuera ni deja nada a medias.
#[test]
fn hostile_options_cannot_move_the_destination() {
    let mut w = page();
    js(
        &mut w,
        r#"
        const off = f => ({ layout: [{ offset: { valueOf() { f(); return 0; } }, stride: 16 }] });
        let d = new Uint8Array(32);
        run(frame('RGBA', 4, 2).copyTo(d, off(() => d.buffer.transfer())));
        const rab = new ArrayBuffer(32, { maxByteLength: 32 });
        const view = new Uint8Array(rab);
        run(frame('RGBA', 4, 2).copyTo(view, off(() => rab.resize(16))), () => 'escrito');
        const f = frame('RGBA', 4, 2);
        const out = new Uint8Array(32);
        run(f.copyTo(out, off(() => f.close())), () => 'copia ' + out.slice(0, 4).join());
        run(frame('RGBA', 4, 2).copyTo(new Uint8Array(31)));
        run(frame('RGBA', 4, 2).copyTo('x'));
        "#,
    );
    let out = log(&mut w);
    let lines: Vec<&str> = out.split('|').collect();
    let small = "TypeError: Failed to execute 'copyTo' on 'VideoFrame': destination is not large enough.";
    assert_eq!(lines[0], small, "separado");
    assert_eq!(lines[1], small, "encogido");
    // Lo que se pidio con el fotograma abierto se copia, como en Chrome.
    assert_eq!(lines[2], "copia 0,7,14,21");
    assert_eq!(lines[3], small);
    assert!(lines[4].starts_with("TypeError: "), "{out}");
}

#[test]
fn audio_data() {
    let mut w = page();
    check(
        &mut w,
        r#"
        self.audio = extra => new AudioData(Object.assign({ format: 's16', sampleRate: 48000, numberOfFrames: 4, numberOfChannels: 2, timestamp: 7,
            data: new Int16Array([1, -2, 32767, -32768, 5, 6, 7, 8]) }, extra));
        const a = audio();
        eq([a.format, a.sampleRate, a.numberOfFrames, a.numberOfChannels, a.duration, a.timestamp].join(), 's16,48000,4,2,83,7');
        eq(a.allocationSize({ planeIndex: 0 }), 16);
        eq(a.allocationSize({ planeIndex: 0, frameOffset: 1, frameCount: 2 }), 8);
        eq(a.allocationSize({ planeIndex: 1, format: 'f32-planar' }), 16);
        const to = (Type, o) => { const d = new Type(a.allocationSize(o) / Type.BYTES_PER_ELEMENT); a.copyTo(d, o); return Array.from(d).join(); };
        eq(to(Int16Array, { planeIndex: 0, frameOffset: 2 }), '5,6,7,8');
        eq(to(Uint8Array, { planeIndex: 0, format: 'u8' }), '128,127,255,0,128,128,128,128');
        eq(to(Int32Array, { planeIndex: 0, format: 's32' }), '65538,-131072,2147483647,-2147483648,327690,393228,458766,524304');
        eq(to(Int16Array, { planeIndex: 1, format: 's16-planar' }), '-2,-32768,6,8');
        const f = new Float32Array(4); a.copyTo(f, { planeIndex: 1, format: 'f32-planar' });
        eq(f[0], -2 / 32768); eq(f[1], -1); eq(f[2], Math.fround(6 / 32767));
        // De planos a intercalado.
        const p = new AudioData({ format: 's16-planar', sampleRate: 8000, numberOfFrames: 2, numberOfChannels: 2, timestamp: 0, data: new Int16Array([1, 2, 3, 4]) });
        const d = new Int16Array(4); p.copyTo(d, { planeIndex: 0, format: 's16' }); eq(d.join(), '1,3,2,4');

        for (const o of [{ planeIndex: 1 }, { planeIndex: 0, frameOffset: 4 }, { planeIndex: 0, frameOffset: 2, frameCount: 3 }]) throws(() => a.allocationSize(o), 'RangeError');
        throws(() => a.allocationSize({}), 'TypeError');
        throws(() => a.copyTo(new Int16Array(3), { planeIndex: 0 }), 'RangeError');
        throws(() => a.copyTo('x', { planeIndex: 0 }), 'TypeError');
        for (const bad of [{ sampleRate: 0 }, { numberOfFrames: 0 }, { numberOfChannels: 0 }, { data: new Int16Array(7) }, { format: 'x' }, { timestamp: undefined }, { sampleRate: Infinity }])
            throws(() => audio(bad), 'TypeError', JSON.stringify(bad));
        throws(() => audio({ sampleRate: 1 }), 'NotSupportedError');
        throws(() => audio({ numberOfChannels: 33, numberOfFrames: 1, data: new Int16Array(33) }), 'NotSupportedError');
        // Un producto que no cabe en 32 bits no engana.
        throws(() => audio({ numberOfFrames: 4294967295, numberOfChannels: 32 }), 'TypeError');

        const c = a.clone();
        const given = new Int16Array(8);
        audio({ data: given, transfer: [given.buffer] }); eq(given.length, 0);
        a.close();
        eq([a.format, a.sampleRate, a.numberOfFrames, a.numberOfChannels, a.duration, a.timestamp].join(), ',0,0,0,0,7');
        for (const g of [() => a.clone(), () => a.allocationSize({ planeIndex: 0 }), () => a.copyTo(new Int16Array(8), { planeIndex: 0 })]) throws(g, 'InvalidStateError');
        eq(c.numberOfFrames, 4);
        // Cerrar desde las opciones: ni se copia ni se rompe nada.
        throws(() => c.copyTo(new Int16Array(8), { get planeIndex() { c.close(); return 0; } }), 'InvalidStateError');
        "#,
    );
}

#[test]
fn encoded_chunks_and_color_space() {
    let mut w = page();
    check(
        &mut w,
        r#"
        for (const C of [EncodedVideoChunk, EncodedAudioChunk]) {
            const c = new C({ type: 'key', timestamp: 3, data: new Uint8Array([1, 2, 3]) });
            eq([c.type, c.timestamp, c.duration, c.byteLength].join(), 'key,3,,3');
            const d = new Uint8Array(4); c.copyTo(d); eq(d.join(), '1,2,3,0');
            throws(() => c.copyTo(new Uint8Array(2)), 'TypeError');
            throws(() => c.copyTo(null), 'TypeError');
            throws(() => new C({ type: 'x', timestamp: 0, data: new Uint8Array(1) }), 'TypeError');
            throws(() => new C({ type: 'key', data: new Uint8Array(1) }), 'TypeError');
            throws(() => new C({ timestamp: 0, data: new Uint8Array(1) }), 'TypeError');
            throws(() => new C({ type: 'key', timestamp: 0 }), 'TypeError');
            eq(new C({ type: 'delta', timestamp: -1.7, duration: 4, data: new ArrayBuffer(0) }).timestamp, -1);
            const given = new Uint8Array(3);
            eq(new C({ type: 'key', timestamp: 0, data: given, transfer: [given.buffer] }).byteLength, 3);
            eq(given.length, 0);
        }
        const video = new EncodedVideoChunk({ type: 'key', timestamp: 0, data: new Uint8Array(1) });
        throws(() => EncodedAudioChunk.prototype.copyTo.call(video, new Uint8Array(1)), 'TypeError');
        eq(JSON.stringify(new VideoColorSpace()), '{"fullRange":null,"matrix":null,"primaries":null,"transfer":null}');
        const cs = new VideoColorSpace({ primaries: 'bt2020', transfer: 'pq', matrix: 'bt2020-ncl', fullRange: false });
        eq([cs.primaries, cs.transfer, cs.matrix, cs.fullRange].join(), 'bt2020,pq,bt2020-ncl,false');
        throws(() => new VideoColorSpace({ transfer: 'x' }), 'TypeError');
        throws(() => new VideoColorSpace(3), 'TypeError');
        "#,
    );
}

/// Giros y espejos compuestos, el recorte de un bufer descrito entero, el relleno de `RGBX` y lo
/// que queda al cerrar.
#[test]
fn orientation_crops_and_closed_frames() {
    let mut w = page();
    check(
        &mut w,
        r#"
        const turn = (rotation, flip) => { const f = frame('RGBA', 2, 2, { rotation, flip }); return f.rotation + ' ' + f.flip; };
        eq([turn(-315), turn(-45), turn(45), turn(134), turn(405)].join(), '90 false,0 false,90 false,90 false,90 false');
        eq(turn(1e20), '270 false');
        throws(() => turn(Infinity), 'TypeError');
        const base = frame('RGBA', 4, 2, { rotation: 90, flip: true });
        const over = new VideoFrame(base, { rotation: 90, flip: true });
        eq([over.rotation, over.flip, over.displayWidth].join(), '0,false,4');
        const plain = new VideoFrame(frame('RGBA', 4, 2, { rotation: 90 }), { rotation: 90 });
        eq([plain.rotation, plain.flip].join(), '180,false');

        // I420 de 4 x 4 entero; se toma el cuadro de 2 x 2 de abajo a la derecha.
        const yuv = new Uint8Array([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 20, 21, 22, 23, 30, 31, 32, 33]);
        const init = { format: 'I420', codedWidth: 4, codedHeight: 4, timestamp: 0, duration: 8 };
        const cut = new VideoFrame(yuv, Object.assign({ visibleRect: { x: 2, y: 2, width: 2, height: 2 } }, init));
        const out = new Uint8Array(cut.allocationSize());
        cut.copyTo(out);
        eq(out.join(), '10,11,14,15,23,33');
        // El bufer ha de cubrir el tamano codificado, no solo lo visible.
        throws(() => new VideoFrame(yuv.subarray(0, 23), Object.assign({ visibleRect: { x: 0, y: 0, width: 2, height: 2 } }, init)), 'TypeError');

        for (const format of ['RGBX', 'BGRX']) {
            const x = frame(format, 2, 1), bytes = new Uint8Array(8);
            x.copyTo(bytes);
            eq(bytes.join(), '0,7,14,255,28,35,42,255');
        }
        for (const format of ['RGBX', 'BGRX']) {
            const bytes = new Uint8Array(8);
            frame('RGBA', 2, 1).copyTo(bytes, { format });
            eq([bytes[3], bytes[7]].join(), '255,255');
        }
        // Una presentacion que al recortar redondea a cero se rechaza.
        const tiny = frame('RGBA', 300, 8, { displayWidth: 1280, displayHeight: 1 });
        throws(() => new VideoFrame(tiny, { visibleRect: { x: 0, y: 0, width: 2, height: 2 }, rotation: 0 }), 'TypeError');
        const dropped = new ArrayBuffer(4);
        structuredClone(dropped, { transfer: [dropped] });
        const source = rgba(2, 1);
        throws(() => new VideoFrame(source, { format: 'RGBA', codedWidth: 2, codedHeight: 1, timestamp: 0, transfer: [source.buffer, dropped] }), 'DataCloneError');
        eq(source.length, 8);
        cut.close();
        eq([cut.duration, cut.timestamp, cut.codedWidth, cut.visibleRect, cut.colorSpace.matrix, cut.rotation, cut.flip].join(), '8,0,0,,,0,false');
        "#,
    );
}

/// Los tres `copyTo` y los constructores admiten `SharedArrayBuffer`, sin tocar el relleno.
#[test]
fn shared_buffers_are_allowed() {
    let mut w = page();
    check(
        &mut w,
        r#"
        const shared = n => new Uint8Array(new (new WebAssembly.Memory({ initial: 1, maximum: 1, shared: true }).buffer.constructor)(n));
        const src = shared(8); src.set(rgba(2, 1));
        const init = { format: 'RGBA', codedWidth: 2, codedHeight: 1, timestamp: 0 };
        const f = new VideoFrame(src, init);
        const out = shared(16).fill(1);
        f.copyTo(out, { layout: [{ offset: 4, stride: 8 }] });
        eq(out.join(), '1,1,1,1,0,7,14,21,28,35,42,49,1,1,1,1');
        const chunk = new EncodedVideoChunk({ type: 'key', timestamp: 0, data: src });
        const bytes = shared(8);
        chunk.copyTo(bytes);
        eq(bytes.join(), src.join());
        const audio = new AudioData({ format: 'u8', sampleRate: 8000, numberOfFrames: 8, numberOfChannels: 1, timestamp: 0, data: src });
        const heard = shared(8);
        audio.copyTo(heard, { planeIndex: 0 });
        eq(heard.join(), src.join());
        run(f.copyTo(shared(4)));
        "#,
    );
    assert_eq!(log(&mut w), "TypeError: Failed to execute 'copyTo' on 'VideoFrame': destination is not large enough.");
}

/// Se clonan, pero no se guardan: ni en el historial ni, por la misma via, en `IndexedDB`.
#[test]
fn codec_data_is_cloned_but_not_stored() {
    let mut w = page();
    check(
        &mut w,
        r#"
        const chunk = new EncodedVideoChunk({ type: 'key', timestamp: 3, data: new Uint8Array(1) });
        const audio = new AudioData({ format: 'u8', sampleRate: 8000, numberOfFrames: 1, numberOfChannels: 1, timestamp: 0, data: new Uint8Array(1) });
        for (const value of [frame('RGBA', 2, 1), audio, chunk]) {
            eq(String(structuredClone(value)), String(value));
            throws(() => history.pushState(value, ''), 'DataCloneError');
            throws(() => history.replaceState({ value }, ''), 'DataCloneError');
            throws(() => new Notification('t', { data: value }), 'DataCloneError');
        }
        eq(structuredClone(chunk).timestamp, 3);
        "#,
    );
}

/// Diez mil fotogramas sin cerrar ni guardar se recogen; guardados, el que ya no cabe lanza y el
/// proceso sigue. Soltar (con `close` o sin el) deja crear otra vez.
#[test]
fn frames_that_are_never_closed_are_collected_or_refused() {
    let _one = heavy();
    let mut w = page();
    check(
        &mut w,
        r#"
        const small = rgba(64, 64);
        const init = (w, h) => ({ format: 'RGBA', codedWidth: w, codedHeight: h, timestamp: 0 });
        for (let i = 0; i < 10000; i++) new VideoFrame(small, init(64, 64));
        // 2048 x 2048 x 4 = 16 MiB; el tope del documento son 512 MiB.
        const big = new Uint8Array(2048 * 2048 * 4);
        for (let i = 0; i < 100; i++) new VideoFrame(big, init(2048, 2048));
        const held = [];
        let error;
        try { for (let i = 0; i < 100; i++) held.push(new VideoFrame(big, init(2048, 2048))); } catch (e) { error = e; }
        eq(error && error.name, 'QuotaExceededError');
        assert(held.length >= 28 && held.length <= 32, held.length);
        // Los clones comparten los pixeles: no cuentan otra vez.
        for (let i = 0; i < 100; i++) held.push(held[0].clone());
        // El tope es de todos: ni audio ni trozos.
        const audio = () => new AudioData({ format: 'f32', sampleRate: 8000, numberOfFrames: 1 << 22, numberOfChannels: 1, timestamp: 0, data: big });
        throws(audio, 'QuotaExceededError');
        throws(() => new EncodedVideoChunk({ type: 'key', timestamp: 0, data: big }), 'QuotaExceededError');
        // Muchas negativas seguidas no tardan ni rompen nada.
        for (let i = 0; i < 200; i++) throws(() => new VideoFrame(big, init(2048, 2048)), 'QuotaExceededError');
        held[1].close();
        held[1] = new VideoFrame(big, init(2048, 2048));
        // Sin `close`: basta con dejar de tenerlos.
        held.length = 0;
        let made;
        for (let i = 0; i < 40 && !made; i++) { try { made = new VideoFrame(big, init(2048, 2048)); } catch (e) { eq(e.name, 'QuotaExceededError'); } }
        assert(made, 'tras soltarlos se puede crear otra vez');
        "#,
    );
}

/// Llena la memoria con fotogramas de 16 MiB hasta que no cabe otro, los cierra y da cuantos eran.
const COUNT: &str = "
self.big = new Uint8Array(2048 * 2048 * 4);
self.held = [];
self.make = () => new VideoFrame(big, { format: 'RGBA', codedWidth: 2048, codedHeight: 2048, timestamp: 0 });
self.fill = () => { try { while (held.length < 64) held.push(make()); } catch (e) { if (e.name !== 'QuotaExceededError') throw e; } return held.length; };
self.count = () => { const n = fill(); held.forEach(f => f.close()); held = []; return n; };
";

/// Al cerrarse un documento se suelta todo lo suyo: tres seguidos caben aunque ninguno cierre nada.
#[test]
fn a_closed_document_releases_its_frames() {
    let _one = heavy();
    for round in 0..3 {
        let mut w = page();
        js(&mut w, COUNT);
        let n: u32 = js(&mut w, "String(fill())").parse().expect("un numero");
        assert!((28..=32).contains(&n), "vuelta {round}: {n}");
    }
}

/// `gif(n)` es un GIF de 2 x 1 con `n` fotogramas y `bmp` una imagen fija de un pixel; `ask` pide un
/// fotograma y apunta como acaba.
const DECODING: &str = "
self.gif = n => { const b = [...'GIF89a'].map(c => c.charCodeAt(0)); b.push(2, 0, 1, 0, 0x80, 0, 0, 255, 0, 0, 0, 0, 255); for (let i = 0; i < n; i++) b.push(0x2c, 0, 0, 0, 0, 2, 0, 1, 0, 0, 2, 2, 0x04, 0x0a, 0); b.push(0x3b); return new Uint8Array(b); };
self.bmp = () => { const b = new Uint8Array(58), v = new DataView(b.buffer); b.set([66, 77]); v.setUint32(2, 58, true); v.setUint32(10, 54, true); v.setUint32(14, 40, true); v.setUint32(18, 1, true); v.setUint32(22, 1, true); v.setUint16(26, 1, true); v.setUint16(28, 24, true); return b; };
self.open = (data, type) => self.d = new ImageDecoder({ data, type });
self.ask = frameIndex => { run(d.decode({ frameIndex }), r => 'ok ' + r.image.timestamp); };
";

/// Corre lo que la ventana mando a otro hilo (un trabajo) y dice cuantos fotogramas costo.
fn run_held(sh: &Shared) -> (u32, CanvasDone, u64) {
    let mut held = std::mem::take(&mut *sh.held.borrow_mut());
    assert_eq!(held.len(), 1);
    let (id, work) = held.remove(0);
    let CanvasWork::Run { job, .. } = work else { panic!("otro trabajo: {work:?}") };
    let before = sillar_webapi_decoders::frames_made();
    let done = CanvasDone::Ran((job.0)());
    (id, done, sillar_webapi_decoders::frames_made() - before)
}

/// Lo que otro hilo esta descomprimiendo deja de hacerse al cerrar, al reiniciar, al cambiar de
/// pista y al irse el documento.
#[test]
fn a_decode_that_is_no_longer_wanted_makes_no_frames() {
    let start = |data: &str, index: u32| {
        let (mut w, sh) = window();
        js(&mut w, PRELUDE);
        js(&mut w, DECODING);
        sh.hold_offload.set(true);
        js(&mut w, &format!("open({data}); ask({index}); 0"));
        w.run_tasks(100);
        (w, sh)
    };
    // Sin anular nada se hacen todos hasta el pedido.
    let (mut w, sh) = start("gif(100), 'image/gif'", 99);
    let (id, done, frames) = run_held(&sh);
    assert_eq!(frames, 100);
    w.offloaded(id, done);
    assert_eq!(log(&mut w), "ok 0");
    for (data, index) in [("gif(100), 'image/gif'", 99), ("bmp(), 'image/bmp'", 0)] {
        for stop in ["d.close()", "d.reset()", "d.tracks[0].selected = false"] {
            let (mut w, sh) = start(data, index);
            js(&mut w, &format!("{stop}; 0"));
            let (id, done, frames) = run_held(&sh);
            assert_eq!(frames, 0, "{data}: {stop}");
            w.offloaded(id, done);
            let out = log(&mut w);
            assert!(out.starts_with("AbortError: "), "{data}: {stop}: {out}");
            if stop == "d.close()" {
                continue;
            }
            // El decodificador sigue valiendo, y empieza de nuevo: de lo parado no quedo nada.
            let next = index.min(9);
            js(&mut w, &format!("d.tracks[0].selected = true; ask({next}); 0"));
            w.run_tasks(100);
            let (id, done, frames) = run_held(&sh);
            assert_eq!(frames, u64::from(next) + 1, "{data}: {stop}");
            w.offloaded(id, done);
            assert_eq!(log(&mut w), "ok 0", "{data}: {stop}");
        }
        let (w, sh) = start(data, index);
        drop(w);
        assert_eq!(run_held(&sh).2, 0, "{data}: documento cerrado");
    }
}

/// Igual con el audio: lo pedido y anulado no se decodifica, y lo que llegue tarde no se entrega.
#[test]
fn audio_that_is_no_longer_wanted_is_not_decoded() {
    let start = || {
        let (mut w, sh) = window();
        js(&mut w, PRELUDE);
        sh.hold_offload.set(true);
        js(
            &mut w,
            "self.out = 0;
            self.d = new AudioDecoder({ output: a => { out++; a.close(); }, error: e => { throw e; } });
            self.config = { codec: 'pcm-u8', sampleRate: 8000, numberOfChannels: 1 };
            self.ask = n => { for (let i = 0; i < n; i++) d.decode(new EncodedAudioChunk({ type: 'key', timestamp: i, data: new Uint8Array(8) })); };
            d.configure(config); ask(10); 0",
        );
        w.run_tasks(100);
        (w, sh)
    };
    // Sin anular nada se decodifica y se entrega todo.
    let (mut w, sh) = start();
    let (id, done, frames) = run_held(&sh);
    assert_eq!(frames, 10);
    w.offloaded(id, done);
    w.run_tasks(100);
    assert_eq!(js(&mut w, "out"), "10");
    for stop in ["d.close()", "d.reset()"] {
        let (mut w, sh) = start();
        js(&mut w, &format!("{stop}; 0"));
        let (id, done, frames) = run_held(&sh);
        assert_eq!(frames, 0, "{stop}");
        w.offloaded(id, done);
        w.run_tasks(100);
        assert_eq!(js(&mut w, "out"), "0", "{stop}");
        if stop == "d.reset()" {
            js(&mut w, "d.configure(config); ask(3); 0");
            w.run_tasks(100);
            let (id, done, frames) = run_held(&sh);
            assert_eq!(frames, 3);
            w.offloaded(id, done);
            w.run_tasks(100);
            assert_eq!(js(&mut w, "out"), "3");
        }
    }
    // Ya hecho cuando se anula: tampoco se entrega, ni se toma por lo que se pide despues.
    let (mut w, sh) = start();
    let (id, done, _) = run_held(&sh);
    js(&mut w, "d.reset(); d.configure(config); ask(3); 0");
    w.run_tasks(100);
    w.offloaded(id, done);
    w.run_tasks(100);
    assert_eq!(js(&mut w, "out"), "0");
    let (id, done, frames) = run_held(&sh);
    assert_eq!(frames, 3);
    w.offloaded(id, done);
    w.run_tasks(100);
    assert_eq!(js(&mut w, "out"), "3");
    let (w, sh) = start();
    drop(w);
    assert_eq!(run_held(&sh).2, 0, "documento cerrado");
}
