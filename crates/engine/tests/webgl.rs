//! WebGL a traves del motor (con lienzo 2D, `ImageData` e `ImageBitmap` de verdad), con un
//! ejecutor WARP en el propio proceso.
#![forbid(unsafe_code)]
// El ejecutor es de Direct3D: solo existe en Windows.
#![cfg(windows)]

mod common;
use common::*;

fn gl2() -> Test {
    let mut t = Test::scripted();
    // Pixeles exactos: sin la perturbacion contra huellas (clave aleatoria por sesion).
    if let Some(s) = t.script.as_mut() {
        s.canvas_noise = false;
    }
    t.services.borrow_mut().webgl = true;
    t.load("<!DOCTYPE html><canvas id=c width=16 height=16></canvas>");
    t.js(r#"
        window.gl = document.getElementById('c').getContext('webgl2');
        window.px = (x, y) => { const b = new Uint8Array(4); gl.readPixels(x, y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, b); return Array.from(b).join(); };
        window.prog = (vs, fs) => {
          const sh = (k, s) => { const x = gl.createShader(k); gl.shaderSource(x, s); gl.compileShader(x); return x; };
          const p = gl.createProgram(); gl.attachShader(p, sh(gl.VERTEX_SHADER, vs)); gl.attachShader(p, sh(gl.FRAGMENT_SHADER, fs));
          gl.linkProgram(p); gl.useProgram(p);
          gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
          gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1,-1, 1,-1, -1,1, -1,1, 1,-1, 1,1]), gl.STATIC_DRAW);
          gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
        };
        'ok'
        "#);
    t
}

/// Regresion: un `ImageBitmap` sin premultiplicar conserva el color donde el alfa es 0 y no le
/// afectan `UNPACK_FLIP_Y_WEBGL` ni `UNPACK_PREMULTIPLY_ALPHA_WEBGL`; con otras fuentes, la imagen
/// se voltea antes de tomar el rectangulo de `UNPACK_SKIP_ROWS`.
#[test]
fn image_bitmap_and_flip_before_skip() {
    let mut t = gl2();
    t.js("window.id = new ImageData(new Uint8ClampedArray([255,0,0,0, 0,255,0,255]), 1, 2); createImageBitmap(id, { premultiplyAlpha: 'none' }).then(b => { window.bm = b; }); 'ok'");
    t.settle();
    let r = t.js(r#"
        prog('#version 300 es\nlayout(location = 0) in vec2 p;\nout vec2 uv;\nvoid main() { uv = p * 0.5 + 0.5; gl_Position = vec4(p, 0.0, 1.0); }',
             '#version 300 es\nprecision highp float;\nin vec2 uv;\nuniform sampler2D s;\nout vec4 o;\nvoid main() { o = vec4(texture(s, uv).rgb, 1.0); }');
        const t = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, t);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
        gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true); gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true);
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, window.bm);
        gl.drawArrays(gl.TRIANGLES, 0, 6);
        const a = px(8, 2) + ' ' + px(8, 13);
        gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
        gl.pixelStorei(gl.UNPACK_SKIP_ROWS, 1);
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, id);
        gl.pixelStorei(gl.UNPACK_SKIP_ROWS, 0); gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
        gl.drawArrays(gl.TRIANGLES, 0, 6);
        a + ' | ' + px(8, 8) + ' ' + gl.getError()
        "#);
    // Fila 0 del bitmap abajo y con su color; luego, volteado y saltada una fila, el rojo.
    assert_eq!(r, "255,0,0,255 0,255,0,255 | 255,0,0,255 0");
}

/// Los niveles de una textura de profundidad recien creada estan borrados todos, no solo el primero:
/// los demas ensenarian lo que hubiera en esa memoria de video.
#[test]
fn every_level_of_a_new_depth_texture_is_cleared() {
    let mut t = gl2();
    let r = t.js(r#"
        prog('#version 300 es\nlayout(location = 0) in vec2 p;\nvoid main() { gl_Position = vec4(p, 0.0, 1.0); }',
             '#version 300 es\nprecision highp float;\nuniform sampler2D s;\nuniform int level;\nout vec4 o;\nvoid main() { o = vec4(texelFetch(s, ivec2(0), level).r, 0.0, 0.0, 1.0); }');
        const out = [];
        for (const [format, levels] of [[gl.DEPTH_COMPONENT16, 4], [gl.DEPTH_COMPONENT24, 4], [gl.DEPTH_COMPONENT32F, 4], [gl.DEPTH24_STENCIL8, 4]]) {
          gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
          gl.texStorage2D(gl.TEXTURE_2D, levels, format, 8, 8);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
          for (let level = 0; level < levels; level++) {
            gl.uniform1i(gl.getUniformLocation(gl.getParameter(gl.CURRENT_PROGRAM), 'level'), level);
            gl.drawArrays(gl.TRIANGLES, 0, 6);
            out.push(px(8, 8).split(',')[0]);
          }
        }
        out.join() + ' ' + gl.getError()
        "#);
    assert_eq!(r, format!("{} 0", ["255"; 16].join(",")));
}

/// WebGL en un `OffscreenCanvas`: dibuja y sirve de fuente de imagen y de `ImageBitmap`.
#[test]
fn offscreen_canvas_webgl() {
    let mut t = gl2();
    let r = t.js(r#"
        const oc = new OffscreenCanvas(2, 2);
        const og = oc.getContext('webgl');
        const ok = og instanceof WebGLRenderingContext && og.canvas === oc && oc.getContext('2d') === null && og.drawingBufferWidth === 2;
        og.clearColor(0, 0, 1, 1); og.clear(og.COLOR_BUFFER_BIT);
        const b = new Uint8Array(4); og.readPixels(0, 0, 1, 1, og.RGBA, og.UNSIGNED_BYTE, b);
        prog('#version 300 es\nlayout(location = 0) in vec2 p;\nout vec2 uv;\nvoid main() { uv = p * 0.5 + 0.5; gl_Position = vec4(p, 0.0, 1.0); }',
             '#version 300 es\nprecision highp float;\nin vec2 uv;\nuniform sampler2D s;\nout vec4 o;\nvoid main() { o = texture(s, uv); }');
        const t = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, t);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, oc);
        gl.drawArrays(gl.TRIANGLES, 0, 6);
        const bm = oc.transferToImageBitmap();
        ok + ' ' + Array.from(b).join() + ' ' + px(8, 8) + ' ' + (bm instanceof ImageBitmap) + ' ' + bm.width
        "#);
    assert_eq!(r, "true 0,0,255,255 0,0,255,255 true 2");
}

/// Las imagenes que crea el propio documento (`data:` y `blob:`) no ensucian: se leen en 2D y se
/// suben a WebGL.
#[test]
fn data_and_blob_images_are_clean() {
    let mut t = gl2();
    t.js(r#"
        const src = document.createElement('canvas'); src.width = src.height = 2;
        const sx = src.getContext('2d'); sx.fillStyle = '#00ff00'; sx.fillRect(0, 0, 2, 2);
        window.di = new Image(); di.src = src.toDataURL(); document.body.appendChild(di);
        src.toBlob(b => { window.bi = new Image(); bi.src = URL.createObjectURL(b); document.body.appendChild(bi); });
        'ok'
        "#);
    t.settle();
    let r = t.js(r#"
        prog('#version 300 es\nlayout(location = 0) in vec2 p;\nout vec2 uv;\nvoid main() { uv = p * 0.5 + 0.5; gl_Position = vec4(p, 0.0, 1.0); }',
             '#version 300 es\nprecision highp float;\nin vec2 uv;\nuniform sampler2D s;\nout vec4 o;\nvoid main() { o = texture(s, uv); }');
        const tex = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, tex);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
        const check = (img) => {
          const c = document.createElement('canvas'); c.width = c.height = 2;
          const x = c.getContext('2d'); x.drawImage(img, 0, 0);
          let r; try { r = x.getImageData(0, 0, 1, 1).data[1]; } catch (e) { r = e.name; }
          let u; try { gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img); gl.drawArrays(gl.TRIANGLES, 0, 6); u = px(8, 8); } catch (e) { u = e.name; }
          return img.complete + ' ' + img.naturalWidth + ' ' + r + ' ' + u;
        };
        check(di) + ' | ' + check(bi)
        "#);
    assert_eq!(r, "true 2 255 0,255,0,255 | true 2 255 0,255,0,255");
}

/// Retroalimentacion de transformaciones: captura entrelazada y separada, sin rasterizar,
/// consulta de primitivas escritas, buffer demasiado pequeno y salidas que solo existen en el
/// sombreador de vertices (y `gl_Position`).
#[test]
fn transform_feedback_captures() {
    let mut t = gl2();
    let r = t.js(r#"
        const vs = '#version 300 es\nlayout(location = 0) in vec4 a;\nout vec4 sum;\nflat out ivec2 n;\nout float only;\nvoid main() { sum = a + vec4(1.0); n = ivec2(gl_VertexID, -gl_VertexID); only = a.x * 2.0; gl_Position = vec4(a.xy, 0.0, 1.0); }';
        const fs = '#version 300 es\nprecision highp float;\nin vec4 sum;\nout vec4 o;\nvoid main() { o = sum; }';
        const sh = (k, s) => { const x = gl.createShader(k); gl.shaderSource(x, s); gl.compileShader(x); return x; };
        const mk = (names, mode) => {
          const p = gl.createProgram(); gl.attachShader(p, sh(gl.VERTEX_SHADER, vs)); gl.attachShader(p, sh(gl.FRAGMENT_SHADER, fs));
          gl.transformFeedbackVaryings(p, names, mode); gl.linkProgram(p); return p;
        };
        const inb = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, inb);
        gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([1,2,3,4, 5,6,7,8, 9,10,11,12]), gl.STATIC_DRAW);
        gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 4, gl.FLOAT, false, 0, 0);
        const read = (b, n, T) => { const a = new (T || Float32Array)(n); gl.bindBuffer(gl.TRANSFORM_FEEDBACK_BUFFER, b); gl.getBufferSubData(gl.TRANSFORM_FEEDBACK_BUFFER, 0, a); return Array.from(a).join(','); };
        const out = [];
        // Entrelazada: sum (4), n (2 enteros), only (1) = 28 bytes por vertice.
        const p1 = mk(['sum', 'n', 'only'], gl.INTERLEAVED_ATTRIBS);
        out.push(gl.getProgramParameter(p1, gl.LINK_STATUS) + ' ' + gl.getProgramParameter(p1, gl.TRANSFORM_FEEDBACK_VARYINGS));
        const v = gl.getTransformFeedbackVarying(p1, 1); out.push(v.name + ' ' + (v.type === gl.INT_VEC2) + ' ' + v.size);
        gl.useProgram(p1);
        const ob = gl.createBuffer(); gl.bindBuffer(gl.TRANSFORM_FEEDBACK_BUFFER, ob); gl.bufferData(gl.TRANSFORM_FEEDBACK_BUFFER, 28 * 3, gl.STATIC_READ);
        const tf = gl.createTransformFeedback(); gl.bindTransformFeedback(gl.TRANSFORM_FEEDBACK, tf);
        gl.bindBufferBase(gl.TRANSFORM_FEEDBACK_BUFFER, 0, ob);
        const q = gl.createQuery();
        gl.enable(gl.RASTERIZER_DISCARD);
        gl.beginQuery(gl.TRANSFORM_FEEDBACK_PRIMITIVES_WRITTEN, q);
        gl.beginTransformFeedback(gl.POINTS); gl.drawArrays(gl.POINTS, 0, 3);
        out.push('activo ' + gl.getParameter(gl.TRANSFORM_FEEDBACK_ACTIVE));
        gl.drawArrays(gl.POINTS, 0, 1); out.push('lleno ' + gl.getError());
        gl.endTransformFeedback(); gl.endQuery(gl.TRANSFORM_FEEDBACK_PRIMITIVES_WRITTEN);
        gl.disable(gl.RASTERIZER_DISCARD);
        gl.bindBufferBase(gl.TRANSFORM_FEEDBACK_BUFFER, 0, null);
        const f = new Float32Array(21); gl.bindBuffer(gl.TRANSFORM_FEEDBACK_BUFFER, ob); gl.getBufferSubData(gl.TRANSFORM_FEEDBACK_BUFFER, 0, f);
        const i = new Int32Array(f.buffer);
        out.push([f[0], f[3], i[4], i[5], f[6], f[7], i[11], i[12], f[13], f[20]].join(','));
        // Separada: gl_Position y sum en dos buffers.
        const p2 = mk(['gl_Position', 'sum'], gl.SEPARATE_ATTRIBS);
        gl.useProgram(p2);
        const b0 = gl.createBuffer(), b1 = gl.createBuffer();
        for (const b of [b0, b1]) { gl.bindBuffer(gl.TRANSFORM_FEEDBACK_BUFFER, b); gl.bufferData(gl.TRANSFORM_FEEDBACK_BUFFER, 48, gl.STATIC_READ); }
        gl.bindBufferBase(gl.TRANSFORM_FEEDBACK_BUFFER, 0, b0); gl.bindBufferBase(gl.TRANSFORM_FEEDBACK_BUFFER, 1, b1);
        gl.beginTransformFeedback(gl.TRIANGLES); gl.drawArrays(gl.TRIANGLES, 0, 3); gl.endTransformFeedback();
        gl.bindBufferBase(gl.TRANSFORM_FEEDBACK_BUFFER, 0, null); gl.bindBufferBase(gl.TRANSFORM_FEEDBACK_BUFFER, 1, null);
        out.push(read(b0, 12)); out.push(read(b1, 4));
        out.push('err ' + gl.getError());
        window.q = q;
        out.join(' | ')
        "#);
    assert_eq!(r, "true 3 | n true 1 | activo true | lleno 1282 | 2,5,0,0,2,6,1,-1,10,18 | 1,2,0,1,5,6,0,1,9,10,0,1 | 2,3,4,5 | err 0");
    t.settle();
    t.tick(50);
    t.settle();
    assert_eq!(t.js("gl.getQueryParameter(q, gl.QUERY_RESULT)"), "3");
}

/// Regresion: `blitFramebuffer` con rectangulos en los extremos de `i32` no tira el ejecutor
/// (antes reservaba memoria sin limite y entraba en panico); los anchos que no caben en 32 bits
/// son `INVALID_VALUE`, y lo que cae fuera del origen no se toca.
#[test]
fn blit_extremes_and_clipping() {
    let mut t = gl2();
    let r = t.js(r#"
        const mk = (rgba) => {
          const tex = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, tex);
          gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 4, 4, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(64).map((_, i) => rgba[i % 4]));
          const fb = gl.createFramebuffer(); gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
          gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
          return fb;
        };
        const src = mk([255, 0, 0, 255]), dst = mk([0, 0, 255, 255]);
        gl.bindFramebuffer(gl.READ_FRAMEBUFFER, src); gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, dst);
        const max = 0x7fffffff, out = [];
        gl.blitFramebuffer(0, 0, max, max, 0, 0, 4, 4, gl.COLOR_BUFFER_BIT, gl.NEAREST);
        gl.blitFramebuffer(0, 0, 4, 4, 0, 0, max, max, gl.COLOR_BUFFER_BIT, gl.NEAREST);
        out.push(gl.getError());
        gl.blitFramebuffer(-1, -1, max, max, 0, 0, 4, 4, gl.COLOR_BUFFER_BIT, gl.NEAREST);
        out.push(gl.getError() === gl.INVALID_VALUE);
        // Origen desplazado fuera por la izquierda: la columna 0 del destino se queda azul.
        const d2 = mk([0, 0, 255, 255]);
        gl.bindFramebuffer(gl.READ_FRAMEBUFFER, src); gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, d2);
        gl.blitFramebuffer(-1, 0, 3, 4, 0, 0, 4, 4, gl.COLOR_BUFFER_BIT, gl.NEAREST);
        gl.bindFramebuffer(gl.READ_FRAMEBUFFER, d2);
        const b = new Uint8Array(16); gl.readPixels(0, 0, 4, 1, gl.RGBA, gl.UNSIGNED_BYTE, b);
        out.push([b[0], b[2], b[4], b[6]].join(','));
        out.push(gl.getError());
        out.join(' ')
        "#);
    assert_eq!(r, "0 true 0,255,255,0 0");
}

/// Regresion: `copyTexSubImage3D` a texturas de luminancia y alfa aplica su formato base, y un
/// cubo entero se muestrea (como matriz de caras).
#[test]
fn copy_to_luminance_and_integer_cube() {
    let mut t = gl2();
    let r = t.js(r#"
        const src = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, src);
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([10, 20, 30, 40]));
        const fb = gl.createFramebuffer(); gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
        gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, src, 0);
        const lum = gl.createTexture(); gl.bindTexture(gl.TEXTURE_3D, lum);
        gl.texParameteri(gl.TEXTURE_3D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
        gl.texImage3D(gl.TEXTURE_3D, 0, gl.LUMINANCE_ALPHA, 1, 1, 1, 0, gl.LUMINANCE_ALPHA, gl.UNSIGNED_BYTE, null);
        gl.copyTexSubImage3D(gl.TEXTURE_3D, 0, 0, 0, 0, 0, 0, 1, 1);
        gl.bindFramebuffer(gl.FRAMEBUFFER, null);
        prog('#version 300 es\nlayout(location = 0) in vec2 p;\nvoid main() { gl_Position = vec4(p, 0.0, 1.0); }',
             '#version 300 es\nprecision highp float;\nuniform highp sampler3D s;\nout vec4 o;\nvoid main() { o = texture(s, vec3(0.5)); }');
        gl.drawArrays(gl.TRIANGLES, 0, 6);
        const a = px(8, 8);
        const cube = gl.createTexture(); gl.activeTexture(gl.TEXTURE1); gl.bindTexture(gl.TEXTURE_CUBE_MAP, cube);
        gl.texParameteri(gl.TEXTURE_CUBE_MAP, gl.TEXTURE_MIN_FILTER, gl.NEAREST); gl.texParameteri(gl.TEXTURE_CUBE_MAP, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
        for (let f = 0; f < 6; f++) gl.texImage2D(gl.TEXTURE_CUBE_MAP_POSITIVE_X + f, 0, gl.RGBA8UI, 1, 1, 0, gl.RGBA_INTEGER, gl.UNSIGNED_BYTE, new Uint8Array([f * 10, 0, 0, 0]));
        prog('#version 300 es\nlayout(location = 0) in vec2 p;\nvoid main() { gl_Position = vec4(p, 0.0, 1.0); }',
             '#version 300 es\nprecision highp float;\nuniform highp usamplerCube s;\nout vec4 o;\nvoid main() { o = vec4(float(texture(s, vec3(0.0, 0.0, -1.0)).r) / 255.0, 0.0, 0.0, 1.0); }');
        gl.uniform1i(gl.getUniformLocation(gl.getParameter(gl.CURRENT_PROGRAM), 's'), 1);
        gl.drawArrays(gl.TRIANGLES, 0, 6);
        a + ' ' + px(8, 8) + ' ' + gl.getError()
        "#);
    // Luminancia y alfa: (L, L, L, A) del rojo y el alfa copiados; cara -Z del cubo: 50.
    assert_eq!(r, "10,10,10,40 50,0,0,255 0");
}

/// Regresion: el tamano de un lienzo sigue las reglas de HTML para enteros (`64px` es 64).
#[test]
fn canvas_size_attribute_with_units() {
    let mut t = Test::scripted();
    t.services.borrow_mut().webgl = true;
    t.load("<!DOCTYPE html><canvas id=c width='64px' height=' 32 px'></canvas>");
    let r = t.js("const g = c.getContext('webgl2'); [c.width, c.height, g.drawingBufferWidth, g.drawingBufferHeight].join()");
    assert_eq!(r, "64,32,64,32");
}

/// WebGL en un worker: el `OffscreenCanvas` transferido dibuja el `<canvas>` de la pagina y uno
/// propio da `ImageBitmap`. Sin WebGL en el integrador, las interfaces estan en el worker y
/// `getContext` da null.
#[test]
fn webgl_in_worker_and_placeholder() {
    use std::time::{Duration, Instant};
    let mut t = Test::scripted();
    if let Some(s) = t.script.as_mut() {
        s.canvas_noise = false;
    }
    t.services.borrow_mut().webgl = true;
    t.load(
        "<!DOCTYPE html><style>body { margin: 0 }</style><canvas id=c width=40 height=40></canvas><script>
         const src = `onmessage = e => { const g = e.data.canvas.getContext('webgl2');
           g.clearColor(0, 1, 0, 1); g.clear(g.COLOR_BUFFER_BIT);
           const b = new Uint8Array(4); g.readPixels(1, 1, 1, 1, g.RGBA, g.UNSIGNED_BYTE, b);
           const p = new OffscreenCanvas(4, 4); const q = p.getContext('webgl'); q.clearColor(0, 0, 1, 1); q.clear(q.COLOR_BUFFER_BIT);
           setTimeout(() => postMessage({ px: Array.from(b).join(), ok: (g instanceof WebGL2RenderingContext) + ' ' + typeof WebGLTexture, bm: p.transferToImageBitmap() }), 0); };`;
         const w = new Worker(URL.createObjectURL(new Blob([src])));
         const off = c.transferControlToOffscreen();
         w.postMessage({ canvas: off }, [off]);
         w.onmessage = e => { const d = document.createElement('canvas'); d.width = 4; d.height = 4; const z = d.getContext('2d'); z.drawImage(e.data.bm, 0, 0);
           const p = z.getImageData(2, 2, 1, 1).data; document.title = e.data.px + ' ' + e.data.ok + ' ' + Array.from(p).join(); };
         </script>",
    );
    let want = "0,255,0,255 true function 0,0,255,255";
    let end = Instant::now() + Duration::from_secs(30);
    while t.host.titles.last().map(String::as_str) != Some(want) {
        assert!(Instant::now() < end, "{:?} {:?}", t.host.titles, t.host.console);
        t.tick(0);
        std::thread::sleep(Duration::from_millis(2));
    }
    // El fotograma del worker llega al <canvas> de la pagina.
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        t.tick(0);
        let r = raster(&t.paint(), 100, 100);
        if pixel(&r, 100, 20, 20) == (0, 255, 0) {
            break;
        }
        assert!(Instant::now() < end, "{:?}", pixel(&r, 100, 20, 20));
        std::thread::sleep(Duration::from_millis(2));
    }

    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script>
        const w = new Worker(URL.createObjectURL(new Blob([`postMessage(typeof WebGLRenderingContext + ' ' + new OffscreenCanvas(1, 1).getContext('webgl'))`])));
        w.onmessage = e => { document.title = e.data; };
        </script>");
    let end = Instant::now() + Duration::from_secs(30);
    while t.host.titles.last().map(String::as_str) != Some("function null") {
        assert!(Instant::now() < end, "{:?} {:?}", t.host.titles, t.host.console);
        t.tick(0);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// La perdida y la recuperacion de un contexto de `OffscreenCanvas` se anuncian en el propio
/// `OffscreenCanvas` (antes no se anunciaban), en el hilo principal y en un worker.
#[test]
fn offscreen_canvas_loss_events() {
    use std::time::{Duration, Instant};
    let mut t = gl2();
    t.js(
        "window.ev = []; window.oc = new OffscreenCanvas(4, 4); window.og = oc.getContext('webgl'); window.lc = og.getExtension('WEBGL_lose_context');
         oc.addEventListener('webglcontextlost', e => { ev.push('lost:' + (e instanceof WebGLContextEvent) + ':' + (e.target === oc)); });
         oc.addEventListener('webglcontextrestored', () => { og.clearColor(0, 1, 0, 1); og.clear(og.COLOR_BUFFER_BIT); const b = new Uint8Array(4); og.readPixels(0, 0, 1, 1, og.RGBA, og.UNSIGNED_BYTE, b); ev.push('restored:' + b.join('-')); });
         lc.loseContext(); 'ok'",
    );
    t.settle();
    assert_eq!(t.js("ev.join() + ' ' + og.isContextLost()"), "lost:true:true true");
    t.js("lc.restoreContext(); 'ok'");
    t.settle();
    assert_eq!(t.js("ev.join() + ' ' + og.isContextLost()"), "lost:true:true,restored:0-255-0-255 false");

    // En un worker, con un `OffscreenCanvas` transferido.
    t.js("const src = `onmessage = e => { const o = e.data; const g = o.getContext('webgl');
           o.addEventListener('webglcontextlost', ev => postMessage('lost:' + (ev instanceof WebGLContextEvent) + ':' + (ev.target === o)));
           g.getExtension('WEBGL_lose_context').loseContext(); };`;
         window.wr = '';
         const w = new Worker(URL.createObjectURL(new Blob([src])));
         w.onmessage = e => { wr = e.data; };
         const c2 = document.createElement('canvas'); const off = c2.transferControlToOffscreen(); w.postMessage(off, [off]); 'ok'");
    // El plazo solo es un tope contra cuelgues de la prueba.
    let end = Instant::now() + Duration::from_secs(120);
    loop {
        t.tick(0);
        let r = t.js("wr");
        if !r.is_empty() {
            assert_eq!(r, "lost:true:true");
            break;
        }
        assert!(Instant::now() < end, "{:?}", t.host.console);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Con la memoria de WebAssembly (compartida) la vista que se pasa es el monton entero: de ella
/// solo se copia lo que cada llamada lee.
#[test]
fn calls_on_the_wasm_heap_copy_only_what_they_read() {
    let mut t = gl2();
    t.js(r#"
        const heap = new WebAssembly.Memory({ initial: 64, maximum: 64, shared: true }).buffer;
        window.u8 = new Uint8Array(heap); window.f32 = new Float32Array(heap); window.i32 = new Int32Array(heap);
        u8.set([255, 0, 0, 255], 1000); f32.set([0, 1, 0, 1], 500); f32.set([-1, -1, 3, -1, -1, 3], 2000); i32[900] = 7;
        prog('#version 300 es\nlayout(location = 0) in vec2 p;\nvoid main() { gl_Position = vec4(p, 0.0, 1.0); }',
             '#version 300 es\nprecision highp float;\nuniform vec4 c;\nuniform sampler2D s;\nuniform int k;\nout vec4 o;\nvoid main() { o = k == 7 ? texture(s, vec2(0.5)) + c : vec4(1.0); }');
        gl.getError()
        "#);
    let before = sillar_shmem::copied_bytes();
    let r = t.js(r#"
        const p = gl.getParameter(gl.CURRENT_PROGRAM);
        const tex = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, tex);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, u8, 1000);
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, u8, 1000);
        gl.bufferData(gl.ARRAY_BUFFER, f32, gl.STATIC_DRAW, 2000, 6);
        gl.bufferSubData(gl.ARRAY_BUFFER, 0, f32, 2000, 6);
        gl.uniform4fv(gl.getUniformLocation(p, 'c'), f32, 500, 4);
        gl.uniform1iv(gl.getUniformLocation(p, 'k'), i32, 900, 1);
        gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
        px(8, 8) + ' ' + gl.getError()
        "#);
    assert_eq!(r, "255,255,0,255 0");
    let copied = sillar_shmem::copied_bytes() - before;
    assert!(copied < 1024, "{copied} bytes copiados");
}

/// Regresion: `toDataURL`, `toBlob` y `convertToBlob` de un lienzo WebGL exportaban su superficie
/// 2D, vacia. Como en Chrome, dan lo dibujado; sin `preserveDrawingBuffer`, componer un lienzo a
/// la vista lo vacia (uno suelto u oculto no se compone).
#[test]
fn webgl_canvas_exports_what_it_drew() {
    let mut t = gl2();
    t.js(r#"
        window.out = {};
        window.read = async s => {
          if (s === 'data:,' || s === null) return String(s);
          let src;
          if (typeof s === 'string') { src = new Image(); src.src = s; await src.decode(); } else src = await createImageBitmap(s);
          const k = document.createElement('canvas'); k.width = src.width; k.height = src.height;
          const x = k.getContext('2d'); x.drawImage(src, 0, 0);
          return src.width + 'x' + src.height + ' ' + x.getImageData(0, 0, 1, 1).data.join();
        };
        window.blob = c => new Promise(r => c.toBlob(r));
        window.make = (how, attrs) => {
          const c = document.createElement('canvas'); c.width = c.height = 4;
          if (how === 'none') c.style.display = 'none';
          if (how === 'hidden') c.style.visibility = 'hidden';
          if (how !== 'detached') document.body.appendChild(c);
          const g = c.getContext('webgl', attrs); g.clearColor(0, 1, 0, 1); g.clear(g.COLOR_BUFFER_BIT);
          return c;
        };
        window.all = [make('shown'), make('shown', { preserveDrawingBuffer: true }), make('detached'), make('none'), make('hidden')];
        (async () => {
          const now = [all.map(c => c.toDataURL()), all.map(blob)];
          out.url = (await Promise.all(now[0].map(read))).join(' | ');
          out.blob = (await Promise.all((await Promise.all(now[1])).map(read))).join(' | ');
        })();
        'ok'
        "#);
    t.settle();
    // Un fotograma despues de dibujar (reloj manual).
    t.tick(20).paint();
    t.tick(20);
    t.js("(async () => { out.later = (await Promise.all(all.map(c => c.toDataURL()).map(read))).join(' | '); const x = document.createElement('canvas').getContext('2d'); x.drawImage(all[0], 0, 0); out.draw = x.getImageData(0, 0, 1, 1).data.join(); })(); 'ok'");
    t.settle();
    let green = "4x4 0,255,0,255";
    let empty = "4x4 0,0,0,0";
    assert_eq!(t.js("out.url"), [green; 5].join(" | "));
    assert_eq!(t.js("out.blob"), [green; 5].join(" | "));
    assert_eq!(t.js("out.later"), [empty, green, green, green, green].join(" | "));
    assert_eq!(t.js("out.draw"), "0,0,0,0");
}

/// Exportar un lienzo WebGL: sin canal alfa, con alfa sin premultiplicar, tras cambiar de tamano,
/// con un lado 0, perdido, y desde un `OffscreenCanvas`.
#[test]
fn webgl_export_edges() {
    let mut t = gl2();
    t.js(r#"
        window.out = [];
        const read = async s => {
          if (s === 'data:,') return s;
          let src;
          if (typeof s === 'string') { src = new Image(); src.src = s; await src.decode(); } else src = await createImageBitmap(s);
          const k = document.createElement('canvas'); k.width = src.width; k.height = src.height;
          const x = k.getContext('2d'); x.drawImage(src, 0, 0);
          return src.width + 'x' + src.height + ' ' + x.getImageData(0, 0, 1, 1).data.join();
        };
        const make = attrs => { const c = document.createElement('canvas'); c.width = c.height = 4; return [c, c.getContext('webgl', attrs)]; };
        const fill = (g, r, gr, b, a) => { g.clearColor(r, gr, b, a); g.clear(g.COLOR_BUFFER_BIT); };
        (async () => {
          let [c, g] = make({ alpha: false });
          out.push(await read(c.toDataURL()));
          [c, g] = make({ premultipliedAlpha: false }); fill(g, 0.2, 0.4, 0.6, 0.4);
          out.push(await read(c.toDataURL()));
          [c, g] = make(); fill(g, 0, 1, 0, 1); c.width = 8; c.height = 2;
          out.push(await read(c.toDataURL()));
          c.width = 0;
          out.push(c.toDataURL() + ' ' + await new Promise(r => c.toBlob(r)));
          [c, g] = make(); fill(g, 0, 1, 0, 1); g.getExtension('WEBGL_lose_context').loseContext();
          out.push(await read(c.toDataURL()));
          const o = new OffscreenCanvas(4, 4); g = o.getContext('webgl'); fill(g, 0, 0, 1, 1);
          out.push(await read(await o.convertToBlob()));
          out.push(await read(await o.convertToBlob()));
          g.getExtension('WEBGL_lose_context').loseContext();
          out.push(await o.convertToBlob().then(() => 'ok', e => e.name));
        })().catch(e => out.push(e.name + ' ' + e.message));
        'ok'
        "#);
    t.settle();
    assert_eq!(
        t.js("out.join(' | ')"),
        "4x4 0,0,0,255 | 4x4 50,103,153,102 | 8x2 0,0,0,0 | data:, null | 4x4 0,0,0,0 | 4x4 0,0,255,255 | 4x4 0,0,255,255 | NotReadableError"
    );
}

#[test]
fn too_many_contexts_lose_the_oldest() {
    let mut t = gl2();
    // Con el de `#c` son 16: todos siguen.
    t.js(r#"
        window.ev = []; window.all = [gl];
        const watch = (c, i) => c.addEventListener('webglcontextlost', e => { ev.push(i + ':' + e.cancelable); e.preventDefault(); });
        watch(document.getElementById('c'), 0);
        window.make = () => { const c = document.createElement('canvas'); c.width = c.height = 4; watch(c, all.length); const g = c.getContext('webgl'); all.push(g); return g; };
        window.lost = () => all.map((g, i) => g.isContextLost() ? i : '').filter(String).join();
        window.draws = g => { g.clearColor(0, 1, 0, 1); g.clear(g.COLOR_BUFFER_BIT); const b = new Uint8Array(4); g.readPixels(0, 0, 1, 1, g.RGBA, g.UNSIGNED_BYTE, b); return b.join('-'); };
        for (let i = 1; i < 16; i++) make();
        'ok'
    "#);
    t.settle();
    assert_eq!(t.js("lost() + '|' + ev.join()"), "|");
    // El 17 y el 18 echan al primero y al segundo, que no vuelven aunque cancelen el suceso.
    t.js("make(); make(); 'ok'");
    t.settle();
    assert_eq!(t.js("lost() + '|' + ev.join()"), "0,1|0:true,1:true");
    assert_eq!(t.js("draws(all[17]) + ' ' + draws(all[2]) + ' ' + draws(all[0])"), "0-255-0-255 0-255-0-255 0-0-0-0");
    assert_eq!(t.js("const e = all[0].getExtension('WEBGL_lose_context'); e && e.restoreContext(); all[0].getError(); all[0].isContextLost()"), "true");
    // Uno soltado a proposito deja su sitio: el siguiente no echa a nadie.
    t.js("window.lc = all[9].getExtension('WEBGL_lose_context'); lc.loseContext(); 'ok'");
    t.settle();
    t.js("ev.length = 0; make(); 'ok'");
    t.settle();
    assert_eq!(t.js("lost() + '|' + ev.join()"), "0,1,9|");
    // Y al recuperarlo, con todo lleno, sale el mas antiguo que quede.
    t.js("lc.restoreContext(); 'ok'");
    t.settle();
    assert_eq!(t.js("lost() + '|' + ev.join() + '|' + draws(all[9])"), "0,1,2|2:true|0-255-0-255");
}

#[test]
fn parallel_compile_and_float_blend_work() {
    let mut t = gl2();
    let r = t.js(r#"
        const out = [];
        for (const kind of ['webgl', 'webgl2']) {
          const c = document.createElement('canvas'); c.width = c.height = 4;
          const g = c.getContext(kind);
          const names = g.getSupportedExtensions();
          out.push(names.includes('KHR_parallel_shader_compile') && names.includes('EXT_float_blend'));
          const sh = (k, s) => { const x = g.createShader(k); g.shaderSource(x, s); g.compileShader(x); return x; };
          const vs = sh(g.VERTEX_SHADER, 'attribute vec2 p; void main(){ gl_Position = vec4(p, 0, 1); }');
          const fs = sh(g.FRAGMENT_SHADER, 'precision mediump float; void main(){ gl_FragColor = vec4(0.75); }');
          const p = g.createProgram(); g.attachShader(p, vs); g.attachShader(p, fs); g.linkProgram(p);
          out.push(g.getProgramParameter(p, 0x91B1) + ' ' + g.getError());
          const e = g.getExtension('KHR_parallel_shader_compile');
          out.push(e.COMPLETION_STATUS_KHR + ' ' + g.getProgramParameter(p, 0x91B1) + ' ' + g.getShaderParameter(vs, 0x91B1) + ' ' + g.getProgramParameter(p, g.LINK_STATUS) + ' ' + g.getError());
          // Mezcla sobre un destino de reales: la suma pasa de 1.
          if (kind === 'webgl') { g.getExtension('OES_texture_float'); g.getExtension('WEBGL_color_buffer_float'); }
          else g.getExtension('EXT_color_buffer_float');
          out.push(!!g.getExtension('EXT_float_blend'));
          const tex = g.createTexture(); g.bindTexture(g.TEXTURE_2D, tex);
          g.texImage2D(g.TEXTURE_2D, 0, kind === 'webgl' ? g.RGBA : g.RGBA32F, 4, 4, 0, g.RGBA, g.FLOAT, null);
          g.bindFramebuffer(g.FRAMEBUFFER, g.createFramebuffer()); g.framebufferTexture2D(g.FRAMEBUFFER, g.COLOR_ATTACHMENT0, g.TEXTURE_2D, tex, 0);
          g.clearColor(0.75, 0.75, 0.75, 0.75); g.clear(g.COLOR_BUFFER_BIT);
          g.useProgram(p); g.bindBuffer(g.ARRAY_BUFFER, g.createBuffer());
          g.bufferData(g.ARRAY_BUFFER, new Float32Array([-1,-1, 3,-1, -1,3]), g.STATIC_DRAW);
          g.enableVertexAttribArray(0); g.vertexAttribPointer(0, 2, g.FLOAT, false, 0, 0);
          g.enable(g.BLEND); g.blendFunc(g.ONE, g.ONE); g.drawArrays(g.TRIANGLES, 0, 3);
          const b = new Float32Array(4); g.readPixels(1, 1, 1, 1, g.RGBA, g.FLOAT, b);
          out.push(b.join() + ' ' + g.getError());
        }
        out.join(' | ')
    "#);
    let one = "true | null 1280 | 37297 true true true 0 | true | 1.5,1.5,1.5,1.5 0";
    assert_eq!(r, format!("{one} | {one}"));
}

#[test]
fn s3tc_textures_sample_like_their_blocks() {
    let mut t = gl2();
    t.js(r#"
        const block = c => [c & 255, c >> 8, 0, 0, 0, 0, 0, 0];
        window.DXT1 = new Uint8Array([...block(0xF800), ...block(0x07E0), ...block(0x001F), ...block(0xFFFF)]);
        window.setup = kind => {
          const c = document.createElement('canvas'); c.width = c.height = 8;
          const g = c.getContext(kind, { antialias: false });
          const sh = (k, s) => { const x = g.createShader(k); g.shaderSource(x, s); g.compileShader(x); return x; };
          const p = g.createProgram();
          g.attachShader(p, sh(g.VERTEX_SHADER, 'attribute vec2 p; varying vec2 v; void main(){ v = p * 0.5 + 0.5; gl_Position = vec4(p, 0, 1); }'));
          g.attachShader(p, sh(g.FRAGMENT_SHADER, 'precision mediump float; varying vec2 v; uniform sampler2D s; uniform float k; void main(){ vec4 t = texture2D(s, v); gl_FragColor = vec4(mix(t.rgb, vec3(t.a), k), 1); }'));
          g.linkProgram(p); g.useProgram(p);
          g.bindBuffer(g.ARRAY_BUFFER, g.createBuffer());
          g.bufferData(g.ARRAY_BUFFER, new Float32Array([-1,-1, 3,-1, -1,3]), g.STATIC_DRAW);
          g.enableVertexAttribArray(0); g.vertexAttribPointer(0, 2, g.FLOAT, false, 0, 0);
          const tex = () => { const x = g.createTexture(); g.bindTexture(g.TEXTURE_2D, x);
            for (const n of [g.TEXTURE_MIN_FILTER, g.TEXTURE_MAG_FILTER]) g.texParameteri(g.TEXTURE_2D, n, g.NEAREST);
            return x; };
          const k = v => g.uniform1f(g.getUniformLocation(p, 'k'), v);
          const at = (x, y) => { const b = new Uint8Array(4); g.readPixels(x, y, 1, 1, g.RGBA, g.UNSIGNED_BYTE, b); return b.slice(0, 3).join('-'); };
          const quads = () => { g.drawArrays(g.TRIANGLES, 0, 3); return [at(1, 1), at(5, 1), at(1, 5), at(5, 5)].join(' '); };
          return { g, tex, k, at, quads };
        };
        'ok'
    "#);
    let r = t.js(r#"(() => {
        const out = [];
        for (const kind of ['webgl', 'webgl2']) {
          const { g, tex, k, at, quads } = setup(kind);
          tex();
          g.compressedTexImage2D(g.TEXTURE_2D, 0, 0x83F0, 8, 8, 0, DXT1);
          out.push(g.getError() + ' ' + g.getParameter(g.COMPRESSED_TEXTURE_FORMATS).length);
          const e = g.getExtension('WEBGL_compressed_texture_s3tc');
          out.push(g.getParameter(g.COMPRESSED_TEXTURE_FORMATS).join());
          g.compressedTexImage2D(g.TEXTURE_2D, 0, e.COMPRESSED_RGB_S3TC_DXT1_EXT, 8, 8, 0, DXT1);
          out.push(g.getError() + ' ' + quads());
          g.compressedTexSubImage2D(g.TEXTURE_2D, 0, 4, 0, 4, 4, e.COMPRESSED_RGB_S3TC_DXT1_EXT, DXT1.subarray(24));
          out.push(g.getError() + ' ' + quads());
          // Errores: datos de otro largo, nivel 0 que no es multiplo de 4, y escribir sin comprimir.
          const errors = [];
          g.compressedTexImage2D(g.TEXTURE_2D, 0, e.COMPRESSED_RGBA_S3TC_DXT5_EXT, 8, 8, 0, DXT1); errors.push(g.getError());
          g.compressedTexImage2D(g.TEXTURE_2D, 0, e.COMPRESSED_RGB_S3TC_DXT1_EXT, 6, 6, 0, DXT1); errors.push(g.getError());
          g.compressedTexSubImage2D(g.TEXTURE_2D, 0, 2, 0, 4, 4, e.COMPRESSED_RGB_S3TC_DXT1_EXT, DXT1.subarray(24)); errors.push(g.getError());
          g.texSubImage2D(g.TEXTURE_2D, 0, 0, 0, 1, 1, g.RGBA, g.UNSIGNED_BYTE, new Uint8Array(4)); errors.push(g.getError());
          g.generateMipmap(g.TEXTURE_2D); errors.push(g.getError());
          g.copyTexSubImage2D(g.TEXTURE_2D, 0, 0, 0, 0, 0, 4, 4); errors.push(g.getError());
          g.bindFramebuffer(g.FRAMEBUFFER, g.createFramebuffer());
          g.framebufferTexture2D(g.FRAMEBUFFER, g.COLOR_ATTACHMENT0, g.TEXTURE_2D, g.getParameter(g.TEXTURE_BINDING_2D), 0);
          errors.push(g.checkFramebufferStatus(g.FRAMEBUFFER) !== g.FRAMEBUFFER_COMPLETE);
          g.bindFramebuffer(g.FRAMEBUFFER, null);
          out.push(errors.join());
          // Alfa de DXT5 y negro transparente de DXT1 (solo en el formato con alfa).
          k(1);
          const dxt5 = new Uint8Array([128, 128, 0,0,0,0,0,0, 0,0xF8, 0,0, 0,0,0,0]);
          const punch = new Uint8Array([0,0, 1,0, 255,255,255,255]);
          for (const [f, data] of [[e.COMPRESSED_RGBA_S3TC_DXT5_EXT, dxt5], [e.COMPRESSED_RGBA_S3TC_DXT1_EXT, punch], [e.COMPRESSED_RGB_S3TC_DXT1_EXT, punch]]) {
            g.compressedTexImage2D(g.TEXTURE_2D, 0, f, 4, 4, 0, data); g.drawArrays(g.TRIANGLES, 0, 3); out.push(at(1, 1));
          }
          // sRGB: el gris 132 se muestrea lineal.
          k(0);
          const s = g.getExtension('WEBGL_compressed_texture_s3tc_srgb');
          g.compressedTexImage2D(g.TEXTURE_2D, 0, s.COMPRESSED_SRGB_S3TC_DXT1_EXT, 4, 4, 0, new Uint8Array(block(0x8410)));
          g.drawArrays(g.TRIANGLES, 0, 3); const grey = at(1, 1).split('-').map(Number);
          out.push(g.getError() + ' ' + grey.every(v => v >= 55 && v <= 61));
        }
        return out.join(' | ');
    })()"#);
    let v1 = "1280 0 | 33776,33777,33778,33779 | 0 255-0-0 0-255-0 0-0-255 255-255-255 | 0 255-0-0 255-255-255 0-0-255 255-255-255 \
              | 1281,1282,1282,1282,1282,1282,true | 128-128-128 | 0-0-0 | 255-255-255 | 0 true";
    assert_eq!(r, format!("{v1} | {v1}"));
    // Lo de WebGL 2: `texStorage2D`, matrices de texturas y el buffer de pixeles.
    let r = t.js(r#"(() => {
        const { g, tex, k, at, quads } = setup('webgl2');
        const e = g.getExtension('WEBGL_compressed_texture_s3tc');
        const F = e.COMPRESSED_RGB_S3TC_DXT1_EXT, out = [];
        tex(); g.texStorage2D(g.TEXTURE_2D, 1, F, 8, 8);
        k(1); g.drawArrays(g.TRIANGLES, 0, 3); out.push(g.getError() + ' ' + at(1, 1)); k(0);
        out.push(quads());
        g.compressedTexSubImage2D(g.TEXTURE_2D, 0, 0, 0, 8, 8, F, DXT1); out.push(g.getError() + ' ' + quads());
        const b = g.createBuffer(); g.bindBuffer(g.PIXEL_UNPACK_BUFFER, b);
        g.bufferData(g.PIXEL_UNPACK_BUFFER, new Uint8Array([9,9,9,9,9,9,9,9, ...DXT1]), g.STATIC_DRAW);
        tex(); g.compressedTexImage2D(g.TEXTURE_2D, 0, F, 8, 8, 0, 32, 8); out.push(g.getError() + ' ' + quads());
        g.compressedTexImage2D(g.TEXTURE_2D, 0, F, 8, 8, 0, DXT1); out.push(g.getError());
        g.bindBuffer(g.PIXEL_UNPACK_BUFFER, null);
        const arr = g.createTexture(); g.bindTexture(g.TEXTURE_2D_ARRAY, arr);
        for (const n of [g.TEXTURE_MIN_FILTER, g.TEXTURE_MAG_FILTER]) g.texParameteri(g.TEXTURE_2D_ARRAY, n, g.NEAREST);
        g.compressedTexImage3D(g.TEXTURE_2D_ARRAY, 0, F, 4, 4, 2, 0, DXT1.subarray(0, 16));
        const p = g.createProgram();
        const sh = (kind, s) => { const x = g.createShader(kind); g.shaderSource(x, s); g.compileShader(x); return x; };
        g.attachShader(p, sh(g.VERTEX_SHADER, '#version 300 es\nlayout(location = 0) in vec2 p; void main(){ gl_Position = vec4(p, 0, 1); }'));
        g.attachShader(p, sh(g.FRAGMENT_SHADER, '#version 300 es\nprecision mediump float; precision mediump sampler2DArray; uniform sampler2DArray s; uniform float layer; out vec4 c; void main(){ c = texture(s, vec3(0.5, 0.5, layer)); }'));
        g.linkProgram(p); g.useProgram(p);
        const read = layer => { g.uniform1f(g.getUniformLocation(p, 'layer'), layer); g.drawArrays(g.TRIANGLES, 0, 3); return at(1, 1); };
        out.push(g.getError() + ' ' + read(0) + ' ' + read(1));
        g.compressedTexSubImage3D(g.TEXTURE_2D_ARRAY, 0, 0, 0, 1, 4, 4, 1, F, DXT1.subarray(16, 24));
        out.push(g.getError() + ' ' + read(0) + ' ' + read(1));
        return out.join(' | ');
    })()"#);
    let quads = "255-0-0 0-255-0 0-0-255 255-255-255";
    let black = "0-0-0 0-0-0 0-0-0 0-0-0";
    assert_eq!(r, format!("0 255-255-255 | {black} | 0 {quads} | 0 {quads} | 1282 | 0 255-0-0 0-255-0 | 0 255-0-0 0-0-255"));
}

/// Con `antialias` (lo que se pide si no se dice nada) los bordes del lienzo salen suavizados.
#[test]
fn antialias_smooths_the_edges_of_the_canvas() {
    let mut t = gl2();
    t.js(r#"
        const green = (attrs) => {
          const c = document.createElement('canvas'); c.width = c.height = 8;
          const g = c.getContext('webgl2', attrs);
          const sh = (k, s) => { const x = g.createShader(k); g.shaderSource(x, s); g.compileShader(x); return x; };
          const p = g.createProgram();
          g.attachShader(p, sh(g.VERTEX_SHADER, '#version 300 es\nin vec2 p; void main(){ gl_Position = vec4(p, 0, 1); }'));
          g.attachShader(p, sh(g.FRAGMENT_SHADER, '#version 300 es\nprecision mediump float; out vec4 o; void main(){ o = vec4(0, 1, 0, 1); }'));
          g.linkProgram(p); g.useProgram(p);
          g.bindBuffer(g.ARRAY_BUFFER, g.createBuffer());
          g.bufferData(g.ARRAY_BUFFER, new Float32Array([-1,-1, 1,-1, -1,1]), g.STATIC_DRAW);
          g.enableVertexAttribArray(0); g.vertexAttribPointer(0, 2, g.FLOAT, false, 0, 0);
          g.drawArrays(g.TRIANGLES, 0, 3);
          return g;
        };
        // La diagonal del triangulo: cuantos pixeles quedan a medias y los dos lados.
        const edge = (g) => {
          const b = new Uint8Array(8 * 8 * 4); g.readPixels(0, 0, 8, 8, g.RGBA, g.UNSIGNED_BYTE, b);
          let half = 0; for (let i = 3; i < b.length; i += 4) if (b[i] > 0 && b[i] < 255) half++;
          return [half > 0, b[3], b[b.length - 1]].join();
        };
        const state = (g) => [g.getContextAttributes().antialias, g.getParameter(g.SAMPLES), g.getParameter(g.SAMPLE_BUFFERS), g.getError()].join();
        const soft = green({}), hard = green({ antialias: false });
        // El lienzo se lee resuelto tambien al pasarlo a otro lienzo y a una textura.
        const two = document.createElement('canvas').getContext('2d'); two.canvas.width = two.canvas.height = 8;
        two.drawImage(soft.canvas, 0, 0);
        const a = two.getImageData(0, 0, 8, 8).data; let half2d = 0; for (let i = 3; i < a.length; i += 4) if (a[i] > 0 && a[i] < 255) half2d++;
        const fbo = soft.createFramebuffer(), t = soft.createTexture();
        soft.bindTexture(soft.TEXTURE_2D, t); soft.texStorage2D(soft.TEXTURE_2D, 1, soft.RGBA8, 8, 8);
        soft.bindFramebuffer(soft.DRAW_FRAMEBUFFER, fbo);
        soft.framebufferTexture2D(soft.DRAW_FRAMEBUFFER, soft.COLOR_ATTACHMENT0, soft.TEXTURE_2D, t, 0);
        soft.blitFramebuffer(0, 0, 8, 8, 0, 0, 8, 8, soft.COLOR_BUFFER_BIT, soft.NEAREST);
        soft.bindFramebuffer(soft.READ_FRAMEBUFFER, fbo);
        const copy = edge(soft) + ',' + soft.getError();
        // Escribir por copia en un lienzo con muestras no se puede, como en los demas.
        soft.bindFramebuffer(soft.DRAW_FRAMEBUFFER, null);
        soft.blitFramebuffer(0, 0, 8, 8, 0, 0, 8, 8, soft.COLOR_BUFFER_BIT, soft.NEAREST);
        const into = soft.getError();
        soft.bindFramebuffer(soft.FRAMEBUFFER, null);
        // Mas grande de lo que se puede suavizar: lo dice en vez de decir que si.
        const big = document.createElement('canvas'); big.width = 4100; big.height = 4100;
        window.out = [edge(soft), edge(hard), state(soft), state(hard), half2d > 0, copy, into === soft.INVALID_OPERATION, state(big.getContext('webgl2'))].join(' ');
        'ok'
    "#);
    assert_eq!(t.js("out"), "true,255,0 false,255,0 true,4,1,0 false,0,0,0 true true,255,0,0 true false,0,0,0");
}

/// `getContext` convierte las opciones a `WebGLContextAttributes` antes de mirar el modo del
/// lienzo (HTML, "convert rendering context options"), leyendo en el orden de WebIDL.
#[test]
fn context_attributes_are_read_before_the_context_mode() {
    let mut t = gl2();
    let r = t.js(r#"
        const names = ['alpha', 'antialias', 'depth', 'desynchronized', 'failIfMajorPerformanceCaveat', 'powerPreference', 'premultipliedAlpha', 'preserveDrawingBuffer', 'stencil'];
        const read = [];
        const spy = {};
        for (const n of names.slice().reverse()) Object.defineProperty(spy, n, { get() { read.push(n); } });
        const gl1 = document.createElement('canvas'), flat = document.createElement('canvas');
        gl1.getContext('webgl'); flat.getContext('2d');
        const runs = c => { read.length = 0; const x = c.getContext('webgl', spy); return [read.join() === names.join(), x === null].join(); };
        const bad = c => { try { c.getContext('webgl', { powerPreference: 'turbo' }); return 'nada'; } catch (e) { return e.name; } };
        const given = document.createElement('canvas'); given.transferControlToOffscreen();
        read.length = 0;
        let moved; try { given.getContext('webgl', spy); } catch (e) { moved = [e.name, read.length].join(); }
        // Un `OffscreenCanvas` transferido (detached): se leen y despues, el error.
        const gone = new OffscreenCanvas(1, 1); new MessageChannel().port1.postMessage(gone, [gone]);
        read.length = 0;
        let detached; try { gone.getContext('webgl', spy); } catch (e) { detached = [e.name, read.length].join(); }
        [runs(gl1), runs(flat), runs(document.createElement('canvas')), bad(document.createElement('canvas')), bad(flat), moved, detached].join(' ')
        "#);
    assert_eq!(r, "true,false true,true true,false TypeError TypeError InvalidStateError,9 InvalidStateError,9");
}

/// `drawingBufferColorSpace`: lo dibujado en Display P3 se ve convertido a sRGB, `readPixels` da lo
/// que hay en el bufer y cambiarlo lo borra. `unpackColorSpace`: las imagenes sRGB se suben
/// convertidas. En los dos contextos, que suben por caminos distintos.
#[test]
fn display_p3_is_converted_when_composed_and_when_uploading() {
    let mut t = gl2();
    t.js(r#"
        window.make = kind => {
          const cv = document.createElement('canvas'); cv.width = cv.height = 4; document.body.appendChild(cv);
          const gl = cv.getContext(kind);
          const px = () => { const b = new Uint8Array(4); gl.readPixels(1, 1, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, b); return Array.from(b); };
          const seen = () => { const c = document.createElement('canvas'); c.width = c.height = 4; const g = c.getContext('2d'); g.drawImage(cv, 0, 0); return Array.from(g.getImageData(1, 1, 1, 1).data); };
          return { gl, px, seen };
        };
        window.near = (got, want, m) => got.every((v, i) => Math.abs(v - want[i]) <= m) ? 'ok' : got.join();
        createImageBitmap(new ImageData(new Uint8ClampedArray([255, 0, 0, 255]), 1, 1)).then(b => { window.bm = b; });
        "#);
    t.settle();
    for kind in ["webgl", "webgl2"] {
        let r = t.js(&format!(
            r#"{{
            const {{ gl, px, seen }} = make('{kind}');
            const fill = (r, g, b, a) => {{ gl.clearColor(r, g, b, a); gl.clear(gl.COLOR_BUFFER_BIT); }};
            fill(1, 0, 0, 1);
            gl.drawingBufferColorSpace = 'srgb';
            const out = [near(px(), [255, 0, 0, 255], 1)];
            gl.drawingBufferColorSpace = 'display-p3';
            out.push(near(px(), [0, 0, 0, 0], 0));
            // El rojo de sRGB escrito en Display P3, tambien a medias con el alfa.
            fill(0.9175, 0.2003, 0.1386, 1);
            out.push(near(px(), [234, 51, 35, 255], 1), near(seen(), [255, 0, 0, 255], 2));
            fill(0.4588, 0.1002, 0.0693, 0.5);
            // Con 8 bits premultiplicados, unos niveles de mas cerca del negro (sin convertir, 52).
            out.push(near(seen(), [255, 0, 0, 128], 8));
            // Lo que sRGB no tiene se recorta.
            fill(1, 0, 0, 1);
            out.push(near(seen(), [255, 0, 0, 255], 1));
            gl.drawingBufferColorSpace = 'srgb';
            const sh = (k, s) => {{ const x = gl.createShader(k); gl.shaderSource(x, s); gl.compileShader(x); return x; }};
            const p = gl.createProgram();
            gl.attachShader(p, sh(gl.VERTEX_SHADER, 'attribute vec2 a; void main() {{ gl_Position = vec4(a, 0.0, 1.0); }}'));
            gl.attachShader(p, sh(gl.FRAGMENT_SHADER, 'precision mediump float; uniform sampler2D s; void main() {{ gl_FragColor = texture2D(s, vec2(0.5)); }}'));
            gl.linkProgram(p); gl.useProgram(p);
            gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
            gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
            gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
            gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
            gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
            const up = src => {{ gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, src); gl.drawArrays(gl.TRIANGLES, 0, 3); return px(); }};
            const red = new ImageData(new Uint8ClampedArray([255, 0, 0, 255]), 1, 1);
            const flat = document.createElement('canvas'); flat.width = flat.height = 1;
            const g2 = flat.getContext('2d'); g2.fillStyle = 'red'; g2.fillRect(0, 0, 1, 1);
            out.push(near(up(red), [255, 0, 0, 255], 1));
            gl.unpackColorSpace = 'display-p3';
            out.push(near(up(red), [234, 51, 35, 255], 1), near(up(flat), [234, 51, 35, 255], 1));
            // Los bytes dados a mano no se convierten.
            gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([255, 0, 0, 255]));
            gl.drawArrays(gl.TRIANGLES, 0, 3);
            out.push(near(px(), [255, 0, 0, 255], 1));
            gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, gl.NONE);
            out.push(near(up(red), [255, 0, 0, 255], 1), near(up(bm), [234, 51, 35, 255], 1));
            out.join(' ') + ' ' + gl.getError()
            }}"#
        ));
        assert_eq!(r, format!("{}0", "ok ".repeat(12)), "{kind}");
    }
}
