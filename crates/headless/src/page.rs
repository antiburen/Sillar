//! Lo que se hace con la pagina: evaluar, esperar a que acabe, capturar y la entrada. Corre en el
//! hilo que decide; cada paso en la interfaz se pide con [`Remote::ui`].
//!
//! Todo lo que vuelve de la pagina es dato hostil: tiene topes y solo se usa como texto o como
//! coordenadas ya comprobadas.

use crate::session::{Command, Remote, TabState, value};
use sillar_mcp::json;
use sillar_mcp::{MouseButton, ScrollDirection};
use sillar_protocol::DocumentId;
use sillar_protocol::PageId;
use sillar_sys::window::{self, HitArea, KeyEvent, Modifiers, WindowEvent, vk};
use std::path::Path;
use std::time::{Duration, Instant};

/// Lo mas que se trae de una pagina en una sola cosa, en caracteres.
const MAX_OUTPUT: usize = 8 << 20;
/// Cada cuanto se mira, mientras se espera un resultado, si el documento sigue siendo el mismo.
const LOOK: Duration = Duration::from_millis(100);
/// Cada cuanto se vuelve a mirar una pagina que aun no se da por acabada.
const STEP: Duration = Duration::from_millis(5);
/// Cuanto se espera a lo que se evalua.
const EVAL_PATIENCE: Duration = Duration::from_secs(20);
/// Sin peticiones ni cambios durante esto, una pagina con scripts ha acabado; tras pulsar o teclear,
/// con menos. La que no tiene nada que la cambie acaba al cargar.
const QUIET: Duration = Duration::from_millis(150);
const ACTION_QUIET: Duration = Duration::from_millis(120);
/// Basta con esto si ademas los scripts no tienen nada que hacer en [`AHEAD`]: es lo que puede tardar
/// en contestar el navegador (IndexedDB, Cache).
const CALM: Duration = Duration::from_millis(10);
const AHEAD: u64 = 500;
/// Una pagina que nunca se queda quieta se da por acabada esto despues de cargar.
const SETTLE_CAP: Duration = Duration::from_secs(3);
/// Lo mismo tras pulsar o teclear.
const ACTION_CAP: Duration = Duration::from_secs(10);
/// Pestanas abiertas a la vez.
pub(crate) const MAX_TABS: usize = 16;

const PROBE: &str = include_str!("js/probe.js");
const LOCATE: &str = include_str!("js/locate.js");
const FOCUS: &str = include_str!("js/focus.js");
const SELECT: &str = include_str!("js/select.js");
const EVALUATE: &str = include_str!("js/evaluate.js");
pub(crate) const SNAPSHOT: &str = include_str!("js/snapshot.js");
pub(crate) const MARKDOWN: &str = include_str!("js/markdown.js");

const NO_SCRIPTS: &str = "this document does not run scripts";

pub(crate) struct Browser {
    pub remote: Remote,
    pub size: (u32, u32),
    pub allow_files: bool,
    /// Lo que se espera a una navegacion.
    pub timeout: Duration,
    /// Marca de nuestras respuestas: la pagina no la conoce de antemano.
    nonce: String,
    count: u64,
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

impl Browser {
    pub fn new(remote: Remote, size: (u32, u32), allow_files: bool, timeout: Duration) -> Result<Browser, String> {
        // Sin azar la marca se podria adivinar: no se sigue.
        let random = sillar_sys::random::u64().map_err(|e| format!("no random numbers: {e}"))?;
        Ok(Browser { remote, size, allow_files, timeout, nonce: format!("s{random:016x}"), count: 0 })
    }

    pub fn tabs(&self) -> Result<Vec<TabState>, String> {
        self.remote.ui(|s| s.tabs())
    }

    pub fn active(&self) -> Result<TabState, String> {
        self.tabs()?.into_iter().find(|t| t.active).ok_or_else(|| "no tab".to_string())
    }

    /// La pagina de la pestana activa.
    pub fn page(&self) -> Result<PageId, String> {
        let tab = self.active()?;
        match (tab.page, tab.error) {
            (_, Some(e)) => Err(format!("the tab shows an error page: {e}")),
            (Some(page), None) => Ok(page),
            (None, None) => Err("there is no page in this tab".into()),
        }
    }

    /// Ejecuta `code` como script y da el texto de su valor o el de la excepcion.
    fn run(&mut self, code: String, patience: Duration) -> Result<Result<String, String>, String> {
        if code.len() > sillar_protocol::limits::MAX_TEST_CODE {
            return Err("the script is too long".into());
        }
        let page = self.page()?;
        self.count += 1;
        let end = format!("{}end{}", self.nonce, self.count);
        let mark = format!("'{end}'");
        self.remote.seen().forget(page);
        let doc = self.remote.ui(move |s| {
            let doc = s.procs().page_doc(page);
            s.procs().test_eval(page, &code);
            s.procs().test_eval(page, &mark);
            doc
        })?;
        let (start, mut looked) = (Instant::now(), Instant::now());
        loop {
            {
                let mut seen = self.remote.seen();
                // Hasta que llegue algo de la pagina; si no llega, se mira si sigue siendo la misma.
                while !seen.refused(page) && !seen.has(page, &end) && looked.elapsed() <= LOOK {
                    seen = self.remote.news(seen, LOOK);
                }
                if seen.refused(page) {
                    return Err(NO_SCRIPTS.into());
                }
                if let Some(found) = seen.answer(page, &end) {
                    return match found {
                        Some(l) if l.starts_with("[Error]") => Ok(Err(value(&l).to_string())),
                        Some(l) => Ok(Ok(value(&l).to_string())),
                        None => Err("the script gave no result".into()),
                    };
                }
            }
            if looked.elapsed() > LOOK {
                looked = Instant::now();
                // Con otro documento, la marca ya no llega: vale lo que hubiera llegado.
                if self.remote.ui(move |s| s.procs().page_doc(page))? != doc {
                    pause(100);
                    let first = self.remote.seen().first(page);
                    return match first {
                        Some(l) => Ok(Ok(value(&l).to_string())),
                        None => Err("the page navigated while the script ran".into()),
                    };
                }
            }
            if start.elapsed() > patience {
                return Err("the page is not responding".into());
            }
        }
    }

    /// El texto de la expresion `expr`, entero: la consola corta los mensajes, asi que viene a trozos.
    pub fn js(&mut self, expr: &str) -> Result<String, String> {
        let n = self.nonce.clone();
        let piece = format!("(function(s,i){{var e=i+3500,c=s.charCodeAt(e-1);if(c>=0xD800&&c<0xDC00)e--;return '{n}='+(e<s.length?e:-1)+'|'+s.slice(i,e)}})");
        let mut code = format!("(function(){{var s;try{{s=String(\n{expr}\n)}}catch(e){{return '{n}!'+e}}window.__sillarOut=s;return {piece}(s,0)}})()");
        let mut out = String::new();
        loop {
            let got = self.run(code, EVAL_PATIENCE)??;
            if let Some(e) = got.strip_prefix(&format!("{n}!")) {
                return Err(format!("script failed: {e}"));
            }
            let Some((next, data)) = got.strip_prefix(&format!("{n}=")).and_then(|r| r.split_once('|')) else {
                return Err("the page changed while it was being read".into());
            };
            out.push_str(data);
            let Some(next) = next.parse::<usize>().ok().filter(|&i| i <= MAX_OUTPUT) else {
                if next != "-1" {
                    out.push_str("\n[truncated]");
                }
                return Ok(out);
            };
            code = format!("{piece}(window.__sillarOut||'',{next})");
        }
    }

    /// Espera a que la pestana activa cargue y se quede quieta. Falla si no llega a cargar en
    /// `max` o si no se puede ensenar.
    pub fn settle(&mut self, max: Duration, cap: Duration, quiet_for: Duration) -> Result<(), String> {
        let start = Instant::now();
        // `seen_at`: cuando se vio `last` ya cargada, que es desde cuando puede llevar quieta.
        let (mut loaded, mut quiet, mut last, mut seen_at) = (None, None, String::new(), None);
        loop {
            let changes = self.remote.changes();
            let mut next = STEP;
            let tab = self.active()?;
            if tab.loading {
                (loaded, quiet, seen_at) = (None, None, None);
            } else {
                if let Some(e) = &tab.error {
                    return Err(format!("could not load the page: {e}"));
                }
                let loaded = *loaded.get_or_insert_with(Instant::now);
                let (fetches, probe) = match tab.page {
                    Some(page) => {
                        let fetches = self.remote.ui(move |s| s.procs().fetch_threads(page).0)?;
                        let probe = self.run(PROBE.to_string(), Duration::from_secs(3));
                        (fetches, probe.ok().and_then(Result::ok).unwrap_or_default())
                    }
                    None => (0, String::new()),
                };
                // Con scripts, sin nada en curso ni nada que les pueda llegar.
                if fetches == 0 && last != probe && probe.starts_with("complete") && probe.ends_with("|1") && self.next_task() == "none" {
                    return Ok(());
                }
                let still = fetches == 0 && probe == last && (probe.is_empty() || probe.starts_with("complete"));
                let now = Instant::now();
                let before = seen_at.replace(now).unwrap_or(now);
                last = probe;
                if fetches == 0 && last.starts_with("complete") && last.ends_with("|0") {
                    return Ok(());
                }
                if still {
                    let calm = quiet.get_or_insert(before).elapsed();
                    // La calma no basta si los scripts aun esperan una respuesta: con el equipo cargado
                    // puede tardar mas que ella.
                    if calm >= quiet_for && (last.is_empty() || self.next_task() != "owed") || calm >= CALM && last.ends_with("|1") && self.nothing_ahead() {
                        return Ok(());
                    }
                } else {
                    quiet = None;
                }
                // Con scripts y sin nada en curso, lo siguiente que puede pasar es que se cumpla la calma.
                if fetches == 0 && last.starts_with("complete") && last.ends_with("|1") {
                    let calm = quiet.map_or(Duration::ZERO, |q: Instant| q.elapsed());
                    next = CALM.checked_sub(calm).filter(|d| !d.is_zero()).unwrap_or(STEP);
                }
                if loaded.elapsed() >= cap {
                    return Ok(());
                }
            }
            if start.elapsed() >= max {
                return match loaded {
                    Some(_) => Ok(()),
                    None => Err(format!("timed out after {} ms waiting for the page to load", max.as_millis())),
                };
            }
            // Cargando, se sigue en cuanto la pestana cambie.
            match tab.loading {
                true => self.remote.moved(changes, next),
                false => std::thread::sleep(next),
            }
        }
    }

    /// Los scripts de la pagina no tienen nada que hacer pronto.
    fn nothing_ahead(&mut self) -> bool {
        let next = self.next_task();
        next == "none" || next.parse::<u64>().is_ok_and(|ms| ms > AHEAD)
    }

    /// Lo que contesta el motor a [`sillar_protocol::limits::NEXT_TASK`]; vacio, si no contesta.
    fn next_task(&mut self) -> String {
        let next = self.run(sillar_protocol::limits::NEXT_TASK.to_string(), Duration::from_secs(3));
        next.ok().and_then(Result::ok).unwrap_or_default()
    }

    /// La direccion que se pide, comprobada. Nunca se busca lo que no lo parezca.
    pub fn address(&self, text: &str) -> Result<sillar_url::Url, String> {
        let t = text.trim();
        let scheme = t.split_once(':').map_or("", |(s, _)| s).to_ascii_lowercase();
        let file = sillar_net::path_url(t);
        let full = match (&file, scheme.as_str()) {
            (Some(url), _) => url.clone(),
            (None, "http" | "https" | "about" | "data" | "file") => t.to_string(),
            _ => {
                // Sin esquema: un servidor. En el propio equipo, sin cifrar.
                let host = t.split(['/', '?', '#', ':']).next().unwrap_or("");
                if t.chars().any(char::is_whitespace) || !(host.contains('.') || host == "localhost") {
                    return Err("only http, https, about:blank and data: URLs are allowed".into());
                }
                let plain = host == "localhost" || host.starts_with("127.");
                format!("{}://{t}", if plain { "http" } else { "https" })
            }
        };
        let url = sillar_url::Url::parse(&full).map_err(|_| "invalid URL".to_string())?;
        match url.scheme() {
            "http" | "https" | "data" => Ok(url),
            "about" if url.as_str() == "about:blank" => Ok(url),
            "file" if self.allow_files => Ok(url),
            "file" => Err("file: URLs need the --allow-files option".into()),
            _ => Err("only http, https, about:blank and data: URLs are allowed".into()),
        }
    }

    pub fn navigate(&mut self, url: sillar_url::Url) -> Result<(), String> {
        let asked = url.as_str().to_string();
        let before = self.document()?;
        self.remote.ui(move |s| s.navigate(url))?;
        self.settle(self.timeout, SETTLE_CAP, QUIET)?;
        let after = self.document()?;
        // Una descarga deja la pestana como estaba: sin pagina, o con la de antes.
        if asked != "about:blank" && (after.1.is_none() || after.0 == "about:blank" || (after == before && after.0 != asked)) {
            return Err("the address did not load a page (downloads are not supported)".into());
        }
        Ok(())
    }

    /// La direccion de la pestana activa y el documento que tiene.
    fn document(&self) -> Result<(String, Option<DocumentId>), String> {
        let tab = self.active()?;
        let page = tab.page;
        let doc = self.remote.ui(move |s| page.and_then(|p| s.procs().page_doc(p)))?;
        Ok((tab.url, doc))
    }

    /// Tras pulsar o teclear: lo que haya empezado a cargar, que acabe.
    fn after(&mut self) -> Result<(), String> {
        pause(30);
        self.settle(ACTION_CAP, Duration::from_millis(1500), ACTION_QUIET)
    }

    fn send(&self, events: Vec<WindowEvent>) -> Result<(), String> {
        self.remote.ui(move |s| events.into_iter().for_each(|e| s.input(e)))
    }

    /// El centro del elemento `n` de `snapshot`, ya a la vista, en pixeles de la ventana.
    fn locate(&mut self, n: u32) -> Result<(i32, i32), String> {
        let got = self.js(&format!("({LOCATE})({n})"))?;
        let gone = || format!("e{n} is not on the page any more; take a new snapshot");
        match got.as_str() {
            "!gone" => return Err(gone()),
            "!hidden" => return Err(format!("e{n} is not visible")),
            _ => {}
        }
        let point = got.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?)));
        let inside = |v: f32, side: u32| v.is_finite().then(|| v.clamp(0.0, side as f32 - 1.0) as i32);
        point.and_then(|(x, y)| Some((inside(x, self.size.0)?, inside(y, self.size.1)?))).ok_or_else(gone)
    }

    fn press_mouse(&self, x: i32, y: i32, button: MouseButton, double: bool) -> Result<(), String> {
        let button = match button {
            MouseButton::Left => window::MouseButton::Left,
            MouseButton::Right => window::MouseButton::Right,
            MouseButton::Middle => window::MouseButton::Middle,
        };
        let (area, mods) = (HitArea::Client, Modifiers::default());
        let mut events = vec![WindowEvent::MouseMove { x, y, area, mods }];
        for clicks in 1..=1 + u32::from(double) {
            events.push(WindowEvent::MouseDown { button, x, y, area, clicks, mods });
            events.push(WindowEvent::MouseUp { button, x, y, area, mods });
        }
        self.send(events)
    }

    pub fn click(&mut self, n: u32, button: MouseButton, double: bool) -> Result<(), String> {
        let (x, y) = self.locate(n)?;
        self.press_mouse(x, y, button, double)?;
        self.after()
    }

    pub fn type_text(&mut self, n: u32, text: &str, submit: bool, append: bool) -> Result<(), String> {
        let (x, y) = self.locate(n)?;
        self.press_mouse(x, y, MouseButton::Left, false)?;
        let ready = self.js(&format!("({FOCUS})({n},{})", !append))?;
        if ready != "ok" {
            return Err(format!("e{n} cannot be typed into"));
        }
        if !text.is_empty() {
            self.send(vec![WindowEvent::Text(text.to_string())])?;
        } else if !append {
            self.key("Delete")?;
        }
        if submit {
            self.key("Enter")?;
        }
        self.after()
    }

    fn key(&mut self, name: &str) -> Result<(), String> {
        let k = parse_key(name)?;
        let (code, held) = (k.key, k.mods);
        let event = move |pressed| KeyEvent { key: code, scancode: 0, extended: false, pressed, repeat: false, mods: held };
        let chord = k.mods.ctrl || k.mods.alt || k.mods.win;
        // Las combinaciones que el navegador usaria para si (otra ventana, imprimir...) van solo a
        // la pagina; las de editar, por donde siempre.
        if chord && !matches!(k.key, 0x41 | 0x43 | 0x56 | 0x58 | 0x59 | 0x5A) {
            let page = self.page()?;
            return self.remote.ui(move |s| {
                for pressed in [true, false] {
                    let e = event(pressed);
                    let mods = sillar_protocol::Modifiers { shift: e.mods.shift, ctrl: e.mods.ctrl, alt: e.mods.alt, meta: e.mods.win };
                    s.procs().input(page, sillar_protocol::InputEvent::Key { key: e.key, scancode: 0, pressed, repeat: false, mods, ask: 0 });
                }
            });
        }
        let mut events = vec![WindowEvent::Key(event(true))];
        events.extend(k.text.filter(|_| !chord).map(WindowEvent::Text));
        events.push(WindowEvent::Key(event(false)));
        self.send(events)
    }

    pub fn press(&mut self, name: &str) -> Result<(), String> {
        self.key(name)?;
        self.after()
    }

    pub fn select(&mut self, n: u32, values: &[String]) -> Result<String, String> {
        let list: Vec<String> = values.iter().map(|v| json::cadena(v)).collect();
        let got = self.js(&format!("({SELECT})({n},[{}])", list.join(",")))?;
        if let Some(why) = got.strip_prefix('!') {
            return Err(format!("e{n}: {why}"));
        }
        self.after()?;
        Ok(got)
    }

    pub fn scroll(&mut self, element: Option<u32>, direction: ScrollDirection, pixels: Option<u32>) -> Result<String, String> {
        if let Some(n) = element {
            self.locate(n)?;
        } else {
            let (w, h) = (self.size.0, self.size.1);
            let (x, y) = match direction {
                ScrollDirection::Down => (0, i64::from(pixels.unwrap_or(h * 4 / 5))),
                ScrollDirection::Up => (0, -i64::from(pixels.unwrap_or(h * 4 / 5))),
                ScrollDirection::Right => (i64::from(pixels.unwrap_or(w * 4 / 5)), 0),
                ScrollDirection::Left => (-i64::from(pixels.unwrap_or(w * 4 / 5)), 0),
            };
            self.js(&format!("(window.scrollBy({{left:{x},top:{y},behavior:'instant'}}),'')"))?;
        }
        self.after()?;
        self.js("'scroll position '+Math.round(scrollX)+','+Math.round(scrollY)+' of page height '+document.documentElement.scrollHeight")
    }

    pub fn wait_for(&mut self, text: Option<&str>, gone: Option<&str>, seconds: Option<f64>, timeout: f64) -> Result<String, String> {
        if let Some(s) = seconds {
            std::thread::sleep(Duration::from_secs_f64(s));
        }
        if text.is_none() && gone.is_none() {
            return Ok("waited".into());
        }
        let has = |t: &str| format!("(document.body?document.body.innerText:'').includes({})", json::cadena(t));
        let test = [text.map(has), gone.map(|t| format!("!{}", has(t)))].into_iter().flatten().collect::<Vec<_>>().join("&&");
        let start = Instant::now();
        loop {
            // Mientras navega, evaluar puede fallar: se vuelve a intentar.
            if self.js(&format!("({test})?'1':'0'")).is_ok_and(|v| v == "1") {
                return Ok("found".into());
            }
            if start.elapsed() > Duration::from_secs_f64(timeout) {
                return Err(format!("not met after {timeout} s"));
            }
            pause(100);
        }
    }

    /// Una expresion (una promesa se espera) o, si no lo es, un script.
    pub fn evaluate(&mut self, code: &str) -> Result<String, String> {
        let syntax = |r: &Result<String, String>| r.as_ref().err().is_some_and(|e| e.starts_with("SyntaxError"));
        let wrapped = |value: String| EVALUATE.replace("__VALUE__", &value);
        let mut got = self.run(wrapped(format!("(\n{code}\n)")), EVAL_PATIENCE)?;
        if syntax(&got) {
            got = self.run(wrapped(format!("(async()=>(\n{code}\n))()")), EVAL_PATIENCE)?;
        }
        if syntax(&got) {
            let script = self.run(code.to_string(), EVAL_PATIENCE)?;
            if !syntax(&script) {
                return script;
            }
            got = self.run(wrapped(format!("(async()=>{{\n{code}\n}})()")), EVAL_PATIENCE)?;
            // Lo que no se entiende de ninguna forma se explica como el script que es.
            if syntax(&got) {
                return script;
            }
        }
        got?;
        let start = Instant::now();
        loop {
            let v = self.js("window.__sillarE===undefined?'?':window.__sillarE===null?'~':window.__sillarE")?;
            match v.split_at_checked(1) {
                Some(("=", value)) => return Ok(value.to_string()),
                Some(("!", error)) => return Err(error.to_string()),
                Some(("~", _)) if start.elapsed() < EVAL_PATIENCE => pause(if start.elapsed().as_millis() < 100 { 2 } else { 30 }),
                Some(("~", _)) => return Err("the promise did not settle".into()),
                _ => return Err("the page navigated before the result was read".into()),
            }
        }
    }

    /// La parte visible de la pagina, en PNG.
    pub fn screenshot(&mut self) -> Result<Vec<u8>, String> {
        let page = self.page()?;
        // El ultimo fotograma del documento de ahora, y que no sigan llegando.
        let (start, mut last, mut same) = (Instant::now(), 0usize, Instant::now());
        loop {
            let frame = self.remote.ui(move |s| {
                let p = s.procs();
                let current = p.painted_doc(page).is_some() && p.painted_doc(page) == p.page_doc(page);
                p.content(page).filter(|_| current && p.drawn(page)).map(|c| c.data.as_ptr() as usize)
            })?;
            match frame {
                Some(f) if f == last => {
                    // Con algo a medias (una imagen por decodificar), se le da mas tiempo a otro fotograma.
                    let calm = same.elapsed();
                    if calm >= QUIET || calm >= Duration::from_millis(34) && !matches!(self.next_task().as_str(), "busy" | "owed") {
                        break;
                    }
                }
                Some(f) => (last, same) = (f, Instant::now()),
                None => {}
            }
            // Una animacion no deja de pintar.
            if start.elapsed() > Duration::from_secs(if last == 0 { 10 } else { 1 }) {
                break;
            }
            pause(5);
        }
        let got = self.remote.ui(move |s| {
            let size = s.procs().content(page).map(|c| (c.width, c.height));
            size.zip(s.procs().snapshot(page))
        })?;
        let Some(((width, height), mut pixels)) = got else { return Err("the page has not been drawn".into()) };
        // BGRA a RGBA.
        pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
        sillar_image::encode_png(width, height, &pixels, sillar_image::PixelFormat::Premultiplied).map_err(|e| format!("{e:?}"))
    }

    /// Guarda la pagina como PDF en `path`.
    pub fn pdf(&mut self, path: &Path) -> Result<(), String> {
        let page = self.page()?;
        let fail = |why: &str| Err(format!("could not write {}: {why}", path.display()));
        if let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return fail(&e.to_string());
        }
        if path.parent().is_some_and(|d| !d.is_dir()) {
            return fail("the folder does not exist");
        }
        let target = path.to_path_buf();
        self.remote.seen().dismissed.clear();
        if !self.remote.ui(move |s| s.procs().print_to(page, target, true))? {
            return fail("this document cannot be printed");
        }
        let start = Instant::now();
        while !path.exists() {
            // Si falla, el navegador lo dice con un dialogo.
            if !self.remote.seen().dismissed.is_empty() {
                return fail("printing failed");
            }
            if start.elapsed() > self.timeout {
                return fail("timed out");
            }
            pause(20);
        }
        Ok(())
    }

    pub fn history(&mut self, command: Command) -> Result<(), String> {
        let tab = self.active()?;
        let possible = match command {
            Command::Back => tab.can_back,
            _ => tab.can_forward,
        };
        if !possible {
            return Err("there is no history in that direction".into());
        }
        self.remote.ui(move |s| s.command(command))?;
        self.after()
    }
}

struct Key {
    key: u16,
    mods: Modifiers,
    text: Option<String>,
}

/// `Enter`, `a`, `Control+a`, `Shift+Tab`...
fn parse_key(name: &str) -> Result<Key, String> {
    let mut mods = Modifiers::default();
    let mut rest = name;
    while let Some((modifier, after)) = rest.split_once('+').filter(|(_, a)| !a.is_empty()) {
        match modifier.to_ascii_lowercase().as_str() {
            "control" | "ctrl" => mods.ctrl = true,
            "shift" => mods.shift = true,
            "alt" => mods.alt = true,
            "meta" | "super" => mods.win = true,
            _ => return Err(format!("unknown modifier: {modifier}")),
        }
        rest = after;
    }
    let mut chars = rest.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        let key = if c.is_ascii_alphanumeric() {
            u16::from(c.to_ascii_uppercase() as u8)
        } else if c == ' ' {
            vk::SPACE
        } else {
            0
        };
        let c = if mods.shift { c.to_uppercase().next().unwrap_or(c) } else { c };
        return Ok(Key { key, mods, text: Some(c.to_string()) });
    }
    let key = match rest.to_ascii_lowercase().as_str() {
        "enter" | "return" => vk::RETURN,
        "escape" | "esc" => vk::ESCAPE,
        "tab" => vk::TAB,
        "space" => vk::SPACE,
        "backspace" => vk::BACK,
        "delete" => vk::DELETE,
        "insert" => vk::INSERT,
        "arrowleft" | "left" => vk::LEFT,
        "arrowright" | "right" => vk::RIGHT,
        "arrowup" | "up" => vk::UP,
        "arrowdown" | "down" => vk::DOWN,
        "home" => vk::HOME,
        "end" => vk::END,
        "pageup" => vk::PAGE_UP,
        "pagedown" => vk::PAGE_DOWN,
        f => f
            .strip_prefix('f')
            .and_then(|n| n.parse::<u16>().ok())
            .filter(|n| (1..=12).contains(n))
            .map(|n| vk::F1 + n - 1)
            .ok_or_else(|| format!("unknown key: {rest}"))?,
    };
    let text = (key == vk::SPACE).then(|| " ".to_string());
    Ok(Key { key, mods, text })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read_as_written() {
        let k = parse_key("Control+a").unwrap();
        assert!(k.key == 0x41 && k.mods.ctrl && !k.mods.shift);
        let k = parse_key("Shift+Tab").unwrap();
        assert!(k.key == vk::TAB && k.mods.shift && k.text.is_none());
        assert_eq!(parse_key("+").unwrap().text.as_deref(), Some("+"));
        assert_eq!(parse_key("Enter").unwrap().key, vk::RETURN);
        assert_eq!(parse_key("F5").unwrap().key, 0x74);
        for wrong in ["", "Hyper+a", "F13", "Enterr"] {
            assert!(parse_key(wrong).is_err(), "{wrong}");
        }
    }
}
