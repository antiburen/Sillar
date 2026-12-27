//! La hoja del agente de usuario de una transicion: lo que la norma dice del arbol de
//! `::view-transition` y, de cada nombre, donde esta su grupo y de donde a donde se mueve.

use crate::Place;
use sillar_css_syntax::util::write_ident;
use std::fmt::Write;

/// Lo que no depende de los nombres.
const BASE: &str = "
::view-transition { position: absolute; top: 0; left: 0; }
::view-transition-group(*) { display: block; position: absolute; top: 0; left: 0; animation-duration: 0.25s; animation-fill-mode: both; }
::view-transition-image-pair(*) { display: block; position: absolute; isolation: isolate; }
::view-transition-old(*), ::view-transition-new(*) { display: block; position: absolute; width: 100%; height: auto; }
::view-transition-image-pair(*), ::view-transition-old(*), ::view-transition-new(*) {
  animation-duration: inherit; animation-fill-mode: inherit; animation-delay: inherit;
  animation-timing-function: inherit; animation-iteration-count: inherit;
  animation-direction: inherit; animation-play-state: inherit;
}
@keyframes -ua-view-transition-fade-in { from { opacity: 0; } }
@keyframes -ua-view-transition-fade-out { to { opacity: 0; } }
@keyframes -ua-mix-blend-mode-plus-lighter { from { mix-blend-mode: plus-lighter; } to { mix-blend-mode: plus-lighter; } }
::view-transition-old(*) { animation-name: -ua-view-transition-fade-out; }
::view-transition-new(*) { animation-name: -ua-view-transition-fade-in; }
";

/// Lo que la hoja del navegador dice de un pseudoelemento de transicion que no existe (sin
/// transicion, o con un nombre que no tiene): `getComputedStyle` lo da igual, porque sus reglas
/// alcanzan cualquier nombre. `text` es el pseudoelemento sin los dos puntos; `None` si no es uno de
/// estos o el argumento no es un nombre.
pub fn absent(text: &str) -> Option<&'static str> {
    const ROOT: &str = "display: block; position: absolute; inset: 0;";
    const GROUP: &str = "display: block; position: absolute; top: 0; left: 0; animation-duration: 0.25s; animation-fill-mode: both;";
    const PAIR: &str = "display: block; position: absolute; inset: 0; animation-duration: 0.25s; animation-fill-mode: both;";
    const IMAGE: &str = "display: block; position: absolute; top: 0; width: 100%; height: auto; animation-duration: 0.25s; animation-fill-mode: both;";
    if text == "view-transition" {
        return Some(ROOT);
    }
    let (kind, name) = text.strip_suffix(')')?.split_once('(')?;
    let name = name.trim();
    if name.is_empty() || name == "*" || name.contains(char::is_whitespace) {
        return None;
    }
    match kind {
        "view-transition-group" => Some(GROUP),
        "view-transition-image-pair" => Some(PAIR),
        "view-transition-old" | "view-transition-new" => Some(IMAGE),
        _ => None,
    }
}

/// Las declaraciones de la caja de un grupo. La transformacion es respecto a su centro, que es el
/// `transform-origin` por defecto.
fn geometry(out: &mut String, p: &Place) {
    let finite = |v: f32| if v.is_finite() { v.clamp(-1e7, 1e7) } else { 0.0 };
    let [a, b, c, d, e, f] = p.matrix.map(finite);
    let (x, y) = (finite(p.width) / 2.0, finite(p.height) / 2.0);
    let (e, f) = (e - x + a * x + c * y, f - y + b * x + d * y);
    let _ = write!(out, "width: {}px; height: {}px; transform: matrix({a}, {b}, {c}, {d}, {}, {});", x * 2.0, y * 2.0, finite(e), finite(f));
}

/// La hoja para un viewport y los grupos `groups`: nombre, sitio antes y sitio despues.
pub(crate) fn sheet<'a>((width, height): (f32, f32), groups: impl Iterator<Item = (&'a str, Option<&'a Place>, Option<&'a Place>)>) -> String {
    let mut out = String::from(BASE);
    let _ = writeln!(out, "::view-transition {{ width: {width}px; height: {height}px; }}");
    for (name, old, new) in groups {
        let mut ident = String::new();
        write_ident(name, &mut ident);
        let Some(at) = new.or(old) else { continue };
        let _ = write!(out, "::view-transition-group({ident}) {{ ");
        geometry(&mut out, at);
        out.push_str(" }\n");
        if let (Some(old), Some(_)) = (old, new) {
            let mut frames = String::new();
            write_ident(&format!("-ua-view-transition-group-anim-{name}"), &mut frames);
            let _ = write!(out, "@keyframes {frames} {{ from {{ ");
            geometry(&mut out, old);
            let _ = write!(out, " }} }}\n::view-transition-group({ident}) {{ animation-name: {frames}; }}\n");
            let _ = writeln!(out, "::view-transition-old({ident}) {{ animation-name: -ua-view-transition-fade-out, -ua-mix-blend-mode-plus-lighter; }}");
            let _ = writeln!(out, "::view-transition-new({ident}) {{ animation-name: -ua-view-transition-fade-in, -ua-mix-blend-mode-plus-lighter; }}");
        }
    }
    out
}
