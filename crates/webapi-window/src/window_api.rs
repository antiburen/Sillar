//! Las interfaces de `Window` y sus objetos: `location`, `navigator`, `screen`, `matchMedia`,
//! `console`, `crypto`, los dialogos y `print()`. La identidad, el reloj, la navegacion y `btoa`/`atob`,
//! que usan tambien otras areas y los workers, son del nucleo (`sillar_webapi_core::window_api`).

use crate::bind::*;
use crate::cx::{Cx, Res, UNDEF};
use crate::events;
use crate::exc::dom_err;
use crate::host::ConsoleLevel;
use crate::obj::ObjData;
use sillar_js::{CallInfo, HostResult, Runtime, Value, ValueType};
use std::rc::Rc;

pub(crate) use sillar_webapi_core::window_api::*;

/// Al terminar de registrar un realm: quita lo que es `[SecureContext]` fuera de un contexto
/// seguro (`deviceMemory`, `userAgentData`), y lo que el proceso no sabe o no anuncia.
pub(crate) fn finish_realm(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let secure = crate::page::secure_context(cx);
    let mut gone = Vec::new();
    if !secure {
        gone.extend(["registerProtocolHandler", "unregisterProtocolHandler"]);
    }
    if !secure || PHYSICAL_MEMORY_MB.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        gone.push("deviceMemory");
    }
    let g = rt.global_object();
    // Su interfaz solo se registra si el proceso fijo los datos.
    let no_uad = !secure || !rt.has_property(g, "NavigatorUAData").map_err(|e| cx.jerr(e))?;
    if no_uad {
        gone.push("userAgentData");
    }
    // Sin su area, `navigator.permissions` no existe.
    if !rt.has_property(g, "Permissions").map_err(|e| cx.jerr(e))? {
        gone.push("permissions");
    }
    // Solo en contextos seguros y si el integrador ofrece claves de acceso.
    if !rt.has_property(g, "CredentialsContainer").map_err(|e| cx.jerr(e))? {
        gone.push("credentials");
    }
    // Lo registra el area de medios: sin ella, no existe.
    if !rt.has_property(g, "MediaCapabilities").map_err(|e| cx.jerr(e))? {
        gone.push("mediaCapabilities");
    }
    if !rt.has_property(g, "MediaSession").map_err(|e| cx.jerr(e))? {
        gone.push("mediaSession");
    }
    // Solo en contextos seguros y si el integrador captura.
    if !rt.has_property(g, "MediaDevices").map_err(|e| cx.jerr(e))? {
        gone.push("mediaDevices");
    }
    for class in ["Navigator", "WorkerNavigator"] {
        let ctor = rt.get_property(g, class).map_err(|e| cx.jerr(e))?;
        if !ctor.is_object() {
            continue;
        }
        let proto = rt.get_property(ctor, "prototype").map_err(|e| cx.jerr(e))?;
        if proto.is_object() {
            for name in &gone {
                rt.delete_property(proto, name).map_err(|e| cx.jerr(e))?;
            }
        }
    }
    if no_uad {
        rt.delete_property(g, "NavigatorUAData").map_err(|e| cx.jerr(e))?;
    }
    // `onpointerrawupdate` tambien es `[SecureContext]`.
    if !secure {
        for class in ["HTMLElement", "SVGElement", "MathMLElement", "Document", "Window"] {
            let ctor = rt.get_property(g, class).map_err(|e| cx.jerr(e))?;
            if ctor.is_object() {
                let proto = rt.get_property(ctor, "prototype").map_err(|e| cx.jerr(e))?;
                rt.delete_property(proto, "onpointerrawupdate").map_err(|e| cx.jerr(e))?;
            }
        }
        rt.delete_property(g, "onpointerrawupdate").map_err(|e| cx.jerr(e))?;
    }
    Ok(())
}

/// `navigator.mediaDevices`: al crearlo se pide que avisen de `devicechange`.
fn media_devices(cx: &Cx, rt: &mut Runtime) -> HostResult {
    let g = rt.global_object();
    let fresh = !cx.slot_get(rt, g, "mediaDevices")?.is_object();
    let v = plain(cx, rt, "MediaDevices", "mediaDevices")?;
    if fresh {
        cx.host().capture_send(sillar_webapi_host::capture::CaptureOp::Watch);
    }
    Ok(v)
}

// ---- consola ----

fn format_args(cx: &Cx, rt: &mut Runtime, args: &[Value]) -> Res<String> {
    let inspect = cx.misc(rt, "inspect");
    let show = |rt: &mut Runtime, v: Value| -> Res<String> {
        if v.is_string() {
            return to_str(cx, rt, v).map(Into::into);
        }
        let r = crate::bind::call(cx, rt, inspect, Value::UNDEFINED, &[v])?;
        to_str(cx, rt, r).map(Into::into)
    };
    let mut out = String::new();
    let mut i = 0;
    if let Some(&first) = args.first()
        && first.is_string()
    {
        let fmt = to_str(cx, rt, first)?;
        i = 1;
        let mut chars = fmt.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '%'
                && let Some(&k) = chars.peek()
            {
                match k {
                    's' | 'd' | 'i' | 'f' | 'o' | 'O' | 'c' => {
                        chars.next();
                        if k == 'c' {
                            i += 1;
                            continue;
                        }
                        let Some(&v) = args.get(i) else {
                            out.push('%');
                            out.push(k);
                            continue;
                        };
                        i += 1;
                        let s = match k {
                            'd' | 'i' => {
                                let n = to_num(cx, rt, v)?;
                                fmt_num(n.trunc())
                            }
                            'f' => fmt_num(to_num(cx, rt, v)?),
                            's' if !v.is_object() => to_str(cx, rt, v)?.into(),
                            _ => show(rt, v)?,
                        };
                        out.push_str(&s);
                        continue;
                    }
                    '%' => {
                        chars.next();
                        out.push('%');
                        continue;
                    }
                    _ => {}
                }
            }
            out.push(c);
        }
    }
    for &v in &args[i.min(args.len())..] {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&show(rt, v)?);
        if out.len() > 1 << 20 {
            out.truncate(1 << 20);
            break;
        }
    }
    Ok(out)
}
fn console_fn(level: ConsoleLevel) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
    move |cx, rt, call| {
        let s = format_args(cx, rt, &call.args)?;
        let indent = "  ".repeat(cx.page.borrow().ev_group_depth() as usize);
        // Con la fuente y la linea de quien llama, como Chrome.
        let (src, line) = rt.caller_location().unwrap_or_default();
        cx.host().console(level, &format!("{indent}{s}"), &src, line);
        UNDEF
    }
}

// ---- crypto ----

fn get_random_values(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let v = call.arg(0);
    crate::data::reject_shared(cx, rt, v, "Failed to execute 'getRandomValues' on 'Crypto'")?;
    let f = cx.misc(rt, "intArrayKind");
    let ok = crate::bind::call(cx, rt, f, Value::UNDEFINED, &[v])?;
    if ok != Value::TRUE {
        return Err(dom_err(cx, rt, "TypeMismatchError", "The provided ArrayBufferView is of type which is not an integer array type."));
    }
    let len = rt.buffer_bytes(v).map_or(0, |b| b.len());
    if len > 65536 {
        return Err(dom_err(
            cx,
            rt,
            "QuotaExceededError",
            &format!("The ArrayBufferView's byte length ({len}) exceeds the number of bytes of entropy available via this API (65536)."),
        ));
    }
    let mut bytes = vec![0u8; len];
    cx.host().random_bytes(&mut bytes);
    let src = rt.array_buffer(&bytes).map_err(|e| cx.jerr(e))?;
    let copy = cx.misc(rt, "copyBytes");
    crate::bind::call(cx, rt, copy, Value::UNDEFINED, &[v, src])?;
    Ok(v)
}
fn random_uuid(cx: &Cx, rt: &mut Runtime, _call: &CallInfo) -> HostResult {
    let mut b = [0u8; 16];
    cx.host().random_bytes(&mut b);
    sv(rt, &uuid(b))
}
fn mql_of(cx: &Cx, rt: &Runtime, v: Value) -> Option<u64> {
    let d = cx.obj_data(rt, v)?;
    matches!(cx.s.borrow().objs.get(d), Some(ObjData::Mql(_))).then_some(d)
}
fn match_media(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    need(cx, rt, call, 1, "matchMedia")?;
    let q = arg_str(cx, rt, call, 0)?;
    let media = sillar_css::MediaList::parse_str(&q).text.to_string();
    let matches = cx.host().media_matches(&media);
    let c = cx.c().get("MediaQueryList");
    let v = cx.new_obj(rt, c, ObjData::Mql(Box::new(MqlData { media, matches })))?;
    let d = cx.obj_data(rt, v).unwrap_or(0);
    let g = rt.global_object();
    let list = cx.slot_obj(rt, g, "mqls")?;
    let wr = cx.misc(rt, "weakRef");
    let r = crate::bind::call(cx, rt, wr, Value::UNDEFINED, &[v])?;
    define(cx, rt, list, &d.to_string(), r)?;
    Ok(v)
}
/// Una `MediaQueryList` con oyentes de `change` sigue viva aunque el script la suelte, como en
/// Chrome: `mqls` solo la tiene en una `WeakRef`, y esta otra tabla de la ventana, de verdad.
pub(crate) fn hold_mql(cx: &Cx, rt: &mut Runtime, target: Value, key: u64) -> Res<()> {
    if !matches!(cx.s.borrow().objs.get(key), Some(ObjData::Mql(_))) {
        return Ok(());
    }
    let g = rt.global_object();
    let held = cx.slot_obj(rt, g, "mqlsHeld")?;
    define(cx, rt, held, &key.to_string(), target)
}

/// Suelta las que se quedaron sin oyentes (quitados, abortados o de una sola vez).
pub(crate) fn release_mqls(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let g = rt.global_object();
    let held = cx.slot_get(rt, g, "mqlsHeld")?;
    if !held.is_object() {
        return Ok(());
    }
    for k in rt.own_property_names(held).map_err(|e| cx.jerr(e))? {
        let listened = k.parse::<u64>().is_ok_and(|d| cx.s.borrow().listeners.get(&d).is_some_and(|l| l.iter().any(|l| &*l.ty == "change")));
        if !listened {
            rt.delete_property(held, &k).map_err(|e| cx.jerr(e))?;
        }
    }
    Ok(())
}

/// Reevalua las `MediaQueryList` vivas y dispara `change` donde cambien.
#[doc(hidden)] // interno de sillar-webapi
pub fn evaluate_media(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let g = rt.global_object();
    let list = cx.slot_obj(rt, g, "mqls")?;
    let keys = rt.own_property_names(list).map_err(|e| cx.jerr(e))?;
    let deref = cx.misc(rt, "weakDeref");
    for k in keys {
        let r = get(cx, rt, list, &k)?;
        let v = crate::bind::call(cx, rt, deref, Value::UNDEFINED, &[r])?;
        let Some(d) = mql_of(cx, rt, v) else {
            rt.delete_property(list, &k).map_err(|e| cx.jerr(e))?;
            continue;
        };
        let media = match cx.s.borrow().objs.get(d) {
            Some(ObjData::Mql(m)) => m.media.clone(),
            _ => continue,
        };
        let now = cx.host().media_matches(&media);
        let changed = match cx.s.borrow_mut().objs.get_mut(d) {
            Some(ObjData::Mql(m)) if m.matches != now => {
                m.matches = now;
                true
            }
            _ => false,
        };
        if changed {
            let (ev, ed) = events::new_trusted_event(cx, rt, "MediaQueryListEvent", "change", false, false)?;
            events::with_event(cx, ed, |e| {
                e.set_str("media", Some(media.as_str().into()));
                e.set_num("matches", if now { 1.0 } else { 0.0 });
            });
            let t = events::target_of(cx, rt, v)?;
            events::dispatch(cx, rt, t, v, ev, ed)?;
        }
    }
    Ok(())
}

/// Pantalla, area de trabajo y ventana en px CSS (pixeles fisicos entre `devicePixelRatio`, como
/// Chrome). Sin datos del integrador: una pantalla del viewport redondeado hacia arriba a
/// multiplos de 100 y una ventana del tamano del viewport.
struct Geometry {
    screen: crate::host::Rect,
    avail: crate::host::Rect,
    window: crate::host::Rect,
}

fn geometry(cx: &Cx) -> Geometry {
    use crate::host::Rect;
    // Sin contexto de navegacion no hay pantalla ni ventana: todo 0, como Chrome.
    if crate::blank::is_discarded(cx) {
        return Geometry { screen: Rect::default(), avail: Rect::default(), window: Rect::default() };
    }
    let vp = cx.host().viewport();
    let info = cx.host().screen_info();
    let dpr = if vp.device_pixel_ratio.is_finite() && vp.device_pixel_ratio > 0.0 { vp.device_pixel_ratio } else { 1.0 };
    // Lo de la pantalla no cambia con el zoom de la pagina, como en Chrome.
    let dpr = dpr / info.map(|s| s.zoom).filter(|z| *z > 0.0).unwrap_or(1.0);
    let css =
        |r: Rect| Rect { x: (r.x / dpr).round(), y: (r.y / dpr).round(), width: (r.width / dpr).round().max(0.0), height: (r.height / dpr).round().max(0.0) };
    match info {
        Some(s) => Geometry { screen: css(s.screen), avail: css(s.avail), window: css(s.window) },
        None => {
            let r = |v: f64| ((v.max(1.0) / 100.0).ceil() * 100.0).min(7680.0);
            let screen = Rect { x: 0.0, y: 0.0, width: r(vp.width), height: r(vp.height) };
            Geometry { screen, avail: screen, window: Rect { x: 0.0, y: 0.0, width: vp.width.floor(), height: vp.height.floor() } }
        }
    }
}

const COLOR_DEPTH: u8 = 24;

/// Donde se guarda, en el global, lo que `screen` ensenaba la ultima vez que se miro.
const SCREEN_SEEN: &str = "screenSeen";

/// Los atributos de `Screen` que pueden cambiar (Window Management: `change` es del cambio de uno
/// de ellos). Nada si el integrador no dio la pantalla: la que se inventa del viewport no avisa.
fn screen_state(cx: &Cx) -> Option<String> {
    cx.host().screen_info()?;
    let Geometry { screen: s, avail: a, .. } = geometry(cx);
    Some(format!("{} {} {} {} {} {}", s.width, s.height, a.x, a.y, a.width, a.height))
}

/// `window.screen`. Al crearlo se apunta lo que ensena: antes nadie podia escuchar sus cambios.
fn screen_object(cx: &Cx, rt: &mut Runtime) -> HostResult {
    let g = rt.global_object();
    let fresh = !cx.slot_get(rt, g, "screen")?.is_object();
    let v = plain(cx, rt, "Screen", "screen")?;
    if fresh {
        remember_screen(cx, rt)?;
    }
    Ok(v)
}

/// Apunta lo que ensena la pantalla; dice si habia algo apuntado y era distinto.
fn remember_screen(cx: &Cx, rt: &mut Runtime) -> Res<bool> {
    let Some(now) = screen_state(cx) else { return Ok(false) };
    let g = rt.global_object();
    let seen = cx.slot_get(rt, g, SCREEN_SEEN)?;
    let changed = seen.is_string() && to_str(cx, rt, seen)?.as_str() != now;
    let now = rt.string(&now)?;
    cx.slot_set(rt, g, SCREEN_SEEN, now)?;
    Ok(changed)
}

/// Pudo cambiar la pantalla: `change` en `screen` si cambio lo que ensena.
#[doc(hidden)] // interno de sillar-webapi
pub fn screen_changed(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let g = rt.global_object();
    let screen = cx.slot_get(rt, g, "screen")?;
    if !screen.is_object() || !remember_screen(cx, rt)? {
        return Ok(());
    }
    let t = events::target_of(cx, rt, screen)?;
    let (ev, d) = events::new_trusted_event(cx, rt, "Event", "change", false, false)?;
    events::dispatch(cx, rt, t, screen, ev, d).map(drop)
}

fn screen_size(cx: &Cx) -> (f64, f64) {
    let s = geometry(cx).screen;
    (s.width, s.height)
}
pub(crate) fn rounded_dpr(v: f64) -> f64 {
    const STEPS: &[f64] = &[1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0];
    let v = if v.is_finite() && v > 0.0 { v } else { 1.0 };
    STEPS.iter().copied().min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs())).unwrap_or(1.0)
}

pub(crate) fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    // Todo `[LegacyUnforgeable]`: propio de `location`, no del prototipo, y en el orden de Chrome.
    let mut loc = Cls::new(cx, "Location")
        .unforgeable_primitive()
        .unforgeable_getter("ancestorOrigins", |cx, rt, call| (crate::areas::areas().ancestor_origins)(cx, rt, call.this))
        .unforgeable_accessor("href", loc_part("href"), loc_set("href"))
        .unforgeable_getter("origin", loc_part("origin"));
    for p in ["protocol", "host", "hostname", "port", "pathname", "search", "hash"] {
        loc = loc.unforgeable_accessor(p, loc_part(p), loc_set(p));
    }
    loc.unforgeable_method("assign", 1, |cx, rt, call| {
        own_location(cx, rt, call)?;
        let v = arg_str(cx, rt, call, 0)?;
        let Some(u) = location_url(cx, rt, &v) else { return Err(dom_err(cx, rt, "SyntaxError", &format!("'{v}' is not a valid URL."))) };
        location_navigate(cx, rt, u, false)?;
        UNDEF
    })
    .unforgeable_method("reload", 0, |cx, rt, call| {
        own_location(cx, rt, call)?;
        (crate::areas::areas().navigation_reload)(cx, rt)?;
        UNDEF
    })
    .unforgeable_method("replace", 1, |cx, rt, call| {
        own_location(cx, rt, call)?;
        let v = arg_str(cx, rt, call, 0)?;
        let Some(u) = location_url(cx, rt, &v) else { return Err(dom_err(cx, rt, "SyntaxError", &format!("'{v}' is not a valid URL."))) };
        location_navigate(cx, rt, u, true)?;
        UNDEF
    })
    .unforgeable_method("toString", 0, loc_part("href"))
    .obj(rt, reg);
    (crate::areas::areas().navigation_register)(cx, rt, reg)?;
    navigator_common(Cls::new(cx, "Navigator"))
        .getter("cookieEnabled", |cx, _, _| boolean(crate::page::cookie_allowed(cx)))
        .getter("maxTouchPoints", |_, _, _| num(0.0))
        .getter("webdriver", |_, _, _| boolean(false))
        .getter("pdfViewerEnabled", |cx, _, _| boolean(cx.page.borrow().pdf_viewer))
        .getter("doNotTrack", |_, _, _| Ok(Value::NULL))
        .getter("plugins", |cx, rt, _| plain(cx, rt, "PluginArray", "plugins"))
        .getter("mimeTypes", |cx, rt, _| plain(cx, rt, "MimeTypeArray", "mimeTypes"))
        .getter("permissions", |cx, rt, _| plain(cx, rt, "Permissions", "permissions"))
        .getter("credentials", |cx, rt, _| plain(cx, rt, "CredentialsContainer", "credentials"))
        .getter("mediaDevices", |cx, rt, _| media_devices(cx, rt))
        .method("javaEnabled", 0, |_, _, _| boolean(false))
        .method("registerProtocolHandler", 2, crate::protocol_handlers::register)
        .method("unregisterProtocolHandler", 2, crate::protocol_handlers::unregister)
        .getter("mediaSession", |cx, rt, call| (crate::areas::areas().media_session)(cx, rt, call.this))
        .getter("userActivation", |cx, rt, _| plain(cx, rt, "UserActivation", "userActivation"))
        .obj(rt, reg);
    let connection = Cls::new(cx, "NetworkInformation")
        .parent(reg.get("EventTarget"))
        .getter("effectiveType", |cx, rt, _| sv(rt, net_quality(cx).effective_type))
        .getter("rtt", |cx, _, _| num(net_quality(cx).rtt))
        .getter("downlink", |cx, _, _| num(net_quality(cx).downlink))
        .getter("saveData", |_, _, _| boolean(false));
    events::handler_props(connection, &["change"]).obj(rt, reg);
    Cls::new(cx, "UserActivation")
        .getter("hasBeenActive", |cx, _, _| boolean(cx.page.borrow().has_been_active))
        .getter("isActive", |cx, _, _| boolean(crate::page::transient_activation(cx)))
        .obj(rt, reg);
    // `locationbar`, `menubar`... de la ventana: visibles, porque Sillar abre toda ventana nueva
    // (tambien las que pide un `window.open` con medidas) como ventana normal, con sus barras.
    Cls::new(cx, "BarProp").getter("visible", |_, _, _| boolean(true)).obj(rt, reg);
    (crate::areas::areas().plugins_register)(cx, rt, reg)?;
    let screen = Cls::new(cx, "Screen")
        .parent(reg.get("EventTarget"))
        .getter("availWidth", |cx, _, _| num(geometry(cx).avail.width))
        .getter("availHeight", |cx, _, _| num(geometry(cx).avail.height))
        .getter("width", |cx, _, _| num(screen_size(cx).0))
        .getter("height", |cx, _, _| num(screen_size(cx).1))
        .getter("colorDepth", |_, _, _| num(f64::from(COLOR_DEPTH)))
        .getter("pixelDepth", |_, _, _| num(f64::from(COLOR_DEPTH)))
        .getter("availLeft", |cx, _, _| num(geometry(cx).avail.x))
        .getter("availTop", |cx, _, _| num(geometry(cx).avail.y))
        .getter("orientation", win_obj("ScreenOrientation", "screenOrientation"));
    // `onchange` es `[SecureContext]`. `isExtended` no esta: diria si hay varios monitores.
    let screen = if crate::page::secure_context(cx) { events::handler_props(screen, &["change"]) } else { screen };
    screen.obj(rt, reg);
    // Orientacion de una pantalla de escritorio: la del viewport redondeado, sin giro ni bloqueo.
    let orientation = Cls::new(cx, "ScreenOrientation")
        .parent(reg.get("EventTarget"))
        .getter("type", |cx, rt, _| {
            let (w, h) = screen_size(cx);
            sv(rt, if w >= h { "landscape-primary" } else { "portrait-primary" })
        })
        .getter("angle", |_, _, _| num(0.0))
        .method("lock", 1, |cx, rt, _| {
            let p = rt.create_promise();
            let e = dom_err(cx, rt, "NotSupportedError", "screen.orientation.lock() is not available on this device.");
            rt.reject_promise_with(p, e).map_err(|e| cx.jerr(e))?;
            Ok(p)
        })
        .method("unlock", 0, |_, _, _| UNDEF);
    events::handler_props(orientation, &["change"]).obj(rt, reg);
    let mql = Cls::new(cx, "MediaQueryList")
        .parent(reg.get("EventTarget"))
        .getter("media", |cx, rt, call| {
            let d = mql_of(cx, rt, call.this);
            let m = d.and_then(|d| match cx.s.borrow().objs.get(d) {
                Some(ObjData::Mql(m)) => Some(m.media.clone()),
                _ => None,
            });
            sv(rt, &m.unwrap_or_default())
        })
        .getter("matches", |cx, rt, call| {
            // El valor de ahora, no el del ultimo `change`: `resize` llega antes que el y lo mira.
            let d = mql_of(cx, rt, call.this);
            let m = d.and_then(|d| match cx.s.borrow().objs.get(d) {
                Some(ObjData::Mql(m)) => Some(m.media.clone()),
                _ => None,
            });
            boolean(m.is_some_and(|m| cx.host().media_matches(&m)))
        })
        .method("addListener", 1, |cx, rt, call| {
            let key = crate::cx::unpack(cx.obj_data(rt, call.this).unwrap_or(0));
            let _ = key;
            let d = cx.obj_data(rt, call.this).unwrap_or(0);
            events::add_listener(
                cx,
                rt,
                call.this,
                d,
                "change",
                call.arg(0),
                events::AddOptions { capture: false, once: false, passive: None, signal: Value::UNDEFINED },
            )?;
            UNDEF
        })
        .method("removeListener", 1, |cx, rt, call| {
            let f = crate::bind::get(cx, rt, call.this, "removeEventListener")?;
            let t = rt.string("change")?;
            crate::bind::call(cx, rt, f, call.this, &[t, call.arg(0)])?;
            UNDEF
        });
    events::handler_props(mql, &["change"]).obj(rt, reg);
    (crate::areas::areas().perf_register)(cx, rt, reg)?;
    let mut con = Cls::new(cx, "Console").unbranded();
    for (name, level) in [
        ("log", ConsoleLevel::Log),
        ("info", ConsoleLevel::Info),
        ("warn", ConsoleLevel::Warn),
        ("error", ConsoleLevel::Error),
        ("debug", ConsoleLevel::Debug),
        ("trace", ConsoleLevel::Debug),
        ("dir", ConsoleLevel::Log),
        ("dirxml", ConsoleLevel::Log),
        ("table", ConsoleLevel::Log),
    ] {
        con = con.method(name, 0, console_fn(level));
    }
    con = con
        .method("assert", 0, |cx, rt, call| {
            if !to_bool(rt, call.arg(0)) {
                let s = format_args(cx, rt, &call.args[call.args.len().min(1)..])?;
                cx.console(ConsoleLevel::Error, &format!("Assertion failed{}{s}", if s.is_empty() { "" } else { ": " }));
            }
            UNDEF
        })
        .method("count", 0, |cx, rt, call| {
            let label = opt_str(cx, rt, call.arg(0))?.unwrap_or_else(|| "default".into());
            let n = {
                let mut p = cx.page.borrow_mut();
                let c = p.console_counts.entry(label.clone()).or_insert(0);
                *c += 1;
                *c
            };
            cx.console(ConsoleLevel::Info, &format!("{label}: {n}"));
            UNDEF
        })
        .method("countReset", 0, |cx, rt, call| {
            let label = opt_str(cx, rt, call.arg(0))?.unwrap_or_else(|| "default".into());
            cx.page.borrow_mut().console_counts.remove(&label);
            UNDEF
        })
        .method("group", 0, |cx, rt, call| {
            let s = format_args(cx, rt, &call.args)?;
            if !s.is_empty() {
                cx.console(ConsoleLevel::Log, &s);
            }
            cx.page.borrow_mut().console_group += 1;
            UNDEF
        })
        .method("groupCollapsed", 0, |cx, rt, call| {
            let s = format_args(cx, rt, &call.args)?;
            if !s.is_empty() {
                cx.console(ConsoleLevel::Log, &s);
            }
            cx.page.borrow_mut().console_group += 1;
            UNDEF
        })
        .method("groupEnd", 0, |cx, _, _| {
            let mut p = cx.page.borrow_mut();
            p.console_group = p.console_group.saturating_sub(1);
            UNDEF
        })
        .method("time", 0, |cx, rt, call| {
            let label = opt_str(cx, rt, call.arg(0))?.unwrap_or_else(|| "default".into());
            let now = cx.now();
            cx.page.borrow_mut().console_timers.insert(label, now);
            UNDEF
        })
        .method("timeLog", 0, |cx, rt, call| {
            let label = opt_str(cx, rt, call.arg(0))?.unwrap_or_else(|| "default".into());
            let start = cx.page.borrow().console_timers.get(&label).copied();
            if let Some(s) = start {
                let d = coarse(cx.now() - s);
                cx.console(ConsoleLevel::Info, &format!("{label}: {} ms", fmt_num(d)));
            }
            UNDEF
        })
        .method("timeEnd", 0, |cx, rt, call| {
            let label = opt_str(cx, rt, call.arg(0))?.unwrap_or_else(|| "default".into());
            let start = cx.page.borrow_mut().console_timers.remove(&label);
            if let Some(s) = start {
                let d = coarse(cx.now() - s);
                cx.console(ConsoleLevel::Info, &format!("{label}: {} ms - timer ended", fmt_num(d)));
            }
            UNDEF
        })
        .method("clear", 0, |_, _, _| UNDEF);
    let con = con.obj(rt, reg);
    // `console` es un objeto, no la instancia de una interfaz que se vea: ni `Console` global ni
    // `console.constructor` propio.
    let (g, proto) = (rt.global_object(), rt.class_prototype(con));
    for (on, name) in [(g, "Console"), (proto, "constructor")] {
        rt.delete_property(on, name).map_err(|e| cx.jerr(e))?;
    }
    (crate::areas::areas().crypto_register)(cx, rt, reg)?;
    (crate::areas::areas().wasm_register)(cx, rt, reg)?;
    (crate::areas::areas().uadata_register)(cx, rt, reg)?;
    (crate::areas::areas().permissions_register)(cx, rt, reg)?;
    (crate::areas::areas().credentials_register)(cx, rt, reg)?;
    (crate::areas::areas().capture_register)(cx, rt, reg)?;
    (crate::areas::areas().trusted_register)(cx, rt, reg)?;
    (crate::areas::areas().compat_register)(cx, rt, reg)?;
    Cls::new(cx, "Crypto")
        .method("getRandomValues", 1, get_random_values)
        .method("randomUUID", 0, random_uuid)
        .getter("subtle", |cx, rt, _| {
            if !crate::page::secure_context(cx) {
                return Ok(Value::UNDEFINED);
            }
            plain(cx, rt, "SubtleCrypto", "subtle")
        })
        .obj(rt, reg);
    register_window(cx, rt, reg)
}

fn dialog(kind: u8) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
    move |cx, rt, call| {
        let msg = if call.args.is_empty() { String::new() } else { arg_str(cx, rt, call, 0)?.into() };
        let leaving = cx.page.borrow().leaving;
        if let Some(event) = leaving {
            let name = ["alert", "confirm", "prompt"][usize::from(kind.min(2))];
            let shown: String = msg.chars().take(200).collect();
            cx.console(ConsoleLevel::Error, &format!("Blocked {name}('{shown}') during {event}."));
            return match kind {
                0 => UNDEF,
                1 => boolean(false),
                _ => Ok(Value::NULL),
            };
        }
        match kind {
            0 => {
                cx.host().alert(&msg);
                UNDEF
            }
            1 => boolean(cx.host().confirm(&msg)),
            _ => {
                let def = opt_str(cx, rt, call.arg(1))?.unwrap_or_default();
                let r = cx.host().prompt(&msg, &def);
                match r {
                    Some(s) => sv(rt, &s),
                    None => Ok(Value::NULL),
                }
            }
        }
    }
}

/// `window.print()`: antes de acabar de cargar queda para despues de `load` y `pageshow`, y no
/// hace nada en un documento retirado, mientras se sale de la pagina ni en un marco aislado sin
/// `allow-modals`. La pagina no ve la pregunta, asi que no sabe si va antes o despues de
/// `beforeprint`; asi no hay sucesos cuando no se atiende.
fn print(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    if crate::blank::is_retired(cx) || crate::blank::is_discarded(cx) || !crate::blank::sandbox(cx).modals {
        return Ok(());
    }
    // Uno a la vez entre el documento de arriba y sus marcos en blanco.
    let root = crate::blank::root(cx);
    let printing = root.page.borrow().printing;
    let (leaving, loading) = {
        let page = cx.page.borrow();
        (page.leaving, page.ready_state != "complete" || page.load_events)
    };
    if let Some(event) = leaving {
        cx.console(ConsoleLevel::Error, &format!("Blocked print() during {event}."));
        return Ok(());
    }
    if printing {
        return Ok(());
    }
    if loading {
        cx.page.borrow_mut().print_pending = true;
        return Ok(());
    }
    let Some(save) = cx.host().print_ask() else { return Ok(()) };
    root.page.borrow_mut().printing = true;
    let before = print_event(cx, rt, "beforeprint");
    // Aunque falle el oyente: quien espera el PDF tiene que recibir su final.
    if save {
        let doc = cx.doc();
        let title = crate::document::title_of(cx, &doc, doc.root());
        (crate::areas::areas().layer_print)(cx);
        cx.host().print_pages(Some(&doc), &title);
    }
    let after = before.and_then(|()| print_event(cx, rt, "afterprint"));
    root.page.borrow_mut().printing = false;
    after
}

/// `beforeprint` o `afterprint` en la ventana y despues en las de sus documentos en blanco, quien
/// contiene antes que lo contenido. Los marcos que cargan un documento propio no lo reciben.
#[doc(hidden)] // interno de sillar-webapi
pub fn print_event(cx: &Cx, rt: &mut Runtime, name: &str) -> Res<()> {
    events::fire(cx, rt, events::Tgt::Window, name, false, false, true)?;
    for c in crate::blank::render_order(cx) {
        if !crate::blank::is_retired(&c.cx) {
            crate::blank::in_realm(rt, c.realm, |rt| events::fire(&c.cx, rt, events::Tgt::Window, name, false, false, true))?;
        }
    }
    Ok(())
}

/// Ya se dieron `load` y `pageshow`: el `print()` que se pidio antes.
#[doc(hidden)] // interno de sillar-webapi
pub fn print_after_load(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    cx.page.borrow_mut().load_events = false;
    if std::mem::take(&mut cx.page.borrow_mut().print_pending) {
        print(cx, rt)?;
    }
    Ok(())
}

/// `navigator.connection` para el host de este documento o worker (el ruido depende de el).
fn net_quality(cx: &Cx) -> sillar_webapi_host::netinfo::Quality {
    sillar_webapi_host::netinfo::quality(crate::page::doc_url(cx).hostname())
}

fn register_window(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    let w = Cls::new(cx, "Window")
        .parent(reg.get("EventTarget"))
        .getter("window", |_, rt, _| Ok(rt.window_object()))
        .getter("self", |_, rt, _| Ok(rt.window_object()))
        .getter("frames", |_, rt, _| Ok(rt.window_object()))
        .getter("top", |cx, rt, _| (crate::areas::areas().window_top)(cx, rt))
        .getter("parent", |cx, rt, _| (crate::areas::areas().window_parent)(cx, rt))
        .accessor("opener", |cx, rt, _| (crate::areas::areas().window_opener)(cx, rt), |cx, rt, c| (crate::areas::areas().set_window_opener)(cx, rt, c))
        .getter("frameElement", |cx, rt, _| crate::blank::frame_element(cx, rt))
        .getter("length", |cx, _, _| num(f64::from(crate::frames::frame_count(cx))))
        .getter("closed", |cx, _, _| boolean((crate::areas::areas().window_closing)(cx)))
        .getter("event", |cx, _, _| Ok(cx.current_event.get()))
        .accessor(
            "name",
            |cx, rt, _| {
                let n = cx.page.borrow().window_name.clone();
                sv(rt, &n)
            },
            |cx, rt, call| {
                let v = arg_str(cx, rt, call, 0)?;
                crate::blank::renamed(cx, &v);
                cx.page.borrow_mut().window_name = v.into();
                UNDEF
            },
        )
        .accessor(
            "status",
            |cx, rt, _| {
                let s = cx.page.borrow().window_status.clone();
                sv(rt, &s)
            },
            |cx, rt, call| {
                let v = arg_str(cx, rt, call, 0)?;
                cx.page.borrow_mut().window_status = v.into();
                UNDEF
            },
        )
        .getter("document", |cx, rt, _| {
            let r = cx.doc().root();
            cx.wrap(rt, r)
        })
        // `location = url` es `location.href = url`.
        .accessor("location", win_obj("Location", "location"), loc_set("href"))
        .getter("history", win_obj("History", "history"))
        .getter("navigator", win_obj("Navigator", "navigator"))
        .getter("clientInformation", win_obj("Navigator", "navigator"))
        .getter("screen", |cx, rt, _| screen_object(cx, rt))
        .getter("performance", win_obj("Performance", "performance"))
        .getter("crypto", win_obj("Crypto", "crypto"))
        .getter("trustedTypes", |cx, rt, call| (crate::areas::areas().trusted_types)(cx, rt, call))
        .getter("locationbar", win_obj("BarProp", "locationbar"))
        .getter("menubar", win_obj("BarProp", "menubar"))
        .getter("personalbar", win_obj("BarProp", "personalbar"))
        .getter("scrollbars", win_obj("BarProp", "scrollbars"))
        .getter("statusbar", win_obj("BarProp", "statusbar"))
        .getter("toolbar", win_obj("BarProp", "toolbar"))
        .getter("isSecureContext", |cx, _, _| boolean(crate::page::secure_context(cx)))
        .getter("crossOriginIsolated", |cx, _, _| boolean(cx.page.borrow().cross_origin_isolated))
        // Cada origen tiene su agente: `document.domain` no relaja nada aqui (ver `set_domain`).
        .getter("originAgentCluster", |_, _, _| boolean(true))
        .getter("origin", |cx, rt, _| {
            let o = cx.page.borrow().origin().serialize();
            sv(rt, &o)
        })
        .getter("innerWidth", |cx, _, _| num(if crate::blank::is_discarded(cx) { 0.0 } else { cx.host().viewport().width.floor() }))
        .getter("innerHeight", |cx, _, _| num(if crate::blank::is_discarded(cx) { 0.0 } else { cx.host().viewport().height.floor() }))
        .getter("outerWidth", |cx, _, _| num(geometry(cx).window.width))
        .getter("outerHeight", |cx, _, _| num(geometry(cx).window.height))
        .getter("devicePixelRatio", |cx, _, _| num(if crate::blank::is_discarded(cx) { 0.0 } else { rounded_dpr(cx.host().viewport().device_pixel_ratio) }))
        .getter("screenX", |cx, _, _| num(geometry(cx).window.x))
        .getter("screenY", |cx, _, _| num(geometry(cx).window.y))
        .getter("screenLeft", |cx, _, _| num(geometry(cx).window.x))
        .getter("screenTop", |cx, _, _| num(geometry(cx).window.y))
        .getter("scrollX", |cx, _, _| num(cx.host().viewport().scroll_x))
        .getter("scrollY", |cx, _, _| num(cx.host().viewport().scroll_y))
        .getter("pageXOffset", |cx, _, _| num(cx.host().viewport().scroll_x))
        .getter("pageYOffset", |cx, _, _| num(cx.host().viewport().scroll_y))
        .method("scroll", 0, |cx, rt, call| crate::geometry::window_scroll(cx, rt, call, false))
        .method("scrollTo", 0, |cx, rt, call| crate::geometry::window_scroll(cx, rt, call, false))
        .method("scrollBy", 0, |cx, rt, call| crate::geometry::window_scroll(cx, rt, call, true))
        .method("alert", 0, dialog(0))
        .method("confirm", 0, dialog(1))
        .method("prompt", 0, dialog(2))
        .method("print", 0, |cx, rt, _| {
            print(cx, rt)?;
            UNDEF
        })
        .method("matchMedia", 1, match_media)
        .method("getSelection", 0, crate::range::get_selection)
        .method("getComputedStyle", 1, |cx, rt, c| (crate::areas::areas().computed_style)(cx, rt, c))
        .method("focus", 0, |cx, rt, _| {
            let from = foreign_caller(cx, rt);
            (crate::areas::areas().window_focus)(cx, rt, from)?;
            UNDEF
        })
        .method("blur", 0, |_, _, _| UNDEF)
        .method("close", 0, |cx, rt, _| {
            (crate::areas::areas().window_close)(cx, foreign_caller(cx, rt));
            UNDEF
        })
        .method("stop", 0, |cx, rt, _| {
            (crate::areas::areas().window_stop)(cx, rt)?;
            UNDEF
        })
        .method("open", 0, |cx, rt, c| (crate::areas::areas().window_open)(cx, rt, c))
        .method("reportError", 1, |cx, rt, call| {
            need(cx, rt, call, 1, "reportError")?;
            crate::events::report_exception(cx, rt, call.arg(0))?;
            UNDEF
        })
        .method("btoa", 1, btoa)
        .method("atob", 1, atob)
        .getter("localStorage", |cx, rt, _| crate::data::storage(cx, rt, crate::host::StorageKind::Local))
        .getter("sessionStorage", |cx, rt, _| crate::data::storage(cx, rt, crate::host::StorageKind::Session));
    // El portapapeles tiene propiedad en elementos y documento, no en la ventana.
    let w = events::GLOBAL_HANDLERS.split(|t| matches!(*t, "copy" | "cut" | "paste")).fold(w, events::handler_props);
    let mut w = events::handler_props(w, events::WINDOW_HANDLERS);
    if crate::page::secure_context(cx) && cx.host().devices() {
        w = events::handler_props(w, &["devicemotion", "deviceorientation", "deviceorientationabsolute"]);
    }
    let w = (crate::areas::areas().dom_members)("Window", w);
    w.plain(rt, reg);
    // `window.chrome` como en Chrome fuera de las extensiones (sin `runtime`); `loadTimes`, `csi` y
    // `app` los pone `compat_install`. Algunas paginas lo miran para creerse el agente de usuario.
    if window_chrome() {
        let g = rt.global_object();
        let o = rt.object();
        rt.define_property(g, "chrome", o, true).map_err(|e| cx.jerr(e))?;
    }
    let _ = ValueType::Undefined;
    Ok(())
}
