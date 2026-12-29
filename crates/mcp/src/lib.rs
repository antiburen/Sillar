//! Servidor MCP (JSON-RPC 2.0, un mensaje por linea) sobre una entrada y una salida cualesquiera.
//! No sabe de ventanas ni de paginas: cada herramienta se la pide a un [`Driver`].
//!
//! Lo que venga de una pagina llega aqui como texto de un [`Reply`] y sale siempre escapado dentro
//! de una cadena JSON: no puede escribir una linea del protocolo.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

/// El lector de JSON con el que se leen los mensajes.
pub use sillar_codec::json;
mod tools;

pub use tools::{MouseButton, ScrollDirection, TabAction, Tool};

use json::Json;
use std::io::{self, BufRead, Write};

/// Lo mas largo que puede ser un mensaje que llega.
pub const MAX_LINE: usize = 1 << 20;
/// Lo mas largo (en caracteres) que es el texto de una respuesta; lo demas se recorta y se dice.
pub const MAX_TEXT: usize = 100_000;
/// Lo mas grande que es una captura.
pub const MAX_PNG: usize = 8 << 20;
/// Mensajes de un lote.
const MAX_BATCH: usize = 32;
const VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];

/// Lo que devuelve una herramienta.
pub enum Reply {
    Text(String),
    Png { png: Vec<u8>, note: String },
}

/// Quien hace de verdad lo que piden las herramientas.
pub trait Driver {
    /// `Err` es un fallo de la herramienta, que ve el modelo.
    fn call(&mut self, tool: Tool) -> Result<Reply, String>;
}

/// Atiende mensajes hasta que se cierre la entrada.
pub fn serve(mut input: impl BufRead, mut output: impl Write, version: &str, driver: &mut dyn Driver) -> io::Result<()> {
    while let Some(line) = read_line(&mut input)? {
        let answer = match line {
            Line::TooLong => Some(error("null", -32600, "message too large")),
            Line::NotText => Some(error("null", -32700, "message is not UTF-8")),
            Line::Text(t) if t.trim().is_empty() => None,
            Line::Text(t) => message(t.trim(), version, driver),
        };
        if let Some(mut a) = answer {
            a.push('\n');
            output.write_all(a.as_bytes())?;
            output.flush()?;
        }
    }
    Ok(())
}

enum Line {
    Text(String),
    TooLong,
    NotText,
}

/// Una linea sin guardar nunca mas de [`MAX_LINE`] bytes; `None` al cerrarse la entrada.
fn read_line(input: &mut impl BufRead) -> io::Result<Option<Line>> {
    let (mut line, mut long, mut any) = (Vec::new(), false, false);
    loop {
        let chunk = match input.fill_buf() {
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if chunk.is_empty() {
            if !any {
                return Ok(None);
            }
            break;
        }
        any = true;
        let end = chunk.iter().position(|&b| b == b'\n');
        let take = end.map_or(chunk.len(), |i| i + 1);
        if !long && line.len() + take <= MAX_LINE {
            line.extend_from_slice(&chunk[..take]);
        } else {
            long = true;
            line = Vec::new();
        }
        input.consume(take);
        if end.is_some() {
            break;
        }
    }
    Ok(Some(if long { Line::TooLong } else { String::from_utf8(line).map_or(Line::NotText, Line::Text) }))
}

fn message(text: &str, version: &str, driver: &mut dyn Driver) -> Option<String> {
    match json::leer(text) {
        None => Some(error("null", -32700, "parse error")),
        Some(Json::Arr(all)) if all.is_empty() || all.len() > MAX_BATCH => Some(error("null", -32600, "invalid batch")),
        Some(Json::Arr(all)) => {
            let answers: Vec<String> = all.iter().filter_map(|m| one(m, version, driver)).collect();
            (!answers.is_empty()).then(|| format!("[{}]", answers.join(",")))
        }
        Some(m) => one(&m, version, driver),
    }
}

fn one(m: &Json, version: &str, driver: &mut dyn Driver) -> Option<String> {
    let id = match m.get("id") {
        None => None,
        Some(Json::Cad(s)) => Some(json::cadena(s)),
        Some(Json::Num(n)) if n.is_finite() => Some(n.to_string()),
        Some(Json::Nulo) => Some("null".to_string()),
        Some(_) => return Some(error("null", -32600, "invalid id")),
    };
    let Some(method) = m.get("method").and_then(Json::cad) else {
        // Una respuesta del cliente no se contesta.
        if m.get("result").is_some() || m.get("error").is_some() {
            return None;
        }
        return Some(error(id.as_deref().unwrap_or("null"), -32600, "invalid request"));
    };
    // Sin `id` es una notificacion: ni se contesta ni hace nada.
    let id = id?;
    let params = m.get("params");
    let result = match method {
        "initialize" => {
            let asked = params.and_then(|p| p.get("protocolVersion")).and_then(Json::cad);
            let agreed = asked.filter(|v| VERSIONS.contains(v)).unwrap_or(VERSIONS[VERSIONS.len() - 1]);
            format!(r#"{{"protocolVersion":"{agreed}","capabilities":{{"tools":{{}}}},"serverInfo":{{"name":"sillar","version":{}}}}}"#, json::cadena(version))
        }
        "ping" => "{}".to_string(),
        "tools/list" => format!(r#"{{"tools":{}}}"#, tools::list()),
        "tools/call" => {
            let name = params.and_then(|p| p.get("name")).and_then(Json::cad);
            let Some(name) = name.filter(|n| tools::exists(n)) else { return Some(error(&id, -32602, "unknown tool")) };
            let args = params.and_then(|p| p.get("arguments")).unwrap_or(&Json::Nulo);
            outcome(tools::parse(name, args).and_then(|t| driver.call(t)))
        }
        _ => return Some(error(&id, -32601, "method not found")),
    };
    Some(format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{result}}}"#))
}

fn outcome(r: Result<Reply, String>) -> String {
    let text = |t: &str| format!(r#"{{"type":"text","text":{}}}"#, json::cadena(&cut(t, MAX_TEXT)));
    match r {
        Ok(Reply::Text(t)) => format!(r#"{{"content":[{}],"isError":false}}"#, text(&t)),
        Ok(Reply::Png { png, note }) if png.len() <= MAX_PNG => format!(
            r#"{{"content":[{{"type":"image","data":"{}","mimeType":"image/png"}},{}],"isError":false}}"#,
            sillar_codec::base64::encode(&png),
            text(&note)
        ),
        Ok(Reply::Png { png, .. }) => outcome(Err(format!("screenshot too large ({} bytes); use a smaller --window-size", png.len()))),
        Err(e) => format!(r#"{{"content":[{}],"isError":true}}"#, text(&e)),
    }
}

/// `t` con no mas de `max` caracteres, diciendo cuantos faltan.
pub fn cut(t: &str, max: usize) -> std::borrow::Cow<'_, str> {
    match t.char_indices().nth(max) {
        None => t.into(),
        Some((at, _)) => format!("{}\n[truncated: {} more characters]", &t[..at], t[at..].chars().count()).into(),
    }
}

fn error(id: &str, code: i32, message: &str) -> String {
    format!(r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":{code},"message":{}}}}}"#, json::cadena(message))
}
