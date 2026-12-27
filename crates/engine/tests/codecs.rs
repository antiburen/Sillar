//! WebCodecs con el resto del navegador: `VideoFrame` de un lienzo y sobre el, WebGL, workers, el
//! tope de memoria y el origen de lo que se captura.
#![forbid(unsafe_code)]

mod common;
use common::*;
use std::sync::{Mutex, MutexGuard};

/// Las pruebas que llenan la memoria van de una en una: el tope del proceso es de todas.
static HEAVY: Mutex<()> = Mutex::new(());

fn heavy() -> MutexGuard<'static, ()> {
    HEAVY.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Llena la memoria con fotogramas de 16 MiB hasta que no cabe otro, los cierra y da cuantos eran.
const COUNT: &str = "
self.big = new Uint8Array(2048 * 2048 * 4);
self.held = [];
self.make = () => new VideoFrame(big, { format: 'RGBA', codedWidth: 2048, codedHeight: 2048, timestamp: 0 });
self.fill = () => { try { while (held.length < 64) held.push(make()); } catch (e) { if (e.name !== 'QuotaExceededError') throw e; } return held.length; };
self.count = () => { const n = fill(); held.forEach(f => f.close()); held = []; return n; };
";

const ASSERT: &str = "
self.assert = (c, m) => { if (!c) throw new Error(m === undefined ? 'assert' : String(m)); };
self.eq = (a, b, m) => { if (a !== b) throw new Error((m || 'eq') + ': ' + String(a).slice(0, 200) + ' != ' + String(b).slice(0, 200)); };
self.throws = (f, name) => { try { f(); } catch (e) { eq(e.name, name); return; } throw new Error('no lanzo ' + name); };
";

fn page() -> Test {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0'>");
    t.js(ASSERT);
    t
}

/// Corre `body` como funcion asincrona, atendiendo tareas, red y workers hasta que acabe.
fn later(t: &mut Test, body: &str) {
    t.js(&format!("window.done = ''; (async () => {{ {body}\n }})().then(() => done = 'ok', e => done = e + ' ' + e.stack); ''"));
    t.wait_until(|t| !t.js("done").is_empty());
    assert_eq!(t.js("done"), "ok", "{:?}", t.host.console);
}

/// Un lienzo de 64 x 48 con un color liso y otras cosas, y como comparar lecturas.
const DRAWN: &str = "
self.paint = (c) => {
    c.width = 64; c.height = 48;
    const x = c.getContext('2d');
    x.fillStyle = 'rgb(10, 20, 30)'; x.fillRect(0, 0, 64, 48);
    x.fillStyle = 'rgba(200, 100, 50, 0.5)'; x.fillRect(5, 5, 30, 20);
    return x;
};
self.canvas = () => { const c = document.createElement('canvas'); paint(c); return c; };
self.read = (c, x, y, w, h) => c.getContext('2d').getImageData(x || 0, y || 0, w || c.width, h || c.height).data.join();
self.copy = (f, opts) => { const o = Object.assign({ format: 'RGBA' }, opts); const a = new Uint8Array(f.allocationSize(o)); f.copyTo(a, o); return a.join(); };
self.drawn = (source, w, h) => { const c = document.createElement('canvas'); c.width = w || 64; c.height = h || 48; c.getContext('2d').drawImage(source, 0, 0); return read(c); };
";

/// Lo que sale de un lienzo lleva por `copyTo` la misma perturbacion que por `getImageData`, pase
/// por donde pase.
#[test]
fn frames_from_a_canvas_read_like_get_image_data() {
    let mut t = page();
    t.js(DRAWN);
    later(
        &mut t,
        r#"
        const c = canvas(), want = read(c);
        // La prueba vale porque hay perturbacion: un color liso no se lee liso.
        const flat = read(c, 40, 30, 24, 18).split(',').map(Number);
        assert(flat.some((v, i) => v !== [10, 20, 30, 255][i % 4]), 'sin perturbacion');
        const f = new VideoFrame(c, { timestamp: 7 });
        eq([f.format, f.codedWidth, f.codedHeight, f.displayWidth, f.timestamp].join(), 'BGRA,64,48,64,7');
        eq(copy(f), want);
        const bgra = new Uint8Array(64 * 48 * 4); await f.copyTo(bgra);
        for (let i = 0; i < bgra.length; i += 4) { const r = bgra[i]; bgra[i] = bgra[i + 2]; bgra[i + 2] = r; }
        eq(bgra.join(), want);
        const rect = { x: 8, y: 4, width: 16, height: 8 };
        eq(copy(f, { rect }), read(c, 8, 4, 16, 8));
        eq(copy(new VideoFrame(c, { timestamp: 0, visibleRect: rect })), read(c, 8, 4, 16, 8));
        eq(copy(f.clone()), want);
        eq(copy(new VideoFrame(f, { timestamp: 1 })), want);
        const opaque = new VideoFrame(c, { timestamp: 0, alpha: 'discard' });
        eq([opaque.format, copy(opaque)].join(' '), ['BGRX', want].join(' '));
        eq(copy(new VideoFrame(await createImageBitmap(c), { timestamp: 0 })), want);
        const bmp = await createImageBitmap(f);
        eq(copy(new VideoFrame(bmp, { timestamp: 0 })), want);
        eq(drawn(f), want);
        eq(drawn(bmp), want);
        const off = new OffscreenCanvas(64, 48); paint(off);
        eq(copy(new VideoFrame(off, { timestamp: 0 })), read(off));
        eq(copy(new VideoFrame(off.transferToImageBitmap(), { timestamp: 0 })), want);
        // Lo dibujado despues no cambia el fotograma ya hecho.
        const x = c.getContext('2d'); x.fillStyle = 'white'; x.fillRect(0, 0, 64, 48);
        eq(copy(f), want);
        throws(() => new VideoFrame(c), 'TypeError');
        throws(() => new VideoFrame(document.createElement('img'), { timestamp: 0 }), 'InvalidStateError');
        "#,
    );
}

/// Un fotograma de un bufer se dibuja como los mismos pixeles puestos con `putImageData`, girado y
/// escalado a su tamano de presentacion.
#[test]
fn drawing_a_frame() {
    let mut t = page();
    t.js(DRAWN);
    later(
        &mut t,
        r#"
        const px = new Uint8ClampedArray([10, 20, 30, 255, 40, 50, 60, 255]);
        const init = { format: 'RGBA', codedWidth: 2, codedHeight: 1, timestamp: 0 };
        const put = (data, w, h) => { const c = document.createElement('canvas'); c.width = w; c.height = h; c.getContext('2d').putImageData(new ImageData(data, w, h), 0, 0); return read(c); };
        const f = new VideoFrame(px, init);
        eq(drawn(f, 2, 1), put(px, 2, 1));
        eq(drawn(f, 2, 1), put(px, 2, 1));
        const turned = new VideoFrame(px, Object.assign({ rotation: 90 }, init));
        eq(drawn(turned, 1, 2), put(px, 1, 2));
        const mirrored = new VideoFrame(px, Object.assign({ flip: true }, init));
        eq(drawn(mirrored, 2, 1), put(new Uint8ClampedArray([40, 50, 60, 255, 10, 20, 30, 255]), 2, 1));
        const same = new Uint8ClampedArray(32).map((_, i) => [1, 2, 3, 255][i % 4]);
        const wide = new VideoFrame(new Uint8Array([1, 2, 3, 255]), Object.assign({}, init, { codedWidth: 1, displayWidth: 4, displayHeight: 2 }));
        eq(drawn(wide, 4, 2), put(same, 4, 2));
        const bmp = await createImageBitmap(wide);
        eq([bmp.width, bmp.height].join(), '4,2');
        const c = document.createElement('canvas');
        assert(c.getContext('2d').createPattern(f, 'repeat') instanceof CanvasPattern);
        const closed = new VideoFrame(px, init);
        closed.close();
        throws(() => c.getContext('2d').drawImage(closed, 0, 0), 'InvalidStateError');
        await createImageBitmap(closed).then(() => { throw 1; }, e => eq(e.name, 'InvalidStateError'));
        throws(() => new VideoFrame(closed), 'InvalidStateError');
        "#,
    );
}

/// `texImage2D` de un fotograma de un lienzo y del propio lienzo dan lo mismo con `readPixels`.
#[test]
#[cfg(windows)]
fn webgl_reads_a_frame_like_its_canvas() {
    let mut t = Test::scripted();
    t.services.borrow_mut().webgl = true;
    t.load("<!DOCTYPE html><body>");
    t.js(ASSERT);
    t.js(DRAWN);
    later(
        &mut t,
        r#"
        const gl = document.createElement('canvas').getContext('webgl');
        const through = source => {
            const t = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, t);
            gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
            gl.bindFramebuffer(gl.FRAMEBUFFER, gl.createFramebuffer());
            gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t, 0);
            const out = new Uint8Array(64 * 48 * 4);
            gl.readPixels(0, 0, 64, 48, gl.RGBA, gl.UNSIGNED_BYTE, out);
            eq(gl.getError(), 0);
            return out.join();
        };
        const c = canvas();
        eq(through(new VideoFrame(c, { timestamp: 0 })), through(c));
        "#,
    );
}

/// Los datos se clonan y se transfieren a un worker y de vuelta; alla se leen igual, con la misma
/// perturbacion.
#[test]
fn frames_go_to_a_worker_and_back() {
    let mut t = page();
    t.js(DRAWN);
    later(
        &mut t,
        r#"
        const src = `
            const copy = (f) => { const a = new Uint8Array(f.allocationSize({ format: 'RGBA' })); f.copyTo(a, { format: 'RGBA' }); return a.join(); };
            onmessage = e => {
                const { f, audio, chunk } = e.data;
                if (!f) {
                    const c = new OffscreenCanvas(64, 48), x = c.getContext('2d');
                    x.fillStyle = 'rgb(10, 20, 30)'; x.fillRect(0, 0, 64, 48);
                    x.fillStyle = 'rgba(200, 100, 50, 0.5)'; x.fillRect(5, 5, 30, 20);
                    const own = new VideoFrame(c, { timestamp: 3 });
                    postMessage({ read: copy(own), want: x.getImageData(0, 0, 64, 48).data.join(), own }, [own]);
                    return;
                }
                const sound = new Float32Array(audio.numberOfFrames);
                audio.copyTo(sound, { planeIndex: 0 });
                const bytes = new Uint8Array(chunk.byteLength);
                chunk.copyTo(bytes);
                postMessage({ read: copy(f), sound: sound.join(), bytes: bytes.join(), names: [f, audio, chunk].map(String).join(), f }, [f]);
            };
        `;
        const worker = new Worker(URL.createObjectURL(new Blob([src], { type: 'text/javascript' })));
        const ask = (m, t) => new Promise((done, fail) => { worker.onmessage = e => done(e.data); worker.onerror = e => fail(e.message); worker.postMessage(m, t || []); });
        const c = canvas(), want = read(c);
        const f = new VideoFrame(c, { timestamp: 0 });
        const audio = new AudioData({ format: 'f32-planar', sampleRate: 8000, numberOfFrames: 3, numberOfChannels: 1, timestamp: 0, data: new Float32Array([0.5, -0.5, 1]) });
        const chunk = new EncodedVideoChunk({ type: 'key', timestamp: 0, data: new Uint8Array([9, 8, 7]) });
        // Clonados: los originales siguen.
        const cloned = await ask({ f, audio, chunk });
        eq(cloned.read, want);
        eq(cloned.sound, '0.5,-0.5,1');
        eq(cloned.bytes, '9,8,7');
        eq(cloned.names, '[object VideoFrame],[object AudioData],[object EncodedVideoChunk]');
        eq(copy(cloned.f), want);
        eq([f.format, audio.format].join(), 'BGRA,f32-planar');
        // Transferidos: quedan cerrados.
        const moved = await ask({ f, audio, chunk }, [f, audio]);
        eq(moved.read, want);
        eq([f.format, f.codedWidth, audio.format, chunk.byteLength].join(), ',0,,3');
        // Hecho en el worker: la misma clave que la pagina.
        const made = await ask({});
        eq(made.read, made.want);
        eq(made.read, want);
        eq(copy(made.own), want);
        eq(made.own.timestamp, 3);
        worker.terminate();

        const g = new VideoFrame(c, { timestamp: 0 });
        const twice = structuredClone({ a: g, b: g });
        assert(twice.a === twice.b && twice.a !== g);
        g.close();
        throws(() => structuredClone(g), 'DataCloneError');
        throws(() => structuredClone(chunk, { transfer: [chunk] }), 'DataCloneError');
        "#,
    );
}

/// El tope del documento cuenta lo que esta en un worker o en camino y lo que retiene un
/// `ImageBitmap` hecho de un fotograma; al terminar el worker se suelta.
#[test]
fn the_document_cap_counts_workers_and_bitmaps() {
    let _one = heavy();
    let mut t = page();
    t.js(COUNT);
    later(
        &mut t,
        r#"
        const all = count();
        assert(all >= 28 && all <= 32, all);
        // Ocho en un worker que no los cierra.
        const worker = new Worker(URL.createObjectURL(new Blob(['const kept = []; onmessage = e => { kept.push(e.data); postMessage(kept.length); };'])));
        for (let i = 0; i < 8; i++) { const f = make(); worker.postMessage(f, [f]); }
        // Aun en camino, o ya alla: cuentan.
        const with8 = count();
        assert(with8 <= all - 8, with8);
        await new Promise(done => worker.onmessage = e => { if (e.data === 8) done(); });
        const there = count();
        assert(there <= all - 8 && there >= all - 10, there);
        worker.terminate();
        while (count() < all - 1) await new Promise(r => setTimeout(r, 5));
        // Ocho `ImageBitmap` de fotogramas ya cerrados.
        const bitmaps = [];
        for (let i = 0; i < 8; i++) { const f = make(); bitmaps.push(await createImageBitmap(f)); f.close(); }
        const kept = count();
        assert(kept <= all - 8, kept);
        bitmaps.forEach(b => b.close());
        bitmaps.length = 0;
        while (count() < all - 1) await new Promise(r => setTimeout(r, 5));
        // Y de fotogramas de un lienzo que despues se repinta.
        const c = document.createElement('canvas'); c.width = 2048; c.height = 2048;
        const x = c.getContext('2d');
        for (let i = 0; i < 8; i++) {
            x.fillStyle = 'rgb(' + i + ',0,0)'; x.fillRect(0, 0, 2048, 2048);
            const f = new VideoFrame(c, { timestamp: i }); bitmaps.push(await createImageBitmap(f)); f.close();
        }
        c.width = 1;
        const canvased = count();
        assert(canvased <= all - 8, canvased);
        "#,
    );
}

/// La marca de origen se decide al crear: de una imagen de otro origen sin CORS, de una que redirige
/// a otro origen y de lo que se haya hecho de ellas no sale ningun fotograma.
#[test]
fn no_frames_from_another_origin() {
    let mut t = Test::scripted();
    let pixel = || png(4, 4, [0, 0, 255, 255]);
    t.resource("https://example.test/dir/own.png", "image/png", pixel());
    t.resource("https://other.test/plain.png", "image/png", pixel());
    t.resource("https://other.test/cors.png", "image/png", pixel());
    t.host.redirects.insert("https://example.test/dir/jump.png".into(), "https://other.test/plain.png".into());
    t.load(
        "<!DOCTYPE html><body><img id=own src=own.png><img id=plain src=https://other.test/plain.png>
        <img id=cors crossorigin src=https://other.test/cors.png><img id=jump src=jump.png>",
    );
    t.settle();
    t.js(ASSERT);
    later(
        &mut t,
        r#"
        const make = s => new VideoFrame(s, { timestamp: 0 });
        const copy = f => { const a = new Uint8Array(f.allocationSize()); f.copyTo(a); return a.length; };
        for (const s of [own, cors]) {
            eq(copy(make(s)), 64);
            eq(copy(make(await createImageBitmap(s))), 64);
        }
        for (const s of [plain, jump]) {
            throws(() => make(s), 'SecurityError');
            const bmp = await createImageBitmap(s);
            throws(() => make(bmp), 'SecurityError');
            for (const c of [document.createElement('canvas'), new OffscreenCanvas(4, 4)]) {
                c.width = c.height = 4;
                c.getContext('2d').drawImage(s, 0, 0);
                throws(() => make(c), 'SecurityError');
            }
        }
        // Ya creado, cambiar la imagen no lo contamina.
        const f = make(own);
        own.src = 'https://other.test/plain.png';
        await new Promise(done => own.onload = done);
        throws(() => make(own), 'SecurityError');
        eq(copy(f), 64);
        eq(copy(new VideoFrame(f)), 64);
        "#,
    );
}

/// Un `ImageBitmap` hecho de un fotograma, el ultimo en soltar sus pixeles, no los deja reservados:
/// ni al cerrarlo ni al irse su documento.
#[test]
fn a_bitmap_released_last_frees_what_it_shared() {
    let _one = heavy();
    // Un tamano que no usa ninguna otra prueba: se cuentan los buferes de esa longitud.
    let len = 331 * 77 * 4;
    let held = || sillar_webapi::media_buffers_held(len);
    let mut t = page();
    let make = "const c = new OffscreenCanvas(331, 77); c.getContext('2d').fillRect(0, 0, 9, 9);
        const f = new VideoFrame(c, { timestamp: 0 }); window.bmp = await createImageBitmap(f); f.close();
        c.width = 1; c.getContext('2d').getImageData(0, 0, 1, 1);";
    later(&mut t, make);
    assert_eq!(held(), 1, "el ImageBitmap aun lo tiene");
    t.js("bmp.close(); ''");
    assert_eq!(held(), 0, "cerrado");
    later(&mut t, make);
    assert_eq!(held(), 1);
    drop(t);
    assert_eq!(held(), 0, "documento cerrado");
}

/// Tambien lo capturado de un lienzo, que no se cierra, se suelta con su documento.
#[test]
fn a_closed_document_releases_its_canvas_frames() {
    let _one = heavy();
    for round in 0..3 {
        let mut t = page();
        let n: u32 = t
            .js("const c = new OffscreenCanvas(2048, 2048), x = c.getContext('2d'); window.held = [];
                 try { while (held.length < 64) { x.fillRect(held.length, 0, 1, 1); held.push(new VideoFrame(c, { timestamp: 0 })); } } catch (e) { if (e.name !== 'QuotaExceededError') throw e; }
                 String(held.length)")
            .parse()
            .expect("un numero");
        assert!((28..=32).contains(&n), "vuelta {round}: {n}");
    }
}
