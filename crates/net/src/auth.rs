//! Autenticacion HTTP `Basic` (RFC 7617): que pide un `WWW-Authenticate` y lo que contesto el
//! usuario, solo en memoria. Cada `Client` tiene lo suyo, asi que incognito va aparte.

use crate::headers::Headers;
use sillar_url::Url;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Lo que se lee de una cabecera y de una respuesta: lo escribe el servidor.
const MAX_VALUE: usize = 8192;
const MAX_ITEMS: usize = 64;
const MAX_REALM: usize = 1024;
const MAX_ENTRIES: usize = 128;
const MAX_DIRS: usize = 32;
/// Bytes de usuario y contrasena juntos.
const MAX_CREDENTIAL: usize = 2048;

/// El `realm` (vacio si no lo dice) del primer desafio `Basic` de la respuesta, si hay alguno. Una
/// cabecera puede traer varios desafios, y cada uno sus parametros, todo separado por comas.
pub fn basic_realm(headers: &Headers) -> Option<String> {
    headers.get_all("www-authenticate").filter(|v| v.len() <= MAX_VALUE).find_map(basic_in)
}

fn basic_in(value: &str) -> Option<String> {
    // El desafio en curso es `Basic`: su `realm`, si ya se vio.
    let mut basic: Option<Option<String>> = None;
    for item in items(value) {
        let (word, rest) = token(item.trim_start_matches([' ', '\t']));
        if word.is_empty() {
            continue;
        }
        let spaced = rest.trim_start_matches([' ', '\t']);
        let param = match spaced.strip_prefix('=') {
            Some(v) => Some((word, v)),
            None => {
                // Otro desafio: se acaba el anterior, y lo que sigue puede ser su primer parametro.
                if let Some(realm) = basic.take() {
                    return finish(realm);
                }
                // Pegado al esquema solo puede ir un espacio: `Basicx` o `Basic"` son otra cosa.
                if !rest.is_empty() && spaced.len() == rest.len() {
                    continue;
                }
                basic = word.eq_ignore_ascii_case("basic").then_some(None);
                let (name, rest) = token(spaced);
                rest.trim_start_matches([' ', '\t']).strip_prefix('=').map(|v| (name, v))
            }
        };
        if let (Some(realm @ None), Some((name, v))) = (&mut basic, param)
            && name.eq_ignore_ascii_case("realm")
        {
            *realm = Some(unquote(v.trim_matches([' ', '\t']))?);
        }
    }
    basic.and_then(finish)
}

fn finish(realm: Option<String>) -> Option<String> {
    let realm = realm.unwrap_or_default();
    (realm.len() <= MAX_REALM).then_some(realm)
}

/// Los trozos entre comas que no van dentro de comillas.
fn items(value: &str) -> impl Iterator<Item = &str> {
    let (mut quoted, mut escaped) = (false, false);
    value
        .split(move |c: char| {
            if escaped {
                escaped = false;
                return false;
            }
            escaped = quoted && c == '\\';
            quoted ^= c == '"';
            c == ',' && !quoted
        })
        .take(MAX_ITEMS)
}

/// El token del principio (puede ser vacio) y lo que sigue.
fn token(s: &str) -> (&str, &str) {
    let end = s.find(|c: char| !(c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c))).unwrap_or(s.len());
    s.split_at(end)
}

/// Un valor: un token, o una cadena entre comillas sin sus escapes. `None`: unas comillas que no
/// cierran.
fn unquote(v: &str) -> Option<String> {
    let Some(rest) = v.strip_prefix('"') else { return Some(v.to_string()) };
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => out.push(chars.next()?),
            c => out.push(c),
        }
    }
    None
}

pub(crate) fn basic(user: &str, password: &str) -> String {
    format!("Basic {}", sillar_codec::base64::encode(format!("{user}:{password}").as_bytes()))
}

struct Entry {
    origin: String,
    realm: String,
    /// El valor de `Authorization`.
    value: String,
    /// Directorios donde valio: ahi se manda sin esperar al 401 (RFC 7617, 2.2).
    dirs: Vec<String>,
}

/// Lo que contesto el usuario, por origen y `realm`.
#[derive(Default)]
pub struct AuthStore {
    entries: Mutex<Vec<Entry>>,
}

/// El directorio de la ruta de `url`, con su barra final.
fn dir(url: &Url) -> &str {
    let path = url.path();
    path.rfind('/').map_or("/", |i| &path[..=i])
}

fn add_dir(e: &mut Entry, dir: &str) {
    if !e.dirs.iter().any(|d| dir.starts_with(d.as_str())) {
        e.dirs.retain(|d| !d.starts_with(dir));
        if e.dirs.len() >= MAX_DIRS {
            e.dirs.remove(0);
        }
        e.dirs.push(dir.to_string());
    }
}

impl AuthStore {
    fn lock(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lo que el usuario contesto a `realm` en el origen de `url`. `false` si no cabe.
    pub fn set(&self, url: &Url, realm: &str, user: &str, password: &str) -> bool {
        if user.len() + password.len() > MAX_CREDENTIAL || realm.len() > MAX_REALM {
            return false;
        }
        let value = basic(user, password);
        let origin = url.origin().serialize();
        let mut g = self.lock();
        g.retain(|e| e.origin != origin || e.realm != realm);
        if g.len() >= MAX_ENTRIES {
            g.remove(0);
        }
        let mut e = Entry { origin, realm: realm.to_string(), value, dirs: Vec::new() };
        add_dir(&mut e, dir(url));
        g.push(e);
        true
    }

    /// Lo que se manda a `url` sin que lo haya pedido: lo del directorio mas hondo que la contiene.
    pub(crate) fn preemptive(&self, url: &Url) -> Option<String> {
        let origin = url.origin().serialize();
        let path = url.path();
        let g = self.lock();
        let mine = g.iter().filter(|e| e.origin == origin);
        let deepest = mine.filter_map(|e| e.dirs.iter().filter(|d| path.starts_with(d.as_str())).map(|d| d.len()).max().map(|n| (n, e)));
        deepest.max_by_key(|x| x.0).map(|x| x.1.value.clone())
    }

    /// Lo que se tiene para `realm` en el origen de `url`.
    pub(crate) fn for_realm(&self, url: &Url, realm: &str) -> Option<String> {
        let origin = url.origin().serialize();
        self.lock().iter().find(|e| e.origin == origin && e.realm == realm).map(|e| e.value.clone())
    }

    /// El servidor acepto lo de `realm` en `url`.
    pub(crate) fn accepted(&self, url: &Url, realm: &str) {
        let origin = url.origin().serialize();
        if let Some(e) = self.lock().iter_mut().find(|e| e.origin == origin && e.realm == realm) {
            add_dir(e, dir(url));
        }
    }

    /// El servidor no quiso `value`: se olvida (si mientras no se contesto otra cosa).
    pub(crate) fn rejected(&self, url: &Url, realm: &str, value: &str) {
        let origin = url.origin().serialize();
        self.lock().retain(|e| e.origin != origin || e.realm != realm || e.value != value);
    }

    pub(crate) fn clear(&self) {
        self.lock().clear();
    }

    /// Lo de los origenes de `site`.
    pub(crate) fn clear_site(&self, site: &sillar_url::Site) {
        self.lock().retain(|e| Url::parse(&e.origin).is_ok_and(|u| sillar_url::Site::from_url(&u) != *site));
    }

    /// No hay nada que mandar ni que reintentar.
    pub(crate) fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn realm(values: &[&str]) -> Option<String> {
        let mut h = Headers::new();
        for v in values {
            h.push_raw("www-authenticate".into(), (*v).to_string());
        }
        basic_realm(&h)
    }

    #[test]
    fn the_basic_challenge_is_found_among_any_others() {
        for (value, want) in [
            ("Basic realm=\"casa\"", Some("casa")),
            ("bAsIc REALM=casa", Some("casa")),
            ("Basic", Some("")),
            ("Basic ", Some("")),
            ("Basic charset=\"UTF-8\", realm=\"dos\"", Some("dos")),
            ("Basic realm = \"con huecos\" , charset=UTF-8", Some("con huecos")),
            ("Basic realm=\"coma, Digest nonce=\\\"x\"", Some("coma, Digest nonce=\"x")),
            ("Newauth realm=\"apps\", type=1, title=\"Login to \\\"apps\\\"\", Basic realm=\"simple\"", Some("simple")),
            ("Negotiate abc+/==, Basic realm=r", Some("r")),
            ("Digest realm=\"d\", nonce=\"n\", Basic realm=\"b\"", Some("b")),
            ("Digest realm=\"d\", nonce=\"n\", qop=\"auth\"", None),
            // El `realm` de otro desafio no es el de este.
            ("Basic, Digest realm=\"d\"", Some("")),
            // Nada de lo que va entre comillas es un desafio.
            ("Digest realm=\"a, Basic realm=b\"", None),
            ("Bearer error_description=\"\\\", Basic realm=x\"", None),
            // Texto torcido.
            ("", None),
            (",,, ,", None),
            ("=Basic", None),
            ("\"Basic\"", None),
            ("Basicx realm=a", None),
            ("Basic\"realm\"", None),
            ("Basic realm=\"sin cerrar", None),
            ("Basic realm=\"escape al final\\", None),
            ("realm=\"a\"", None),
        ] {
            assert_eq!(realm(&[value]).as_deref(), want, "{value:?}");
        }
    }

    #[test]
    fn repeated_headers_and_oversized_values() {
        assert_eq!(realm(&["Digest realm=\"d\"", "Basic realm=\"b\""]).as_deref(), Some("b"));
        assert_eq!(realm(&[]), None);
        let long = "r".repeat(MAX_REALM + 1);
        assert_eq!(realm(&[&format!("Basic realm=\"{long}\"")]), None);
        assert_eq!(realm(&[&format!("Basic x={}", "y".repeat(MAX_VALUE))]), None);
        let many = format!("{}Basic realm=tarde", "a,".repeat(MAX_ITEMS));
        assert_eq!(realm(&[&many]), None);
        // Bytes al azar en trozos que la sintaxis usa: no cae y no inventa.
        let parts = ["Basic", " ", ",", "=", "\"", "\\", "realm", "é", "\t", "x"];
        let mut seed = 0x2545_f491_u64;
        for _ in 0..4000 {
            let mut v = String::new();
            for _ in 0..(seed % 24) {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                v.push_str(parts[(seed >> 33) as usize % parts.len()]);
            }
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            if realm(&[&v]).is_some() {
                assert!(v.to_ascii_lowercase().contains("basic"), "{v:?}");
            }
        }
    }

    #[test]
    fn credentials_are_kept_by_origin_and_realm_and_sent_ahead_only_where_they_worked() {
        let url = |s: &str| Url::parse(s).unwrap();
        let s = AuthStore::default();
        assert!(s.set(&url("http://a.test/uno/dos/pagina"), "r", "u", "clave"));
        let value = "Basic dTpjbGF2ZQ==";
        assert_eq!(s.preemptive(&url("http://a.test/uno/dos/otra")).as_deref(), Some(value));
        assert_eq!(s.preemptive(&url("http://a.test/uno/dos/tres/x")).as_deref(), Some(value));
        assert_eq!(s.preemptive(&url("http://a.test/uno/x")), None);
        assert_eq!(s.for_realm(&url("http://a.test/uno/x"), "r").as_deref(), Some(value));
        for other in ["https://a.test/uno/dos/x", "http://a.test:8080/uno/dos/x", "http://b.test/uno/dos/x"] {
            assert_eq!(s.preemptive(&url(other)), None, "{other}");
            assert_eq!(s.for_realm(&url(other), "r"), None, "{other}");
        }
        assert_eq!(s.for_realm(&url("http://a.test/uno/x"), "otro"), None);
        s.accepted(&url("http://a.test/uno/x"), "r");
        assert_eq!(s.preemptive(&url("http://a.test/uno/x")).as_deref(), Some(value));
        // La que manda el directorio mas hondo.
        assert!(s.set(&url("http://a.test/uno/dos/x"), "hondo", "v", "w"));
        assert_eq!(s.preemptive(&url("http://a.test/uno/dos/y")).as_deref(), Some("Basic djp3"));
        assert_eq!(s.preemptive(&url("http://a.test/uno/y")).as_deref(), Some(value));
        s.rejected(&url("http://a.test/x"), "r", "Basic otra");
        assert!(s.for_realm(&url("http://a.test/x"), "r").is_some());
        s.rejected(&url("http://a.test/x"), "r", value);
        assert!(s.for_realm(&url("http://a.test/x"), "r").is_none());
        assert!(!s.set(&url("http://a.test/"), "r", &"u".repeat(MAX_CREDENTIAL), "c"));
        s.clear();
        assert!(s.is_empty());
    }
}
