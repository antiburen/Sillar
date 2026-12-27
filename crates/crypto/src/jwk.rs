//! JSON Web Key (RFC 7517 y 7518): el diccionario `JsonWebKey`, base64url y el paso a JSON y desde
//! JSON que necesitan `wrapKey` y `unwrapKey`.

use crate::{Secret, wipe, wipe_words};

/// Mayor JSON de una clave que se acepta al desenvolver.
pub const MAX_JSON: usize = 64 * 1024;
/// Profundidad maxima de valores anidados en ese JSON (los miembros desconocidos se saltan).
const MAX_DEPTH: u32 = 16;
/// Mayor numero de entradas de `key_ops`.
const MAX_KEY_OPS: usize = 64;

/// El diccionario `JsonWebKey` (sin `oth`, que no se admite: solo se anota si estaba).
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Jwk {
    pub alg: Option<String>,
    pub crv: Option<String>,
    pub d: Option<String>,
    pub dp: Option<String>,
    pub dq: Option<String>,
    pub e: Option<String>,
    pub ext: Option<bool>,
    pub k: Option<String>,
    pub key_ops: Option<Vec<String>>,
    pub kty: Option<String>,
    pub n: Option<String>,
    pub oth: bool,
    pub p: Option<String>,
    pub q: Option<String>,
    pub qi: Option<String>,
    pub use_: Option<String>,
    pub x: Option<String>,
    pub y: Option<String>,
}

impl Drop for Jwk {
    fn drop(&mut self) {
        for f in [&mut self.d, &mut self.dp, &mut self.dq, &mut self.k, &mut self.p, &mut self.q, &mut self.qi] {
            if let Some(s) = f.take() {
                wipe(&mut s.into_bytes());
            }
        }
    }
}

/// Miembros de texto de `JsonWebKey`, en el orden lexicografico en que WebIDL los lee.
pub const STRING_MEMBERS: [&str; 15] = ["alg", "crv", "d", "dp", "dq", "e", "k", "kty", "n", "p", "q", "qi", "use", "x", "y"];

impl Jwk {
    /// Miembro de texto por su nombre en el diccionario.
    pub fn field_mut(&mut self, name: &str) -> Option<&mut Option<String>> {
        Some(match name {
            "alg" => &mut self.alg,
            "crv" => &mut self.crv,
            "d" => &mut self.d,
            "dp" => &mut self.dp,
            "dq" => &mut self.dq,
            "e" => &mut self.e,
            "k" => &mut self.k,
            "kty" => &mut self.kty,
            "n" => &mut self.n,
            "p" => &mut self.p,
            "q" => &mut self.q,
            "qi" => &mut self.qi,
            "use" => &mut self.use_,
            "x" => &mut self.x,
            "y" => &mut self.y,
            _ => return None,
        })
    }

    /// Miembros presentes, en el orden en que se exportan: (nombre, valor).
    pub fn entries(&self) -> Vec<(&'static str, JwkValue<'_>)> {
        let mut out = Vec::new();
        let fields: [(&'static str, &Option<String>); 15] = [
            ("kty", &self.kty),
            ("crv", &self.crv),
            ("alg", &self.alg),
            ("use", &self.use_),
            ("k", &self.k),
            ("n", &self.n),
            ("e", &self.e),
            ("x", &self.x),
            ("y", &self.y),
            ("d", &self.d),
            ("p", &self.p),
            ("q", &self.q),
            ("dp", &self.dp),
            ("dq", &self.dq),
            ("qi", &self.qi),
        ];
        for (n, v) in fields {
            if let Some(v) = v {
                out.push((n, JwkValue::Str(v)));
            }
        }
        if let Some(ops) = &self.key_ops {
            out.push(("key_ops", JwkValue::List(ops)));
        }
        if let Some(e) = self.ext {
            out.push(("ext", JwkValue::Bool(e)));
        }
        out
    }

    /// Bytes de texto que lleva (miembros y `key_ops`), para acotar lo que se importa.
    pub fn text_len(&self) -> usize {
        self.entries()
            .iter()
            .map(|(_, v)| match v {
                JwkValue::Str(s) => s.len(),
                JwkValue::Bool(_) => 1,
                JwkValue::List(l) => l.iter().map(String::len).sum(),
            })
            .sum()
    }

    /// JSON de la clave (UTF-8), para `wrapKey`.
    pub fn to_json(&self) -> Vec<u8> {
        let entries = self.entries();
        // El largo exacto de antemano: un texto que crece suelta trozos de la clave sin borrar.
        let largo: usize = entries
            .iter()
            .map(|(n, v)| {
                // Las comillas del nombre, `:` y la coma o la llave que lo precede.
                let valor = match v {
                    JwkValue::Str(s) => json_len(s),
                    JwkValue::Bool(b) => 5 - usize::from(*b),
                    JwkValue::List(l) => 1 + l.iter().map(|s| json_len(s) + 1).sum::<usize>() + usize::from(l.is_empty()),
                };
                json_len(n) + 2 + valor
            })
            .sum();
        let mut o = String::with_capacity(largo + 1 + usize::from(entries.is_empty()));
        o.push('{');
        for (i, (n, v)) in entries.into_iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            json_str(n, &mut o);
            o.push(':');
            match v {
                JwkValue::Str(s) => json_str(s, &mut o),
                JwkValue::Bool(b) => o.push_str(if b { "true" } else { "false" }),
                JwkValue::List(l) => {
                    o.push('[');
                    for (j, s) in l.iter().enumerate() {
                        if j > 0 {
                            o.push(',');
                        }
                        json_str(s, &mut o);
                    }
                    o.push(']');
                }
            }
        }
        o.push('}');
        o.into_bytes()
    }

    /// Lee el JSON de una clave desenvuelta. `None` si no es un objeto JSON valido o si un miembro
    /// conocido tiene un tipo que no es el suyo.
    pub fn from_json(data: &[u8]) -> Option<Jwk> {
        if data.len() > MAX_JSON {
            return None;
        }
        let text = std::str::from_utf8(data).ok()?;
        let mut p = Json { s: text.as_bytes(), i: 0 };
        p.ws();
        let mut jwk = Jwk::default();
        p.eat(b'{')?;
        p.ws();
        if p.peek() == Some(b'}') {
            p.i += 1;
        } else {
            loop {
                p.ws();
                let name = p.string()?;
                p.ws();
                p.eat(b':')?;
                p.ws();
                match name.as_str() {
                    "ext" => jwk.ext = Some(p.boolean()?),
                    "key_ops" => jwk.key_ops = Some(p.string_list()?),
                    "oth" => {
                        p.skip(0)?;
                        jwk.oth = true;
                    }
                    n => match jwk.field_mut(n) {
                        // Un miembro repetido: vale el ultimo, y el anterior se borra.
                        Some(f) => {
                            if let Some(viejo) = f.replace(p.string()?) {
                                wipe(&mut viejo.into_bytes());
                            }
                        }
                        None => p.skip(0)?,
                    },
                }
                p.ws();
                match p.next()? {
                    b',' => continue,
                    b'}' => break,
                    _ => return None,
                }
            }
        }
        p.ws();
        (p.i == p.s.len()).then_some(jwk)
    }
}

/// Valor de un miembro exportado.
#[derive(Debug, PartialEq)]
pub enum JwkValue<'a> {
    Str(&'a str),
    Bool(bool),
    List(&'a [String]),
}

/// Lo que ocupa [`json_str`].
fn json_len(s: &str) -> usize {
    2 + s
        .chars()
        .map(|c| match c {
            '"' | '\\' => 2,
            c if (c as u32) < 0x20 => 6,
            c => c.len_utf8(),
        })
        .sum::<usize>()
}

fn json_str(s: &str, o: &mut String) {
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
}

/// Analizador JSON minimo, sin recursion sin limite.
struct Json<'a> {
    s: &'a [u8],
    i: usize,
}

impl Json<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn next(&mut self) -> Option<u8> {
        let c = self.peek()?;
        self.i += 1;
        Some(c)
    }
    fn eat(&mut self, c: u8) -> Option<()> {
        (self.next()? == c).then_some(())
    }
    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }
    fn lit(&mut self, w: &[u8]) -> Option<()> {
        if self.s.get(self.i..self.i + w.len())? == w {
            self.i += w.len();
            Some(())
        } else {
            None
        }
    }
    fn boolean(&mut self) -> Option<bool> {
        match self.peek()? {
            b't' => self.lit(b"true").map(|_| true),
            b'f' => self.lit(b"false").map(|_| false),
            _ => None,
        }
    }
    fn hex4(&mut self) -> Option<u32> {
        let h = self.s.get(self.i..self.i + 4)?;
        // Solo cuatro digitos hexadecimales (`from_str_radix` aceptaria un signo).
        if !h.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        self.i += 4;
        u32::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()
    }
    /// Bytes hasta la comilla que cierra (o hasta el final): cota de lo que ocupa el texto descodificado.
    fn raw_len(&self) -> usize {
        let resto = &self.s[self.i..];
        let mut j = 0;
        while j < resto.len() && resto[j] != b'"' {
            j += if resto[j] == b'\\' { 2 } else { 1 };
        }
        j.min(resto.len())
    }
    fn string(&mut self) -> Option<String> {
        self.eat(b'"')?;
        // Puede ser un miembro secreto: reservado entero de antemano, no crece, y si falla a medias se borra.
        let mut texto = Secret(Vec::with_capacity(self.raw_len()));
        let out = &mut texto.0;
        loop {
            match self.next()? {
                b'"' => break,
                b'\\' => match self.next()? {
                    b'"' => out.push(b'"'),
                    b'\\' => out.push(b'\\'),
                    b'/' => out.push(b'/'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'u' => {
                        let mut c = self.hex4()?;
                        if (0xD800..0xDC00).contains(&c) && self.s.get(self.i..self.i + 2) == Some(b"\\u") {
                            let save = self.i;
                            self.i += 2;
                            let lo = self.hex4()?;
                            if (0xDC00..0xE000).contains(&lo) {
                                c = 0x10000 + ((c - 0xD800) << 10) + (lo - 0xDC00);
                            } else {
                                self.i = save;
                            }
                        }
                        let ch = char::from_u32(c).unwrap_or('\u{FFFD}');
                        let mut b = [0u8; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut b).as_bytes());
                    }
                    _ => return None,
                },
                c if c < 0x20 => return None,
                c => out.push(c),
            }
        }
        String::from_utf8(std::mem::take(out)).map_err(|e| wipe(&mut e.into_bytes())).ok()
    }
    fn string_list(&mut self) -> Option<Vec<String>> {
        self.eat(b'[')?;
        let mut v = Vec::new();
        self.ws();
        if self.peek() == Some(b']') {
            self.i += 1;
            return Some(v);
        }
        loop {
            self.ws();
            if v.len() >= MAX_KEY_OPS {
                return None;
            }
            v.push(self.string()?);
            self.ws();
            match self.next()? {
                b',' => continue,
                b']' => return Some(v),
                _ => return None,
            }
        }
    }
    fn number(&mut self) -> Option<()> {
        let start = self.i;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        let digits = |p: &mut Self| {
            let s = p.i;
            while matches!(p.peek(), Some(b'0'..=b'9')) {
                p.i += 1;
            }
            p.i > s
        };
        if !digits(self) {
            return None;
        }
        if self.peek() == Some(b'.') {
            self.i += 1;
            if !digits(self) {
                return None;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !digits(self) {
                return None;
            }
        }
        (self.i > start).then_some(())
    }
    /// Salta un valor cualquiera.
    fn skip(&mut self, depth: u32) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.peek()? {
            // Lo que se salta puede ser secreto (`oth` lleva primos).
            b'"' => self.string().map(|s| wipe(&mut s.into_bytes())),
            b't' => self.lit(b"true"),
            b'f' => self.lit(b"false"),
            b'n' => self.lit(b"null"),
            b'[' | b'{' => {
                let obj = self.next()? == b'{';
                let close = if obj { b'}' } else { b']' };
                self.ws();
                if self.peek() == Some(close) {
                    self.i += 1;
                    return Some(());
                }
                loop {
                    self.ws();
                    if obj {
                        self.string()?;
                        self.ws();
                        self.eat(b':')?;
                        self.ws();
                    }
                    self.skip(depth + 1)?;
                    self.ws();
                    match self.next()? {
                        b',' => continue,
                        c if c == close => return Some(()),
                        _ => return None,
                    }
                }
            }
            _ => self.number(),
        }
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// base64url sin relleno.
pub fn b64_encode(data: &[u8]) -> String {
    let mut o = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            o.push(B64[(n >> (18 - 6 * i)) as usize & 63] as char);
        }
    }
    o
}

/// base64url sin relleno (RFC 7515, 2): solo la forma canonica. `None` si no es valido.
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => {
                wipe(&mut out);
                return None;
            }
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    // Los bits sobrantes deben ser cero (codificacion canonica).
    if acc & ((1 << bits) - 1) != 0 {
        wipe(&mut out);
        return None;
    }
    wipe_words(std::slice::from_mut(&mut acc));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url() {
        for n in 0..40usize {
            let d: Vec<u8> = (0..n as u8).map(|x| x.wrapping_mul(37)).collect();
            let e = b64_encode(&d);
            assert!(!e.contains('='));
            assert_eq!(b64_decode(&e).unwrap(), d);
        }
        assert_eq!(b64_encode(b"\xfb\xff"), "-_8");
        assert!(b64_decode("a").is_none());
        assert!(b64_decode("ab+/").is_none());
        assert!(b64_decode("AB").is_none()); // bits sobrantes no nulos
        // Relleno: no es la forma canonica.
        assert!(b64_decode("AA==").is_none());
        assert!(b64_decode("AA====").is_none());
    }

    #[test]
    fn json_ida_y_vuelta() {
        let mut j = Jwk::default();
        j.kty = Some("oct".into());
        j.k = Some("AAEC".into());
        j.alg = Some("A128KW".into());
        j.key_ops = Some(vec!["wrapKey".into()]);
        j.ext = Some(true);
        let s = j.to_json();
        assert_eq!(std::str::from_utf8(&s).unwrap(), r#"{"kty":"oct","alg":"A128KW","k":"AAEC","key_ops":["wrapKey"],"ext":true}"#);
        assert_eq!(Jwk::from_json(&s).unwrap(), j);
    }

    /// Ni al leer ni al escribir crece ningun texto (cada vez que crece suelta lo que tenia sin borrar).
    #[test]
    fn los_textos_no_crecen() {
        let d = "A".repeat(1000);
        let j = Jwk::from_json(format!(r#"{{"d":"x","kty":"RSA","d":"{d}"}}"#).as_bytes()).unwrap();
        assert_eq!(j.d.as_ref().map(|s| (s.len(), s.capacity())), Some((1000, 1000)));
        // Con escapes, lo reservado es lo que ocupaba escrito.
        let escrito = r#"\u0041\n\\\"\ud83d\ude00\ud800"#.repeat(20);
        let k = Jwk::from_json(format!(r#"{{"k":"{escrito}"}}"#).as_bytes()).unwrap();
        let k = k.k.as_ref().unwrap();
        assert_eq!(*k, "A\n\\\"\u{1F600}\u{FFFD}".repeat(20));
        assert_eq!(k.capacity(), escrito.len());
        // Al escribir, el largo justo, tambien con escapes, listas vacias y sin miembros.
        let mut j = Jwk::default();
        let justo = |j: &Jwk| {
            let t = j.to_json();
            assert_eq!(t.capacity(), t.len(), "{}", String::from_utf8_lossy(&t));
        };
        justo(&j);
        j.key_ops = Some(Vec::new());
        justo(&j);
        j.ext = Some(false);
        j.key_ops = Some(vec!["sign".into(), "a\"b\\c\u{1}\u{e9}".into()]);
        j.d = Some("A".repeat(1000));
        j.kty = Some("RSA\n".into());
        justo(&j);
        j.ext = Some(true);
        justo(&j);
        assert_eq!(Jwk::from_json(&j.to_json()).unwrap(), j);
    }

    #[test]
    fn json_hostil() {
        assert!(Jwk::from_json(b"").is_none());
        assert!(Jwk::from_json(b"[]").is_none());
        assert!(Jwk::from_json(b"{\"kty\":5}").is_none());
        assert!(Jwk::from_json(b"{\"kty\":\"oct\"").is_none());
        assert!(Jwk::from_json(b"{\"kty\":\"oct\"} x").is_none());
        let j = Jwk::from_json(b" { \"x-otro\" : {\"a\":[1,2.5e3,null,true]}, \"kty\":\"oct\", \"oth\":[{}] } ").unwrap();
        assert_eq!(j.kty.as_deref(), Some("oct"));
        assert!(j.oth);
        // Anidamiento profundo: rechazo sin desbordar la pila.
        let deep = format!("{{\"z\":{}{}}}", "[".repeat(100_000), "]".repeat(100_000));
        assert!(Jwk::from_json(deep.as_bytes()).is_none());
        let deep = format!("{{\"z\":{}{}}}", "[".repeat(10), "]".repeat(10));
        assert!(Jwk::from_json(deep.as_bytes()).is_some());
        assert_eq!(Jwk::from_json(br#"{"kty":"\u00e9\ud83d\ude00"}"#).unwrap().kty.as_deref(), Some("\u{e9}\u{1F600}"));
        // Escape con signo: no son cuatro digitos.
        assert!(Jwk::from_json(br#"{"kty":"\u+06B"}"#).is_none());
        // Bytes al azar.
        let mut x: u32 = 7;
        let alphabet = b"{}[]\",:0123456789.eE-+truefalsnl \\u\"kty";
        for _ in 0..20000 {
            let n = (x % 30) as usize;
            let mut b = Vec::new();
            for _ in 0..n {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                b.push(alphabet[(x >> 16) as usize % alphabet.len()]);
            }
            let _ = Jwk::from_json(&b);
        }
    }
}
