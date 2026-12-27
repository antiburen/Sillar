//! Lo que Web IDL fija de cada interfaz, espacio de nombres y miembro que hay en la ventana, leido
//! de los IDL de las normas: orden de las claves, datos y accesores, atributos, `name` y `length`,
//! `@@toStringTag`, herencia, constantes, donde vive cada miembro y las propiedades de `window`.
//! Los IDL no estan en el repositorio: `SILLAR_WPT_DIR` (la raiz de web-platform-tests, con
//! `interfaces/`). El informe entero, con lo que sobra, en el archivo de `SILLAR_IDL_INFORME`.
//! El orden de las claves se mira ademas en los workers. Con `SILLAR_IDL_TABLA=<archivo>` escribe la
//! tabla del orden de los miembros (`sillar-webapi-core/src/idl_order_table.rs`).
#![forbid(unsafe_code)]

mod common;

use common::threads::*;
use common::*;
use sillar_webapi::*;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::Path;
use std::rc::Rc;

const CHECK: &str = include_str!("webidl.js");

/// Desviaciones que quedan como mucho: solo puede bajar.
const MAX_DEVIATIONS: usize = 0;
/// Nombres que hay y no salen en los IDL: van al final de su grupo. Solo puede bajar.
const MAX_EXTRAS: usize = 97;

/// Lo que se aparta de la norma a proposito: principio de la desviacion y por que.
const ON_PURPOSE: &[(&str, &str)] =
    &[("SVGPoint: no es DOMPoint", SVG_APART), ("SVGRect: no es DOMRect", SVG_APART), ("SVGMatrix: no es DOMMatrix", SVG_APART)];

/// Geometry los declara alias de los `DOM*`, y ningun navegador lo hace: con el alias `inverse()`
/// de una matriz no invertible dejaria de lanzar y los prototipos serian los de la geometria.
const SVG_APART: &str = "Firefox y Chrome los tienen aparte";

fn literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + s.len() / 8);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Erratas de los IDL publicados. Scroll Snap 2 declara `onsnapchanged` y `onsnapchanging`, pero
/// sus sucesos son `scrollsnapchange` y `scrollsnapchanging`, y su apendice A nombra los
/// manejadores como ellos. Window Management hace de `Screen` un `EventTarget` (sobre el da
/// `change`), pero una interfaz parcial no puede decir de quien hereda y lo deja en un comentario.
/// Web Animations 2 declara `rangeStart` y `rangeEnd` en `Animation` (4.2) y la copia que se
/// publica de sus IDL no los trae.
const ERRATA: &[(&str, &str)] = &[
    ("EventHandler onsnapchanged;", "EventHandler onscrollsnapchange;"),
    ("EventHandler onsnapchanging;", "EventHandler onscrollsnapchanging;"),
    ("\ninterface Screen {", "\ninterface Screen : EventTarget {"),
    (
        "attribute AnimationTrigger?   trigger;",
        "attribute AnimationTrigger?   trigger;\n    \
         attribute (TimelineRangeOffset or CSSNumericValue or CSSKeywordValue or DOMString) rangeStart;\n    \
         attribute (TimelineRangeOffset or CSSNumericValue or CSSKeywordValue or DOMString) rangeEnd;",
    ),
];

fn idl(root: &Path) -> String {
    let mut files: Vec<_> = std::fs::read_dir(root.join("interfaces"))
        .expect("interfaces/ en SILLAR_WPT_DIR")
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "idl"))
        .collect();
    files.sort();
    let all: String = files.iter().map(|f| std::fs::read_to_string(f).expect("IDL legible") + "\n").collect();
    ERRATA.iter().fold(all, |all, (wrong, right)| all.replace(wrong, right))
}

/// La tabla de `sillar-webapi-core`, de las interfaces que hay y sus madres.
fn table(rows: &BTreeMap<String, (String, String)>, present: &BTreeSet<String>) -> String {
    let mut wanted = present.clone();
    for name in present {
        let mut at = name.as_str();
        while let Some((parent, _)) = rows.get(at).filter(|r| r.0 != "-") {
            wanted.insert(parent.clone());
            at = parent;
        }
    }
    let lines: Vec<String> = wanted.iter().filter_map(|n| rows.get(n).map(|(parent, members)| format!("{n} {parent} {members}"))).collect();
    format!(
        "//! Generado automaticamente: no editar a mano.\n\
         //! El orden de los miembros de cada interfaz y espacio de nombres que tiene el navegador, sacado\n\
         //! de los IDL de las normas (DOM, HTML, Fetch, CSSOM y las demas, como las publica\n\
         //! `interfaces/` de web-platform-tests). Solo nombres y su orden. Se rehace con\n\
         //! `SILLAR_WPT_DIR=<web-platform-tests> SILLAR_IDL_TABLA=<este archivo> cargo test -p sillar-webapi --test webidl`.\n\n\
         /// Una linea por interfaz, ordenadas por nombre: el nombre, la que hereda (`-` si ninguna) y\n\
         /// sus miembros en el orden del IDL.\n\
         pub(crate) const TABLE: &str = \"\\\n{}\";\n",
        lines.join("\n")
    )
}

/// Separa el informe (un JSON) en desviaciones, lo que sobra, lo que hay y las filas de la tabla.
fn parts(w: &mut Window, report: &str) -> [Vec<String>; 4] {
    let lists = js(
        w,
        &format!(
            "(r => [r.deviations, r.extras, r.present, r.table.map(t => t.join('\\t'))].map(l => l.join('\\n')).join('\\n\\n'))(JSON.parse({}))",
            literal(report)
        ),
    );
    let mut blocks = lists.split("\n\n").map(|b| b.lines().map(str::to_string).collect());
    std::array::from_fn(|_| blocks.next().unwrap_or_default())
}

#[test]
fn las_interfaces_son_como_dicen_sus_idl() {
    let Ok(root) = std::env::var("SILLAR_WPT_DIR") else {
        let _ = std::io::stderr().write_all(b"OMITIDA las_interfaces_son_como_dicen_sus_idl: sin SILLAR_WPT_DIR\n");
        return;
    };
    let mut language = sillar_js::Runtime::new(sillar_js::Limits::default());
    let names = language.eval("Object.getOwnPropertyNames(globalThis).join()", "names.js").expect("nombres del lenguaje");
    let names = language.value_to_string(names).expect("texto");
    let args = format!("{}, {}.split(',')", literal(&idl(Path::new(&root))), literal(&names));
    let shared = Rc::new(Shared { seed: std::cell::Cell::new(0x9e3779b97f4a7c15), ..Default::default() });
    shared.canvas.set(true);
    shared.service_workers.set(true);
    shared.audio_sink.set(true);
    let opts = WindowOptions { url: "https://example.test/".into(), ..Default::default() };
    let (mut w, _) = window_with_shared("<!DOCTYPE html><html><head></head><body></body></html>", opts, shared);
    let report = js(&mut w, &format!("({CHECK})({args}, 'Window')"));
    let [mut deviations, extras, present, rows] = parts(&mut w, &report);
    let mut present: BTreeSet<String> = present.into_iter().collect();
    for (scope, kind) in [("DedicatedWorker", Thread::Dedicated), ("SharedWorker", Thread::Shared), ("ServiceWorker", Thread::Service)] {
        let report = in_thread(kind, "", &format!("({CHECK})({args}, '{scope}')"));
        let [there, _, here, _] = parts(&mut w, &report);
        // De los workers, de momento, solo el orden.
        deviations.extend(there.into_iter().filter(|d| d.contains(": orden: ")).map(|d| format!("{scope}: {d}")));
        present.extend(here);
    }
    let rows: BTreeMap<String, (String, String)> = rows
        .iter()
        .filter_map(|r| {
            let mut f = r.split('\t');
            Some((f.next()?.to_string(), (f.next()?.to_string(), f.next().unwrap_or_default().to_string())))
        })
        .collect();
    if let Ok(out) = std::env::var("SILLAR_IDL_TABLA") {
        std::fs::write(out, table(&rows, &present)).expect("tabla");
    }
    deviations.retain(|d| !ON_PURPOSE.iter().any(|(start, _)| d.starts_with(start)));
    let disorder = deviations.iter().filter(|d| d.contains("orden: ")).count();
    let text = format!(
        "{} interfaces y espacios de nombres, {} desviaciones ({disorder} de orden), {} nombres que no salen en los IDL\n\n{}\n\nFUERA DE LOS IDL\n{}\n",
        present.len(),
        deviations.len(),
        extras.len(),
        deviations.join("\n"),
        extras.join("\n")
    );
    if let Ok(out) = std::env::var("SILLAR_IDL_INFORME") {
        std::fs::write(out, &text).expect("informe");
    }
    assert!(present.len() > 400, "{text}");
    assert_eq!(disorder, 0, "{text}");
    // Sin ninguna permitida, `<=` seria `==` (y clippy lo dice).
    assert!(deviations.len() == MAX_DEVIATIONS && extras.len() <= MAX_EXTRAS, "{text}");
}
