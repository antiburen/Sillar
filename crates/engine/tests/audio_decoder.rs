//! `AudioDecoder` con el resto del navegador: lo que da cada codec, el orden de sus avisos, parar a
//! medias, sus errores y sus topes. Lo que Chrome 159 hace se anoto con paginas propias.
#![forbid(unsafe_code)]

mod common;
use common::*;
use std::sync::{Mutex, MutexGuard};

/// Las pruebas que llenan la memoria van de una en una: el tope del proceso es de todas.
static HEAVY: Mutex<()> = Mutex::new(());

fn heavy() -> MutexGuard<'static, ()> {
    HEAVY.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Los trozos de cada codec son silencios (o constantes) hechos a mano.
const HELPERS: &str = "
self.assert = (c, m) => { if (!c) throw new Error(m === undefined ? 'assert' : String(m)); };
self.eq = (a, b, m) => { if (a !== b) throw new Error((m || 'eq') + ': ' + String(a).slice(0, 300) + ' != ' + String(b).slice(0, 300)); };
self.failure = p => p.then(v => { throw new Error('no fallo'); }, e => e.name + ': ' + e.message);
self.caught = f => { try { f(); } catch (e) { return e.name + ': ' + e.message; } return 'no lanzo'; };
self.bytes = list => new Uint8Array(list);
self.chunk = (timestamp, data, type) => new EncodedAudioChunk({ type: type || 'key', timestamp, data: bytes(data) });
self.pcm = (codec, sampleRate = 8000, numberOfChannels = 1) => ({ codec, sampleRate, numberOfChannels });
self.tick = () => new Promise(r => setTimeout(r, 0));
self.describe = a => [a.format, a.numberOfFrames, a.numberOfChannels, a.sampleRate, a.timestamp, a.duration].join(' ');
/// Configura, decodifica los trozos y vacia: lo que sale, o el fallo.
self.run = async (config, chunks, each = describe) => {
    const out = [];
    let failed;
    const d = new AudioDecoder({ output: a => { out.push(each(a)); a.close(); }, error: e => failed = e.name + ': ' + e.message });
    d.configure(config);
    chunks.forEach((data, i) => d.decode(chunk(1000 + i * 77777, data)));
    try { await d.flush(); } catch (e) { return failed === e.name + ': ' + e.message ? failed : 'solo flush: ' + e.message; }
    d.close();
    return out.join(', ');
};
self.aac = [0x21, 0x10, 0x04, 0x60, 0x8c, 0x1c];
self.adts = [0xff, 0xf1, 0x4c, 0x80, 0x01, 0xbf, 0xfc, ...aac];
self.mp3 = new Uint8Array(417);
mp3.set([0xff, 0xfb, 0x90, 0x00]);
self.opus = [0xfc, 0xff, 0xfe];
self.opusHead = bytes([79, 112, 117, 115, 72, 101, 97, 100, 1, 2, 0x38, 1, 0x80, 0xbb, 0, 0, 0, 0, 0]);
self.flacHead = bytes([102, 76, 97, 67, 128, 0, 0, 34, 18, 0, 18, 0, 0, 0, 0, 0, 0, 0, 10, 196, 66, 240, ...new Array(20).fill(0)]);
self.flacFrame = [255, 248, 121, 24, 0, 17, 255, 183, 0, 18, 52, 0, 254, 220, 62, 231];
self.vorbisHead = bytes([2, 30, 16, 1, 118, 111, 114, 98, 105, 115, 0, 0, 0, 0, 2, 128, 187, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 102, 1,
    3, 118, 111, 114, 98, 105, 115, 0, 0, 0, 0, 0, 0, 0, 0, 1,
    5, 118, 111, 114, 98, 105, 115, 0, 66, 67, 86, 1, 0, 2, 0, 0, 0, 16, 1, 0, 128, 226, 1, 0, 160, 98, 64, 0, 0, 0, 8, 0, 0, 24, 16, 0, 0, 0, 0, 0, 2, 0, 240, 1,
    0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128]);
";

fn page() -> Test {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html>");
    t.js(HELPERS);
    t
}

/// Corre `body` como funcion asincrona, atendiendo tareas y workers hasta que acabe.
fn later(t: &mut Test, body: &str) {
    t.js(&format!("window.done = ''; (async () => {{ {body}\n }})().then(() => done = 'ok', e => done = e + ' ' + e.stack); ''"));
    t.wait_until(|t| !t.js("done").is_empty());
    assert_eq!(t.js("done"), "ok", "{:?}", t.host.console);
}

/// El formato, las muestras, la frecuencia y las marcas de cada codec.
#[test]
fn every_codec_gives_what_chrome_gives() {
    let mut t = page();
    later(
        &mut t,
        r#"
        const lc = { codec: 'mp4a.40.2', sampleRate: 48000, numberOfChannels: 2 };
        const two = 'f32-planar 1024 2 48000 1000 21333, f32-planar 1024 2 48000 22333 21333';
        eq(await run(lc, [aac, aac]), two, 'aac');
        eq(await run({ ...lc, description: bytes([0x11, 0x90]) }, [aac, aac]), two, 'aac con description');
        eq(await run(lc, [adts, adts]), two, 'adts');
        // Con ADTS manda su cabecera, no lo pedido; dos tramas en un trozo salen juntas.
        eq(await run({ ...lc, sampleRate: 8000, numberOfChannels: 1 }, [[...adts, ...adts]]), 'f32-planar 2048 2 48000 1000 42666', 'adts doble');
        eq(await run({ codec: 'mp3', sampleRate: 8000, numberOfChannels: 1 }, [mp3, mp3]), 'f32-planar 1152 2 44100 1000 26122, f32-planar 1152 2 44100 27122 26122', 'mp3');
        const opus2 = { codec: 'opus', sampleRate: 8000, numberOfChannels: 2 };
        eq(await run({ ...opus2, description: opusHead }, [opus, opus]), 'f32 648 2 48000 1000 13500, f32 960 2 48000 14500 20000', 'opus');
        eq(await run(opus2, [opus]), 'f32 960 2 48000 1000 20000', 'opus sin description');
        const vorbis = { codec: 'vorbis', sampleRate: 8000, numberOfChannels: 2, description: vorbisHead };
        eq(await run(vorbis, [[0], [0], [0]]), 'f32-planar 32 2 48000 1000 666, f32-planar 32 2 48000 1666 666', 'vorbis');
        const flac = { codec: 'flac', sampleRate: 48000, numberOfChannels: 2, description: flacHead };
        eq(await run(flac, [flacFrame, flacFrame]), 's32 4608 2 44100 1000 104489, s32 4608 2 44100 105489 104489', 'flac');

        // Como Chrome, con una marca negativa la salida empieza donde acaba lo que el codec se traga.
        const early = async (config, chunks) => {
            const stamps = [];
            const d = new AudioDecoder({ output: a => { stamps.push(a.timestamp); a.close(); }, error: e => { throw e; } });
            d.configure(config);
            chunks.forEach((data, i) => d.decode(chunk(i * 20000 - 42, data)));
            await d.flush();
            return stamps.join();
        };
        eq(await early({ ...opus2, description: opusHead }, [opus, opus]), '6458,19958');
        eq(await early(vorbis, [[0], [0], [0]]), '625,1291');
        eq(await early(lc, [aac, aac]), '-42,21291');

        const values = (format, frames) => a => {
            const out = new format(a.numberOfFrames * a.numberOfChannels);
            a.copyTo(out, { planeIndex: 0, format: a.format.replace('-planar', '') });
            return describe(a) + ' ' + Array.from(out.slice(0, frames)).join(' ');
        };
        const long = (sample) => new Array(80).fill(sample).flat();
        eq(await run(pcm('ulaw'), [long(0x80)], values(Int16Array, 2)), 's16 80 1 8000 1000 10000 32124 32124');
        eq(await run(pcm('alaw'), [long(0x2a)], values(Int16Array, 1)), 's16 80 1 8000 1000 10000 -32256');
        eq(await run(pcm('pcm-u8'), [long(7)], values(Uint8Array, 1)), 'u8 80 1 8000 1000 10000 7');
        eq(await run(pcm('pcm-s16'), [long([1, 2])], values(Int16Array, 1)), 's16 80 1 8000 1000 10000 513');
        eq(await run(pcm('pcm-s24'), [long([1, 2, 3])], values(Int32Array, 1)), 's32 80 1 8000 1000 10000 50462976');
        eq(await run(pcm('pcm-s32'), [long([1, 2, 3, 4])], values(Int32Array, 1)), 's32 80 1 8000 1000 10000 67305985');
        eq(await run(pcm('pcm-f32'), [long([0, 0, 0x80, 0x3f])], values(Float32Array, 1)), 'f32-planar 80 1 8000 1000 10000 1');
        const flacValues = await run(flac, [flacFrame], values(Int32Array, 2));
        assert(flacValues.endsWith(' 305397760 -19136512'), flacValues);
        "#,
    );
}

/// `dequeue` antes de cada salida, `flush()` al final, todo en tareas; las marcas empiezan de nuevo
/// tras `flush()` y `configure()`, y entonces hace falta un trozo clave.
#[test]
fn events_and_flush_come_in_order() {
    let mut t = page();
    later(
        &mut t,
        r#"
        const log = [];
        const d = new AudioDecoder({ output: a => { log.push(`out ${a.timestamp} ${d.decodeQueueSize}`); a.close(); }, error: e => log.push(e.name) });
        d.ondequeue = () => log.push('dq ' + d.decodeQueueSize);
        const eighty = new Array(80).fill(0);
        eq(d.state, 'unconfigured');
        eq(d.configure(pcm('pcm-u8')), undefined);
        eq(d.state, 'configured');
        eq(caught(() => d.decode(chunk(0, eighty, 'delta'))), "DataError: Failed to execute 'decode' on 'AudioDecoder'");
        d.decode(chunk(5000, eighty));
        d.decode(chunk(777, eighty, 'delta'));
        eq(d.decodeQueueSize, 2);
        const f = d.flush().then(() => log.push('flush'));
        eq(caught(() => d.decode(chunk(0, eighty, 'delta'))), "DataError: Failed to execute 'decode' on 'AudioDecoder'");
        eq(log.length, 0);
        await f;
        eq(log.join(), 'dq 1,out 5000 1,dq 0,out 15000 0,flush');
        eq(d.state, 'configured');

        log.length = 0;
        d.decode(chunk(500000, eighty));
        // Volver a configurar no tira lo pedido, y las marcas siguen al siguiente trozo.
        d.configure(pcm('ulaw'));
        d.decode(chunk(900000, eighty));
        await d.flush();
        eq(log.join(), 'dq 1,out 500000 1,dq 0,out 900000 0');

        // Un trozo que no da nada solo avisa de que sale de la cola.
        log.length = 0;
        d.configure(pcm('pcm-s16'));
        d.decode(chunk(1, [9]));
        await d.flush();
        eq(log.join(), 'dq 0');

        // Muchos trozos, en varias tandas.
        log.length = 0;
        d.configure(pcm('pcm-u8'));
        d.ondequeue = null;
        for (let i = 0; i < 500; i++) d.decode(chunk(i, eighty));
        await d.flush();
        eq(log.length, 500);
        eq(log[499], 'out 4990000 0');
        "#,
    );
}

/// `reset()` y `close()` tiran lo pendiente, tambien desde dentro de los avisos.
#[test]
fn reset_and_close_half_way() {
    let mut t = page();
    later(
        &mut t,
        r#"
        const log = [];
        let inside = null;
        const d = new AudioDecoder({
            output: a => { log.push('out ' + a.timestamp); a.close(); if (inside === 'output') d.reset(); },
            error: e => log.push(e.name),
        });
        d.ondequeue = () => { log.push('dq ' + d.decodeQueueSize); if (inside === 'dequeue') d.close(); };
        const three = () => { d.configure(pcm('pcm-u8')); for (let i = 0; i < 3; i++) d.decode(chunk(i, [1, 2, 3, 4, 5, 6, 7, 8])); return d.flush(); };
        const settle = async () => { for (let i = 0; i < 20; i++) await tick(); };

        let f = failure(three());
        eq(d.reset(), undefined);
        eq([d.state, d.decodeQueueSize].join(), 'unconfigured,0');
        eq(await f, 'AbortError: Aborted due to reset()');
        await settle();
        eq(log.join(), 'dq 0');
        d.reset();

        log.length = 0; inside = 'output';
        eq(await failure(three()), 'AbortError: Aborted due to reset()');
        await settle();
        eq(log.join(), 'dq 2,out 0,dq 0');
        eq(d.state, 'unconfigured');

        // Despues de `reset()` sirve como nuevo.
        inside = null; log.length = 0;
        await three();
        eq(log.join(), 'dq 2,out 0,dq 1,out 1000,dq 0,out 2000');

        log.length = 0; inside = 'dequeue';
        eq(await failure(three()), 'AbortError: Aborted due to close()');
        await settle();
        eq(log.join(), 'dq 2,dq 0');
        eq(d.state, 'closed');
        eq(caught(() => d.close()), "InvalidStateError: Failed to execute 'close' on 'AudioDecoder': Cannot call 'close' on a closed codec.");
        eq(caught(() => d.reset()), "InvalidStateError: Failed to execute 'reset' on 'AudioDecoder': Cannot call 'reset' on a closed codec.");
        eq(caught(() => d.configure(pcm('ulaw'))), "InvalidStateError: Failed to execute 'configure' on 'AudioDecoder': Cannot call 'configure' on a closed codec.");
        eq(caught(() => d.decode(chunk(0, [1]))), "InvalidStateError: Failed to execute 'decode' on 'AudioDecoder': Cannot call 'decode' on a closed codec.");
        eq(await failure(d.flush()), "InvalidStateError: Failed to execute 'flush' on 'AudioDecoder': Cannot call 'flush' on a closed codec.");
        "#,
    );
}

/// Lo que no se puede decodificar cierra el decodificador: avisa a `error` y las promesas de
/// `flush()` fallan con lo mismo.
#[test]
fn errors_close_the_decoder() {
    let mut t = page();
    later(
        &mut t,
        r#"
        const log = [];
        const d = new AudioDecoder({ output: a => a.close(), error: e => log.push('error ' + e.name + ' ' + d.state) });
        d.ondequeue = () => log.push('dq ' + d.decodeQueueSize);
        d.configure(pcm('vp8'));
        eq(d.state, 'configured');
        d.decode(chunk(0, [1]));
        const f = failure(d.flush()).then(m => log.push('flush ' + m));
        await f;
        await tick();
        eq(log.join(), 'error NotSupportedError closed,flush NotSupportedError: Unknown or ambiguous codec name.,dq 0');
        eq(d.decodeQueueSize, 0);

        const stereo = (codec, extra) => ({ codec, sampleRate: 48000, numberOfChannels: 2, ...extra });
        const unsupported = 'Unsupported configuration. Check isConfigSupported() and separately verify the description (if required) prior to calling configure().';
        for (const codec of ['flac', 'vorbis']) {
            eq(await run(stereo(codec), []), 'NotSupportedError: Invalid config; description is required.', codec);
            eq(await run(stereo(codec, { description: bytes([]) }), []), 'NotSupportedError: Invalid config; description must not be empty.', codec);
            eq(await run(stereo(codec, { description: bytes([2, 1, 1, 1]) }), []), 'OperationError: ' + unsupported, codec);
        }
        eq(await run(stereo('opus', { description: bytes([]) }), []), 'NotSupportedError: Invalid config; description must not be empty (omit description if not needed).');
        eq(await run(stereo('opus', { description: bytes([1, 2, 3]) }), []), 'OperationError: ' + unsupported);
        eq(await run({ ...stereo('opus'), numberOfChannels: 3 }, []), 'NotSupportedError: Invalid config; description is required.');
        // HE-AAC no se decodifica, ni pidiendolo como AAC LC.
        eq(await run(stereo('mp4a.40.2', { description: bytes([0x2b, 0x92, 0x08, 0x00]) }), []), 'NotSupportedError: ' + unsupported);
        eq(await run(stereo('mp4a.40.5'), []), 'NotSupportedError: Unknown or ambiguous codec name.');

        const junk = new Array(100).fill(0xa5);
        eq(await run(stereo('opus'), [junk]), 'EncodingError: Decoding error.');
        eq(await run(stereo('mp4a.40.2'), [junk]), 'EncodingError: Decoding error.');
        for (const codec of ['opus', 'mp3', 'mp4a.40.2', 'pcm-s16'])
            eq(await run(stereo(codec), [[]]), 'EncodingError: Null or empty decoder buffer.', codec);
        // Como en Chrome, lo que no se entiende en MP3, FLAC o Vorbis se salta.
        eq(await run(stereo('mp3'), [[1, 2, 3], mp3]), 'f32-planar 1152 2 44100 78777 26122'.replace('78777', '1000'));
        eq(await run(stereo('flac', { description: flacHead }), [[1, 2, 3]]), '');
        eq(await run(stereo('vorbis', { description: vorbisHead }), [[1, 2, 3]]), '');

        // Una configuracion mala seguida de `reset()` no avisa de nada.
        log.length = 0;
        const quiet = new AudioDecoder({ output: a => a.close(), error: e => log.push(e.name) });
        quiet.configure(stereo('vorbis', { description: bytes([0]) }));
        quiet.reset();
        for (let i = 0; i < 20; i++) await tick();
        eq([log.join(), quiet.state].join(), ',unconfigured');
        "#,
    );
}

/// El constructor, `configure`, `decode` e `isConfigSupported` comprueban lo que se les da, y
/// `isConfigSupported` solo dice que si a lo que se decodifica.
#[test]
fn what_is_asked_is_checked() {
    let mut t = page();
    later(
        &mut t,
        r#"
        const is = async (codec, sampleRate = 48000, numberOfChannels = 2) => (await AudioDecoder.isConfigSupported({ codec, sampleRate, numberOfChannels })).supported;
        for (const codec of ['opus', 'Opus', 'vorbis', 'mp3', 'mp4a.69', 'mp4a.6B', 'mp4a.67', 'mp4a.40.2', 'mp4a.40.02', 'flac', 'fLaC', 'pcm-u8', 'pcm-s16', 'pcm-s24', 'pcm-s32', 'pcm-f32', 'ulaw', 'alaw'])
            eq(await is(codec), true, codec);
        for (const codec of ['mp4a.40.5', 'mp4a.40.29', 'mp4a.66', 'mp4a.6b', 'mp4a.40', 'aac', 'pcm', 'pcm-s16be', 'ac-3', 'vp8', 'foo', ' opus', 'opus ', 'audio/webm; codecs="opus"'])
            eq(await is(codec), false, codec);
        eq(await is('mp3', 48000, 6), false);
        eq(await is('opus', 48000, 9), false);
        eq(await is('pcm-s16', 100), false);
        eq(await is('pcm-s16', 48000, 32), true);

        const extra = bytes([1, 2]);
        const got = await AudioDecoder.isConfigSupported({ sampleRate: 44100.7, numberOfChannels: 2, description: extra, codec: 'opus', other: 1 });
        eq(Object.keys(got.config).join(), 'codec,description,numberOfChannels,sampleRate');
        eq([got.config.codec, got.config.sampleRate, got.config.numberOfChannels, got.config.description.constructor.name, new Uint8Array(got.config.description).join(), got.supported].join(), 'opus,44100,2,ArrayBuffer,1,2,true');

        const gone = new ArrayBuffer(4);
        structuredClone(gone, { transfer: [gone] });
        const bad = [
            [{ sampleRate: 1, numberOfChannels: 1 }, "Failed to read the 'codec' property from 'AudioDecoderConfig': Required member is undefined."],
            [{ codec: 'opus', sampleRate: 1 }, "Failed to read the 'numberOfChannels' property from 'AudioDecoderConfig': Required member is undefined."],
            [{ codec: '', sampleRate: 1, numberOfChannels: 1 }, 'Invalid codec; codec is required.'],
            [{ codec: 'opus', sampleRate: 0, numberOfChannels: 1 }, 'Invalid sample rate; sample rate must be non-zero, received 0.'],
            [{ codec: 'opus', sampleRate: 1, numberOfChannels: 0 }, 'Invalid channel count; channel count must be non-zero, received 0.'],
            [{ codec: 'opus', sampleRate: -1, numberOfChannels: 1 }, "Failed to read the 'sampleRate' property from 'AudioDecoderConfig': Value is outside the 'unsigned long' value range."],
            [{ codec: 'opus', sampleRate: 1, numberOfChannels: 1, description: gone }, "The 'description' is not a usable ArrayBuffer or ArrayBufferView."],
        ];
        const d = new AudioDecoder({ output() {}, error() {} });
        for (const [config, message] of bad) {
            eq(await failure(AudioDecoder.isConfigSupported(config)), "TypeError: Failed to execute 'isConfigSupported' on 'AudioDecoder': " + message);
            eq(caught(() => d.configure(config)), "TypeError: Failed to execute 'configure' on 'AudioDecoder': " + message);
        }
        eq(d.state, 'unconfigured');

        const what = "TypeError: Failed to construct 'AudioDecoder': ";
        eq(caught(() => new AudioDecoder()).slice(0, 10), 'TypeError:');
        eq(caught(() => new AudioDecoder(5)), what + "The provided value is not of type 'AudioDecoderInit'.");
        eq(caught(() => new AudioDecoder({})), what + "Failed to read the 'error' property from 'AudioDecoderInit': Required member is undefined.");
        eq(caught(() => new AudioDecoder({ error() {}, output: 1 })), what + "Failed to read the 'output' property from 'AudioDecoderInit': The given value is not a function.");

        eq(caught(() => d.decode(chunk(0, [1]))), "InvalidStateError: Failed to execute 'decode' on 'AudioDecoder': Cannot call 'decode' on an unconfigured codec.");
        eq(await failure(d.flush()), "InvalidStateError: Failed to execute 'flush' on 'AudioDecoder': Cannot call 'flush' on an unconfigured codec.");
        d.configure(pcm('ulaw'));
        const video = new EncodedVideoChunk({ type: 'key', timestamp: 0, data: bytes([1]) });
        for (const wrong of [video, {}, null])
            eq(caught(() => d.decode(wrong)), "TypeError: Failed to execute 'decode' on 'AudioDecoder': parameter 1 is not of type 'EncodedAudioChunk'.");
        eq(caught(() => d.decode()).slice(0, 10), 'TypeError:');

        eq(Object.getOwnPropertyNames(AudioDecoder.prototype).sort().join(), 'close,configure,constructor,decode,decodeQueueSize,flush,ondequeue,reset,state');
        eq([AudioDecoder.length, d.configure.length, d.decode.length, d.flush.length, AudioDecoder.isConfigSupported.length].join(), '1,1,1,0,1');
        assert(d instanceof EventTarget);
        "#,
    );
}

/// La cola tiene tope de bytes y de llamadas; pasado, el decodificador se cierra con un error.
#[test]
fn the_queue_is_bounded() {
    let _one = heavy();
    let mut t = page();
    later(
        &mut t,
        r#"
        let outputs = 0, errors = [];
        const make = () => new AudioDecoder({ output: a => { outputs++; a.close(); }, error: e => errors.push(e.name + ': ' + e.message) });
        const full = 'QuotaExceededError: The decoder has too much pending work.';
        const big = new EncodedAudioChunk({ type: 'key', timestamp: 0, data: new Uint8Array(1 << 20) });
        // 64 MiB caben; uno mas, no.
        let d = make();
        d.configure(pcm('pcm-u8'));
        for (let i = 0; i < 64; i++) d.decode(big);
        await d.flush();
        eq([outputs, errors.length, d.state].join(), '64,0,configured');
        for (let i = 0; i < 65; i++) d.decode(big);
        eq([d.decodeQueueSize, d.state].join(), '64,configured');
        eq(await failure(d.flush()), full);
        eq([outputs, errors.join(), d.state, d.decodeQueueSize].join(), ['64', full, 'closed', 0].join());

        // Un trozo demasiado grande.
        errors = [];
        d = make();
        d.configure(pcm('pcm-u8'));
        d.decode(chunk(0, new Uint8Array((16 << 20) + 1)));
        eq(await failure(d.flush()), full);

        // Las llamadas, aunque no pesen.
        errors = [];
        d = make();
        d.configure(pcm('pcm-s16'));
        const tiny = chunk(0, [1]);
        for (let i = 0; i <= 1 << 18; i++) d.decode(tiny);
        eq(await failure(d.flush()).then(m => m.split(':')[0]), 'QuotaExceededError');
        eq([errors.join(), d.state].join(), [full, 'closed'].join());
        "#,
    );
}

/// Sin sitio para lo que salga, el decodificador no decodifica: espera a que se cierren datos. Lo
/// decodificado cuenta desde que llega.
#[test]
fn it_waits_for_memory() {
    let _one = heavy();
    let mut t = page();
    later(
        &mut t,
        r#"
        const held = [], big = new Uint8Array(16 << 20);
        const fill = size => {
            const data = big.subarray(0, size);
            try {
                for (;;) held.push(new AudioData({ format: 'u8', sampleRate: 48000, numberOfFrames: size, numberOfChannels: 1, timestamp: 0, data }));
            } catch (e) { if (e.name !== 'QuotaExceededError') throw e; }
        };
        const four = new EncodedAudioChunk({ type: 'key', timestamp: 0, data: big.subarray(0, 4 << 20) });
        const small = new EncodedAudioChunk({ type: 'key', timestamp: 0, data: big.subarray(0, 80) });
        // Quedan menos de 2 MiB libres.
        fill(16 << 20);
        fill(2 << 20);
        // Lo que vuelve de otros hilos llega en el orden en que se mando: cuando esta imagen esta,
        // lo que un decodificador hubiera mandado antes tambien.
        const gif = bytes([71, 73, 70, 56, 57, 97, 1, 0, 1, 0, 0x80, 0, 0, 255, 0, 0, 0, 0, 255, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3b]);
        const others = async () => {
            // Dos veces: tras la primera, la tarea que mandaria lo del decodificador ya ha pasado.
            for (let round = 0; round < 2; round++) {
                const picture = new ImageDecoder({ data: gif, type: 'image/gif' });
                (await picture.decode()).image.close();
                picture.close();
            }
            for (let i = 0; i < 20; i++) await tick();
        };
        let outputs = 0, dequeues = 0, flushed = false;
        const make = error => new AudioDecoder({ output: a => { outputs++; a.close(); }, error });
        const d = make(e => { throw e; });
        d.ondequeue = () => dequeues++;
        d.configure(pcm('ulaw'));
        d.decode(four);
        d.decode(four);
        const f = d.flush().then(() => flushed = true);
        await others();
        eq([outputs, dequeues, flushed, d.decodeQueueSize, d.state].join(), '0,0,false,2,configured');
        // Cerrar uno de los que llenan basta.
        held.shift().close();
        await f;
        eq([outputs, dequeues, d.decodeQueueSize].join(), '2,2,0');

        // Sitio para apartar, pero no para lo que sale de un trozo suelto: error.
        fill(2 << 20);
        held.pop().close();
        let failed;
        const g = make(e => failed = e.name + ': ' + e.message);
        g.configure(pcm('ulaw'));
        g.decode(four);
        const message = 'QuotaExceededError: There is not enough memory for the decoded audio.';
        eq(await failure(g.flush()), message);
        eq([failed, g.state].join(), message + ',closed');

        // Sitio para apartar uno solo: el segundo decodificador sigue cuando el primero recibe lo
        // suyo, sin que nadie cierre nada.
        fill(64 << 10);
        held.splice(held.findIndex(a => a.numberOfFrames === 2 << 20), 1)[0].close();
        const kept = [];
        const both = [0, 1].map(() => {
            const x = new AudioDecoder({ output: a => kept.push(a), error: e => { throw e; } });
            x.configure(pcm('ulaw'));
            x.decode(small);
            return x.flush();
        });
        await Promise.all(both);
        eq(kept.length, 2);
        kept.concat(held).forEach(a => a.close());
        "#,
    );
}

/// En un worker dedicado, igual; en un contexto no seguro, no existe.
#[test]
fn in_a_worker_and_only_when_secure() {
    let mut t = page();
    later(
        &mut t,
        r#"
        const src = `onmessage = () => {
            const out = [];
            let inside = true;
            const d = new AudioDecoder({ output: a => { out.push([a.format, a.numberOfFrames, a.timestamp, inside].join(' ')); a.close(); }, error: e => out.push(e.name) });
            d.configure({ codec: 'ulaw', sampleRate: 8000, numberOfChannels: 1 });
            d.decode(new EncodedAudioChunk({ type: 'key', timestamp: 7, data: new Uint8Array(80) }));
            d.decode(new EncodedAudioChunk({ type: 'key', timestamp: 0, data: new Uint8Array(80) }));
            d.flush().then(() => postMessage(out.join()));
            inside = false;
        };`;
        const worker = new Worker(URL.createObjectURL(new Blob([src], { type: 'text/javascript' })));
        const out = await new Promise((done, fail) => { worker.onmessage = e => done(e.data); worker.onerror = e => fail(e.message); worker.postMessage(0); });
        eq(out, 's16 80 7 false,s16 80 10007 false');
        worker.terminate();
        "#,
    );
    let mut t = Test::scripted();
    t.load_as("http://example.test/page.html", "text/html", b"<!DOCTYPE html>");
    assert_eq!(t.js("typeof AudioDecoder"), "undefined");
}
