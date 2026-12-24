//! URL Pattern Standard: de un patron a la expresion regular y la forma canonica de cada uno de
//! los ocho componentes, y de una URL (o un diccionario) al texto que se compara con ellas.
//!
//! No ejecuta las expresiones: las da como texto para que las compile el motor de JavaScript (con
//! la bandera `v`), que es quien acota su trabajo.

mod canon;
mod constructor;
mod init;
mod parser;
mod tokenizer;

pub use init::Init;

use crate::{Url, is_special_scheme};

pub const PROTOCOL: usize = 0;
pub const USERNAME: usize = 1;
pub const PASSWORD: usize = 2;
pub const HOSTNAME: usize = 3;
pub const PORT: usize = 4;
pub const PATHNAME: usize = 5;
pub const SEARCH: usize = 6;
pub const HASH: usize = 7;
/// Los componentes, por su nombre y en el orden de sus indices.
pub const NAMES: [&str; 8] = ["protocol", "username", "password", "hostname", "port", "pathname", "search", "hash"];
/// Los esquemas especiales que decide si la ruta se divide por `/`.
pub const SPECIAL_SCHEMES: [&str; 6] = ["ftp", "file", "http", "https", "ws", "wss"];

/// Lo mas largo que puede ser el patron de un componente, o el de una URL entera, en bytes.
pub const MAX_PATTERN_LEN: usize = 64 * 1024;
/// Las partes (texto fijo y grupos) que puede tener un componente.
pub const MAX_PARTS: usize = 1024;

/// `ID_Start` (con `true`) o `ID_Continue` (con `false`), de quien tenga las tablas de Unicode.
pub type IdChar = fn(char, bool) -> bool;

/// Puede ir en el nombre de un grupo, como en un identificador de JavaScript.
fn name_char(c: char, first: bool, id: IdChar) -> bool {
    c == '$' || (first && c == '_') || (!first && matches!(c, '\u{200c}' | '\u{200d}')) || id(c, first)
}

/// El patron ya compilado de un componente.
#[derive(Debug)]
pub struct Component {
    /// La forma canonica que dan los atributos.
    pub pattern: String,
    /// La expresion regular, para compilar con `v` (y `i` si `ignore_case`).
    pub regexp: String,
    /// El nombre de cada grupo que captura, en orden.
    pub names: Vec<String>,
    pub ignore_case: bool,
    /// Tiene algun grupo con expresion propia (`hasRegExpGroups`).
    pub has_regexp_groups: bool,
}

/// Lo que recibe el constructor.
pub enum Source<'a> {
    /// El patron de una URL entera y su base.
    Text(&'a str, Option<&'a str>),
    Init(Init),
}

/// Por que no se pudo compilar.
#[derive(Debug)]
pub enum Error<E> {
    /// El patron no vale (un `TypeError`).
    Type(String),
    /// Lo que dio el motor de expresiones.
    Engine(E),
}

impl<E> From<String> for Error<E> {
    fn from(message: String) -> Self {
        Error::Type(message)
    }
}

type Encode = fn(&str) -> Result<String, String>;

fn chars(pattern: &str) -> Result<Vec<char>, String> {
    if pattern.len() > MAX_PATTERN_LEN {
        return Err(format!("Pattern is longer than {MAX_PATTERN_LEN} bytes."));
    }
    Ok(pattern.chars().collect())
}

fn component(pattern: &str, encode: Encode, options: parser::Options, ignore_case: bool, id: IdChar) -> Result<Component, String> {
    let input = chars(pattern)?;
    let parts = parser::parse(&input, options, &encode, id)?;
    let (regexp, names) = parser::regexp(&parts, options);
    Ok(Component {
        pattern: parser::pattern_string(&parts, options, id),
        regexp,
        names,
        ignore_case,
        has_regexp_groups: parts.iter().any(|p| p.kind == parser::PartKind::Regexp),
    })
}

/// "Create a URL pattern". `matches_any` compila una expresion (con `v`) y dice si casa con alguno
/// de [`SPECIAL_SCHEMES`].
pub fn compile<E>(source: Source<'_>, ignore_case: bool, id: IdChar, matches_any: &mut dyn FnMut(&str) -> Result<bool, E>) -> Result<[Component; 8], Error<E>> {
    let mut special = |pattern: &str| -> Result<bool, Error<E>> {
        let protocol = component(pattern, canon::protocol, parser::DEFAULT, false, id)?;
        matches_any(&protocol.regexp).map_err(Error::Engine)
    };
    let init = match source {
        Source::Text(pattern, base) => {
            let values = constructor::parse(&chars(pattern)?, id, &mut special)?;
            if base.is_none() && values[PROTOCOL].is_none() {
                return Err(Error::Type("A relative pattern needs a base URL.".to_string()));
            }
            Init { values, base_url: base.map(str::to_string) }
        }
        Source::Init(init) => init,
    };
    let mut given = init::process(&init, true)?.map(|v| v.unwrap_or_else(|| "*".to_string()));
    let default_port = crate::default_port(&given[PROTOCOL]);
    if default_port.is_some_and(|d| d.to_string() == given[PORT]) {
        given[PORT].clear();
    }
    let [protocol, username, password, hostname, port, pathname, search, hash] = given;
    // "Hostname pattern is an IPv6 address".
    let ipv6 = hostname.len() >= 2 && (hostname.starts_with('[') || hostname.starts_with("{[") || hostname.starts_with("\\["));
    let host_encode: Encode = if ipv6 { canon::ipv6_hostname } else { canon::hostname };
    // El puerto de cada parte fija se canoniza sin esquema: el por defecto ya se quito arriba.
    let port_encode: Encode = |v| canon::port(v, "");
    let protocol_part = component(&protocol, canon::protocol, parser::DEFAULT, false, id)?;
    let is_special = matches_any(&protocol_part.regexp).map_err(Error::Engine)?;
    let (path_encode, path_options): (Encode, _) = if is_special { (canon::pathname, parser::PATHNAME) } else { (canon::opaque_pathname, parser::DEFAULT) };
    Ok([
        protocol_part,
        component(&username, canon::userinfo, parser::DEFAULT, false, id)?,
        component(&password, canon::userinfo, parser::DEFAULT, false, id)?,
        component(&hostname, host_encode, parser::HOSTNAME, false, id)?,
        component(&port, port_encode, parser::DEFAULT, false, id)?,
        component(&pathname, path_encode, path_options, ignore_case, id)?,
        component(&search, canon::search, parser::DEFAULT, ignore_case, id)?,
        component(&hash, canon::hash, parser::DEFAULT, ignore_case, id)?,
    ])
}

/// El texto de cada componente de `input` (relativa a `base`), o `None` si alguna no es una URL.
pub fn url_inputs(input: &str, base: Option<&str>) -> Option<[String; 8]> {
    let base = match base {
        Some(b) => Some(Url::parse(b).ok()?),
        None => None,
    };
    let url = Url::parse_with_base(input, base.as_ref()).ok()?;
    Some([
        url.scheme().to_string(),
        url.username().to_string(),
        url.password().to_string(),
        url.hostname().to_string(),
        url.port_str(),
        url.path().to_string(),
        url.query().unwrap_or("").to_string(),
        url.fragment().unwrap_or("").to_string(),
    ])
}

/// Lo mismo para un diccionario; `None` si alguno de sus valores no vale.
pub fn init_inputs(init: &Init) -> Option<[String; 8]> {
    Some(init::process(init, false).ok()?.map(Option::unwrap_or_default))
}

/// Si `scheme` es especial (su ruta se divide por `/`).
pub fn is_special(scheme: &str) -> bool {
    is_special_scheme(scheme)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ascii_id(c: char, first: bool) -> bool {
        c.is_ascii_alphabetic() || (!first && (c.is_ascii_digit() || c == '_'))
    }

    /// Las pruebas no tienen motor de expresiones: el protocolo especial se reconoce por su texto.
    fn literal_special(regexp: &str) -> Result<bool, ()> {
        Ok(SPECIAL_SCHEMES.iter().any(|s| regexp == format!("^{s}$")) || regexp == "^([^]+?)$" || regexp == "^(.*)$")
    }

    fn build(source: Source<'_>) -> Result<[String; 8], String> {
        match compile(source, false, ascii_id, &mut literal_special) {
            Ok(c) => Ok(c.map(|c| c.pattern)),
            Err(Error::Type(m)) => Err(m),
            Err(Error::Engine(())) => unreachable!(),
        }
    }

    fn path(pattern: &str) -> Component {
        let mut init = Init::default();
        init.values[PATHNAME] = Some(pattern.to_string());
        let [.., pathname, _, _] = compile(Source::Init(init), false, ascii_id, &mut literal_special).expect(pattern);
        pathname
    }

    #[test]
    fn a_url_pattern_is_split_into_its_components() {
        // El `:` de la contrasena se escapa (`:pw` seria un nombre) y un `?` tras un nombre es su
        // modificador, no el principio de la consulta.
        let parts = build(Source::Text("https://us{er}?\\:pw@*.example.com:8080/:id?/b?q=1#top", None)).expect("patron");
        assert_eq!(parts, ["https", "us{er}?", "pw", "*.example.com", "8080", "/:id?/b", "q=1", "top"]);
        let relative = build(Source::Text("/books/*", Some("https://example.com:443/x?y#z"))).expect("relativo");
        assert_eq!(relative, ["https", "*", "*", "example.com", "", "/books/*", "*", "*"]);
        let opaque = build(Source::Text("data\\:text/*", None)).expect("opaco");
        assert_eq!((opaque[PROTOCOL].as_str(), opaque[PATHNAME].as_str()), ("data", "text/*"));
        assert!(build(Source::Text("/books", None)).is_err());
    }

    #[test]
    fn groups_become_captures_and_the_canonical_pattern_reads_back() {
        let c = path("/:lang?/books/(\\d+){-:slug}?/*");
        assert_eq!(c.pattern, "/:lang?/books/(\\d+){-:slug}?/*");
        assert_eq!(c.names, ["lang", "0", "slug", "1"]);
        assert_eq!(c.regexp, "^(?:\\/([^\\/]+?))?\\/books(?:\\/(\\d+))(?:-([^\\/]+?))?(?:\\/(.*))$");
        assert!(c.has_regexp_groups);
        let repeated = path("/:p+");
        assert_eq!(repeated.regexp, "^(?:\\/((?:[^\\/]+?)(?:\\/(?:[^\\/]+?))*))$");
        assert!(!repeated.has_regexp_groups);
        assert_eq!(path("{a}:b").pattern, "a:b");
        assert_eq!(path("/:a{b}").pattern, "{/:a}b");
    }

    #[test]
    fn bad_patterns_are_type_errors() {
        for bad in ["(", "()", "(?:x)", "((x))", ":", "{", "a}", "\\", "/:x/:x", "é(é)"] {
            let mut init = Init::default();
            init.values[PATHNAME] = Some(bad.to_string());
            assert!(build(Source::Init(init)).is_err(), "{bad}");
        }
    }

    /// Los topes: ni un patron enorme ni uno con muchas partes.
    #[test]
    fn size_and_part_limits_are_enforced() {
        let with = |component: usize, pattern: String| {
            let mut init = Init::default();
            init.values[component] = Some(pattern);
            build(Source::Init(init))
        };
        assert!(with(PATHNAME, "a".repeat(MAX_PATTERN_LEN)).is_ok());
        assert!(with(PATHNAME, "a".repeat(MAX_PATTERN_LEN + 1)).unwrap_err().contains("longer"));
        assert!(with(PATHNAME, "*".to_string()).is_ok());
        let groups = |n: usize| (0..n).map(|i| format!("/:a{i}")).collect::<String>();
        assert!(with(PATHNAME, groups(MAX_PARTS)).is_ok());
        assert!(with(PATHNAME, groups(MAX_PARTS + 1)).unwrap_err().contains("parts"));
        assert!(build(Source::Text(&"a".repeat(MAX_PATTERN_LEN + 1), None)).is_err());
        // Parentesis sin cerrar en el patron de una URL: se recorren una vez.
        assert!(build(Source::Text(&format!("https://x/{}", "(a".repeat(30_000)), None)).is_err());
    }

    #[test]
    fn inputs_are_canonical() {
        let url = url_inputs("b?x#y", Some("https://u:p@EXAMPLE.com:443/a/")).expect("url");
        assert_eq!(url, ["https", "u", "p", "example.com", "", "/a/b", "x", "y"]);
        assert!(url_inputs("b", None).is_none());
        let mut init = Init::default();
        init.values[PROTOCOL] = Some("HTTP:".to_string());
        init.values[HOSTNAME] = Some("Example.COM".to_string());
        init.values[PORT] = Some("80".to_string());
        init.values[PATHNAME] = Some("/a b/../c".to_string());
        init.values[SEARCH] = Some("?q v".to_string());
        assert_eq!(init_inputs(&init).expect("init"), ["http", "", "", "example.com", "", "/c", "q%20v", ""]);
        init.values[PORT] = Some("x".to_string());
        assert!(init_inputs(&init).is_none());
    }
}
