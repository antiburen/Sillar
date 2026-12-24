//! Las "encoding callbacks" (URL Pattern Standard): cada componente pasa por el analizador de URL
//! que le toca, sobre una URL de relleno `https://dummy.invalid/`.

use crate::parser::{self, Path, Record, State};
use crate::{MAX_INPUT_LEN, Url, default_port};

fn dummy() -> Record {
    Record { scheme: "https".to_string(), host: Some(crate::Host::Domain("dummy.invalid".to_string())), ..Record::default() }
}

fn invalid(what: &str, value: &str) -> String {
    let short: String = value.chars().take(80).collect();
    format!("Invalid {what} '{short}'.")
}

/// Ejecuta el analizador desde `state` sobre `record`.
fn run(what: &str, value: &str, record: &mut Record, state: State) -> Result<(), String> {
    if value.len() > MAX_INPUT_LEN {
        return Err(invalid(what, value));
    }
    parser::basic_parse(value, None, record, Some(state)).map_err(|_| invalid(what, value))
}

pub(super) fn protocol(value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    let url = Url::parse(&format!("{value}://dummy.invalid/")).map_err(|_| invalid("protocol", value))?;
    Ok(url.scheme().to_string())
}

/// Usuario y contrasena.
pub(super) fn userinfo(value: &str) -> Result<String, String> {
    Ok(crate::percent::utf8_percent_encode(value, crate::percent::USERINFO))
}

pub(super) fn hostname(value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    let mut record = dummy();
    run("hostname", value, &mut record, State::Hostname)?;
    Ok(record.host.map(|h| h.serialize()).unwrap_or_default())
}

pub(super) fn ipv6_hostname(value: &str) -> Result<String, String> {
    if value.chars().all(|c| c.is_ascii_hexdigit() || matches!(c, '[' | ']' | ':')) {
        Ok(value.to_ascii_lowercase())
    } else {
        Err(invalid("IPv6 hostname", value))
    }
}

/// Las cifras con las que empieza, sin el puerto por defecto de `protocol`. Es el estado "port"
/// con "state override": lo que sigue a las cifras se descarta y sin ninguna es un error.
pub(super) fn port(value: &str, protocol: &str) -> Result<String, String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    let mut number: Option<u32> = None;
    for c in value.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')) {
        let Some(digit) = c.to_digit(10) else { break };
        let n = number.unwrap_or(0) * 10 + digit;
        if n > u32::from(u16::MAX) {
            return Err(invalid("port", value));
        }
        number = Some(n);
    }
    let number = number.ok_or_else(|| invalid("port", value))?;
    Ok(if default_port(protocol).is_some_and(|d| u32::from(d) == number) { String::new() } else { number.to_string() })
}

fn serialized(path: Path) -> String {
    match path {
        Path::Opaque(p) => p,
        Path::List(segments) => segments.iter().flat_map(|s| ["/", s]).collect(),
    }
}

pub(super) fn pathname(value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    // Sin barra inicial no debe ganarla: se le pone `/-` delante y se quita despues.
    let rooted = value.starts_with('/');
    let input = if rooted { value.to_string() } else { format!("/-{value}") };
    let mut record = dummy();
    run("pathname", &input, &mut record, State::PathStart)?;
    let mut path = serialized(record.path);
    if !rooted {
        path.drain(..2.min(path.len()));
    }
    Ok(path)
}

pub(super) fn opaque_pathname(value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    let mut record = dummy();
    record.path = Path::Opaque(String::new());
    run("pathname", value, &mut record, State::OpaquePath)?;
    Ok(serialized(record.path))
}

pub(super) fn search(value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    let mut record = dummy();
    record.query = Some(String::new());
    run("search", value, &mut record, State::Query)?;
    Ok(record.query.unwrap_or_default())
}

pub(super) fn hash(value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    let mut record = dummy();
    record.fragment = Some(String::new());
    run("hash", value, &mut record, State::Fragment)?;
    Ok(record.fragment.unwrap_or_default())
}
