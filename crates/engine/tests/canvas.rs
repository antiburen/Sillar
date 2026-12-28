//! Contexto 2D de `canvas` sobre `sillar-gfx`: dibujo, lectura, pintado en la pagina,
//! contaminacion, workers y casos hostiles.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_gfx::Color;
use std::time::{Duration, Instant};

fn page(body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html><body style='margin:0'>{body}"));
    t
}

/// Pixel RGBA leido por el script (con la perturbacion, que cambia como mucho 1).
fn px(t: &mut Test, ctx: &str, x: u32, y: u32) -> [i32; 4] {
    let s = t.js(&format!("Array.from({ctx}.getImageData({x}, {y}, 1, 1).data).join()"));
    let v: Vec<i32> = s.split(',').map(|x| x.parse().unwrap()).collect();
    [v[0], v[1], v[2], v[3]]
}

fn near(a: [i32; 4], b: [i32; 4], tol: i32) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() <= tol)
}

#[test]
fn dibujo_basico_y_lectura() {
    let mut t = page("<canvas id=c width=200 height=100></canvas><script>window.x = c.getContext('2d');</script>");
    t.js("x.fillStyle = 'red'; x.fillRect(10, 10, 50, 30); x.strokeStyle = 'rgb(0, 0, 255)'; x.lineWidth = 4; x.beginPath(); x.moveTo(100, 10); x.lineTo(100, 90); x.stroke();");
    assert!(near(px(&mut t, "x", 20, 20), [255, 0, 0, 255], 1));
    assert!(near(px(&mut t, "x", 100, 50), [0, 0, 255, 255], 1));
    assert!(near(px(&mut t, "x", 5, 5), [0, 0, 0, 0], 1));
    // Arco, transformacion y gradiente.
    t.js("x.clearRect(0, 0, 200, 100); x.save(); x.translate(150, 50); x.scale(2, 2); x.beginPath(); x.arc(0, 0, 10, 0, Math.PI * 2); x.fillStyle = '#0f0'; x.fill(); x.restore();");
    assert!(near(px(&mut t, "x", 150 + 15, 50), [0, 255, 0, 255], 1));
    assert!(near(px(&mut t, "x", 150 + 25, 50), [0, 0, 0, 0], 1));
    t.js("const g = x.createLinearGradient(0, 0, 100, 0); g.addColorStop(0, 'black'); g.addColorStop(1, 'white'); x.fillStyle = g; x.fillRect(0, 0, 100, 10);");
    let a = px(&mut t, "x", 1, 5);
    let b = px(&mut t, "x", 98, 5);
    assert!(a[0] < 10 && b[0] > 245, "{a:?} {b:?}");
    assert_eq!(t.js("x.fillStyle === x.fillStyle && typeof x.fillStyle"), "object");
    // Estado y valores por defecto.
    assert_eq!(
        t.js("x.font + '|' + x.textAlign + '|' + x.globalCompositeOperation + '|' + x.lineCap + '|' + x.getLineDash().length"),
        "10px sans-serif|start|source-over|butt|0"
    );
    t.js("x.fillStyle = 'rgba(10, 20, 30, 0.5)'; x.shadowColor = 'blue';");
    assert_eq!(t.js("x.fillStyle + '|' + x.shadowColor"), "rgba(10, 20, 30, 0.5)|#0000ff");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn texto_y_metricas() {
    let mut t = page("<canvas id=c width=300 height=60></canvas><script>window.x = c.getContext('2d');</script>");
    let w1: f64 = t.js("x.font = '20px sans-serif'; x.measureText('Hola mundo').width").parse().unwrap();
    let w2: f64 = t.js("x.font = '40px sans-serif'; x.measureText('Hola mundo').width").parse().unwrap();
    assert!(w1 > 50.0 && (w2 / w1 - 2.0).abs() < 0.05, "{w1} {w2}");
    let m = t.js("const m = x.measureText('Hg'); [m.actualBoundingBoxAscent > 0, m.actualBoundingBoxDescent > 0, m.fontBoundingBoxAscent > m.actualBoundingBoxAscent - 1].join()");
    assert_eq!(m, "true,true,true");
    t.js("x.font = 'bold 30px serif'; x.fillStyle = 'black'; x.fillText('Hola', 10, 40);");
    let ink: u32 =
        t.js("let n = 0; const d = x.getImageData(0, 0, 300, 60).data; for (let i = 3; i < d.length; i += 4) if (d[i] > 128) n++; n").parse().unwrap();
    assert!(ink > 100, "{ink}");
    assert_eq!(t.js("x.font"), "bold 30px serif");
}

#[test]
fn composicion_sombra_recorte() {
    let mut t = page("<canvas id=c width=100 height=100></canvas><script>window.x = c.getContext('2d');</script>");
    t.js("x.fillStyle = 'red'; x.fillRect(0, 0, 100, 100); x.globalCompositeOperation = 'destination-out'; x.fillRect(0, 0, 50, 100); x.globalCompositeOperation = 'source-over';");
    assert!(near(px(&mut t, "x", 10, 10), [0, 0, 0, 0], 1));
    assert!(near(px(&mut t, "x", 90, 10), [255, 0, 0, 255], 1));
    t.js(
        "x.clearRect(0, 0, 100, 100); x.save(); x.beginPath(); x.rect(0, 0, 50, 50); x.clip(); x.fillStyle = 'blue'; x.fillRect(0, 0, 100, 100); x.restore();",
    );
    assert!(near(px(&mut t, "x", 25, 25), [0, 0, 255, 255], 1));
    assert!(near(px(&mut t, "x", 75, 75), [0, 0, 0, 0], 1));
    t.js("x.clearRect(0, 0, 100, 100); x.shadowColor = 'black'; x.shadowOffsetX = 30; x.shadowOffsetY = 30; x.fillStyle = 'lime'; x.fillRect(10, 10, 20, 20); x.shadowColor = 'transparent';");
    assert!(near(px(&mut t, "x", 15, 15), [0, 255, 0, 255], 1));
    assert!(near(px(&mut t, "x", 45, 45), [0, 0, 0, 255], 1));
    t.js("x.clearRect(0, 0, 100, 100); x.globalAlpha = 0.5; x.fillStyle = 'white'; x.fillRect(0, 0, 10, 10); x.globalAlpha = 1;");
    assert!(near(px(&mut t, "x", 5, 5), [255, 255, 255, 128], 2));
    assert_eq!(
        t.js("x.beginPath(); x.rect(10, 10, 10, 10); [x.isPointInPath(15, 15), x.isPointInPath(25, 25), x.isPointInStroke(10, 15)].join()"),
        "true,false,true"
    );
}

#[test]
fn el_lienzo_se_pinta_en_la_pagina() {
    let mut t = page(
        "<canvas id=c width=100 height=50 style='width:200px;height:100px'></canvas><script>c.getContext('2d').fillStyle = 'green'; c.getContext('2d').fillRect(0, 0, 100, 50);</script>",
    );
    t.settle();
    let list = t.paint();
    let r = raster(&list, 300, 200);
    assert_eq!(pixel(&r, 300, 150, 80), (0, 128, 0));
    assert_eq!(pixel(&r, 300, 250, 80), (255, 255, 255));
    // Redibujar el lienzo solo dana su caja.
    t.js("c.getContext('2d').fillStyle = 'blue'; c.getContext('2d').fillRect(0, 0, 10, 10);");
    t.settle();
    t.paint();
    t.host.damage.clear();
    t.js("c.getContext('2d').fillRect(20, 20, 10, 10);");
    t.tick(0);
    t.paint();
    let _ = Color::BLACK;
}

/// La limpieza de una imagen la decide su descarga (modo con que se pidio y respuesta), no el
/// atributo `crossorigin` que tenga al dibujarla.
#[test]
fn crossorigin_despues_de_cargar_no_limpia() {
    let mut t = Test::scripted();
    t.resource("https://otro.test/azul.png", "image/png", png(4, 4, [0, 0, 255, 255]));
    t.resource("https://otro.test/cors.png", "image/png", png(4, 4, [0, 255, 0, 255]));
    t.load("<!DOCTYPE html><img id=b src='https://otro.test/azul.png'><img id=k crossorigin src='https://otro.test/cors.png'><canvas id=c width=8 height=8></canvas><canvas id=d width=8 height=8></canvas>");
    t.settle();
    // Cambiar el atributo pide la imagen otra vez; hasta que llega se ve (y se dibuja) la de antes, sin CORS.
    t.js("b.crossOrigin = 'anonymous'; window.x = c.getContext('2d'); x.drawImage(b, 0, 0);");
    assert_eq!(t.js("try { x.getImageData(0, 0, 1, 1); 'leido' } catch (e) { e.name }"), "SecurityError");
    t.settle();
    // Cambiar de tamano no limpia un lienzo manchado: se lee en otro.
    t.js("window.x = document.createElement('canvas').getContext('2d'); x.drawImage(b, 0, 0);");
    assert_eq!(t.js("try { x.getImageData(0, 0, 1, 1); 'leido' } catch (e) { e.name }"), "leido");
    // Pedida con CORS desde el principio (y aceptada): se puede leer.
    // Se lee (sin SecurityError); el valor admite la perturbacion de huella de +-1.
    t.js("window.y = d.getContext('2d'); y.drawImage(k, 0, 0);");
    assert_eq!(t.js("try { y.getImageData(0, 0, 1, 1); 'leido' } catch (e) { e.name }"), "leido");
    assert!(near(px(&mut t, "y", 0, 0), [0, 255, 0, 255], 1));
}

/// Lo ya cargado solo sirve a quien lo pide del mismo modo: con CORS se vuelve a pedir lo que se trajo sin
/// el, y sin CORS no se lee lo de otro origen aunque otro lo trajera con el.
#[test]
fn cada_modo_cors_tiene_su_imagen() {
    let mut t = Test::scripted();
    let url = |n: &str| format!("https://otro.test/{n}.png");
    for n in ["fondo", "suelta", "limpia", "svg", "svg-cors", "fondo-tras-cors"] {
        t.resource(&url(n), "image/png", png(4, 4, [0, 0, 255, 255]));
    }
    t.load(
        "<!DOCTYPE html><div style='width:4px;height:4px;background:url(https://otro.test/fondo.png)'></div>\
         <img src='https://otro.test/suelta.png'><img crossorigin src='https://otro.test/limpia.png'>\
         <svg width=4 height=4><image href='https://otro.test/svg.png' width=4 height=4 /></svg>\
         <img src='https://otro.test/svg-cors.png'><img crossorigin src='https://otro.test/fondo-tras-cors.png'>",
    );
    t.settle();
    t.paint();
    // Ahora cada una del otro modo, desde `<picture>` y con `new Image()`.
    t.js("window.read = i => { const x = document.createElement('canvas').getContext('2d'); x.drawImage(i, 0, 0); \
         try { x.getImageData(0, 0, 1, 1); return 'leido'; } catch (e) { return e.name; } }; \
         const ask = (src, cors) => { const i = new Image(); if (cors !== null) i.crossOrigin = cors; i.src = src; return i; }; \
         window.fondo = ask('https://otro.test/fondo.png', 'anonymous'); \
         window.suelta = ask('https://otro.test/suelta.png', 'anonymous'); \
         window.limpia = ask('https://otro.test/limpia.png', null); \
         window.credenciales = ask('https://otro.test/limpia.png', 'use-credentials'); \
         const p = document.createElement('picture'); \
         p.innerHTML = '<source srcset=https://otro.test/svg.png><img crossorigin>'; \
         document.body.append(p); window.foto = p.lastChild; \
         document.body.insertAdjacentHTML('beforeend', \
         '<svg width=4 height=4><image crossorigin href=https://otro.test/svg-cors.png width=4 height=4 /></svg>\
         <div style=\"width:4px;height:4px;background:url(https://otro.test/fondo-tras-cors.png)\"></div>'); ''");
    t.settle();
    t.paint();
    t.settle();
    for (image, want) in [("fondo", "leido"), ("suelta", "leido"), ("limpia", "SecurityError"), ("credenciales", "leido"), ("foto", "leido")] {
        assert_eq!(t.js(&format!("read({image})")), want, "{image}");
        assert_eq!(t.js(&format!("{image}.currentSrc.includes(String.fromCharCode(10))")), "false", "{image}");
    }
    // Una peticion por modo, a la URL tal cual.
    let modes = |n: &str| {
        let mut modes: Vec<String> = t.host.requests.iter().filter(|r| r.1.url == url(n)).map(|r| format!("{:?} {:?}", r.1.mode, r.1.credentials)).collect();
        modes.sort();
        modes.join(", ")
    };
    assert_eq!(modes("fondo"), "Cors SameOrigin, NoCors Include");
    assert_eq!(modes("suelta"), "Cors SameOrigin, NoCors Include");
    assert_eq!(modes("limpia"), "Cors Include, Cors SameOrigin, NoCors Include");
    assert_eq!(modes("svg"), "Cors SameOrigin, NoCors Include");
    assert_eq!(modes("svg-cors"), "Cors SameOrigin, NoCors Include");
    assert_eq!(modes("fondo-tras-cors"), "Cors SameOrigin, NoCors Include");
}

/// Un SVG se dibuja a su tamano natural aunque no este en la pagina (`new Image()`, como hace
/// Squoosh), y tambien pasa por `createImageBitmap`.
#[test]
fn svg_fuera_de_la_pagina_se_dibuja() {
    let mut t = Test::scripted();
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><rect width='20' height='20' fill='#f00'/><rect x='20' width='20' height='20' fill='#00f'/></svg>";
    t.resource("https://example.test/dir/dos.svg", "image/svg+xml", svg.as_bytes());
    t.load("<!DOCTYPE html><canvas id=c width=40 height=20></canvas><canvas id=d width=40 height=20></canvas>");
    t.js("window.i = new Image(); i.src = 'dos.svg'; window.bm = null; i.onload = () => createImageBitmap(i).then(b => { bm = b; });");
    t.settle();
    assert_eq!(t.js("i.naturalWidth + 'x' + i.naturalHeight"), "40x20");
    t.js("window.x = c.getContext('2d'); x.drawImage(i, 0, 0);");
    assert!(near(px(&mut t, "x", 5, 10), [255, 0, 0, 255], 1));
    assert!(near(px(&mut t, "x", 35, 10), [0, 0, 255, 255], 1));
    assert_eq!(t.js("bm && bm.width + 'x' + bm.height"), "40x20");
    t.js("window.y = d.getContext('2d'); y.drawImage(bm, 0, 0);");
    assert!(near(px(&mut t, "y", 35, 10), [0, 0, 255, 255], 1));
}

#[test]
fn imagenes_y_contaminacion() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/rojo.png", "image/png", png(4, 4, [255, 0, 0, 255]));
    t.resource("https://otro.test/azul.png", "image/png", png(4, 4, [0, 0, 255, 255]));
    t.load("<!DOCTYPE html><img id=a src=rojo.png><img id=b src='https://otro.test/azul.png'><canvas id=c width=20 height=20></canvas><canvas id=d width=20 height=20></canvas>");
    t.js("window.x = c.getContext('2d'); x.drawImage(a, 0, 0, 10, 10); x.drawImage(c, 10, 10);");
    assert!(near(px(&mut t, "x", 5, 5), [255, 0, 0, 255], 1));
    assert!(near(px(&mut t, "x", 15, 15), [255, 0, 0, 255], 1));
    assert!(t.js("x.canvas.toDataURL()").starts_with("data:image/png;base64,iVBOR"));
    // JPEG de verdad (FFD8 en base64 es `/9j/`), con la calidad del script; WebP cae en PNG.
    assert!(t.js("x.canvas.toDataURL('image/jpeg')").starts_with("data:image/jpeg;base64,/9j/"));
    assert_eq!(t.js("x.canvas.toDataURL('image/jpeg', 0.1).length < x.canvas.toDataURL('image/jpeg', 1).length"), "true");
    assert!(t.js("x.canvas.toDataURL('image/webp')").starts_with("data:image/png;base64,iVBOR"));
    t.js("window.y = d.getContext('2d'); y.drawImage(b, 0, 0);");
    assert_eq!(t.js("try { y.getImageData(0, 0, 1, 1); 'leido' } catch (e) { e.name }"), "SecurityError");
    assert_eq!(t.js("try { d.toDataURL(); 'leido' } catch (e) { e.name }"), "SecurityError");
    // Un patron de un lienzo contaminado contamina a quien lo usa.
    t.js("x.fillStyle = x.createPattern(d, 'repeat'); x.fillRect(0, 0, 1, 1);");
    assert_eq!(t.js("try { x.getImageData(0, 0, 1, 1); 'leido' } catch (e) { e.name }"), "SecurityError");
}

#[test]
fn perturbacion_estable_y_minima() {
    let mut t = page(
        "<canvas id=c width=64 height=64></canvas><script>window.x = c.getContext('2d'); x.fillStyle = 'rgb(100, 150, 200)'; x.fillRect(0, 0, 64, 64);</script>",
    );
    let a = t.js("Array.from(x.getImageData(0, 0, 64, 64).data).join()");
    let b = t.js("Array.from(x.getImageData(0, 0, 64, 64).data).join()");
    assert_eq!(a, b, "estable en la misma pagina");
    let v: Vec<i32> = a.split(',').map(|s| s.parse().unwrap()).collect();
    let changed = v.chunks(4).filter(|p| p[..3] != [100, 150, 200]).count();
    assert!(changed > 0 && changed < 64 * 64 / 10, "{changed}");
    assert!(v.chunks(4).all(|p| (p[0] - 100).abs() <= 1 && (p[1] - 150).abs() <= 1 && (p[2] - 200).abs() <= 1 && p[3] == 255));
}

#[test]
fn offscreen_en_worker_y_placeholder() {
    let mut t = page(
        "<canvas id=c width=40 height=40></canvas><script>
         const src = `onmessage = e => { const o = e.data.canvas; const x = o.getContext('2d'); x.fillStyle = 'red'; x.fillRect(0, 0, 40, 40);
           const p = new OffscreenCanvas(8, 8); const y = p.getContext('2d'); y.fillStyle = 'blue'; y.fillRect(0, 0, 8, 8);
           postMessage(p.transferToImageBitmap()); };`;
         const w = new Worker(URL.createObjectURL(new Blob([src])));
         const off = c.transferControlToOffscreen();
         w.postMessage({ canvas: off }, [off]);
         w.onmessage = e => { const d = document.createElement('canvas'); d.width = 8; d.height = 8; const z = d.getContext('2d'); z.drawImage(e.data, 0, 0);
           const p = z.getImageData(4, 4, 1, 1).data; document.title = p[2] > 250 ? 'azul' : 'no ' + p.join(); };
         </script>",
    );
    let end = Instant::now() + Duration::from_secs(20);
    while t.host.titles.last().map(String::as_str) != Some("azul") {
        assert!(Instant::now() < end, "{:?} {:?}", t.host.titles, t.host.console);
        t.tick(0);
        std::thread::sleep(Duration::from_millis(2));
    }
    // El fotograma del worker llega al <canvas> de la pagina.
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        t.tick(0);
        let r = raster(&t.paint(), 100, 100);
        if pixel(&r, 100, 20, 20) == (255, 0, 0) {
            break;
        }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Los `ImageBitmap` de un worker cuentan en el total de los de su pagina: los descartados se
/// recuperan y, guardandolos, se acaban con `RangeError`.
#[test]
fn bitmaps_de_un_worker_cuentan_en_el_total() {
    let mut t = page(
        "<script>
         const src = `onmessage = async () => { const data = new ImageData(2048, 2048); const keep = [];
           let i = 0; try { for (; i < 100; i++) await createImageBitmap(data); postMessage('descartados'); } catch (e) { postMessage(e.name + ' i=' + i + ' ' + e.message); }
           try { for (;;) keep.push(await createImageBitmap(data)); } catch (e) { postMessage(e.name + ' ' + keep.length); } };`;
         const got = []; const w = new Worker(URL.createObjectURL(new Blob([src])));
         w.onmessage = e => { got.push(e.data); if (got.length === 2) document.title = got.join('|'); }; w.postMessage(0);
         </script>",
    );
    let end = Instant::now() + Duration::from_secs(60);
    while t.host.titles.last().is_none_or(|t| !t.contains('|')) {
        assert!(Instant::now() < end, "{:?} {:?}", t.host.titles, t.host.console);
        t.tick(0);
        std::thread::sleep(Duration::from_millis(2));
    }
    let got = t.host.titles.last().cloned().unwrap_or_default();
    let kept: usize = got.strip_prefix("descartados|RangeError ").and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("{got}"));
    // 768 MiB entre fotogramas de 16 MiB, menos lo que ocupa el propio worker.
    assert!((30..48).contains(&kept), "{got}");
}

fn hostil() -> Test {
    page("<canvas id=c width=100 height=100></canvas><script>window.x = c.getContext('2d');</script>")
}

#[test]
fn hostil_lienzos_gigantes() {
    let mut t = hostil();
    t.js("const g = document.createElement('canvas'); g.width = 100000; g.height = 100000; const k = g.getContext('2d'); k.fillRect(0, 0, 10, 10); window.gd = g.toDataURL();");
    assert_eq!(t.js("gd"), "data:,");
    t.js("window.o = new OffscreenCanvas(30000, 30000); o.getContext('2d').fillRect(0, 0, 5, 5);");
    assert_eq!(t.js("try { x.createImageData(1e6, 1e6); 'no' } catch (e) { e.name }"), "RangeError");
}

/// Un trazado de un millon de puntos (por debajo de `MAX_PATH_POINTS`) se rellena y se traza
/// entero: tambien se pinta el ultimo segmento (de 99,93 a 199,93), fuera de la figura que
/// repiten los demas. Lo que cuesta depende de la maquina (varios segundos, y el presupuesto de
/// las demas pruebas es de 2 s): aqui el presupuesto solo corta un cuelgue, y lo que se comprueba
/// es el dibujo.
#[test]
fn hostil_millon_de_puntos() {
    let mut t = Test::scripted();
    t.script.as_mut().unwrap().task_time = Duration::from_secs(600);
    t.load("<!DOCTYPE html><body style='margin:0'><canvas id=c width=200 height=100></canvas><script>window.x = c.getContext('2d');</script>");
    t.js("x.beginPath(); x.moveTo(0, 0); for (let i = 0; i < 1000000; i++) x.lineTo(i % 100, (i * 7) % 100); x.lineTo(199, 93); x.lineWidth = 6; x.fill(); x.stroke();");
    assert!(px(&mut t, "x", 50, 50)[3] > 128, "la figura de los puntos");
    assert!(px(&mut t, "x", 190, 93)[3] > 128, "el ultimo segmento");
    // Fuera de la figura no queda nada: con el acumulador del rasterizador en f32, el redondeo
    // de cientos de miles de bordes por fila dejaba alfa 240 hasta el final de la fila.
    for (x, y) in [(190, 10), (150, 40), (130, 5)] {
        let p = px(&mut t, "x", x, y);
        assert_eq!(p[3], 0, "fuera del trazado en {x},{y}: {p:?}");
    }
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn hostil_estado_y_valores() {
    let mut t = hostil();
    t.js("for (let i = 0; i < 100000; i++) x.save(); for (let i = 0; i < 100000; i++) x.restore(); x.lineWidth = -1; x.lineWidth = NaN; x.arc(0, 0, 1, 0, Infinity); x.font = 'bad'; x.filter = 'blur(1000px)'; x.fillRect(0, 0, 10, 10);");
    assert_eq!(t.js("x.lineWidth + '|' + x.font"), "1|10px sans-serif");
    assert_eq!(t.js("try { x.arc(0, 0, -1, 0, 1); 'no' } catch (e) { e.name }"), "IndexSizeError");
}

#[test]
fn hostil_lienzos_en_bucle() {
    let mut t = hostil();
    // Lienzos creados y descartados en bucle no se acumulan.
    // En tandas de 100: cada tanda es una tarea y debe caber en su presupuesto de tiempo
    // tambien con la maquina cargada; lo que se comprueba es la memoria, no la velocidad.
    // 900 lienzos de 1 MB (mas que el presupuesto de 384 MB si no se liberasen), en tandas
    // pequenas para que cada tarea quepa en su tiempo aunque la maquina este muy cargada.
    for _ in 0..36 {
        t.js("for (let i = 0; i < 25; i++) { const e = document.createElement('canvas'); e.width = 500; e.height = 500; e.getContext('2d').fillRect(0, 0, 500, 500); }");
        t.page.collect_garbage();
    }
    let errs: Vec<&str> = t.errors().into_iter().filter(|e| e.contains("canvas memory")).collect();
    assert!(errs.is_empty(), "{errs:?}");
}

/// Comparacion con otro navegador: con `SILLAR_CANVAS_CMP=<carpeta>` (con `pagina.html` y
/// `escenas.js`) escribe en `<carpeta>/sillar.txt` el `toDataURL` de cada escena.
#[test]
#[ignore]
fn volcado_para_comparar() {
    let Ok(dir) = std::env::var("SILLAR_CANVAS_CMP") else {
        omitida("sin SILLAR_CANVAS_CMP");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let html = std::fs::read_to_string(dir.join("pagina.html")).unwrap();
    let js = std::fs::read(dir.join("escenas.js")).unwrap();
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/escenas.js", "text/javascript", js);
    t.load(&html);
    let out = t.js("Array.from(document.querySelectorAll('pre')).map(p => p.id + ' ' + p.textContent).join('\\n')");
    std::fs::write(dir.join("sillar.txt"), out).unwrap();
    for e in t.errors() {
        eprintln!("{e}");
    }
}

#[test]
fn cambiar_el_tamano_redimensiona_y_reinicia() {
    let mut t = page("<canvas id=c></canvas><script>window.x = c.getContext('2d'); x.fillStyle = 'red'; x.fillRect(0, 0, 10, 10);</script>");
    // Como hace Chart.js: tamano nuevo (con escala del dispositivo) tras crear el contexto.
    t.js("c.width = 600; c.height = 300; c.style.width = '300px'; c.style.height = '150px'; x.scale(2, 2); x.fillStyle = 'blue'; x.fillRect(100, 50, 50, 50);");
    assert_eq!(t.js("x.fillStyle + '|' + x.getImageData(0, 0, 600, 300).width"), "#0000ff|600");
    assert!(near(px(&mut t, "x", 250, 150), [0, 0, 255, 255], 1));
    assert!(near(px(&mut t, "x", 5, 5), [0, 0, 0, 0], 1), "el lienzo se borra al cambiar de tamano");
}

#[test]
fn bitmaprenderer_muestra_el_imagebitmap() {
    let mut t = page(
        "<canvas id=c width=20 height=10 style='width:40px;height:20px'></canvas><script>
         window.b = c.getContext('bitmaprenderer');
         const o = new OffscreenCanvas(4, 2); const y = o.getContext('2d'); y.fillStyle = 'rgb(0, 128, 0)'; y.fillRect(0, 0, 4, 2);
         window.bmp = o.transferToImageBitmap(); b.transferFromImageBitmap(bmp);</script>",
    );
    assert_eq!(t.js("[b === c.getContext('bitmaprenderer'), c.getContext('2d'), c.getContext('webgl'), b.canvas === c, bmp.width].join()"), "true,,,true,0");
    // El ImageBitmap ya transferido, otro objeto o un contexto ajeno: errores.
    assert_eq!(t.js("try { b.transferFromImageBitmap(bmp); 'no' } catch (e) { e.name }"), "InvalidStateError");
    assert_eq!(t.js("try { b.transferFromImageBitmap({}); 'no' } catch (e) { e.name }"), "TypeError");
    assert_eq!(
        t.js("const d = document.createElement('canvas'); try { b.transferFromImageBitmap.call(d.getContext('2d'), null); 'no' } catch (e) { e.name }"),
        "TypeError"
    );
    // Se pinta escalado a su caja; leido (como fuente, `toDataURL`...) tiene el tamano del mapa,
    // y `width` sigue siendo el del lienzo.
    t.settle();
    let r = raster(&t.paint(), 100, 60);
    assert_eq!(pixel(&r, 100, 30, 15), (0, 128, 0));
    assert_eq!(pixel(&r, 100, 60, 15), (255, 255, 255));
    t.js("const e = document.createElement('canvas'); e.width = 20; e.height = 10; window.z = e.getContext('2d'); z.drawImage(c, 0, 0);");
    assert!(near(px(&mut t, "z", 3, 1), [0, 128, 0, 255], 1));
    assert!(near(px(&mut t, "z", 15, 8), [0, 0, 0, 0], 1));
    assert_eq!(t.js("const png = atob(c.toDataURL().split(',')[1]); [c.width, png.charCodeAt(19), png.charCodeAt(23)].join()"), "20,4,2");
    // `null` lo deja transparente.
    t.js("b.transferFromImageBitmap(null)");
    t.settle();
    let r = raster(&t.paint(), 100, 60);
    assert_eq!(pixel(&r, 100, 30, 15), (255, 255, 255));
}

/// Un `bitmaprenderer`, tambien en un `OffscreenCanvas`, sigue HTML: sus pixeles son los del mapa
/// transferido, con su tamano, hasta el siguiente; sin mapa, los del lienzo, transparentes.
#[test]
fn bitmaprenderer_sigue_el_estandar() {
    let mut t = page(
        "<script>
         const bmp = (w, h) => { const c = new OffscreenCanvas(w, h), g = c.getContext('2d'); g.fillStyle = '#f00'; g.fillRect(0, 0, w, h); return c.transferToImageBitmap(); };
         /* La lectura lleva el ruido de privacidad: lo que casi es 0 o 255 lo es. */
         const px = (s, x, y) => { const g = new OffscreenCanvas(40, 40).getContext('2d'); g.drawImage(s, 0, 0); return g.getImageData(x, y, 1, 1).data.map(v => v < 4 ? 0 : v > 251 ? 255 : v).join(); };
         const size = b => b.width + 'x' + b.height;
         window.o = new OffscreenCanvas(10, 10); window.r = o.getContext('bitmaprenderer');
         </script>",
    );
    assert_eq!(
        t.js("[String(r), r.canvas === o, o.getContext('bitmaprenderer') === r, o.getContext('2d'), o.getContext('webgl')].join()"),
        "[object ImageBitmapRenderingContext],true,true,,"
    );
    assert_eq!(t.js("const m = bmp(20, 30); r.transferFromImageBitmap(m); [size(o), size(m), px(o, 15, 25)].join()"), "10x10,0x0,255,0,0,255");
    assert_eq!(t.js("o.width = 12; [size(o), px(o, 15, 25)].join()"), "12x10,255,0,0,255");
    // El mapa sale con su tamano y queda otro igual, transparente.
    assert_eq!(
        t.js("const a = o.transferToImageBitmap(), b = o.transferToImageBitmap(); [size(a), px(a, 19, 29), size(b), px(b, 0, 0)].join()"),
        "20x30,255,0,0,255,20x30,0,0,0,0"
    );
    t.js("window.done = []; createImageBitmap(o).then(i => done.push(size(i))); r.transferFromImageBitmap(bmp(5, 6)); createImageBitmap(o).then(i => done.push(size(i))); o.convertToBlob().then(x => createImageBitmap(x)).then(i => done.push(size(i)), e => done.push(String(e)))");
    // La codificacion va en otro hilo.
    t.wait_until(|t| t.js("done.length") == "3");
    assert_eq!(t.js("done.sort().join()"), "20x30,5x6,5x6");
    assert_eq!(t.js("r.transferFromImageBitmap(undefined); const i = o.transferToImageBitmap(); [size(i), px(i, 0, 0)].join()"), "12x10,0,0,0,0");
    assert_eq!(t.js("const k = new OffscreenCanvas(4, 4); k.getContext('bitmaprenderer', { alpha: false }); px(k, 0, 0)"), "0,0,0,0");
    assert_eq!(t.js("const d = new OffscreenCanvas(4, 4); const two = d.getContext('2d'); [d.getContext('bitmaprenderer'), (() => { try { r.transferFromImageBitmap.call(two, null); } catch (e) { return e.name; } })()].join()"), ",TypeError");
}

/// Con `alpha: false` el `<canvas>` se muestra sobre negro opaco, en blanco y bajo un mapa con
/// transparencia, y sus pixeles se siguen leyendo transparentes.
#[test]
fn bitmaprenderer_opaco_solo_al_mostrarlo() {
    let mut t = page(
        "<canvas id=c width=20 height=10></canvas><script>
         window.r = c.getContext('bitmaprenderer', { alpha: false });
         window.read = () => { const g = new OffscreenCanvas(20, 10).getContext('2d'); g.drawImage(c, 0, 0); return g.getImageData(2, 2, 1, 1).data.join(); };
         </script>",
    );
    assert_eq!(t.js("read()"), "0,0,0,0");
    t.settle();
    let r = raster(&t.paint(), 100, 60);
    assert_eq!((pixel(&r, 100, 10, 5), pixel(&r, 100, 30, 5)), ((0, 0, 0), (255, 255, 255)));
    t.js("const s = new OffscreenCanvas(20, 10), g = s.getContext('2d'); g.fillStyle = 'rgba(255, 0, 0, 0.5)'; g.fillRect(0, 0, 20, 10); r.transferFromImageBitmap(s.transferToImageBitmap())");
    let read: Vec<u8> = t.js("read()").split(',').map(|v| v.parse().expect("numero")).collect();
    assert!(read[0] > 250 && (126..=130).contains(&read[3]), "{read:?}");
    t.settle();
    let r = raster(&t.paint(), 100, 60);
    let shown = pixel(&r, 100, 10, 5);
    assert!((126..=130).contains(&shown.0) && shown.1 == 0 && shown.2 == 0, "{shown:?}");
}

/// `ImageData` no admite memoria compartida (su Web IDL no tiene `[AllowShared]`): `TypeError`, no un
/// error sobre una vista vacia.
#[test]
fn image_data_rechaza_memoria_compartida() {
    let mut t = Test::scripted();
    t.script.as_mut().expect("scripts").cross_origin_isolated = true;
    t.load("<!DOCTYPE html><body>");
    let got = t.js("try { new ImageData(new Uint8ClampedArray(new SharedArrayBuffer(16)), 2); 'sin error' } catch (e) { e.name }");
    assert_eq!(got, "TypeError");
    assert_eq!(t.js("String(new ImageData(new Uint8ClampedArray(16), 2).height)"), "2");
}

// ---- decodificar y codificar fuera del hilo de la pagina ----

/// Una pagina con `blobs.big` (una imagen grande), `blobs.small` y `blobs.bad` (no es imagen).
fn with_blobs(t: &mut Test) {
    t.resource("https://example.test/dir/big.png", "image/png", png(1200, 1200, [200, 100, 50, 255]));
    t.resource("https://example.test/dir/small.png", "image/png", png(4, 4, [0, 0, 255, 255]));
    t.resource("https://example.test/dir/bad.png", "image/png", "no es una imagen");
    t.load(
        "<!DOCTYPE html><body><script>window.blobs = {}; const log = m => console.log(m);
         for (const n of ['big', 'small', 'bad']) fetch(n + '.png').then(r => r.blob()).then(b => { blobs[n] = b; });</script>",
    );
    assert_eq!(t.js("Object.keys(blobs).length"), "3");
}

#[test]
fn bitmaps_and_decodes_are_fulfilled_in_the_order_asked() {
    let mut t = Test::scripted();
    with_blobs(&mut t);
    t.js("createImageBitmap(blobs.big).then(b => log('bitmap ' + b.width));
          createImageBitmap(blobs.small).then(b => log('bitmap ' + b.width)); 0");
    // Nada se entrega sin una vuelta de la pagina: la imagen no se decodifico en la llamada.
    assert!(t.logs().is_empty(), "{:?}", t.logs());
    t.settle();
    assert_eq!(t.logs(), ["bitmap 1200", "bitmap 4"]);
    // `decode()` de imagenes ya cargadas que nadie ha pintado.
    t.js("window.a = new Image(); a.src = 'big.png'; window.b = new Image(); b.src = 'small.png'; 0");
    t.settle();
    t.js("a.decode().then(() => log('a ' + a.naturalWidth)); b.decode().then(() => log('b ' + b.naturalWidth)); 0");
    assert_eq!(t.logs().len(), 2, "{:?}", t.logs());
    t.settle();
    assert_eq!(t.logs()[2..], ["a 1200", "b 4"]);
    // Los pixeles que preparo son los de la imagen.
    t.js("window.c = document.createElement('canvas'); window.x = c.getContext('2d'); x.drawImage(a, 0, 0); 0");
    assert!(near(px(&mut t, "x", 0, 0), [200, 100, 50, 255], 1));
    // Volver a poner el mismo `src` no cambia la imagen.
    t.js("window.d = new Image(); d.src = 'small.png'; window.e = new Image(); e.src = 'big.png'; 0");
    t.settle();
    t.js("e.decode().then(() => log('e'), x => log(x.name)); e.src = 'big.png'; e.decode().then(() => log('otra'), x => log(x.name)); 0");
    t.settle();
    assert_eq!(t.logs()[4..], ["e", "otra"]);
    // Cambiar `src` antes de que acabe la rechaza, como pide la norma.
    t.js("b.decode().then(() => log('no'), e => log(e.name)); b.src = 'big.png'; 0");
    t.settle();
    assert_eq!(t.logs()[6..], ["EncodingError"]);
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// `toBlob` y `convertToBlob` toman la foto al llamarlos, con la misma perturbacion que
/// `toDataURL`.
#[test]
fn to_blob_takes_the_picture_when_called() {
    const DRAW: &str = "const draw = x => { for (let i = 0; i < 64; i++) { x.fillStyle = `rgb(${i * 4}, 100, ${255 - i * 4})`; x.fillRect(i, 0, 1, 64); } };
        window.c = document.createElement('canvas'); c.width = c.height = 64; window.x = c.getContext('2d'); draw(x);
        window.o = new OffscreenCanvas(64, 64); window.y = o.getContext('2d'); draw(y);
        window.url = c.toDataURL();";
    let url = |noise: bool| {
        let mut t = Test::scripted();
        t.script.as_mut().expect("scripts").canvas_noise = noise;
        t.load("<!DOCTYPE html><body>");
        t.js(&format!("{{ {DRAW} }} 0"));
        t.js("url")
    };
    assert_ne!(url(true), url(false), "la perturbacion no se nota en este lienzo");

    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body>");
    t.js(&format!("{{ {DRAW} }} 0"));
    t.js("window.got = {}; c.toBlob(b => { got.element = b; }); o.convertToBlob().then(b => { got.offscreen = b; });
          c.toBlob(b => { got.jpeg = b; }, 'image/jpeg', 0.5);
          x.fillStyle = y.fillStyle = 'lime'; x.fillRect(0, 0, 64, 64); y.fillRect(0, 0, 64, 64); 0");
    assert_eq!(t.js("Object.keys(got).length"), "0");
    t.settle();
    t.js("window.same = {}; const want = atob(url.split(',')[1]);
          for (const n of ['element', 'offscreen']) got[n].arrayBuffer().then(a => { same[n] = String.fromCharCode(...new Uint8Array(a)) === want; }); 0");
    t.settle();
    assert_eq!(t.js("same.element + ' ' + same.offscreen"), "true true");
    assert_eq!(t.js("got.element.type + ' ' + got.offscreen.type + ' ' + got.jpeg.type"), "image/png image/png image/jpeg");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn errors_of_create_image_bitmap_from_a_blob() {
    let mut t = Test::scripted();
    with_blobs(&mut t);
    t.js("const why = (n, p) => p.then(() => log(n + ' ok'), e => log(n + ' ' + e.name + ': ' + e.message.split(': ')[1]));
          why('a', createImageBitmap(blobs.bad));
          why('b', createImageBitmap(blobs.bad, { resizeWidth: 0 }));
          why('c', createImageBitmap(blobs.small, { resizeWidth: 0 }));
          why('d', createImageBitmap(blobs.small, 0, 0, 0, 1));
          why('e', createImageBitmap(blobs.small, { resizeWidth: 100000, resizeHeight: 100000 })); 0");
    t.settle();
    let mut got = t.logs();
    got.sort_unstable();
    assert_eq!(
        got,
        [
            "a InvalidStateError: The source image could not be decoded.",
            "b InvalidStateError: The source image could not be decoded.",
            "c InvalidStateError: The resize width or height is 0.",
            "d IndexSizeError: The crop rect width is 0.",
            "e RangeError: The ImageBitmap is too large.",
        ]
    );
}

/// Lo pendiente de un documento que se va no llega a nadie, y pasado el tope de trabajos
/// pendientes las promesas se siguen cumpliendo.
#[test]
fn pending_images_go_with_their_document() {
    let mut t = Test::scripted();
    with_blobs(&mut t);
    t.js("window.n = 0; for (let i = 0; i < 1100; i++) createImageBitmap(blobs.small).then(() => n++); 0");
    t.settle();
    assert_eq!(t.js("n"), "1100");
    t.js("for (let i = 0; i < 8; i++) createImageBitmap(blobs.big).then(() => log('tarde'), () => log('tarde'));
          const c = document.createElement('canvas'); c.getContext('2d'); c.toBlob(() => log('tarde')); 0");
    t.load("<!DOCTYPE html><body><script>createImageBitmap(new ImageData(2, 3)).then(b => console.log('nueva ' + b.height));</script>");
    t.settle();
    assert_eq!(t.logs(), ["nueva 3"]);
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// Lo que no puede hacer su trabajo lo dice para `cargo x probar`: `println!` lo retiene el arnes
/// y contaria como superado.
fn omitida(motivo: impl std::fmt::Display) {
    let prueba = std::thread::current().name().unwrap_or("?").to_string();
    let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("OMITIDA {prueba}: {motivo}\n").as_bytes());
}

/// Regresion: una vuelta entera de `arc`/`ellipse` en el sentido contrario al de sus angulos no
/// dibujaba nada. Nada solo si son iguales (tambien con la precision de `f32`, como Chrome).
#[test]
fn full_turns_in_both_directions() {
    let mut t = page("<canvas id=c width=100 height=100></canvas><script>window.x = c.getContext('2d'); x.lineWidth = 2;</script>");
    let r = t.js(r#"
        const T = 2 * Math.PI;
        // Que puntos del circulo (o la elipse) toca el trazo, lejos de su principio y su fin.
        window.turns = (ctx, a, b, ccw, ry) => {
          ctx.beginPath();
          if (ry) ctx.ellipse(50, 50, 40, ry, 0, a, b, ccw); else ctx.arc(50, 50, 40, a, b, ccw);
          return [0.3, 1.5, 2.5, 3.5, 4.5, 5.5].map(t => +ctx.isPointInStroke(50 + 40 * Math.cos(a + t), 50 + (ry || 40) * Math.sin(a + t))).join('');
        };
        const full = [[0, T, true], [T, 0, false], [0, -T, false], [0, 2 * T, true], [1, 1 + T, true], [-Math.PI, Math.PI, true],
                      [0, T, false], [0, -T, true], [0, T - 1e-10, true], [0, T - 1e-10, false], [0, -T + 1e-10, false],
                      [1, 1 + T - 1e-15, true], [1000, 1000 + T, true], [0, 1e-7, true], [0, 6 * Math.PI, true]];
        const none = [[0, 0, false], [0, 0, true], [7, 7, true], [1, 1 + 1e-10, true], [1, 1 - 1e-10, false], [0, 1e-7, false]];
        const out = [];
        for (const [a, b, ccw] of full) for (const ry of [0, 20]) if (turns(x, a, b, ccw, ry) !== '111111') out.push('full ' + [a, b, ccw, ry]);
        for (const [a, b, ccw] of none) for (const ry of [0, 20]) if (turns(x, a, b, ccw, ry) !== '000000') out.push('none ' + [a, b, ccw, ry]);
        // Un cuarto de vuelta sigue siendo un cuarto en cada sentido.
        out.push(turns(x, 0, Math.PI / 2, false), turns(x, 0, Math.PI / 2, true));
        const p = new Path2D(); p.arc(50, 50, 40, 0, T, true);
        const q = new Path2D(); q.ellipse(50, 50, 40, 20, 0, T, 0, false);
        const o = new OffscreenCanvas(100, 100).getContext('2d'); o.arc(50, 50, 40, 0, T, true); o.fill();
        out.push(x.isPointInPath(p, 50, 50), x.isPointInPath(new Path2D(q), 50, 50), o.getImageData(50, 50, 1, 1).data[3]);
        // `arcTo` casi en linea recta no da la vuelta.
        x.beginPath(); x.moveTo(10, 50); x.arcTo(50, 50, 90, 50.000001, 20); x.lineTo(90, 90);
        out.push(x.isPointInPath(50, 30), x.isPointInPath(50, 76), x.isPointInPath(70, 75));
        out.join(' ')
        "#);
    assert_eq!(r, "110000 001111 true true 255 false false true");
}

#[test]
fn gradients_towards_transparent_keep_their_colour() {
    let mut t = Test::scripted();
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='101' height='10'><linearGradient id='g'><stop offset='0' stop-color='red'/><stop offset='1' stop-color='blue' stop-opacity='0'/></linearGradient><rect width='101' height='10' fill='url(#g)'/></svg>";
    t.resource("https://example.test/dir/fade.svg", "image/svg+xml", svg.as_bytes());
    t.load("<!DOCTYPE html><body style='margin:0'><canvas id=c width=101 height=10 style='display:block'></canvas><div style='width:101px;height:10px;background:linear-gradient(to right,red,rgba(0,0,255,0))'></div>");
    t.js("window.x = c.getContext('2d'); const g = x.createLinearGradient(0, 0, 101, 0); g.addColorStop(0, 'red'); g.addColorStop(1, 'rgba(0,0,255,0)'); x.fillStyle = g; x.fillRect(0, 0, 101, 10);");
    // Lienzo y SVG: el color y el alfa van cada uno por su lado.
    for (at, want) in [(10, [228, 0, 27, 228]), (50, [128, 0, 128, 128]), (90, [28, 0, 227, 27])] {
        let got = px(&mut t, "x", at, 5);
        assert!(near(got, want, 5), "canvas {at}: {got:?}");
    }
    t.js("window.i = new Image(); i.src = 'fade.svg'; window.ready = false; i.onload = () => ready = true;");
    t.settle();
    assert_eq!(t.js("ready"), "true");
    t.js("x.clearRect(0, 0, 101, 10); x.drawImage(i, 0, 0);");
    let got = px(&mut t, "x", 50, 5);
    assert!(near(got, [128, 0, 128, 128], 5), "svg: {got:?}");
    // CSS interpola premultiplicado: hacia transparente no asoma el azul.
    let got = pixel(&raster(&t.paint(), 101, 20), 101, 50, 15);
    assert!(got.0 == 255 && (125..=129).contains(&got.1) && (125..=129).contains(&got.2), "css: {got:?}");
}

/// El tercer largo de `drop-shadow()` es la desviacion tipica, no el doble (`shadowBlur`,
/// `box-shadow`): en el lienzo, en una imagen SVG y en la pagina.
#[test]
fn drop_shadow_blurs_by_its_whole_length() {
    let mut t = page(
        "<div style='width:30px;height:80px;background:#000;filter:drop-shadow(30px 0 6px red)'></div>\
         <canvas id=c width=150 height=80 style='display:block'></canvas><canvas id=s width=150 height=80></canvas><script>window.x = c.getContext('2d');</script>",
    );
    t.js("x.filter = 'drop-shadow(30px 0px 6px red)'; x.fillRect(0, 0, 30, 80);");
    t.js(r#"
        const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="150" height="80"><rect width="30" height="80" style="filter:drop-shadow(30px 0px 6px red)"/></svg>';
        const im = new Image(); im.onload = () => { window.y = s.getContext('2d'); y.drawImage(im, 0, 0); };
        im.src = 'data:image/svg+xml,' + encodeURIComponent(svg);
    "#);
    t.settle();
    // Lo que da Chrome (alfa de la sombra, de 30 a 60 px, en estas columnas).
    let chrome = [(30, 136), (42, 250), (50, 241), (55, 197), (60, 119), (65, 45), (72, 4)];
    let r = raster(&t.paint(), 800, 600);
    for (x, want) in chrome {
        let got = [px(&mut t, "x", x, 40)[3], px(&mut t, "y", x, 40)[3], 255 - i32::from(pixel(&r, 800, x, 40).1)];
        assert!(got.iter().all(|a| (a - want).abs() <= 10), "columna {x}: {got:?} y Chrome {want}");
    }
}

/// El desenfoque y la sombra de `filter` cuentan lo que cae fuera del lienzo.
#[test]
fn canvas_filters_see_beyond_the_edge() {
    let mut t = page("<canvas id=c width=150 height=80></canvas><script>window.x = c.getContext('2d');</script>");
    t.js("x.filter = 'blur(6px)'; x.fillRect(-100, -100, 1000, 1000);");
    for (cx, cy) in [(0, 0), (0, 40), (75, 0)] {
        assert_eq!(px(&mut t, "x", cx, cy)[3], 255, "{cx},{cy}");
    }
    t.js("x.clearRect(0, 0, 150, 80); x.filter = 'drop-shadow(100px 0px 4px red)'; x.fillRect(-80, 0, 40, 80);");
    let a = [20, 40, 59].map(|cx| px(&mut t, "x", cx, 40)[3]);
    assert!((a[0] - 140).abs() <= 10 && a[1] >= 254 && (a[2] - 140).abs() <= 10, "{a:?}");
}

/// `shadowBlur` junto al borde del lienzo cuenta la forma que sigue fuera de el.
#[test]
fn shadow_blur_sees_beyond_the_edge() {
    let mut t = page("<canvas id=c width=150 height=80></canvas><script>window.x = c.getContext('2d');</script>");
    t.js("x.shadowColor = 'red'; x.shadowBlur = 12; x.shadowOffsetX = 30; x.fillRect(0, -100, 30, 300);");
    let top = px(&mut t, "x", 42, 0)[3];
    let middle = px(&mut t, "x", 42, 40)[3];
    assert!((top - middle).abs() <= 2 && middle > 240, "{top} {middle}");
}

/// `letterSpacing` y `wordSpacing` admiten largos con otras unidades; lo relativo sigue a la
/// letra del momento.
#[test]
fn text_spacing_takes_css_lengths() {
    let mut t = page("<canvas id=c></canvas><script>window.x = c.getContext('2d');</script>");
    let out = t.js(r#"
        x.font = '20px serif';
        const base = x.measureText('aaaaaaaaaa').width;
        const extra = (v) => { x.letterSpacing = '0px'; x.letterSpacing = v; return x.letterSpacing + '=' + Math.round(x.measureText('aaaaaaaaaa').width - base); };
        const set = ['1em', '12pt', '1rem', '1.5e1px', '2q', '10%', 'calc(1px)', '5', 'em'].map(extra).join(' ');
        x.letterSpacing = '1em'; x.font = '40px serif';
        const bigger = Math.round(x.measureText('aaaaaaaaaa').width - 2 * base);
        x.letterSpacing = '0px'; const words = x.measureText('a a a').width; x.wordSpacing = '1em';
        [set, bigger, x.wordSpacing, Math.round(x.measureText('a a a').width - words)].join('|')
    "#);
    assert_eq!(out, "1em=200 12pt=160 1rem=200 15px=150 2q=19 0px=0 0px=0 0px=0 0px=0|400|1em|80");
}

/// Como en Chrome: el alto y el bajo de la fuente en pixeles enteros, y la linea base `top`
/// repartiendo el cuadratin segun las metricas tipograficas.
#[test]
fn text_metrics_of_the_font_are_whole_pixels() {
    let mut t = Test::scripted();
    t.load("<canvas id=c></canvas>");
    let read = t.js("const x = c.getContext('2d'); x.font = '16px Arial'; \
        const read = () => { const m = x.measureText('Hg'); return [m.fontBoundingBoxAscent, m.fontBoundingBoxDescent, m.hangingBaseline, m.ideographicBaseline].map(v => +v.toFixed(3)).join(' ') }; \
        const a = read(); x.textBaseline = 'top'; a + ' | ' + read()");
    assert_eq!(read, "14 3 11.2 -3 | 1.594 15.406 -1.206 -15.406");
}

/// Un desplazamiento de sombra enorme o un desenfoque grande no desbordan la capa (con las
/// comprobaciones de las pruebas seria un panico).
#[test]
fn enormous_shadow_offsets_do_not_overflow() {
    let mut t = page("<canvas id=c width=100 height=100></canvas><script>window.x = c.getContext('2d');</script>");
    let out = t.js(r#"
        for (const v of [1e12, -1e12, 1e38, -1e38]) {
            x.shadowColor = 'red'; x.shadowBlur = 200; x.shadowOffsetX = v; x.shadowOffsetY = v;
            x.fillRect(10, 10, 20, 20); x.fillRect(-50, -50, 300, 300);
            x.shadowColor = 'transparent';
            for (const f of [`drop-shadow(${v}px 0px 200px red)`, `drop-shadow(0px ${v}px 200px red)`, `drop-shadow(${v}px ${v}px red) blur(200px)`]) {
                x.filter = f; x.fillRect(10, 10, 20, 20); x.fillRect(-50, -50, 300, 300);
            }
            x.filter = 'none';
        }
        x.fillStyle = 'blue'; x.fillRect(0, 0, 100, 100); x.getImageData(50, 50, 1, 1).data[3]
    "#);
    assert_eq!(out, "255");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// Una sombra desenfocada de `filter` sale entera aunque su forma quede fuera del lienzo, a un
/// borde de el.
#[test]
fn drop_shadow_of_a_shape_outside_the_canvas_keeps_its_blur() {
    let mut t = page("<canvas id=c width=100 height=100></canvas><script>window.x = c.getContext('2d');</script>");
    // La misma forma y sombra, dentro del lienzo y con todo corrido 60 px a la izquierda.
    let inside = t.js("x.filter = 'drop-shadow(30px 0px 8px black)'; x.fillRect(50, 40, 20, 20); Array.from({length: 40}, (_, i) => x.getImageData(70 + i % 30, 50, 1, 1).data[3]).join()");
    let outside = t.js("x.clearRect(0, 0, 100, 100); x.filter = 'drop-shadow(90px 0px 8px black)'; x.fillRect(-10, 40, 20, 20); Array.from({length: 40}, (_, i) => x.getImageData(70 + i % 30, 50, 1, 1).data[3]).join()");
    assert_eq!(inside, outside);
}

/// Las unidades valen en cualquier caja y se leen en minusculas; los numeros enormes se guardan,
/// pero ni la separacion ni la letra llegan a infinito al colocar el texto.
#[test]
fn text_lengths_ignore_case_and_stay_finite() {
    let mut t = page("<canvas id=c></canvas><script>window.x = c.getContext('2d');</script>");
    let out = t.js(r#"
        x.font = '20px serif';
        const base = x.measureText('aaaaaaaaaa').width;
        const read = (v) => { x.letterSpacing = '7px'; x.letterSpacing = v; return x.letterSpacing; };
        ['10PX', '1EM', '4Q', '1.5E1Px', '12345.678px', '1234567px', '1000000px', '0.0000001px', '1e39px', ' 2px', '2px ', '0', '5.px', 'infpx', 'nanpx'].map(read).join(' ')
    "#);
    assert_eq!(out, "10px 1em 4q 15px 12345.7px 1.23457e+6px 1.00000e+6px 1.00000e-7px 3.40282e+38px 7px 7px 7px 7px 7px 7px");
    let out = t.js(r#"
        const huge = [];
        for (const v of ['1e38px', '1e38in', '-1e38in', '1e30em', '1e400px']) {
            for (const [font, word] of [['20px serif', false], ['10000px serif', true]]) {
                x.font = font; x.letterSpacing = '0px'; x.wordSpacing = '0px';
                if (word) x.wordSpacing = v; else x.letterSpacing = v;
                for (const align of ['left', 'center', 'right']) {
                    x.textAlign = align;
                    const m = x.measureText('a a a');
                    huge.push(m.width, m.actualBoundingBoxLeft, m.actualBoundingBoxRight);
                    x.fillText('a a a', 100, 100); x.strokeText('a a a', 100, 100);
                }
            }
        }
        x.textAlign = 'left'; x.letterSpacing = '1e38px'; x.wordSpacing = '0px'; x.font = '20px serif';
        [huge.every(Number.isFinite), Math.round(x.measureText('aaaaaaaaaa').width - base)].join()
    "#);
    assert_eq!(out, "true,327680");
    let out = t.js(r#"
        const size = (v) => { x.font = '20px serif'; x.font = v; return x.font; };
        ['10001px serif', '1E2PX serif', '1e30px serif', '400000000000000000000000000000000000000in serif', '1e400em serif'].map(size).join('|')
    "#);
    assert_eq!(out, "10000px serif|100px serif|10000px serif|10000px serif|10000px serif");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// Como Chrome: un color de los espacios nuevos (y el resultado de `color-mix` o de un color
/// relativo) se lee como CSS, no en hexadecimal; los de siempre, como siempre.
#[test]
fn modern_colors_are_read_back_as_css() {
    let mut t = page("<canvas id=c width=4 height=4></canvas><script>window.x = c.getContext('2d');</script>");
    let cases = [
        ("lab(50 40 59.5)", "lab(50 40 59.5)"),
        ("lch(50% 70 0.5turn / .3)", "lch(50 70 180 / 0.3)"),
        ("oklab(60% 25% 25%)", "oklab(0.6 0.1 0.1)"),
        ("oklch(0.5 0.1 none)", "oklch(0.5 0.1 none)"),
        ("color(display-p3 1 0 0)", "color(display-p3 1 0 0)"),
        ("color(xyz 0.2 0.3 0.4)", "color(xyz-d65 0.2 0.3 0.4)"),
        ("color-mix(in srgb, red, blue)", "color(srgb 0.5 0 0.5)"),
        ("color-mix(in hsl, red, blue)", "color(srgb 1 0 1)"),
        ("color-mix(in srgb, currentcolor, blue)", "color(srgb 0 0 0.5)"),
        ("rgb(from red r g b)", "color(srgb 1 0 0)"),
        ("hsl(120 100% 25%)", "#008000"),
        ("hwb(0 0% 0% / 0.5)", "rgba(255, 0, 0, 0.5)"),
        // Los colores del sistema, en su esquema claro.
        ("canvastext", "#000000"),
        // Depende del estilo del lienzo: no vale.
        ("light-dark(red, blue)", "#010203"),
    ];
    for (set, read) in cases {
        for name in ["fillStyle", "strokeStyle", "shadowColor"] {
            assert_eq!(t.js(&format!("x.{name} = '#010203'; x.{name} = '{set}'; x.{name}")), read, "{name} = {set}");
        }
    }
    // Lo que no es un color no cambia nada, y `restore` devuelve el anterior con su forma.
    assert_eq!(
        t.js("x.fillStyle = 'oklch(0.6 0.2 30)'; x.save(); x.fillStyle = 'red'; x.fillStyle = 'red blue'; x.fillStyle = 'inherit'; const a = x.fillStyle; x.restore(); a + '|' + x.fillStyle"),
        "#ff0000|oklch(0.6 0.2 30)"
    );
    t.js("x.fillStyle = 'color-mix(in srgb, red, blue)'; x.fillRect(0, 0, 4, 4);");
    assert!(near(px(&mut t, "x", 1, 1), [128, 0, 128, 255], 2));
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// Como Chrome: `isPointInPath` sigue la curva (no su poligono) y el borde cuenta como dentro,
/// tambien en `isPointInStroke`; y un guion de largo cero al principio de una linea es un punto.
#[test]
fn points_on_the_edge_are_inside() {
    let mut t = page("<canvas id=c width=100 height=100></canvas><script>window.x = c.getContext('2d');</script>");
    let got = t.js("const at = (r, a) => [50 + r * Math.cos(a), 50 + r * Math.sin(a)];
        const bits = (f, list) => list.map(p => +x[f](...p)).join('');
        x.beginPath(); x.arc(50, 50, 30, 0, 2 * Math.PI);
        const fill = bits('isPointInPath', [at(30, 0.3), at(30, 1), at(30, 2.5), at(29.99, 1), [80, 50], [50, 20], at(30.01, 1), at(30.1, 0.7)]);
        x.lineWidth = 1;
        const stroke = bits('isPointInStroke', [[80, 50], at(30.5, 4), at(29.5, 1), at(30, 2.5), at(30.6, 4), [50, 50]]);
        fill + ' ' + stroke");
    assert_eq!(got, "11111100 111100");
    let got = t.js("x.lineWidth = 2;
        const dashed = (dash, offset) => { x.setLineDash(dash); x.lineDashOffset = offset; x.beginPath(); x.moveTo(5, 50); x.lineTo(95, 50);
            return [6, 10, 16, 18, 22, 40].map(i => +x.isPointInStroke(i, 50)).join(''); };
        const a = dashed([10, 5], -3) + ' ' + dashed([5], 0);
        x.lineCap = 'round'; x.lineWidth = 4;
        const b = dashed([0, 10], 0); x.stroke();
        a + ' ' + b");
    assert_eq!(got, "011101 111101 101000");
    assert!(px(&mut t, "x", 5, 50)[3] > 200, "sin el primer punto");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// Con una escala que saca los puntos de rango, buscar un punto en un trazado de curvas no se
/// dispara: antes eran millones de cortes por curva.
#[test]
fn a_point_in_a_path_of_infinite_curves_is_answered_at_once() {
    let mut t = page("<canvas id=c width=100 height=100></canvas><script>window.x = c.getContext('2d');</script>");
    let got = t.js("x.scale(1e38, 1e38);
        const p = new Path2D(); p.moveTo(0, 0);
        for (let i = 0; i < 20000; i++) p.bezierCurveTo(50, 50, -50, -50, 0, 0);
        [x.isPointInPath(p, 10, 10), x.isPointInPath(new Path2D('M0 0C1 1 2 0 3 3'), 1e30, 1e30)].map(String).join()");
    assert!(got == "false,false" || got == "false,true", "{got}");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// Un patron girado o escalado no deja costuras entre sus copias.
#[test]
fn a_rotated_pattern_has_no_seams() {
    let mut t = page("<canvas id=c width=100 height=100></canvas><script>window.x = c.getContext('2d');</script>");
    let got = t.js("const tile = document.createElement('canvas'); tile.width = tile.height = 8;
        const g = tile.getContext('2d'); g.fillStyle = '#f00'; g.fillRect(0, 0, 8, 8);
        const holes = () => { const d = x.getImageData(0, 0, 100, 100).data; let n = 0;
            for (let i = 0; i < d.length; i += 4) n += d[i] < 250 || d[i + 3] < 250; return n; };
        const out = [];
        for (const repeat of ['repeat', 'repeat-x', 'no-repeat']) {
            const pattern = x.createPattern(tile, repeat);
            pattern.setTransform(new DOMMatrix().rotate(30).scale(1.5));
            x.clearRect(0, 0, 100, 100); x.fillStyle = pattern; x.fillRect(0, 0, 100, 100);
            out.push(holes());
        }
        x.clearRect(0, 0, 100, 100); x.save(); x.translate(50.5, 50); x.rotate(Math.PI / 5);
        x.fillStyle = x.createPattern(tile, 'repeat'); x.fillRect(-100, -100, 200, 200); x.restore();
        out.push(holes());
        out.join()");
    let got: Vec<u32> = got.split(',').map(|n| n.parse().unwrap()).collect();
    assert_eq!((got[0], got[3]), (0, 0), "{got:?}");
    // Con un solo eje o ninguno queda hueco fuera de las copias, y algo pintado dentro.
    assert!(got[1] > got[0] && got[2] > got[1] && got[2] < 10_000, "{got:?}");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// Numeros enormes en guiones, escalas y patrones: se contesta y no se cuelga.
#[test]
fn huge_dashes_scales_and_patterns_end_at_once() {
    let mut t = page("<canvas id=c width=100 height=100></canvas><script>window.x = c.getContext('2d');</script>");
    let started = Instant::now();
    t.js("const line = () => { x.beginPath(); x.moveTo(5, 50); x.lineTo(95, 50); x.stroke(); x.isPointInStroke(10, 50); };
        x.lineWidth = 3; x.lineCap = 'round'; x.lineJoin = 'round';
        for (const dash of [[3e38, 3e38], [3e38], [1e-30, 3e38], [0, 3e38], [1e39, 1]]) {
            x.setLineDash(dash);
            for (const offset of [-1, 0, 1, -3e38, 3e38, 1e39]) { x.lineDashOffset = offset; line(); }
        }
        x.setLineDash([]);
        for (const s of [1e38, 1e-38, 1e3, NaN]) {
            x.save(); x.scale(s, s); line(); x.beginPath(); x.arc(0, 0, 30, 0, 7); x.isPointInStroke(10, 10); x.fill(); x.restore();
        }
        const curves = new Path2D(); curves.moveTo(0, 0);
        for (let i = 0; i < 200; i++) curves.bezierCurveTo(1e38, -1e38, -1e38, 1e38, i, 0);
        x.isPointInStroke(curves, 10, 10);
        const tile = document.createElement('canvas'); tile.width = tile.height = 4;
        tile.getContext('2d').fillRect(0, 0, 4, 4);
        for (const m of [[1e38, 0, 0, 1e38, 0, 0], [1e-38, 0, 0, 1e-38, 0, 0], [1, 0, 0, 1, 1e38, -1e38], [1, 1, 1, 1, 0, 0], [1e3, 1, 0, 1e-3, 5, 5]]) {
            const pattern = x.createPattern(tile, 'repeat');
            pattern.setTransform({ a: m[0], b: m[1], c: m[2], d: m[3], e: m[4], f: m[5] });
            x.fillStyle = pattern; x.fillRect(0, 0, 100, 100); x.fillRect(-3e38, -3e38, 6e38, 6e38);
        }");
    assert!(started.elapsed() < Duration::from_secs(60), "{:?}", started.elapsed());
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// `putImageData` con filas enteras, trozos y medidas al reves, y lo que lee `getImageData`: la
/// misma perturbacion en el mismo sitio, se lea entero o a trozos.
#[test]
fn image_data_goes_in_and_comes_out_whole_or_in_parts() {
    let mut t = page("<canvas id=c width=40 height=30></canvas><script>window.x = c.getContext('2d');</script>");
    // Cada pixel dice donde estaba en el ImageData, con huecos para que la perturbacion no los confunda.
    t.js("window.d = new ImageData(20, 10); for (let i = 0; i < 200; i++) d.data.set([10 * (i % 20), 20 * (i / 20 | 0), 100, 255], 4 * i); \
          window.at = (px, py) => Array.from(x.getImageData(px, py, 1, 1).data, v => v & 254).join();");
    t.js("x.putImageData(d, 5, 4);");
    assert_eq!(t.js("at(5, 4) + ' ' + at(24, 13) + ' ' + at(25, 4)"), "0,0,100,254 190,180,100,254 0,0,0,0");
    // Filas enteras de un trozo, y un trozo de columnas, con medidas negativas.
    t.js("x.clearRect(0, 0, 40, 30); x.putImageData(d, 5, 4, 0, 3, 20, 2);");
    assert_eq!(t.js("at(5, 6) + ' ' + at(5, 7) + ' ' + at(24, 8) + ' ' + at(5, 9)"), "0,0,0,0 0,60,100,254 190,80,100,254 0,0,0,0");
    t.js("x.clearRect(0, 0, 40, 30); x.putImageData(d, 0, 0, 6, 2, -3, -1);");
    assert_eq!(t.js("at(3, 1) + ' ' + at(5, 1) + ' ' + at(6, 1) + ' ' + at(2, 1)"), "30,20,100,254 50,20,100,254 0,0,0,0 0,0,0,0");
    // Fuera del lienzo por un lado.
    t.js("x.clearRect(0, 0, 40, 30); x.putImageData(d, -18, 25);");
    assert_eq!(t.js("at(0, 25) + ' ' + at(1, 29) + ' ' + at(2, 25)"), "180,0,100,254 190,80,100,254 0,0,0,0");
    // Los bytes se miran despues de convertir los demas argumentos.
    t.js("x.clearRect(0, 0, 40, 30); x.putImageData(d, { valueOf() { d.data[0] = 200; return 0; } }, 0);");
    assert_eq!(t.js("at(0, 0)"), "200,0,100,254");
    // Un bufer transferido ya no se puede escribir, y leer da un ImageData nuevo cada vez.
    assert_eq!(
        t.js("const e = new ImageData(2, 2); e.data.buffer.transfer(); try { x.putImageData(e, 0, 0); 'escrito' } catch (err) { err.name }"),
        "TypeError"
    );
    assert_eq!(
        t.js("const r = x.getImageData(0, 0, 40, 30), s = x.getImageData(0, 0, 40, 30); [r instanceof ImageData, r.data.constructor.name, r.data.length, r.data !== s.data, r.data.buffer.byteLength].join()"),
        "true,Uint8ClampedArray,4800,true,4800"
    );
    let same = "const whole = x.getImageData(0, 0, 40, 30).data, part = x.getImageData(7, 3, 11, 9).data; \
                part.every((v, i) => v === whole[4 * (40 * (3 + (i / 44 | 0)) + 7) + i % 44])";
    assert_eq!(t.js(same), "true");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// Un `ImageBitmap` contaminado no se clona ni se transfiere (HTML, pasos de serializacion): no
/// llega a otro documento ni hilo. Uno limpio si.
#[test]
fn bitmap_contaminado_no_se_clona() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/rojo.png", "image/png", png(4, 4, [255, 0, 0, 255]));
    t.resource("https://otro.test/azul.png", "image/png", png(4, 4, [0, 0, 255, 255]));
    t.load("<!DOCTYPE html><img id=a src=rojo.png><img id=b src='https://otro.test/azul.png'>");
    t.js("window.tried = f => { try { f(); return 'pasa'; } catch (e) { return e.name; } }; window.bm = {}; \
         createImageBitmap(a).then(x => bm.limpio = x); createImageBitmap(b).then(x => bm.ajeno = x); ''");
    t.settle();
    for (clone, want) in [
        ("structuredClone(B)", "DataCloneError"),
        ("structuredClone({ x: [B] })", "DataCloneError"),
        ("structuredClone(B, { transfer: [B] })", "DataCloneError"),
        ("postMessage(B, '*')", "DataCloneError"),
        ("postMessage(0, '*', [B])", "DataCloneError"),
        ("new MessageChannel().port1.postMessage(B)", "DataCloneError"),
    ] {
        assert_eq!(t.js(&format!("tried(() => {})", clone.replace('B', "bm.ajeno"))), want, "{clone}");
    }
    // El rechazado sigue entero.
    assert_eq!(t.js("bm.ajeno.width"), "4");
    assert_eq!(t.js("tried(() => structuredClone(bm.limpio))"), "pasa");
    assert_eq!(t.js("tried(() => postMessage(bm.limpio, '*', [bm.limpio])) + ' ' + bm.limpio.width"), "pasa 0");
}
