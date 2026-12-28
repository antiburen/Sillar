//! Compose y teclas muertas: las tablas del formato de `Compose(5)` y donde las busca el sistema. Los archivos
//! son dato ajeno: con topes de tamano, de lineas incluidas y de profundidad, sin recursion sin fin. No abre
//! nada: quien lo usa le da el entorno y la lectura de archivos.

use crate::Error;
use crate::keysym::Sym;
use std::collections::BTreeMap;

/// Bytes de un archivo.
pub const MAX_COMPOSE_FILE: usize = 4 << 20;
/// Bytes de todos los leidos para una tabla.
pub const MAX_COMPOSE_TOTAL: usize = 8 << 20;
/// Archivos incluidos unos dentro de otros.
pub const MAX_COMPOSE_DEPTH: usize = 5;
/// Archivos incluidos en total.
pub const MAX_COMPOSE_INCLUDES: usize = 32;
/// Teclas de una secuencia.
pub const MAX_COMPOSE_SEQUENCE: usize = 16;
/// Nodos de la tabla.
pub const MAX_COMPOSE_NODES: usize = 1 << 17;
/// Bytes de lo que escribe una secuencia.
pub const MAX_COMPOSE_RESULT: usize = 256;
/// Donde estan las tablas del sistema si no lo dice `XLOCALEDIR`.
const SYSTEM: &str = "/usr/share/X11/locale";
/// La que sirve cuando la localizacion no tiene una en UTF-8.
const FALLBACK: &str = "en_US.UTF-8";

/// Una variable de entorno.
pub type Env<'a> = dyn Fn(&str) -> Option<String> + 'a;
/// Los bytes de un archivo regular de como mucho [`MAX_COMPOSE_FILE`]; `None` si no los hay.
pub type Read<'a> = dyn FnMut(&str) -> Option<Vec<u8>> + 'a;

#[derive(Debug)]
enum Node {
    Branch(BTreeMap<u32, u32>),
    Leaf(Box<str>),
}

/// Que hace una tecla en una secuencia.
#[derive(Debug, PartialEq, Eq)]
pub enum Step<'a> {
    /// No es de ninguna: se escribe como siempre.
    Pass,
    /// Va a medias: no escribe nada.
    Composing,
    /// La cierra, con lo que escribe.
    Composed(&'a str),
    /// No sigue ninguna: se pierden la secuencia y la tecla.
    Cancelled,
}

/// Una tabla de secuencias.
#[derive(Debug)]
pub struct Compose {
    /// El primero es la raiz.
    nodes: Vec<Node>,
}

struct Load<'a, 'r> {
    table: Compose,
    read: &'a mut Read<'r>,
    /// Lo que sustituye a `%H`, `%S` y `%L`.
    home: Option<String>,
    dir: String,
    system: String,
    bytes: usize,
    includes: usize,
}

fn error(what: &'static str) -> Error {
    Error { line: 0, what }
}

/// Lo que hay entre comillas, con sus escapes, y lo que sigue.
fn quoted(text: &str) -> Option<(String, &str)> {
    let mut chars = text.strip_prefix('"')?.char_indices().peekable();
    let mut out: Vec<u8> = Vec::new();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((String::from_utf8(out).ok()?, &text[i + 2..])),
            '\\' => {
                let (_, e) = chars.next()?;
                let radix = match e {
                    'x' | 'X' => 16,
                    '0'..='7' => 8,
                    'n' => {
                        out.push(b'\n');
                        continue;
                    }
                    other => {
                        out.extend_from_slice(other.encode_utf8(&mut [0; 4]).as_bytes());
                        continue;
                    }
                };
                let (mut value, mut digits) = if radix == 8 { (e.to_digit(8)?, 1) } else { (0, 0) };
                while digits < if radix == 8 { 3 } else { 2 } {
                    let Some(d) = chars.peek().and_then(|&(_, d)| d.to_digit(radix)) else { break };
                    value = value * radix + d;
                    chars.next();
                    digits += 1;
                }
                out.push(u8::try_from(value).ok().filter(|_| digits > 0)?);
            }
            c => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
        if out.len() > MAX_COMPOSE_RESULT {
            return None;
        }
    }
    None
}

/// `<a> <b> : "x" nombre`. `None` en una linea que no se entiende (tambien las que piden modificadores, que no
/// se atienden): se salta.
fn sequence(line: &str) -> Option<(Vec<u32>, String)> {
    let mut rest = line;
    let mut keys = Vec::new();
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix(':') {
            rest = after.trim_start();
            break;
        }
        let (name, after) = rest.strip_prefix('<')?.split_once('>')?;
        let sym = Sym::from_name(name).filter(|&s| s != Sym::NONE && s != Sym::OPAQUE)?;
        if keys.len() >= MAX_COMPOSE_SEQUENCE {
            return None;
        }
        keys.push(sym.0);
        rest = after;
    }
    let result = if rest.starts_with('"') {
        quoted(rest)?.0
    } else {
        let name = rest.split([' ', '\t', '#']).next()?;
        Sym::from_name(name)?.to_char().map(String::from).unwrap_or_default()
    };
    (!keys.is_empty() && !result.chars().any(char::is_control)).then_some((keys, result))
}

impl Compose {
    fn empty() -> Compose {
        Compose { nodes: vec![Node::Branch(BTreeMap::new())] }
    }

    /// La ultima definicion manda, tambien sobre una secuencia que empieza igual.
    fn insert(&mut self, keys: &[u32], result: &str) -> Result<(), Error> {
        let mut at = 0;
        for (i, &key) in keys.iter().enumerate() {
            let last = i + 1 == keys.len();
            let Node::Branch(map) = &self.nodes[at] else { return Err(error("tabla de Compose rota")) };
            let child = map.get(&key).map(|&c| c as usize);
            if !last && let Some(c) = child.filter(|&c| matches!(self.nodes[c], Node::Branch(_))) {
                at = c;
                continue;
            }
            let node = if last { Node::Leaf(result.into()) } else { Node::Branch(BTreeMap::new()) };
            if let Some(c) = child.filter(|&c| last && matches!(self.nodes[c], Node::Leaf(_))) {
                self.nodes[c] = node;
                return Ok(());
            }
            if self.nodes.len() >= MAX_COMPOSE_NODES {
                return Err(error("demasiadas secuencias de Compose"));
            }
            let new = self.nodes.len();
            self.nodes.push(node);
            if let Node::Branch(map) = &mut self.nodes[at] {
                map.insert(key, new as u32);
            }
            at = new;
        }
        Ok(())
    }

    /// Avanza la secuencia `at` (0: ninguna) con `sym`.
    pub(crate) fn feed(&self, at: &mut u32, sym: Sym) -> Step<'_> {
        let from = std::mem::take(at);
        let Some(Node::Branch(map)) = self.nodes.get(from as usize) else { return Step::Pass };
        let Some(&next) = map.get(&sym.0) else {
            return if from == 0 { Step::Pass } else { Step::Cancelled };
        };
        match self.nodes.get(next as usize) {
            Some(Node::Leaf(result)) => Step::Composed(result),
            _ => {
                *at = next;
                Step::Composing
            }
        }
    }

    /// Lo que escribe una tecla muerta por si sola: segun la tabla, repetida o seguida de un espacio.
    pub(crate) fn alone(&self, dead: Sym) -> Option<&str> {
        [dead, Sym(0x20)].into_iter().find_map(|second| {
            let mut at = 0;
            match (self.feed(&mut at, dead), self.feed(&mut at, second)) {
                (Step::Composing, Step::Composed(result)) => Some(result),
                _ => None,
            }
        })
    }

    /// Una tabla a partir del texto de un archivo; `read` da los que incluya por su ruta. `%H` es `home`.
    pub fn parse(text: &[u8], home: Option<String>, read: &mut Read<'_>) -> Result<Compose, Error> {
        let mut load = Load { table: Compose::empty(), read, home, dir: SYSTEM.into(), system: format!("{SYSTEM}/{FALLBACK}/Compose"), bytes: 0, includes: 0 };
        load.file(text, 0)?;
        Ok(load.table)
    }

    /// La tabla del usuario: `$XCOMPOSEFILE`, `~/.XCompose` o la que `compose.dir` da a su localizacion. La
    /// primera que exista y se pueda leer.
    pub fn load(env: &Env<'_>, read: &mut Read<'_>) -> Result<Compose, Error> {
        let set = |name: &str| env(name).filter(|v| !v.is_empty());
        let dir = set("XLOCALEDIR").unwrap_or_else(|| SYSTEM.into());
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"].into_iter().find_map(set);
        let system = system_table(&dir, locale.as_deref().unwrap_or("C"), read);
        let home = set("HOME");
        let candidates = [set("XCOMPOSEFILE"), home.as_ref().map(|h| format!("{h}/.XCompose")), Some(system.clone())];
        let mut last = error("no hay archivo de Compose");
        for path in candidates.into_iter().flatten() {
            let Some(text) = read(&path) else { continue };
            let mut load =
                Load { table: Compose::empty(), read: &mut *read, home: home.clone(), dir: dir.clone(), system: system.clone(), bytes: 0, includes: 0 };
            match load.file(&text, 0) {
                Ok(()) => return Ok(load.table),
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

/// Las dos primeras palabras de cada linea de `compose.dir` y `locale.alias`, sin sus `:`.
fn pairs(text: &[u8]) -> impl Iterator<Item = (&str, &str)> {
    text.split(|&b| b == b'\n').filter_map(|line| {
        let mut words = std::str::from_utf8(line).ok()?.split_ascii_whitespace().map(|w| w.trim_end_matches(':'));
        Some((words.next()?, words.next()?)).filter(|p| !p.0.starts_with('#'))
    })
}

/// El archivo del sistema para la localizacion.
fn system_table(dir: &str, locale: &str, read: &mut Read<'_>) -> String {
    let fallback = format!("{dir}/{FALLBACK}/Compose");
    if matches!(locale, "C" | "POSIX") {
        return fallback;
    }
    let aliases = read(&format!("{dir}/locale.alias")).unwrap_or_default();
    let name = pairs(&aliases).find(|p| p.0 == locale).map_or(locale, |p| p.1);
    if !name.split('@').next().is_some_and(|n| n.ends_with(".UTF-8")) {
        return fallback;
    }
    let index = read(&format!("{dir}/compose.dir")).unwrap_or_default();
    pairs(&index).find(|p| p.1 == name).map_or(fallback, |p| format!("{dir}/{}", p.0))
}

impl Load<'_, '_> {
    fn expand(&self, path: &str) -> Option<String> {
        let mut out = String::new();
        let mut chars = path.chars();
        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            match chars.next()? {
                '%' => out.push('%'),
                'H' => out.push_str(self.home.as_deref()?),
                'S' => out.push_str(&self.dir),
                'L' => out.push_str(&self.system),
                _ => return None,
            }
        }
        out.starts_with('/').then_some(out)
    }

    fn file(&mut self, text: &[u8], depth: usize) -> Result<(), Error> {
        self.bytes = self.bytes.saturating_add(text.len());
        if text.len() > MAX_COMPOSE_FILE || self.bytes > MAX_COMPOSE_TOTAL {
            return Err(error("archivo de Compose demasiado grande"));
        }
        for line in text.split(|&b| b == b'\n') {
            // Una linea que no es UTF-8 no puede escribir nada aqui.
            let Ok(line) = std::str::from_utf8(line) else { continue };
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix("include") {
                let Some(path) = quoted(rest.trim_start()).and_then(|q| self.expand(&q.0)) else { continue };
                self.includes += 1;
                if depth >= MAX_COMPOSE_DEPTH || self.includes > MAX_COMPOSE_INCLUDES {
                    return Err(error("demasiados archivos de Compose incluidos"));
                }
                // Uno que no se puede leer no quita los demas.
                if let Some(text) = (self.read)(&path) {
                    self.file(&text, depth + 1)?;
                }
                continue;
            }
            if let Some((keys, result)) = sequence(line) {
                self.table.insert(&keys, &result)?;
            }
        }
        Ok(())
    }
}
