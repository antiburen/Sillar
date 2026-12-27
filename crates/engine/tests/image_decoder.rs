//! `ImageDecoder` con el resto del navegador: imagenes fijas y animadas, por flujo, en un worker y
//! sus topes.
#![forbid(unsafe_code)]

mod common;
use common::*;
use std::sync::{Mutex, MutexGuard};

/// Las pruebas que llenan la memoria van de una en una: el tope del proceso es de todas.
static HEAVY: Mutex<()> = Mutex::new(());

fn heavy() -> MutexGuard<'static, ()> {
    HEAVY.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

const HELPERS: &str = "
self.assert = (c, m) => { if (!c) throw new Error(m === undefined ? 'assert' : String(m)); };
self.eq = (a, b, m) => { if (a !== b) throw new Error((m || 'eq') + ': ' + String(a).slice(0, 200) + ' != ' + String(b).slice(0, 200)); };
self.failure = p => p.then(v => { throw new Error('no fallo'); }, e => e.name + ': ' + e.message);
self.copy = async f => { const a = new Uint8Array(f.allocationSize({ format: 'RGBA' })); await f.copyTo(a, { format: 'RGBA' }); return a.join(); };
self.read = (source, w, h) => { const c = new OffscreenCanvas(w, h).getContext('2d'); c.drawImage(source, 0, 0); return c.getImageData(0, 0, w, h).data; };
self.decoder = (data, type, extra) => new ImageDecoder(Object.assign({ data, type }, extra));
/// Un `ReadableStream` al que la prueba empuja los trozos.
self.pipe = () => { const p = { cancelled: false }; p.stream = new ReadableStream({ start(c) { p.controller = c; }, cancel() { p.cancelled = true; } }); return p; };
";

fn page() -> Test {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0'>");
    t.js(HELPERS);
    t
}

/// Corre `body` como funcion asincrona, atendiendo tareas y workers hasta que acabe.
fn later(t: &mut Test, body: &str) {
    t.js(&format!("window.done = ''; (async () => {{ {body}\n }})().then(() => done = 'ok', e => done = e + ' ' + e.stack); ''"));
    t.wait_until(|t| !t.js("done").is_empty());
    assert_eq!(t.js("done"), "ok", "{:?}", t.host.console);
}

/// Pone `bytes` en `self.<name>` como `Uint8Array`.
fn give(t: &mut Test, name: &str, bytes: &[u8]) {
    let list: Vec<String> = bytes.iter().map(u8::to_string).collect();
    t.js(&format!("self.{name} = new Uint8Array([{}]); ''", list.join(",")));
}

/// Un archivo de las pruebas de `sillar-image`.
fn image_fixture(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../image/tests/data").join(name);
    std::fs::read(path).unwrap()
}

/// Un GIF de 2 x 1: el fotograma `i` pinta los dos pixeles del color `i % 2` (rojo o azul) y dura
/// `delays[i]` centesimas.
fn gif(loops: Option<u8>, delays: &[u8]) -> Vec<u8> {
    let mut out = b"GIF89a\x02\x00\x01\x00\x80\x00\x00\xff\x00\x00\x00\x00\xff".to_vec();
    if let Some(n) = loops {
        out.extend_from_slice(b"\x21\xff\x0bNETSCAPE2.0\x03\x01");
        out.extend_from_slice(&[n, 0, 0]);
    }
    for (i, d) in delays.iter().enumerate() {
        out.extend_from_slice(&[0x21, 0xf9, 4, 0, *d, 0, 0, 0, 0x2c, 0, 0, 0, 0, 2, 0, 1, 0, 0]);
        // LZW de tamano 2: borrar, el color dos veces y fin.
        out.extend_from_slice(if i % 2 == 0 { &[2, 2, 0x04, 0x0a, 0] } else { &[2, 2, 0x4c, 0x0a, 0] });
    }
    out.push(0x3b);
    out
}

/// Un JPEG de 64 x 48 con un color en cada cuarto (rojo, verde; azul, blanco) y, con `orientation`,
/// su Exif.
fn jpeg(orientation: Option<u8>) -> Vec<u8> {
    let colors = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 255, 255]];
    let px: Vec<u8> = (0..48).flat_map(|y| (0..64).flat_map(move |x| colors[usize::from(y >= 24) * 2 + usize::from(x >= 32)])).collect();
    let mut out = sillar_image::encode_jpeg(64, 48, &px, sillar_image::PixelFormat::Straight, 0.95).unwrap();
    if let Some(o) = orientation {
        let mut exif = b"\xff\xe1\x00\x22Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
        exif.extend_from_slice(&[o, 0, 0, 0, 0, 0, 0]);
        out.splice(2..2, exif);
    }
    out
}

/// Una imagen fija: las promesas en el orden de Chrome, las pistas, los mismos pixeles que la imagen
/// de la pagina (con su perturbacion) y los errores de quien llama.
#[test]
fn a_still_image() {
    let mut t = page();
    give(&mut t, "png", &png(40, 30, [200, 100, 50, 255]));
    give(&mut t, "half", &png(4, 4, [200, 100, 50, 128]));
    later(
        &mut t,
        r#"
        const d = decoder(png, 'IMAGE/PNG'), order = [];
        eq([d.type, d.complete, d.tracks.length, d.tracks.selectedIndex, d.tracks.selectedTrack].join(), 'image/png,true,0,-1,');
        await Promise.all([d.completed.then(() => order.push('completed')), d.tracks.ready.then(() => order.push('ready')), d.decode().then(() => order.push('decode'))]);
        eq(order.join(), 'completed,ready,decode');
        const t = d.tracks.selectedTrack;
        eq([d.tracks.length, d.tracks.selectedIndex, t === d.tracks[0], t.animated, t.frameCount, t.repetitionCount, t.selected].join(), '1,0,true,false,1,0,true');
        const { image, complete } = await d.decode({ frameIndex: 0 });
        eq([complete, image.format, image.codedWidth, image.codedHeight, image.timestamp, image.duration].join(), 'true,BGRX,40,30,0,');
        eq([image.colorSpace.matrix, image.colorSpace.transfer, image.colorSpace.fullRange].join(), 'rgb,iec61966-2-1,true');
        const normal = await createImageBitmap(new Blob([png], { type: 'image/png' }));
        const want = read(normal, 40, 30).join();
        eq(read(image, 40, 30).join(), want);
        eq(await copy(image), want);
        // La prueba vale porque hay perturbacion: el color liso no se lee liso.
        assert(want.split(',').some((v, i) => +v !== [200, 100, 50, 255][i % 4]), 'sin perturbacion');
        const translucent = (await decoder(half, 'image/apng').decode()).image;
        eq(translucent.format, 'BGRA');
        eq(read(translucent, 4, 4).join(), read(await createImageBitmap(new Blob([half])), 4, 4).join());

        eq(await failure(d.decode({ frameIndex: 1 })), 'RangeError: The frame index provided (1) is outside the range [0, 1).');
        assert((await failure(d.decode({ frameIndex: -1 }))).startsWith('TypeError'));
        t.selected = false;
        eq([d.tracks.selectedIndex, d.tracks.selectedTrack].join(), '-1,');
        eq(await failure(d.decode()), 'InvalidStateError: No selected track.');
        t.selected = true;
        assert((await d.decode()).image.codedWidth === 40);
        d.close();
        eq([d.type, d.complete, d.tracks.length, d.tracks[0], d.tracks.selectedIndex].join(), ',true,0,,-1');
        eq(await failure(d.decode()), 'InvalidStateError: The decoder has been closed.');
        await d.completed; await d.tracks.ready; d.close(); d.reset();

        const yes = ['image/png', 'image/apng', 'image/jpeg', 'image/jpg', 'image/pjpeg', 'image/gif', 'image/webp', 'image/bmp', 'image/avif', 'IMAGE/PNG'];
        for (const type of yes) eq(await ImageDecoder.isTypeSupported(type), true, type);
        for (const type of ['image/svg+xml', 'image/x-icon', 'image/tiff', 'image/png; a=b', '']) eq(await ImageDecoder.isTypeSupported(type), false, type);
        for (const init of [undefined, {}, { data: png }, { type: 'image/png' }, { data: 5, type: 'image/png' }, { data: new ArrayBuffer(0), type: 'image/png' }, { data: {}, type: 'image/png' }]) {
            let name = '';
            try { new ImageDecoder(init); } catch (e) { name = e.name; }
            eq(name, 'TypeError', JSON.stringify(init));
        }
        const moved = png.slice(), kept = decoder(moved, 'image/png', { transfer: [moved.buffer] });
        eq(moved.byteLength, 0);
        assert((await kept.decode()).image.codedWidth === 40);
        "#,
    );
}

/// Los fotogramas de una animacion, en cualquier orden, con sus marcas y duraciones.
#[test]
fn an_animation() {
    let mut t = page();
    give(&mut t, "gif", &gif(Some(3), &[0, 2, 5]));
    give(&mut t, "once", &gif(None, &[1, 1]));
    give(&mut t, "lone", &gif(None, &[10]));
    give(&mut t, "apng", &image_fixture("apng.png"));
    give(&mut t, "webp", &image_fixture("webp_anim.webp"));
    later(
        &mut t,
        r#"
        const d = decoder(gif, 'image/gif');
        await d.tracks.ready;
        const t = d.tracks.selectedTrack;
        eq([t.animated, t.frameCount, t.repetitionCount].join(), 'true,3,3');
        const red = '255,0,0,255', blue = '0,0,255,255';
        const want = [[red, 0, 0], [blue, 0, 20000], [red, 20000, 50000]];
        for (const i of [0, 1, 2, 0, 2, 2, 1]) {
            const f = (await d.decode({ frameIndex: i })).image;
            const [color, timestamp, duration] = want[i];
            eq([f.format, f.timestamp, f.duration].join(), ['BGRX', timestamp, duration].join(), i);
            const got = read(f, 2, 1);
            for (let k = 0; k < 8; k++) assert(Math.abs(got[k] - +color.split(',')[k % 4]) <= 2, i + ': ' + got.join());
        }
        eq((await failure(d.decode({ frameIndex: 3 }))).split(':')[0], 'RangeError');
        const lists = async data => { const d = decoder(data, 'image/gif'); await d.tracks.ready; const t = d.tracks[0]; return [t.animated, t.frameCount, t.repetitionCount].join(); };
        eq(await lists(once), 'true,2,0');
        eq(await lists(lone), 'true,1,Infinity');
        // Pedidos de golpe y desordenados, los mismos pixeles que uno a uno.
        for (const [data, type] of [[apng, 'image/png'], [webp, 'image/webp']]) {
            const a = decoder(data, type), b = decoder(data, type);
            await a.tracks.ready;
            const n = a.tracks[0].frameCount;
            assert(a.tracks[0].animated && n > 1, type);
            const frames = [];
            for (let i = 0; i < n; i++) frames.push(await copy((await a.decode({ frameIndex: i })).image));
            assert(new Set(frames).size > 1, 'fotogramas distintos');
            const order = [n - 1, 0, n - 1, 1];
            const got = await Promise.all(order.map(i => b.decode({ frameIndex: i })));
            for (let k = 0; k < order.length; k++) eq(await copy(got[k].image), frames[order[k]], type + ' ' + order[k]);
        }
        "#,
    );
}

/// La orientacion de Exif sale aplicada, como en una imagen de la pagina, y un JPEG pedido mas pequeno se descomprime
/// reducido.
#[test]
fn jpeg_orientation_and_size() {
    let mut t = page();
    give(&mut t, "plain", &jpeg(None));
    give(&mut t, "turned", &jpeg(Some(6)));
    give(&mut t, "mirrored", &jpeg(Some(2)));
    give(&mut t, "png", &png(40, 30, [1, 2, 3, 255]));
    later(
        &mut t,
        r#"
        const names = { '1,0,0': 'r', '0,1,0': 'g', '0,0,1': 'b', '1,1,1': 'w' };
        const corners = f => {
            const w = f.displayWidth, h = f.displayHeight, px = read(f, w, h);
            return [[2, 2], [w - 3, 2], [2, h - 3], [w - 3, h - 3]].map(([x, y]) => names[[0, 1, 2].map(c => px[(y * w + x) * 4 + c] > 128 ? 1 : 0).join()]).join('');
        };
        const frame = async (data, extra) => (await decoder(data, 'image/jpeg', extra).decode()).image;
        const a = await frame(plain);
        eq([a.displayWidth, a.displayHeight, corners(a)].join(), '64,48,rgbw');
        const b = await frame(turned);
        eq([b.codedWidth, b.codedHeight, b.displayWidth, b.displayHeight, b.rotation, b.flip, corners(b)].join(), '48,64,48,64,0,false,brwg');
        const c = await frame(mirrored);
        eq([c.displayWidth, c.flip, corners(c)].join(), '64,false,grwb');
        const small = await frame(turned, { desiredWidth: 6, desiredHeight: 8 });
        eq([small.codedWidth, small.codedHeight, corners(await frame(turned, { desiredWidth: 24, desiredHeight: 32 }))].join(), '6,8,brwg');
        const sizes = [[{ desiredWidth: 5, desiredHeight: 5 }, '8,6'], [{ desiredWidth: 30, desiredHeight: 20 }, '32,24'], [{ desiredWidth: 33, desiredHeight: 24 }, '64,48'], [{ desiredWidth: 10 }, '64,48']];
        for (const [extra, want] of sizes) {
            const f = await frame(plain, extra);
            eq([f.codedWidth, f.codedHeight].join(), want, JSON.stringify(extra));
            eq(corners(f), 'rgbw');
        }
        const p = (await decoder(png, 'image/png', { desiredWidth: 10, desiredHeight: 10 }).decode()).image;
        eq(p.codedWidth, 40);
        "#,
    );
}

/// Lo que no es una imagen, o no la que dice, y lo que se anula a medias.
#[test]
fn bad_input_and_cancelled_calls() {
    let mut t = page();
    give(&mut t, "png", &png(40, 30, [1, 2, 3, 255]));
    give(&mut t, "gif", &gif(Some(0), &[1, 1]));
    later(
        &mut t,
        r#"
        for (const type of ['junk/type', 'image/svg+xml', '']) {
            const d = decoder(png, type), message = `NotSupportedError: The provided image type (${type}) is not supported`;
            eq(await failure(d.tracks.ready), message);
            eq(await failure(d.decode()), message);
            d.close();
            eq(await failure(d.completed), 'AbortError: Aborted by failure.');
        }
        // Los bytes de otro formato, basura y un archivo cortado: la primera llamada falla y se cierra.
        const garbage = new Uint8Array(100).fill(7);
        for (const [data, type, listed] of [[png, 'image/gif', false], [garbage, 'image/png', false], [png.slice(0, 45), 'image/png', true]]) {
            const d = decoder(data, type), order = [];
            const ready = d.tracks.ready.then(() => order.push('ready'), e => order.push(e.name));
            const decode = d.decode().then(() => order.push('image'), e => order.push(e.name));
            const second = d.decode({ frameIndex: 1 }).then(() => order.push('image'), e => order.push(e.name));
            await Promise.all([ready, decode, second, d.completed]);
            eq(order.filter(x => x !== 'RangeError').join(), (listed ? 'ready' : 'InvalidStateError') + ',EncodingError' + (listed ? ',EncodingError' : ',EncodingError'), type);
            eq(await failure(d.decode()), 'InvalidStateError: The decoder has been closed.');
            eq([d.tracks.length, d.type].join(), '0,');
        }
        const d = decoder(gif, 'image/gif');
        // Una lista congelada antes de saber nada no impide lo demas.
        const frozen = decoder(gif, 'image/gif');
        Object.freeze(frozen.tracks);
        await frozen.tracks.ready;
        eq([frozen.tracks.length, (await frozen.decode()).complete].join(), '1,true');
        frozen.close();
        await d.tracks.ready;
        eq(d.tracks[0].repetitionCount, Infinity);
        const reset = failure(d.decode()), other = failure(d.decode({ frameIndex: 1 }));
        d.reset();
        eq([await reset, await other].join(), 'AbortError: Aborted by reset.,AbortError: Aborted by reset.');
        assert((await d.decode({ frameIndex: 1 })).image.timestamp === 10000, 'sigue tras reset');
        // En otro hilo: con las pistas sabidas, el fotograma no esta en las microtareas de la llamada.
        let done = false;
        const pending = d.decode({ frameIndex: 0 }).then(() => done = true);
        for (let i = 0; i < 20; i++) await null;
        assert(!done, 'se ha descomprimido en el hilo de la pagina');
        await pending;
        // Cambiar de pista anula lo pedido.
        const changed = failure(d.decode({ frameIndex: 1 }));
        d.tracks[0].selected = false;
        eq(await changed, 'AbortError: Aborted by track change.');
        d.tracks[0].selected = true;
        const closing = failure(d.decode({ frameIndex: 1 }));
        d.close();
        eq(await closing, 'AbortError: Aborted by failure.');
        const early = decoder(png, 'image/png'), a = failure(early.decode()), b = failure(early.tracks.ready), c = failure(early.completed);
        early.close();
        eq([await a, await b, await c].join(' / '), 'AbortError: Aborted by failure. / InvalidStateError: Failed to retrieve track metadata. / AbortError: Aborted by failure.');
        "#,
    );
}

/// Por un flujo: las pistas y los fotogramas aparecen segun llegan, y el final decide lo demas.
#[test]
fn input_from_a_stream() {
    let mut t = page();
    give(&mut t, "gif", &gif(Some(3), &[1, 2, 3]));
    later(
        &mut t,
        r#"
        const p = pipe(), d = decoder(p.stream, 'image/gif');
        assert(p.stream.locked);
        eq([d.complete, d.tracks.length].join(), 'false,0');
        let ready = false;
        d.tracks.ready.then(() => ready = true);
        const first = d.decode(), third = d.decode({ frameIndex: 2 }), beyond = failure(d.decode({ frameIndex: 5 }));
        const settled = () => new Promise(r => setTimeout(r, 0));
        p.controller.enqueue(gif.slice(0, 30));
        await settled();
        assert(!ready, 'sin ningun fotograma no hay pistas');
        // El primero entero (acaba en el byte 66) y el segundo a medias.
        p.controller.enqueue(gif.slice(30, 75));
        eq((await first).image.timestamp, 0);
        eq([ready, d.complete, d.tracks[0].frameCount].join(), 'true,false,1');
        p.controller.enqueue(gif.slice(75));
        eq((await third).image.timestamp, 30000);
        eq(d.tracks[0].frameCount, 3);
        eq(d.complete, false);
        p.controller.close();
        await d.completed;
        eq([d.complete, await beyond].join(), 'true,RangeError: The frame index provided (5) is outside the range [0, 3).');

        // Un flujo que falla acaba ahi.
        const e = pipe(), de = decoder(e.stream, 'image/gif');
        e.controller.error(new Error('roto'));
        eq(await failure(de.tracks.ready), 'InvalidStateError: Failed to retrieve track metadata.');
        await de.completed;
        // Un trozo que no son bytes lo cierra; `close()` cancela el flujo.
        const bad = pipe(), db = decoder(bad.stream, 'image/gif');
        bad.controller.enqueue('hola');
        eq(await failure(db.tracks.ready), 'InvalidStateError: Failed to retrieve track metadata.');
        eq(await failure(db.decode()), 'InvalidStateError: The decoder has been closed.');
        assert(bad.cancelled);
        const open = pipe(), dn = decoder(open.stream, 'image/gif');
        const waiting = failure(dn.decode()), completed = failure(dn.completed);
        dn.close();
        eq((await waiting).split(':')[0], 'AbortError');
        eq((await completed).split(':')[0], 'AbortError');
        assert(open.cancelled, 'cancelado');
        let name = '';
        const locked = pipe().stream; locked.getReader();
        try { decoder(locked, 'image/gif'); } catch (e) { name = e.message; }
        assert(name.endsWith('not yet locked to a reader'), name);
        "#,
    );
}

/// Un flujo sin fin no crece sin tope, y lo que un decodificador retiene se suelta al cerrarlo.
#[test]
fn what_a_decoder_holds_is_bounded() {
    let _one = heavy();
    let mut t = page();
    give(&mut t, "gif", &gif(Some(0), &[1]));
    later(
        &mut t,
        r#"
        self.big = new Uint8Array(2048 * 2048 * 4);
        const count = () => {
            const held = [];
            try { while (held.length < 64) held.push(new VideoFrame(big, { format: 'RGBA', codedWidth: 2048, codedHeight: 2048, timestamp: 0 })); }
            catch (e) { if (e.name !== 'QuotaExceededError') throw e; }
            held.forEach(f => f.close());
            return held.length;
        };
        const before = count();
        // Una cabecera de GIF y despues ceros sin fin, de 1 MiB en 1 MiB.
        let pulls = 0, cancelled = false;
        const source = {
            start(c) { c.enqueue(gif.slice(0, gif.length - 1)); },
            pull(c) { if (++pulls > 200) throw new Error('sin tope'); c.enqueue(new Uint8Array(1 << 20)); },
            cancel() { cancelled = true; },
        };
        const d = decoder(new ReadableStream(source), 'image/gif');
        eq((await failure(d.completed)), 'AbortError: Aborted by failure.');
        assert(cancelled && pulls >= 63 && pulls <= 66, pulls);
        eq(await failure(d.decode()), 'InvalidStateError: The decoder has been closed.');
        eq(count(), before, 'cerrado por el tope');
        // Lo que retiene uno abierto cuenta: sus bytes y el lienzo por donde va.
        const whole = new Uint8Array(40 << 20);
        whole.set(gif);
        const open = decoder(whole, 'image/gif');
        await open.decode();
        assert(count() <= before - 2, 'los bytes cuentan: ' + count() + ' de ' + before);
        open.close();
        eq(count(), before, 'cerrado a mano');
        "#,
    );
}

/// En un worker dedicado, igual; en un contexto no seguro, no existe.
#[test]
fn in_a_worker_and_only_when_secure() {
    let mut t = page();
    give(&mut t, "gif", &gif(Some(0), &[1, 1]));
    later(
        &mut t,
        r#"
        const src = `onmessage = async e => {
            const d = new ImageDecoder({ data: e.data, type: 'image/gif' });
            const { image } = await d.decode({ frameIndex: 1 });
            postMessage([image.timestamp, d.tracks[0].frameCount, image], [image]);
        };`;
        const worker = new Worker(URL.createObjectURL(new Blob([src], { type: 'text/javascript' })));
        const [timestamp, frames, image] = await new Promise((done, fail) => { worker.onmessage = e => done(e.data); worker.onerror = e => fail(e.message); worker.postMessage(gif); });
        eq([timestamp, frames, image.codedWidth].join(), '10000,2,2');
        worker.terminate();
        "#,
    );
    let mut t = Test::scripted();
    t.load_as("http://example.test/page.html", "text/html", b"<!DOCTYPE html>");
    assert_eq!(t.js("[typeof ImageDecoder, typeof ImageTrack, typeof ImageTrackList].join()"), "undefined,undefined,undefined");
}
