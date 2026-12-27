//! `cargo x api`: interfaz publica de cada crate en `api/<crate>.txt`.
//!
//! Analizador propio y tolerante (sin `syn`): recorre los modulos desde `src/lib.rs`, separa los items
//! de primer nivel y anota los `pub` alcanzables desde la raiz (por modulos `pub` o por `pub use`):
//! firmas de funciones, tipos con sus campos publicos y variantes, rasgos con sus items, constantes,
//! alias, macros exportadas, reexportaciones y los `impl` de los tipos exportados. Las invocaciones de
//! macros de primer nivel (`wire_enum! { pub enum ... }`) se leen como si su cuerpo fuera codigo.
//! El listado es el de Windows, el sistema que se publica, se genere donde se genere: lo que su `cfg`
//! deja fuera no se lee. Los alias (`use x as y`) se resuelven siempre; las cadenas de `pub use`, los `*`
//! anidados y los `pub mod` que arrastra un `*` se siguen cuando pasan por un modulo partido por sistema:
//! el que tiene un hijo declarado con un `cfg` como `windows`, y esos hijos con los suyos.
//! Busca precision razonable, no perfeccion: lo que no entiende lo ignora sin fallar.

use crate::rust;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

pub const CARPETA: &str = "api";

/// Un item de primer nivel: atributos, cabecera (antes del cuerpo) y cuerpo entre llaves.
#[derive(Debug, Clone)]
struct Item {
    attrs: Vec<String>,
    cabecera: String,
    cuerpo: Option<String>,
    /// Cuerpo sin limpiar (para `#[path]` y similares no hace falta; se guarda para submodulos en linea).
    cuerpo_crudo: Option<String>,
}

/// Parte un bloque de codigo limpio (sin comentarios ni cadenas) en items de primer nivel.
fn partir(codigo: &str, crudo: &str) -> Vec<Item> {
    let b = codigo.as_bytes();
    let mut out = Vec::new();
    let mut attrs = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() || c == b';' {
            i += 1;
            continue;
        }
        if c == b'#' {
            // Atributo: `#[...]` o `#![...]`.
            let ini = i;
            let mut j = i + 1;
            if b.get(j) == Some(&b'!') {
                j += 1;
            }
            if b.get(j) != Some(&b'[') {
                i += 1;
                continue;
            }
            let fin = cierre(b, j, b'[', b']').unwrap_or(b.len() - 1);
            if b[ini + 1] != b'!' {
                attrs.push(crudo.get(ini..=fin).unwrap_or("").to_string());
            }
            i = fin + 1;
            continue;
        }
        // Cabecera hasta `;` o `{` fuera de parentesis y corchetes.
        let ini = i;
        let mut prof = 0i32;
        let mut j = i;
        let mut cuerpo = None;
        while j < b.len() {
            match b[j] {
                b'(' | b'[' => prof += 1,
                b')' | b']' => prof -= 1,
                b';' if prof <= 0 => break,
                b'{' if prof <= 0 => {
                    let fin = cierre(b, j, b'{', b'}').unwrap_or(b.len() - 1);
                    // Las llaves de `use a::{b, c};` no son un cuerpo.
                    if sin_visibilidad(&codigo[ini..j]).starts_with("use ") {
                        j = fin + 1;
                        continue;
                    }
                    cuerpo = Some((j + 1, fin));
                    break;
                }
                _ => {}
            }
            j += 1;
        }
        let cabecera = codigo[ini..j.min(b.len())].to_string();
        let (cuerpo_t, cuerpo_c, fin) = match cuerpo {
            Some((a, f)) => (Some(codigo[a..f].to_string()), Some(crudo.get(a..f).unwrap_or("").to_string()), f + 1),
            None => (None, None, j + 1),
        };
        out.push(Item { attrs: std::mem::take(&mut attrs), cabecera, cuerpo: cuerpo_t, cuerpo_crudo: cuerpo_c });
        i = fin;
    }
    out
}

/// Posicion del cierre que corresponde a la apertura en `i`.
fn cierre(b: &[u8], i: usize, abre: u8, cierra: u8) -> Option<usize> {
    let mut prof = 0i32;
    for (k, &c) in b.iter().enumerate().skip(i) {
        if c == abre {
            prof += 1;
        } else if c == cierra {
            prof -= 1;
            if prof == 0 {
                return Some(k);
            }
        }
    }
    None
}

/// Espacios normalizados y sin comas finales, para que el formato no cambie la interfaz.
pub fn normalizar(s: &str) -> String {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut t = t.replace("\" \"", "\"\"");
    for (a, b) in [
        ("( ", "("),
        (" )", ")"),
        ("[ ", "["),
        (" ]", "]"),
        ("< ", "<"),
        (" >", ">"),
        (" ,", ","),
        (",)", ")"),
        (",]", "]"),
        (",>", ">"),
        (", }", " }"),
        (",}", "}"),
        (" :", ":"),
    ] {
        while t.contains(a) {
            t = t.replace(a, b);
        }
    }
    t.replace(" ::", "::").trim().to_string()
}

/// Separa por comas de primer nivel (para campos y variantes).
fn partir_comas(s: &str) -> Vec<String> {
    cortes(s).into_iter().map(|r| normalizar(&quitar_attrs(&s[r]))).filter(|x| !x.is_empty()).collect()
}

/// Posiciones de los trozos separados por comas de primer nivel.
fn cortes(s: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    // Parentesis, corchetes y llaves por un lado y genericos por otro: un `>` suelto en una
    // expresion no puede cerrar un parentesis.
    let (mut prof, mut generico) = (0i32, 0i32);
    let mut ini = 0;
    let cs: Vec<(usize, char)> = s.char_indices().collect();
    let en = |k: usize| cs.get(k).map_or(' ', |x| x.1);
    let mut k = 0;
    while k < cs.len() {
        let (pos, c) = cs[k];
        // Un desplazamiento (` << `, ` >> `) va entre espacios; los `>>` de `Vec<Vec<u8>>`, no.
        if (c == '<' || c == '>') && en(k + 1) == c && k > 0 && en(k - 1) == ' ' && en(k + 2) == ' ' {
            k += 2;
            continue;
        }
        // `->` y `=>` no cierran genericos.
        let flecha = c == '>' && k > 0 && (en(k - 1) == '-' || en(k - 1) == '=');
        match c {
            '(' | '[' | '{' => prof += 1,
            ')' | ']' | '}' => prof -= 1,
            '<' => generico += 1,
            '>' if !flecha && generico > 0 => generico -= 1,
            ',' if prof <= 0 && generico <= 0 => {
                out.push(ini..pos);
                ini = pos + 1;
            }
            _ => {}
        }
        k += 1;
    }
    out.push(ini..s.len());
    out
}

/// Campos o variantes de un cuerpo cuyo `cfg` se cumple en `sistema`. `crudo` tiene las mismas
/// posiciones que `cuerpo` y conserva las cadenas de los atributos.
fn partes_activas(cuerpo: &str, crudo: &str, sistema: Sistema) -> Vec<String> {
    let b = cuerpo.as_bytes();
    let mut out = Vec::new();
    for r in cortes(cuerpo) {
        let mut i = r.start;
        let mut attrs = Vec::new();
        loop {
            while i < r.end && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if !cuerpo[i..r.end].starts_with("#[") {
                break;
            }
            let Some(fin) = cierre(b, i + 1, b'[', b']') else { break };
            attrs.push(crudo.get(i..=fin).unwrap_or(""));
            i = fin + 1;
        }
        let parte = normalizar(&quitar_attrs(&cuerpo[r]));
        if !parte.is_empty() && activo(&attrs, sistema) {
            out.push(parte);
        }
    }
    out
}

/// El sistema para el que se leen los `cfg`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Sistema {
    #[default]
    Windows,
    Linux,
}

impl Sistema {
    fn otro(self) -> Sistema {
        match self {
            Sistema::Windows => Sistema::Linux,
            Sistema::Linux => Sistema::Windows,
        }
    }
}

/// Valor de un predicado de `cfg`; `None` si no depende solo del sistema (`feature`, arquitectura...).
fn valor_cfg(predicado: &str, sistema: Sistema) -> Option<bool> {
    let p = predicado.trim();
    let windows = sistema == Sistema::Windows;
    if let Some((funcion, resto)) = p.split_once('(') {
        let v: Vec<Option<bool>> = partir_comas(resto.strip_suffix(')')?).iter().map(|x| valor_cfg(x, sistema)).collect();
        return match funcion.trim() {
            "not" => v.first().copied().flatten().map(|b| !b),
            "all" if v.contains(&Some(false)) => Some(false),
            "all" => v.iter().all(|x| *x == Some(true)).then_some(true),
            "any" if v.contains(&Some(true)) => Some(true),
            "any" => v.iter().all(|x| *x == Some(false)).then_some(false),
            _ => None,
        };
    }
    if let Some((clave, valor)) = p.split_once('=') {
        let valor = valor.trim().trim_matches('"');
        return match clave.trim() {
            "target_os" => Some(valor == if windows { "windows" } else { "linux" }),
            "target_family" => Some(valor == if windows { "windows" } else { "unix" }),
            _ => None,
        };
    }
    match p {
        "windows" => Some(windows),
        "unix" => Some(!windows),
        "test" => Some(false),
        _ => None,
    }
}

/// Si ningun `#[cfg(...)]` de `attrs` deja el elemento fuera de `sistema`. Ante la duda, dentro.
fn activo<S: AsRef<str>>(attrs: &[S], sistema: Sistema) -> bool {
    !attrs.iter().any(|a| {
        let predicado = a
            .as_ref()
            .strip_prefix("#[")
            .and_then(|r| r.trim_start().strip_prefix("cfg"))
            .and_then(|r| r.trim_start().strip_prefix('('))
            .and_then(|r| r.trim_end().strip_suffix(']'))
            .and_then(|r| r.trim_end().strip_suffix(')'));
        predicado.is_some_and(|p| valor_cfg(p, sistema) == Some(false))
    })
}

fn quitar_attrs(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'#' && b.get(i + 1) == Some(&b'[') {
            i = cierre(b, i + 1, b'[', b']').map_or(b.len(), |f| f + 1);
            continue;
        }
        out.push(b[i] as char);
        i += 1;
    }
    out
}

/// Visibilidad: `Some(true)` si es `pub` sin restricciones, `Some(false)` si es `pub(...)`, `None` si privada.
fn publico(cab: &str) -> Option<bool> {
    let t = cab.trim_start();
    let r = t.strip_prefix("pub")?;
    if r.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
        return None;
    }
    Some(!r.trim_start().starts_with('('))
}

fn sin_visibilidad(cab: &str) -> String {
    let t = cab.trim_start();
    let Some(r) = t.strip_prefix("pub") else { return t.to_string() };
    let r = r.trim_start();
    if r.starts_with('(') {
        let b = r.as_bytes();
        let fin = cierre(b, 0, b'(', b')').unwrap_or(0);
        return r[fin + 1..].trim_start().to_string();
    }
    r.to_string()
}

/// Palabra clave del item (`fn`, `struct`...) y nombre.
fn clase(cab: &str) -> Option<(&'static str, String)> {
    let t = sin_visibilidad(cab);
    let palabras: Vec<&str> =
        t.split(|c: char| c.is_whitespace() || c == '<' || c == '(' || c == ':' || c == '=' || c == '{').filter(|s| !s.is_empty()).collect();
    for (k, p) in palabras.iter().enumerate() {
        let clave: &'static str = match *p {
            "fn" => "fn",
            "struct" => "struct",
            "enum" => "enum",
            "union" => "union",
            "trait" => "trait",
            "type" => "type",
            "const" if palabras.get(k + 1) != Some(&"fn") && palabras.get(k + 1) != Some(&"unsafe") => "const",
            "static" => "static",
            "mod" => "mod",
            "use" => "use",
            "impl" => return Some(("impl", String::new())),
            "macro_rules!" => "macro",
            "unsafe" | "async" | "extern" | "const" | "default" | "auto" => continue,
            _ if p.starts_with('"') => continue,
            x if x.ends_with('!') => return Some(("invocacion", x.trim_end_matches('!').to_string())),
            _ => return None,
        };
        let nombre = palabras.get(k + 1).map(|n| n.trim_end_matches('!').to_string()).unwrap_or_default();
        return Some((clave, nombre));
    }
    None
}

fn tiene_attr(item: &Item, f: impl Fn(&str) -> bool) -> bool {
    item.attrs.iter().any(|a| f(&a.split_whitespace().collect::<String>()))
}

/// La firma de una estructura de tupla sin los campos que no son `pub`: no salen del crate.
fn sin_campos_privados(firma: &str) -> String {
    let mut genericos = 0i32;
    let abre = firma.char_indices().find(|&(i, c)| {
        match c {
            '<' => genericos += 1,
            '>' if !firma[..i].ends_with('-') => genericos -= 1,
            _ => {}
        }
        c == '(' && genericos == 0
    });
    match (abre, firma.rfind(')')) {
        (Some((i, _)), Some(j)) if i < j => {
            let campos: Vec<String> = partir_comas(&firma[i + 1..j]).into_iter().filter(|c| publico(c) == Some(true)).collect();
            format!("{}({}){}", &firma[..i], campos.join(", "), &firma[j + 1..])
        }
        _ => firma.to_string(),
    }
}

fn es_oculto(item: &Item) -> bool {
    tiene_attr(item, |a| a == "#[doc(hidden)]")
}

fn es_de_prueba(item: &Item) -> bool {
    tiene_attr(item, |a| a.starts_with("#[cfg(test") || a == "#[test]" || a.starts_with("#[cfg(all(test"))
}

/// Ruta y nombre local de lo que trae un `use`.
type Uso = (Vec<String>, String);

#[derive(Debug, Default)]
struct Modulo {
    /// Alcanzable desde la raiz solo por modulos `pub`.
    publico: bool,
    /// Declarado `pub mod`, aunque su padre no lo sea.
    declarado_pub: bool,
    /// El o un antecesor se declara con un `cfg` que solo cumple este sistema.
    de_sistema: bool,
    /// Items publicos: nombre -> lineas de su firma.
    items: BTreeMap<String, Vec<String>>,
    /// `pub use`: (ruta, nombre o `*`).
    usos: Vec<Uso>,
    /// El resto de los `use`: no salen en el listado, pero dan los alias (`use windows as os`).
    importados: Vec<Uso>,
    hijos: BTreeSet<String>,
}

#[derive(Debug, Default)]
struct Crate {
    modulos: BTreeMap<String, Modulo>,
    /// (nombre del tipo, cabecera del impl, metodos publicos)
    impls: Vec<(String, String, Vec<String>)>,
    /// Solo lo que se ve: ni lo que lleva `#[doc(hidden)]` ni campos privados.
    sin_ocultos: bool,
    sistema: Sistema,
}

impl Crate {
    fn de_sistema(&self, ruta: &str) -> bool {
        self.modulos.get(ruta).is_some_and(|m| m.de_sistema)
    }

    /// Un modulo partido por sistema (tiene hijos de un sistema) o una de sus partes.
    fn partido(&self, ruta: &str) -> bool {
        self.de_sistema(ruta) || self.modulos.get(ruta).is_some_and(|m| m.hijos.iter().any(|h| self.de_sistema(&unir(ruta, h))))
    }
}

fn unir(base: &str, nombre: &str) -> String {
    if base.is_empty() { nombre.to_string() } else { format!("{base}::{nombre}") }
}

/// Archivo de un submodulo declarado en `archivo`.
fn archivo_de_mod(archivo: &Path, nombre: &str, item: &Item) -> Option<PathBuf> {
    for a in &item.attrs {
        let a2: String = a.split_whitespace().collect();
        if let Some(r) = a2.strip_prefix("#[path=\"") {
            let ruta = r.trim_end_matches("\"]");
            return Some(archivo.parent()?.join(ruta));
        }
    }
    let dir = archivo.parent()?;
    let nombre_archivo = archivo.file_name()?.to_string_lossy();
    let base = if matches!(nombre_archivo.as_ref(), "lib.rs" | "main.rs" | "mod.rs") { dir.to_path_buf() } else { dir.join(archivo.file_stem()?) };
    [base.join(format!("{nombre}.rs")), base.join(nombre).join("mod.rs")].into_iter().find(|p| p.is_file())
}

fn leer_modulo(c: &mut Crate, ruta: &str, publico_mod: bool, codigo: &str, crudo: &str, archivo: &Path, prof: usize) {
    if prof > 32 {
        return;
    }
    c.modulos.entry(ruta.to_string()).or_default().publico = publico_mod;
    for item in partir(codigo, crudo) {
        if es_de_prueba(&item) || !activo(&item.attrs, c.sistema) || (c.sin_ocultos && es_oculto(&item)) {
            continue;
        }
        let Some((clase_, nombre)) = clase(&item.cabecera) else { continue };
        let vis = publico(&item.cabecera);
        let cab = normalizar(&sin_visibilidad(&item.cabecera));
        match clase_ {
            "mod" => {
                let sub = unir(ruta, &nombre);
                let es_pub = publico_mod && vis == Some(true);
                c.modulos.entry(ruta.to_string()).or_default().hijos.insert(nombre.clone());
                let de_sistema = c.de_sistema(ruta) || !activo(&item.attrs, c.sistema.otro());
                let hijo = c.modulos.entry(sub.clone()).or_default();
                hijo.declarado_pub = vis == Some(true);
                hijo.de_sistema = de_sistema;
                match (&item.cuerpo, &item.cuerpo_crudo) {
                    (Some(cu), Some(cc)) => leer_modulo(c, &sub, es_pub, cu, cc, archivo, prof + 1),
                    _ => {
                        if let Some(f) = archivo_de_mod(archivo, &nombre, &item)
                            && let Ok(t) = std::fs::read_to_string(&f)
                        {
                            let limpio = rust::solo_codigo(&t);
                            leer_modulo(c, &sub, es_pub, &limpio, &t, &f, prof + 1);
                        }
                    }
                }
            }
            "invocacion" => {
                // Cuerpo de una macro de primer nivel: se lee como codigo del mismo modulo.
                if let (Some(cu), Some(cc)) = (&item.cuerpo, &item.cuerpo_crudo) {
                    leer_cuerpo_macro(c, ruta, publico_mod, cu, cc, archivo, prof);
                }
            }
            "impl" => {
                let tipo = tipo_de_impl(&cab);
                let mut metodos = Vec::new();
                if !cab.contains(" for ")
                    && let (Some(cu), Some(cc)) = (&item.cuerpo, &item.cuerpo_crudo)
                {
                    for m in partir(cu, cc) {
                        if publico(&m.cabecera) == Some(true) && !es_de_prueba(&m) && activo(&m.attrs, c.sistema) && !(c.sin_ocultos && es_oculto(&m)) {
                            metodos.push(normalizar(&sin_visibilidad(&m.cabecera)));
                        }
                    }
                }
                c.impls.push((tipo, cab, metodos));
            }
            "macro" => {
                if tiene_attr(&item, |a| a.starts_with("#[macro_export")) {
                    c.modulos.entry(String::new()).or_default().items.insert(nombre.clone(), vec![format!("macro {nombre}!")]);
                }
            }
            "use" if vis != Some(true) => {
                let usos = arbol_use(cab.trim_start_matches("use").trim());
                c.modulos.entry(ruta.to_string()).or_default().importados.extend(usos);
            }
            _ if vis != Some(true) => {}
            "use" => {
                let m = c.modulos.entry(ruta.to_string()).or_default();
                for (camino, n) in arbol_use(cab.trim_start_matches("use").trim()) {
                    m.usos.push((camino, n));
                }
                m.items.insert(format!("use {cab}"), vec![cab.clone()]);
            }
            _ => {
                let firma = quitar_inicializador(&cab, clase_);
                let mut lineas = vec![if c.sin_ocultos && clase_ == "struct" { sin_campos_privados(&firma) } else { firma }];
                if let Some(cu) = &item.cuerpo {
                    let cc = item.cuerpo_crudo.as_deref().unwrap_or("");
                    match clase_ {
                        "struct" | "union" => {
                            for campo in partes_activas(cu, cc, c.sistema) {
                                if publico(&campo) == Some(true) {
                                    lineas.push(format!("{nombre}.{}", sin_visibilidad(&campo)));
                                }
                            }
                        }
                        "enum" => {
                            for v in partes_activas(cu, cc, c.sistema) {
                                lineas.push(format!("{nombre}::{v}"));
                            }
                        }
                        "trait" => {
                            for t in partir(cu, cc).into_iter().filter(|t| activo(&t.attrs, c.sistema)) {
                                lineas.push(format!("{nombre}: {}", normalizar(&t.cabecera)));
                            }
                        }
                        _ => {}
                    }
                }
                c.modulos.entry(ruta.to_string()).or_default().items.insert(nombre, lineas);
            }
        }
    }
}

fn leer_cuerpo_macro(c: &mut Crate, ruta: &str, publico_mod: bool, cu: &str, cc: &str, archivo: &Path, prof: usize) {
    // Variantes de `wire_enum!`: `Nombre = 1 { campos }` dentro del enum se ven como texto; basta con
    // leer el cuerpo como items.
    leer_modulo_sin_reiniciar(c, ruta, publico_mod, cu, cc, archivo, prof + 1);
}

fn leer_modulo_sin_reiniciar(c: &mut Crate, ruta: &str, publico_mod: bool, cu: &str, cc: &str, archivo: &Path, prof: usize) {
    let antes = c.modulos.get(ruta).map(|m| m.publico);
    leer_modulo(c, ruta, publico_mod, cu, cc, archivo, prof);
    if let (Some(p), Some(m)) = (antes, c.modulos.get_mut(ruta)) {
        m.publico = p;
    }
}

fn quitar_inicializador(cab: &str, clase_: &str) -> String {
    if matches!(clase_, "const" | "static") { cab.split(" =").next().unwrap_or(cab).trim().to_string() } else { cab.to_string() }
}

/// Nombre del tipo de `impl<..> Tipo<..>` o `impl Rasgo for Tipo<..>`.
fn tipo_de_impl(cab: &str) -> String {
    let t = cab.trim_start_matches("unsafe ").trim_start_matches("impl");
    // Quita los genericos del impl.
    let t = t.trim_start();
    let t = if t.starts_with('<') { cierre(t.as_bytes(), 0, b'<', b'>').map_or(t, |f| &t[f + 1..]) } else { t };
    let tras_for = t.split(" for ").last().unwrap_or(t);
    let tipo = tras_for.trim().trim_start_matches('&').trim_start_matches("mut ").trim_start_matches("dyn ");
    let ultimo: String = tipo.split('<').next().unwrap_or("").split(" where").next().unwrap_or("").to_string();
    ultimo.rsplit("::").next().unwrap_or("").trim().to_string()
}

/// `a::b::{c, d as e, f::*}` -> [(["a","b"], "c"), (["a","b"], "e"), (["a","b","f"], "*")]
fn arbol_use(s: &str) -> Vec<(Vec<String>, String)> {
    let s = s.trim().trim_end_matches(';');
    if let Some(i) = s.find('{') {
        let base: Vec<String> = s[..i].trim_end_matches("::").split("::").filter(|x| !x.is_empty()).map(|x| x.trim().to_string()).collect();
        let fin = cierre(s.as_bytes(), i, b'{', b'}').unwrap_or(s.len() - 1);
        let mut out = Vec::new();
        for parte in partir_comas(&s[i + 1..fin]) {
            for (mut c, n) in arbol_use(&parte) {
                let mut camino = base.clone();
                camino.append(&mut c);
                out.push((camino, n));
            }
        }
        return out;
    }
    let (camino, alias) = match s.split_once(" as ") {
        Some((c, a)) => (c, Some(a.trim())),
        None => (s, None),
    };
    let mut partes: Vec<String> = camino.split("::").map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
    let Some(ultimo) = partes.pop() else { return Vec::new() };
    if ultimo == "self" {
        let n = partes.last().cloned().unwrap_or_default();
        return vec![(partes, alias.unwrap_or(&n).to_string())];
    }
    let nombre = if ultimo == "*" { "*".to_string() } else { alias.map(str::to_string).unwrap_or(ultimo.clone()) };
    // El nombre local puede diferir del original: se guarda el original al final del camino.
    let mut c = partes;
    if ultimo != "*" {
        c.push(ultimo);
    }
    vec![(c, nombre)]
}

/// Pares (modulo, nombre) ya buscados: cortan los ciclos de `use`.
type Vistos = BTreeSet<(String, String)>;

/// Lo que un nombre significa en un modulo. Puede ser a la vez un item y un modulo.
#[derive(Debug, Default)]
struct Destino {
    /// (modulo donde se define, nombre)
    item: Option<(String, String)>,
    modulo: Option<String>,
    /// Se llego a traves de otro `use`, no esta definido donde apunta la ruta.
    encadenado: bool,
}

/// Busca `nombre` en el modulo `donde`: lo que define, lo que importa con ese nombre y lo que traen sus `*`.
fn buscar(c: &Crate, donde: &str, nombre: &str, vistos: &mut Vistos) -> Destino {
    let mut d = Destino::default();
    let Some(m) = c.modulos.get(donde) else { return d };
    if !vistos.insert((donde.to_string(), nombre.to_string())) {
        return d;
    }
    if m.items.contains_key(nombre) {
        d.item = Some((donde.to_string(), nombre.to_string()));
    }
    if m.hijos.contains(nombre) {
        d.modulo = Some(unir(donde, nombre));
    }
    if d.item.is_some() || d.modulo.is_some() {
        return d;
    }
    let todos = || m.usos.iter().chain(&m.importados);
    for (camino, _) in todos().filter(|(_, n)| n == nombre) {
        let d = destino(c, donde, camino, vistos);
        if d.item.is_some() || d.modulo.is_some() {
            return Destino { encadenado: true, ..d };
        }
    }
    for (camino, _) in todos().filter(|(_, n)| n == "*") {
        if let Some(origen) = modulo_de(c, donde, camino, vistos) {
            let d = buscar(c, &origen, nombre, vistos);
            if d.item.is_some() || d.modulo.is_some() {
                return Destino { encadenado: true, ..d };
            }
        }
    }
    d
}

/// A que lleva la ruta de un `use` (sin `*`) escrito en el modulo `desde`.
fn destino(c: &Crate, desde: &str, camino: &[String], vistos: &mut Vistos) -> Destino {
    let Some((ultimo, padre)) = camino.split_last() else { return Destino::default() };
    let padre = if padre.is_empty() { Some(desde.to_string()) } else { modulo_de(c, desde, padre, vistos) };
    padre.map(|p| buscar(c, &p, ultimo, vistos)).unwrap_or_default()
}

/// Modulo que nombra `camino` desde el modulo `desde`; `None` si es de otro crate.
fn modulo_de(c: &Crate, desde: &str, camino: &[String], vistos: &mut Vistos) -> Option<String> {
    let mut actual: Vec<&str> = desde.split("::").filter(|x| !x.is_empty()).collect();
    let mut it = camino.iter().map(String::as_str).peekable();
    let mut relativo = false;
    match it.peek().copied()? {
        "crate" => {
            actual.clear();
            it.next();
        }
        "self" => {
            it.next();
        }
        "super" => {
            while it.next_if_eq(&"super").is_some() {
                actual.pop();
            }
        }
        _ => relativo = true,
    }
    let mut actual = actual.join("::");
    for s in it {
        actual = match buscar(c, &actual, s, vistos).modulo {
            Some(m) => m,
            // En la raiz tambien se puede nombrar un modulo hijo de la raiz.
            None if relativo && c.modulos.get("")?.hijos.contains(s) => s.to_string(),
            None => return None,
        };
        relativo = false;
    }
    Some(actual)
}

/// Lo que se ve desde fuera, mientras se recorren las reexportaciones.
struct Salida<'a> {
    c: &'a Crate,
    lineas: BTreeSet<String>,
    tipos: BTreeSet<String>,
    /// (modulo donde se define, modulo publico donde se expone) ya recorridos.
    expuestos: Vistos,
}

impl Salida<'_> {
    fn anotar(&mut self, ruta: &str, nombre: &str, lineas: &[String]) {
        let pre = if ruta.is_empty() { String::new() } else { format!("{ruta}: ") };
        self.lineas.extend(lineas.iter().map(|l| format!("{pre}{l}")));
        self.tipos.insert(nombre.to_string());
    }

    /// Sigue los `pub use` del modulo `desde`, cuyo contenido se ve en el modulo publico `donde`.
    /// `anidada`: `desde` no es el publico, se llego a el por un `*`.
    fn reexportaciones(&mut self, desde: &str, donde: &str, anidada: bool) {
        let c = self.c;
        let Some(m) = c.modulos.get(desde) else { return };
        let partido = c.partido(desde);
        for (camino, nombre) in &m.usos {
            let mut vistos = Vistos::new();
            if nombre == "*" {
                if let Some(origen) = modulo_de(c, desde, camino, &mut vistos) {
                    let seguir = partido || c.de_sistema(&origen);
                    self.glob(&origen, donde, !anidada || seguir, seguir);
                }
                continue;
            }
            let d = destino(c, desde, camino, &mut vistos);
            let directo = !anidada && !d.encadenado;
            if let Some((r, n)) = d.item
                && (directo || partido || c.de_sistema(&r))
                && let Some(l) = c.modulos.get(&r).and_then(|m| m.items.get(&n))
            {
                self.anotar(&r, &n, l);
            }
            // Un modulo entero; si ya es publico, sale por su propia ruta.
            let Some(sub) = d.modulo else { continue };
            let Some(ms) = c.modulos.get(&sub).filter(|ms| !ms.publico) else { continue };
            if partido || ms.de_sistema {
                self.modulo(&sub, &unir(donde, nombre));
            } else if directo {
                for (n, l) in &ms.items {
                    self.anotar(&sub, n, l);
                }
            }
        }
    }

    /// `pub use origen::*` en `donde`. Los items salen con el modulo que los define; los `pub mod` que
    /// arrastra (`con_modulos`), con la ruta por la que se ven.
    fn glob(&mut self, origen: &str, donde: &str, con_items: bool, con_modulos: bool) {
        let c = self.c;
        let Some(m) = c.modulos.get(origen) else { return };
        if !self.expuestos.insert((origen.to_string(), donde.to_string())) {
            return;
        }
        if con_items {
            for (n, l) in &m.items {
                self.anotar(origen, n, l);
            }
        }
        self.reexportaciones(origen, donde, true);
        if con_modulos && !m.publico {
            for h in &m.hijos {
                let sub = unir(origen, h);
                let tapado = c.modulos.get(donde).is_some_and(|d| d.hijos.contains(h));
                if !tapado && c.modulos.get(&sub).is_some_and(|m| m.declarado_pub) {
                    self.modulo(&sub, &unir(donde, h));
                }
            }
        }
    }

    /// Un modulo privado por su sitio pero publico por reexportacion: se ve como `ruta`.
    fn modulo(&mut self, origen: &str, ruta: &str) {
        let c = self.c;
        let Some(m) = c.modulos.get(origen) else { return };
        if !self.expuestos.insert((origen.to_string(), ruta.to_string())) || ruta.split("::").count() > 32 {
            return;
        }
        self.lineas.insert(format!("mod {ruta}"));
        for (n, l) in &m.items {
            self.anotar(ruta, n, l);
        }
        self.reexportaciones(origen, ruta, false);
        for h in &m.hijos {
            let sub = unir(origen, h);
            if c.modulos.get(&sub).is_some_and(|m| m.declarado_pub) {
                self.modulo(&sub, &unir(ruta, h));
            }
        }
    }
}

/// Interfaz publica de un crate en Windows, o `None` si no tiene biblioteca.
pub fn interfaz(dir_crate: &Path) -> Option<Vec<String>> {
    interfaz_de(dir_crate, false, Sistema::Windows)
}

/// Lo que se ve desde fuera en cualquiera de los dos sistemas: sin lo marcado `#[doc(hidden)]` ni campos
/// privados. Es para comprobar lo que no debe asomar, asi que tambien mira lo que solo compila en Linux.
pub fn interfaz_visible(dir_crate: &Path) -> Option<Vec<String>> {
    let mut out: BTreeSet<String> = interfaz_de(dir_crate, true, Sistema::Windows)?.into_iter().collect();
    out.extend(interfaz_de(dir_crate, true, Sistema::Linux)?);
    Some(out.into_iter().collect())
}

fn interfaz_de(dir_crate: &Path, sin_ocultos: bool, sistema: Sistema) -> Option<Vec<String>> {
    let lib = dir_crate.join("src").join("lib.rs");
    let t = std::fs::read_to_string(&lib).ok()?;
    let mut c = Crate { sin_ocultos, sistema, ..Crate::default() };
    leer_modulo(&mut c, "", true, &rust::solo_codigo(&t), &t, &lib, 0);
    let mut s = Salida { c: &c, lineas: BTreeSet::new(), tipos: BTreeSet::new(), expuestos: Vistos::new() };
    for (ruta, m) in &c.modulos {
        if !m.publico {
            continue;
        }
        if !ruta.is_empty() {
            s.lineas.insert(format!("mod {ruta}"));
        }
        for (n, l) in &m.items {
            s.anotar(ruta, n, l);
        }
        // Reexportaciones desde modulos privados (o desde otros publicos con otro nombre).
        s.reexportaciones(ruta, ruta, false);
    }
    for (tipo, cab, metodos) in &c.impls {
        if !s.tipos.contains(tipo) {
            continue;
        }
        s.lineas.insert(cab.clone());
        for m in metodos {
            s.lineas.insert(format!("{tipo}:: {m}"));
        }
    }
    Some(s.lineas.into_iter().collect())
}

pub fn archivo_de(raiz: &Path, nombre_crate: &str) -> PathBuf {
    raiz.join(CARPETA).join(format!("{nombre_crate}.txt"))
}

pub fn texto(nombre_crate: &str, lineas: &[String]) -> String {
    let mut s = format!("# Interfaz publica de {nombre_crate} (`cargo x api`). Cambiarla es un cambio de contrato: lo revisa el coordinador.\n");
    for l in lineas {
        s.push_str(l);
        s.push('\n');
    }
    s
}

/// Interfaz de cada crate con biblioteca del workspace, en paralelo.
pub fn todas(raiz: &Path, g: &crate::grafo::Grafo) -> Vec<(String, Vec<String>)> {
    let crates: Vec<&crate::grafo::Crate> = g.crates.values().collect();
    crate::archivos::en_paralelo(&crates, |c| interfaz(&raiz.join(&c.dir)).map(|a| (c.nombre.clone(), a))).into_iter().flatten().collect()
}

/// `cargo x api`: reescribe `api/<crate>.txt` y quita los de crates que ya no tienen biblioteca.
pub fn escribir(raiz: &Path) -> bool {
    let g = match crate::grafo::Grafo::leer(raiz) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("{e}");
            return false;
        }
    };
    let _ = std::fs::create_dir_all(raiz.join(CARPETA));
    let todas = todas(raiz, &g);
    let nombres: BTreeSet<String> = todas.iter().map(|(n, _)| format!("{n}.txt")).collect();
    for (n, a) in &todas {
        let p = archivo_de(raiz, n);
        let nuevo = texto(n, a);
        if std::fs::read_to_string(&p).ok().as_deref() != Some(nuevo.as_str()) {
            eprintln!("api/{n}.txt: {} lineas", a.len());
            if let Err(e) = std::fs::write(&p, nuevo) {
                eprintln!("{}: {e}", p.display());
                return false;
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(raiz.join(CARPETA)) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.ends_with(".txt") && !nombres.contains(&n) {
                eprintln!("api/{n}: el crate ya no tiene biblioteca; se borra");
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    true
}

/// Para `comprobar`: interfaces que no coinciden con lo guardado.
pub fn comprobar(raiz: &Path, g: &crate::grafo::Grafo) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (n, a) in todas(raiz, g) {
        let p = archivo_de(raiz, &n);
        let Ok(guardado) = std::fs::read_to_string(&p) else {
            out.push((format!("{CARPETA}/{n}.txt"), "falta: `cargo x api` lo crea".to_string()));
            continue;
        };
        let (quitadas, anadidas) = diferencias(&guardado, &a);
        if quitadas.is_empty() && anadidas.is_empty() {
            continue;
        }
        let mut m = format!("la interfaz publica de {n} cambio sin actualizar el archivo (`cargo x api`; el cambio lo revisa el coordinador):");
        for q in quitadas.iter().take(5) {
            m.push_str(&format!("\n      - {q}"));
        }
        for a in anadidas.iter().take(5) {
            m.push_str(&format!("\n      + {a}"));
        }
        if quitadas.len() + anadidas.len() > 10 {
            m.push_str(&format!("\n      ... {} cambios en total", quitadas.len() + anadidas.len()));
        }
        out.push((format!("{CARPETA}/{n}.txt"), m));
    }
    out
}

/// Diferencias entre la interfaz guardada y la actual: (quitadas, anadidas).
pub fn diferencias(guardado: &str, actual: &[String]) -> (Vec<String>, Vec<String>) {
    let g: BTreeSet<&str> = guardado.lines().filter(|l| !l.starts_with('#') && !l.is_empty()).collect();
    let a: BTreeSet<&str> = actual.iter().map(String::as_str).collect();
    (g.difference(&a).map(|s| s.to_string()).collect(), a.difference(&g).map(|s| s.to_string()).collect())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn crate_de_prueba(nombre: &str, archivos: &[(&str, &str)]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sillar-api-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for (r, t) in archivos {
            let p = d.join(r);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
        d
    }

    const LIB: &str = r#"
//! Documentacion.
pub mod publico;
mod privado;
#[cfg(test)]
mod tests;
pub use privado::{Reexportado, otra_fn as renombrada};

/// Doc.
pub fn suma(a: u32,
            b: u32) -> u32 { a + b }
pub(crate) fn interna() {}
fn privada() {}
pub const LIMITE: usize = 4 << 20;
pub struct Punto { pub x: f32, y: f32, pub(crate) z: f32 }
pub struct Envoltura(pub u8);
pub enum Forma { Circulo { r: f32 }, Cuadrado(f32), Nada = 3 }
pub trait Dibujar { fn dibujar(&self) -> u32; const N: usize; }
impl Punto {
    pub fn nuevo() -> Punto { Punto { x: 0.0, y: 0.0, z: 0.0 } }
    fn oculto(&self) {}
}
impl Dibujar for Punto { fn dibujar(&self) -> u32 { 1 } const N: usize = 1; }
impl Privado2 { pub fn no(&self) {} }
struct Privado2;
#[macro_export]
macro_rules! mi_macro { () => {} }
wire_enum! {
    pub enum Mensaje { Hola = 1 { v: u16 }, Adios = 2 {} }
}
"#;

    #[test]
    fn interfaz_de_un_crate() {
        let d = crate_de_prueba(
            "basico",
            &[
                ("src/lib.rs", LIB),
                ("src/publico.rs", "pub fn en_publico() {}\nfn no() {}\npub mod hondo { pub struct Hondo; }\n"),
                ("src/privado/mod.rs", "pub struct Reexportado { pub a: u8 }\npub fn otra_fn() -> u8 { 0 }\npub fn no_reexportada() {}\n"),
                ("src/tests.rs", "pub fn de_prueba() {}\n"),
            ],
        );
        let api = interfaz(&d).unwrap();
        let texto = api.join("\n");
        for esperado in [
            "fn suma(a: u32, b: u32) -> u32",
            "const LIMITE: usize",
            "struct Punto",
            "Punto.x: f32",
            "struct Envoltura(pub u8)",
            "enum Forma",
            "Forma::Circulo { r: f32 }",
            "Forma::Cuadrado(f32)",
            "Forma::Nada = 3",
            "trait Dibujar",
            "Dibujar: fn dibujar(&self) -> u32",
            "impl Punto",
            "Punto:: fn nuevo() -> Punto",
            "impl Dibujar for Punto",
            "macro mi_macro!",
            "enum Mensaje",
            "Mensaje::Hola = 1 { v: u16 }",
            "mod publico",
            "publico: fn en_publico()",
            "mod publico::hondo",
            "publico::hondo: struct Hondo",
            "privado: struct Reexportado",
            "privado: Reexportado.a: u8",
            "privado: fn otra_fn() -> u8",
            "use privado::{Reexportado, otra_fn as renombrada}",
        ] {
            assert!(api.iter().any(|l| l == esperado), "falta `{esperado}` en:\n{texto}");
        }
        for ausente in ["interna", "privada", "Punto.y", "Punto.z", "no_reexportada", "de_prueba", "Privado2", "oculto", "fn no()"] {
            assert!(!texto.contains(ausente), "sobra `{ausente}` en:\n{texto}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn los_campos_tras_genericos_anidados_tambien_cuentan() {
        let campos = "pub a: Vec<Vec<u8>>, pub b: Option<Rc<Vec<(&'static str, Option<Rc<str>>)>>>, c: Option<Box<dyn Fn() -> Vec<u8>>>, pub d: u8, pub e: [u8; 1 << 4], pub f: u8";
        assert_eq!(
            partir_comas(campos),
            [
                "pub a: Vec<Vec<u8>>",
                "pub b: Option<Rc<Vec<(&'static str, Option<Rc<str>>)>>>",
                "c: Option<Box<dyn Fn() -> Vec<u8>>>",
                "pub d: u8",
                // `normalizar` junta el espacio de despues de `<`, tambien en un desplazamiento.
                "pub e: [u8; 1 <<4]",
                "pub f: u8",
            ]
        );
        assert_eq!(partir_comas("A = 1 << 2, B = 8 >> 1, C(Vec<Vec<u8>>), D"), ["A = 1 <<2", "B = 8>> 1", "C(Vec<Vec<u8>>)", "D"]);
    }

    #[test]
    fn formato_no_cambia_la_interfaz() {
        let a = crate_de_prueba("fmt1", &[("src/lib.rs", "pub fn f(a: u32, b: Vec<u8>,) -> Option<u8> { None }\n")]);
        let b = crate_de_prueba("fmt2", &[("src/lib.rs", "pub fn f(\n    a: u32,\n    b: Vec< u8 >,\n) -> Option<u8> {\n    None\n}\n")]);
        assert_eq!(interfaz(&a), interfaz(&b));
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    /// La interfaz de un crate hecho de `archivos`, y la que mira los dos sistemas.
    fn interfaces(nombre: &str, archivos: &[(&str, &str)]) -> (Vec<String>, Vec<String>) {
        let d = crate_de_prueba(nombre, archivos);
        let out = (interfaz(&d).unwrap(), interfaz_visible(&d).unwrap());
        let _ = std::fs::remove_dir_all(&d);
        out
    }

    fn estan(api: &[String], lineas: &[&str]) {
        for l in lineas {
            assert!(api.iter().any(|x| x == l), "falta `{l}` en:\n{}", api.join("\n"));
        }
    }

    fn no_estan(api: &[String], trozos: &[&str]) {
        for t in trozos {
            assert!(!api.iter().any(|x| x.contains(t)), "sobra `{t}` en:\n{}", api.join("\n"));
        }
    }

    /// Un modulo comun con un alias `os` por sistema.
    const COMUN: &str = r#"
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;
"#;

    #[test]
    fn alias_de_modulo() {
        let comun = format!("{COMUN}pub use os::{{Region, nueva as crear}};\n");
        let (api, visible) = interfaces(
            "alias",
            &[
                ("src/lib.rs", "pub mod memoria;\n"),
                ("src/memoria.rs", &comun),
                ("src/memoria/windows.rs", "pub struct Region { pub base: usize }\nimpl Region { pub fn de_windows(&self) {} }\npub fn nueva() -> Region {}\n"),
                ("src/memoria/linux.rs", "pub struct Region { pub fd: i32 }\nimpl Region { pub fn de_linux(&self) {} }\npub fn nueva() -> Region {}\n"),
            ],
        );
        estan(
            &api,
            &[
                "memoria::windows: struct Region",
                "memoria::windows: Region.base: usize",
                "memoria::windows: fn nueva() -> Region",
                "Region:: fn de_windows(&self)",
            ],
        );
        no_estan(&api, &["linux", "fd: i32"]);
        estan(&visible, &["memoria::windows: Region.base: usize", "memoria::linux: Region.fd: i32", "Region:: fn de_linux(&self)"]);
    }

    #[test]
    fn globales_y_cadenas_de_reexportaciones() {
        let (api, visible) = interfaces(
            "cadenas",
            &[
                (
                    "src/lib.rs",
                    "#[cfg(windows)]\nmod compose;\n#[cfg(windows)]\nmod windows;\n#[cfg(windows)]\npub use windows::*;\n#[cfg(target_os = \"linux\")]\nmod linux;\n#[cfg(target_os = \"linux\")]\npub use linux::*;\n",
                ),
                ("src/compose.rs", "mod hondo;\npub use hondo::Fondo;\npub struct Mezcla;\npub struct SinExportar;\n"),
                ("src/compose/hondo.rs", "pub struct Fondo;\n"),
                ("src/windows.rs", "pub use crate::compose::{Fondo, Mezcla};\npub fn abrir() {}\n"),
                ("src/linux.rs", "pub struct Mezcla { pub fd: i32 }\npub fn abrir(fd: i32) {}\n"),
            ],
        );
        estan(&api, &["compose::hondo: struct Fondo", "compose: struct Mezcla", "windows: fn abrir()"]);
        no_estan(&api, &["linux:", "fd: i32", "SinExportar"]);
        estan(&visible, &["compose::hondo: struct Fondo", "linux: fn abrir(fd: i32)", "linux: Mezcla.fd: i32"]);
    }

    #[test]
    fn global_a_traves_de_un_alias() {
        let comun = format!("mod interno;\n{COMUN}pub use os::*;\n");
        let (api, _) = interfaces(
            "global-alias",
            &[
                // El modulo comun es privado: se llega a `os` a traves de dos `*`.
                ("src/lib.rs", "mod captura;\npub use captura::*;\n"),
                ("src/captura.rs", &comun),
                ("src/captura/windows.rs", "pub use super::interno::Camara;\npub fn camaras() {}\n"),
                ("src/captura/linux.rs", "pub fn camaras(v4l: i32) {}\n"),
                ("src/captura/interno.rs", "pub struct Camara;\n"),
            ],
        );
        estan(&api, &["captura::interno: struct Camara", "captura::windows: fn camaras()", "use captura::*"]);
        no_estan(&api, &["v4l"]);
    }

    #[test]
    fn modulos_publicos_dentro_del_modulo_de_un_sistema() {
        let comun = format!("{COMUN}pub use os::{{audio, pruebas as ensayo}};\n");
        let (api, _) = interfaces(
            "path",
            &[
                ("src/lib.rs", "pub mod ventana;\npub mod medios;\n"),
                (
                    "src/ventana.rs",
                    "mod tipos;\npub use tipos::*;\n#[cfg(windows)]\nmod windows;\n#[cfg(windows)]\npub use windows::*;\n#[cfg(target_os = \"linux\")]\nmod linux;\n#[cfg(target_os = \"linux\")]\npub use linux::*;\n",
                ),
                ("src/ventana/windows.rs", "#[path = \"auth.rs\"]\npub mod auth;\n#[path = \"panel.rs\"]\nmod panel;\npub struct Ventana;\n"),
                ("src/ventana/auth.rs", "pub struct Pregunta;\n"),
                ("src/ventana/tipos.rs", "pub mod teclas {\n    pub const ENTRAR: u16 = 13;\n}\n"),
                ("src/ventana/panel.rs", "pub struct Panel;\n"),
                ("src/ventana/linux.rs", "pub mod auth {\n    pub struct Falsa;\n}\n"),
                ("src/medios.rs", &comun),
                ("src/medios/windows.rs", "#[path = \"audio.rs\"]\npub mod audio;\npub mod pruebas {\n    pub fn probar() {}\n}\n"),
                ("src/medios/audio.rs", "pub struct Salida;\n"),
                ("src/medios/linux.rs", "pub mod audio {\n    pub struct Muda;\n}\n"),
            ],
        );
        estan(
            &api,
            &[
                "mod ventana::auth",
                "mod ventana::teclas",
                "ventana::teclas: const ENTRAR: u16",
                "ventana::auth: struct Pregunta",
                "ventana::windows: struct Ventana",
                "mod medios::audio",
                "medios::audio: struct Salida",
                "mod medios::ensayo",
                "medios::ensayo: fn probar()",
            ],
        );
        no_estan(&api, &["Panel", "Falsa", "Muda"]);
    }

    #[test]
    fn dos_modulos_con_el_mismo_nombre_en_cfg_distintos() {
        let (api, visible) = interfaces(
            "mismo-nombre",
            &[
                ("src/lib.rs", "#[cfg(windows)]\npub mod aislado;\n#[cfg(target_os = \"linux\")]\n#[path = \"lanzar_linux.rs\"]\npub mod aislado;\n"),
                ("src/aislado.rs", "pub struct Estado { pub integridad: u32 }\npub fn lanzar() {}\n"),
                ("src/lanzar_linux.rs", "pub struct Estado { pub semillas: bool }\npub fn lanzar(fd: i32) {}\n"),
            ],
        );
        estan(&api, &["mod aislado", "aislado: Estado.integridad: u32", "aislado: fn lanzar()"]);
        no_estan(&api, &["semillas", "fd: i32"]);
        estan(&visible, &["aislado: Estado.integridad: u32", "aislado: Estado.semillas: bool", "aislado: fn lanzar()", "aislado: fn lanzar(fd: i32)"]);
    }

    #[test]
    fn el_cfg_tambien_cuenta_dentro_de_un_item() {
        let (api, visible) = interfaces(
            "cfg-dentro",
            &[(
                "src/lib.rs",
                r#"
pub struct Cosa {
    #[cfg(windows)]
    pub asa: usize,
    /// Doc, con comas.
    #[cfg(target_os = "linux")]
    pub descriptor: i32,
    #[cfg(any(test, feature = "x"))]
    pub quiza: u8,
}
pub enum Fallo {
    #[cfg(not(windows))]
    Senal(i32),
    #[cfg(all(windows, target_arch = "x86_64"))]
    Codigo(u32),
}
pub trait Rasgo {
    #[cfg(unix)]
    fn de_unix(&self);
    fn comun(&self);
}
impl Cosa {
    #[cfg(target_family = "unix")]
    pub fn cerrar(&self) {}
}
#[cfg(all(unix, feature = "x"))]
pub fn solo_unix() {}
"#,
            )],
        );
        estan(&api, &["Cosa.asa: usize", "Cosa.quiza: u8", "Fallo::Codigo(u32)", "Rasgo: fn comun(&self)"]);
        no_estan(&api, &["descriptor", "Senal", "de_unix", "cerrar", "solo_unix"]);
        estan(&visible, &["Cosa.descriptor: i32", "Fallo::Senal(i32)", "Rasgo: fn de_unix(&self)", "Cosa:: fn cerrar(&self)", "fn solo_unix()"]);
    }

    #[test]
    fn predicados_de_cfg() {
        use Sistema::{Linux, Windows};
        for (p, windows, linux) in [
            ("windows", Some(true), Some(false)),
            ("target_os = \"linux\"", Some(false), Some(true)),
            ("not(windows)", Some(false), Some(true)),
            ("any(windows, target_os = \"linux\")", Some(true), Some(true)),
            ("all(windows, feature = \"x\")", None, Some(false)),
            ("any(test, feature = \"x\")", None, None),
            ("debug_assertions", None, None),
        ] {
            assert_eq!((valor_cfg(p, Windows), valor_cfg(p, Linux)), (windows, linux), "{p}");
        }
    }

    #[test]
    fn los_ciclos_de_use_terminan() {
        let (api, _) = interfaces(
            "ciclos",
            &[
                ("src/lib.rs", "#[cfg(windows)]\nmod a;\n#[cfg(windows)]\nmod b;\nuse x as y;\nuse y as x;\npub use a::*;\npub use x::Nada;\n"),
                ("src/a.rs", "pub use crate::b::*;\npub use crate::b::Perdido;\npub struct A;\n"),
                ("src/b.rs", "pub use crate::a::*;\npub use crate::a::Perdido;\npub struct B;\n"),
            ],
        );
        estan(&api, &["a: struct A", "b: struct B"]);
    }

    #[test]
    fn sin_modulo_de_sistema_el_listado_no_cambia() {
        let (api, _) = interfaces(
            "sin-sistema",
            &[
                ("src/lib.rs", "mod a;\nmod b;\npub use a::*;\npub use a::Lejano;\n"),
                ("src/a.rs", "pub use crate::b::Lejano;\npub mod hijo {\n    pub struct Hijo;\n}\npub struct Cerca;\n"),
                ("src/b.rs", "pub struct Lejano;\n"),
            ],
        );
        assert_eq!(api, ["a: struct Cerca", "a: use crate::b::Lejano", "use a::*", "use a::Lejano"]);
    }

    #[test]
    fn diferencias_y_texto() {
        let actual = vec!["fn a()".to_string(), "fn c()".to_string()];
        let guardado = texto("x", &["fn a()".to_string(), "fn b()".to_string()]);
        let (q, n) = diferencias(&guardado, &actual);
        assert_eq!((q, n), (vec!["fn b()".to_string()], vec!["fn c()".to_string()]));
        assert!(diferencias(&texto("x", &actual), &actual).0.is_empty());
    }

    #[test]
    fn sin_biblioteca_no_hay_interfaz() {
        let d = crate_de_prueba("bin", &[("src/main.rs", "fn main() {}\n")]);
        assert!(interfaz(&d).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn crates_reales_tolerados() {
        // Todos los crates del workspace se leen sin panico y el protocolo expone sus mensajes.
        let raiz = crate::proceso::raiz();
        let g = crate::grafo::Grafo::leer(&raiz).unwrap();
        for c in g.crates.values() {
            let _ = interfaz(&raiz.join(&c.dir));
        }
        let p = interfaz(&raiz.join("crates/protocol")).unwrap();
        assert!(p.iter().any(|l| l == "msg: enum ToRenderer"), "{p:?}");
        assert!(p.iter().any(|l| l.starts_with("const PROTOCOL_VERSION")), "{p:?}");
    }
}
