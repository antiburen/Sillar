//! Almacen de contrasenas: solo en el proceso navegador y, en disco, cifrado con DPAPI (la clave
//! del usuario de Windows) dentro del perfil. Las credenciales son de un origen exacto
//! (esquema, host y puerto), como en Chrome: una de `https://a.example` no vale en
//! `https://b.a.example` ni en `http://a.example`.
//!
//! Las del cuadro de usuario y contrasena del navegador (HTTP `Basic`) van aparte, por origen y
//! `realm`: no se ofrecen en formularios ni las de formularios en ese cuadro, y se guardan en su
//! propio archivo (`http.rs`), de modo que `contrasenas.bin` lo sigue entendiendo una version
//! anterior.
//!
//! Cada entrada se senala por su [`EntryId`], nunca por su puesto: anadir, quitar o juntar lo no
//! leido no hace que lo ya pintado senale a otra.

use super::EntryId;
use super::http::{self, Http, Logins};
use super::sealed::{Kept, Sealed, get_list, put_list};
use crate::pending::Note;
use crate::profile;
use sillar_protocol::autofill::{FormKind, MAX_VALUE, SubmittedForm};
use sillar_protocol::wire::{DecodeError, Reader, Wire, Writer};
use sillar_url::Origin;
use std::path::Path;

/// Credenciales guardadas como maximo.
pub const MAX_CREDENTIALS: usize = 10_000;
/// Sitios marcados como «nunca» como maximo.
pub const MAX_NEVER: usize = 10_000;
const FILE: &str = "contrasenas.bin";
/// Ofrecer guardar contrasenas (encendido por defecto).
pub const PREF_OFFER_SAVE: u32 = 1;
/// Autorrelleno de direcciones (apagado por defecto).
pub const PREF_ADDRESSES: u32 = 2;
/// Ofrecer lo guardado en incognito (apagado por defecto).
pub const PREF_INCOGNITO: u32 = 4;
pub const DEFAULT_PREFS: u32 = PREF_OFFER_SAVE;
const ENTROPY: &[u8] = b"sillar-contrasenas-v1";
/// Clases de borrado apuntado: una credencial (origen y usuario) y un sitio de «nunca».
const CREDENTIAL: u8 = 1;
const NEVER: u8 = 2;

#[derive(Clone, PartialEq)]
pub struct Credential {
    /// Origen serializado (`https://example.org`).
    pub origin: String,
    pub username: String,
    pub password: String,
    pub created: i64,
    pub last_used: i64,
    pub times_used: u32,
}

/// Sin la contrasena: un `{:?}` puede acabar en un registro.
impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credential").field("origin", &self.origin).field("username", &self.username).finish_non_exhaustive()
    }
}

impl Wire for Credential {
    fn put(&self, w: &mut Writer) {
        self.origin.put(w);
        self.username.put(w);
        self.password.put(w);
        self.created.put(w);
        self.last_used.put(w);
        self.times_used.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Credential, DecodeError> {
        Ok(Credential {
            origin: Wire::get(r)?,
            username: Wire::get(r)?,
            password: Wire::get(r)?,
            created: Wire::get(r)?,
            last_used: Wire::get(r)?,
            times_used: Wire::get(r)?,
        })
    }
}

/// Una credencial de formulario.
struct Form {
    id: EntryId,
    c: Credential,
}

impl Form {
    fn new(c: Credential) -> Form {
        Form { id: EntryId::new(), c }
    }

    fn is(&self, origin: &str, username: &str) -> bool {
        self.c.origin == origin && self.c.username == username
    }
}

/// Lo de `contrasenas.bin`, tal como lo publico la primera version.
struct Forms {
    entries: Vec<Form>,
    never: Vec<String>,
    prefs: u32,
}

impl Default for Forms {
    fn default() -> Forms {
        Forms { entries: Vec::new(), never: Vec::new(), prefs: DEFAULT_PREFS }
    }
}

impl Kept for Forms {
    const FILE: &'static str = FILE;
    const ENTROPY: &'static [u8] = ENTROPY;
    type Saved = Forms;

    fn decode(data: &[u8]) -> Option<Forms> {
        let mut r = Reader::new(data);
        let entries = get_list::<Credential>(&mut r, MAX_CREDENTIALS).ok()?.into_iter().map(Form::new).collect();
        let never = get_list(&mut r, MAX_NEVER).ok()?;
        let prefs = r.u32().ok()?;
        r.finish().ok()?;
        Some(Forms { entries, never, prefs })
    }

    fn encode(&self, w: &mut Writer) {
        put_list(w, &self.entries.iter().map(|f| f.c.clone()).collect::<Vec<_>>());
        put_list(w, &self.never);
        w.u32(self.prefs);
    }

    fn take(&mut self, saved: Forms) {
        *self = saved;
    }

    fn join(&mut self, mut saved: Forms, gone: &[Note]) {
        let was = |kind: u8, what: &str| gone.iter().any(|n| n.kind == kind && n.what == what);
        saved.entries.retain(|f| !was(CREDENTIAL, &format!("{}\t{}", f.c.origin, f.c.username)));
        saved.never.retain(|o| !was(NEVER, o));
        saved.entries.truncate(MAX_CREDENTIALS);
        // Lo de ahora manda, y sigue con su numero: hay pantallas que lo senalan.
        for f in std::mem::replace(&mut self.entries, saved.entries) {
            match self.entries.iter().position(|d| d.is(&f.c.origin, &f.c.username)) {
                Some(i) => self.entries[i] = f,
                None if self.entries.len() < MAX_CREDENTIALS => self.entries.push(f),
                None => {}
            }
        }
        for o in std::mem::replace(&mut self.never, saved.never) {
            if !self.never.contains(&o) && self.never.len() < MAX_NEVER {
                self.never.push(o);
            }
        }
        if self.prefs == DEFAULT_PREFS {
            self.prefs = saved.prefs;
        }
    }

    /// Las preferencias se quedan.
    fn wipe(&mut self) {
        self.entries.clear();
        self.never.clear();
    }
}

/// Con que se apunta en «nunca» lo de un `realm`; un origen no lleva tabuladores.
fn never_key(origin: &str, realm: &str) -> String {
    format!("{origin}\t{}", clean(realm))
}

/// Lo que se ofrece tras enviar un formulario.
#[derive(Clone, PartialEq, Eq)]
pub enum Offer {
    /// Guardar una credencial nueva.
    Save { origin: String, username: String, password: String },
    /// Cambiar la contrasena de una guardada.
    Update { origin: String, username: String, password: String },
    /// Guardar o cambiar (`update`) la de un `realm` HTTP.
    Http { origin: String, realm: String, username: String, password: String, update: bool },
}

/// Sin la contrasena.
impl std::fmt::Debug for Offer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self {
            Offer::Save { .. } => "Save",
            Offer::Update { .. } => "Update",
            Offer::Http { .. } => "Http",
        };
        f.debug_struct(kind).field("origin", &self.origin()).field("username", &self.username()).finish_non_exhaustive()
    }
}

impl Offer {
    pub fn origin(&self) -> &str {
        match self {
            Offer::Save { origin, .. } | Offer::Update { origin, .. } | Offer::Http { origin, .. } => origin,
        }
    }
    pub fn username(&self) -> &str {
        match self {
            Offer::Save { username, .. } | Offer::Update { username, .. } | Offer::Http { username, .. } => username,
        }
    }
    /// Cambia una guardada en vez de anadir otra.
    pub fn is_update(&self) -> bool {
        matches!(self, Offer::Update { .. } | Offer::Http { update: true, .. })
    }
    /// Lo que «nunca» apunta: el origen, y con HTTP tambien su `realm`.
    pub fn never_key(&self) -> String {
        match self {
            Offer::Http { origin, realm, .. } => never_key(origin, realm),
            _ => self.origin().to_string(),
        }
    }
}

fn clean(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).collect();
    if s.len() <= MAX_VALUE {
        return s;
    }
    let mut end = MAX_VALUE;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// Lo guardado: lo de formularios y lo HTTP, cada cosa en su archivo.
#[derive(Default)]
pub struct PasswordStore {
    forms: Sealed<Forms>,
    http: Sealed<Logins>,
}

impl PasswordStore {
    /// Sin disco (pruebas).
    pub fn memory() -> PasswordStore {
        PasswordStore::default()
    }

    pub fn pref(&self, bit: u32) -> bool {
        self.forms.data.prefs & bit != 0
    }

    pub fn set_pref(&mut self, bit: u32, on: bool) {
        let prefs = &mut self.forms.data.prefs;
        *prefs = if on { *prefs | bit } else { *prefs & !bit };
        self.forms.dirty = true;
    }

    /// Lee lo guardado en el perfil (ver `sealed.rs`).
    pub fn open(dir: Option<&Path>) -> PasswordStore {
        PasswordStore { forms: Sealed::open(dir), http: Sealed::open(dir) }
    }

    /// Algo de lo guardado no se ha podido leer (todavia).
    pub fn unread(&self) -> bool {
        self.unread_files() > 0
    }

    /// Cuantos de sus archivos siguen sin leer.
    pub fn unread_files(&self) -> usize {
        usize::from(self.forms.unread()) + usize::from(self.http.unread())
    }

    /// Lo de formularios no se puede leer ni guardar, tampoco lo de al lado.
    pub fn blocked(&self) -> bool {
        self.forms.blocked()
    }

    /// Escribe si hubo cambios. `false` si queda algo sin escribir.
    pub fn save(&mut self) -> bool {
        let forms = self.forms.save();
        self.http.save() && forms
    }

    /// Las de formularios.
    pub fn all(&self) -> Vec<&Credential> {
        self.forms.data.entries.iter().map(|f| &f.c).collect()
    }

    /// Las HTTP, con su `realm`.
    pub fn http(&self) -> impl Iterator<Item = (&str, &Credential)> {
        self.http.data.entries.iter().map(|h| (h.realm.as_str(), &h.c))
    }

    pub fn len(&self) -> usize {
        self.forms.data.entries.len() + self.http.data.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// La credencial `id`, de formulario o HTTP. `None` si ya no esta.
    pub fn get(&self, id: EntryId) -> Option<&Credential> {
        self.form(id).or_else(|| self.login(id).map(|h| &h.c))
    }

    /// La de formulario `id`: lo unico que puede ir a una pagina.
    pub fn form(&self, id: EntryId) -> Option<&Credential> {
        self.forms.data.entries.iter().find(|f| f.id == id).map(|f| &f.c)
    }

    fn login(&self, id: EntryId) -> Option<&Http> {
        self.http.data.entries.iter().find(|h| h.id == id)
    }

    /// La credencial `id` para cambiarla: su archivo queda por escribir.
    fn get_mut(&mut self, id: EntryId) -> Option<&mut Credential> {
        if let Some(f) = self.forms.data.entries.iter_mut().find(|f| f.id == id) {
            self.forms.dirty = true;
            return Some(&mut f.c);
        }
        let h = self.http.data.entries.iter_mut().find(|h| h.id == id)?;
        self.http.dirty = true;
        Some(&mut h.c)
    }

    /// El `realm` de la credencial `id`, si es HTTP.
    pub fn realm(&self, id: EntryId) -> Option<&str> {
        self.login(id).map(|h| h.realm.as_str())
    }

    /// La HTTP de `realm` en ese origen exacto que se uso por ultima vez.
    pub fn http_for(&self, origin: &Origin, realm: &str) -> Option<EntryId> {
        if origin.is_opaque() {
            return None;
        }
        let (o, realm) = (origin.serialize(), clean(realm));
        let mine = self.http.data.entries.iter().filter(|h| h.c.origin == o && h.realm == realm);
        mine.max_by_key(|h| h.c.last_used).map(|h| h.id)
    }

    /// La HTTP que ya es esta, para anotar que se uso.
    pub fn http_same(&self, origin: &Origin, realm: &str, username: &str, password: &str) -> Option<EntryId> {
        let (o, realm) = (origin.serialize(), clean(realm));
        self.http.data.entries.iter().find(|h| h.is(&o, &realm, username) && h.c.password == password).map(|h| h.id)
    }

    /// Que ofrecer cuando el servidor acepta lo contestado a `realm`. `None`: ya guardada igual,
    /// «nunca», sin contrasena o con algo que no se guardaria tal cual.
    pub fn offer_http(&self, origin: &Origin, realm: &str, username: &str, password: &str) -> Option<Offer> {
        let as_is = |s: &str| clean(s) == s;
        if self.http.blocked() || origin.is_opaque() || password.is_empty() || !as_is(username) || !as_is(password) {
            return None;
        }
        let (origin_text, realm) = (origin.serialize(), clean(realm));
        if self.is_never(&never_key(&origin_text, &realm)) || self.http_same(origin, &realm, username, password).is_some() {
            return None;
        }
        let update = self.http.data.entries.iter().any(|h| h.is(&origin_text, &realm, username));
        Some(Offer::Http { origin: origin_text, realm, username: username.into(), password: password.into(), update })
    }

    /// Las credenciales de formulario de un origen exacto, las mas usadas primero.
    pub fn for_origin(&self, origin: &Origin) -> Vec<EntryId> {
        if origin.is_opaque() {
            return Vec::new();
        }
        let o = origin.serialize();
        let mut v: Vec<&Form> = self.forms.data.entries.iter().filter(|f| f.c.origin == o).collect();
        v.sort_by(|a, b| {
            let (x, y) = (&a.c, &b.c);
            y.times_used.cmp(&x.times_used).then(y.last_used.cmp(&x.last_used)).then(x.username.cmp(&y.username))
        });
        v.into_iter().map(|f| f.id).collect()
    }

    /// Las credenciales cuyo sitio o usuario contiene `query` (sin distinguir mayusculas), por sitio.
    pub fn search(&self, query: &str) -> Vec<EntryId> {
        let q = query.trim().to_lowercase();
        let forms = self.forms.data.entries.iter().map(|f| (f.id, &f.c));
        let all = forms.chain(self.http.data.entries.iter().map(|h| (h.id, &h.c)));
        let mut v: Vec<(EntryId, &Credential)> =
            all.filter(|(_, c)| q.is_empty() || c.origin.to_lowercase().contains(&q) || c.username.to_lowercase().contains(&q)).collect();
        v.sort_by(|(_, x), (_, y)| display_origin(&x.origin).cmp(&display_origin(&y.origin)).then(x.username.cmp(&y.username)));
        v.into_iter().map(|x| x.0).collect()
    }

    /// Los «nunca» de un ambito HTTP (`origen<tab>realm`) van en el archivo de las HTTP.
    pub fn is_never(&self, key: &str) -> bool {
        let list = if key.contains('\t') { &self.http.data.never } else { &self.forms.data.never };
        list.iter().any(|o| o == key)
    }

    /// Los de formularios y despues los de ambitos HTTP.
    pub fn never_list(&self) -> Vec<&str> {
        self.forms.data.never.iter().chain(&self.http.data.never).map(String::as_str).collect()
    }

    pub fn set_never(&mut self, key: &str, never: bool) {
        let (list, dirty) = if key.contains('\t') {
            if !never {
                self.http.forget(http::NEVER, key.to_string());
            }
            (&mut self.http.data.never, &mut self.http.dirty)
        } else {
            if !never {
                self.forms.forget(NEVER, key.to_string());
            }
            (&mut self.forms.data.never, &mut self.forms.dirty)
        };
        list.retain(|o| o != key);
        if never && list.len() < MAX_NEVER {
            list.push(key.to_string());
        }
        *dirty = true;
    }

    /// Que ofrecer al enviarse `form` en `origin`. `None` si no hay nada que hacer (ya
    /// guardada igual, el sitio esta en «nunca» o el origen no es valido).
    pub fn offer(&self, origin: &Origin, form: &SubmittedForm) -> Option<Offer> {
        if self.blocked() || origin.is_opaque() || !form.is_valid() {
            return None;
        }
        let o = origin.serialize();
        if self.is_never(&o) {
            return None;
        }
        let user = clean(form.username.trim());
        let pass = clean(&form.password);
        let mine: Vec<&Credential> = self.forms.data.entries.iter().map(|f| &f.c).filter(|c| c.origin == o).collect();
        let found = match form.kind {
            FormKind::Change if user.is_empty() => mine.iter().find(|c| !form.old_password.is_empty() && c.password == form.old_password).copied(),
            _ => mine.iter().find(|c| c.username == user).copied(),
        };
        match found {
            Some(c) if c.password == pass => None,
            Some(c) => Some(Offer::Update { origin: o, username: c.username.clone(), password: pass }),
            // Sin usuario, una contrasena ya guardada para el sitio no se repite.
            None if user.is_empty() && mine.iter().any(|c| c.password == pass) => None,
            None => Some(Offer::Save { origin: o, username: user, password: pass }),
        }
    }

    /// Aplica una oferta aceptada.
    pub fn accept(&mut self, offer: &Offer) {
        let now = profile::now();
        let new = |origin: &str, username: &str, password: &str| Credential {
            origin: origin.into(),
            username: username.into(),
            password: password.into(),
            created: now,
            last_used: now,
            times_used: 0,
        };
        let key = offer.never_key();
        match offer {
            Offer::Http { origin, realm, username, password, .. } => {
                let entries = &mut self.http.data.entries;
                if let Some(h) = entries.iter_mut().find(|h| h.is(origin, realm, username)) {
                    h.c.password = password.clone();
                    h.c.last_used = now;
                } else if entries.len() < MAX_CREDENTIALS {
                    entries.push(Http::new(realm.clone(), new(origin, username, password)));
                }
                self.http.data.never.retain(|o| *o != key);
                self.http.forget(http::NEVER, key);
                self.http.dirty = true;
            }
            Offer::Save { origin, username, password } | Offer::Update { origin, username, password } => {
                let entries = &mut self.forms.data.entries;
                if let Some(f) = entries.iter_mut().find(|f| f.is(origin, username)) {
                    f.c.password = password.clone();
                    f.c.last_used = now;
                } else if entries.len() < MAX_CREDENTIALS {
                    entries.push(Form::new(new(origin, username, password)));
                }
                self.forms.data.never.retain(|o| *o != key);
                self.forms.forget(NEVER, key);
                self.forms.dirty = true;
            }
        }
    }

    /// Anota que se uso una credencial para rellenar.
    pub fn used(&mut self, id: EntryId) {
        if let Some(c) = self.get_mut(id) {
            c.times_used = c.times_used.saturating_add(1);
            c.last_used = profile::now();
        }
    }

    /// Cambia usuario y contrasena. `false` si ya no esta, o si ya hay otra con ese usuario en el
    /// sitio (y el ambito).
    pub fn edit(&mut self, id: EntryId, username: &str, password: &str) -> bool {
        let (u, p) = (clean(username.trim()), clean(password));
        let Some((origin, old)) = self.get(id).map(|c| (c.origin.clone(), c.username.clone())) else { return false };
        let realm = self.realm(id).map(str::to_string);
        let taken = match &realm {
            Some(r) => self.http.data.entries.iter().any(|h| h.id != id && h.is(&origin, r, &u)),
            None => self.forms.data.entries.iter().any(|f| f.id != id && f.is(&origin, &u)),
        };
        if p.is_empty() || taken {
            return false;
        }
        if old != u {
            match &realm {
                Some(r) => self.http.forget(http::LOGIN, Http::note(&origin, r, &old)),
                None => self.forms.forget(CREDENTIAL, format!("{origin}\t{old}")),
            }
        }
        let Some(c) = self.get_mut(id) else { return false };
        c.username = u;
        c.password = p;
        true
    }

    /// Quita la credencial `id`; `None` si ya no esta, y entonces no se toca nada.
    pub fn remove(&mut self, id: EntryId) -> Option<Credential> {
        if let Some(i) = self.http.data.entries.iter().position(|h| h.id == id) {
            // Lo apartado puede tener lo que se esta borrando.
            self.http.purge();
            let gone = self.http.data.entries.remove(i);
            self.http.forget(http::LOGIN, Http::note(&gone.c.origin, &gone.realm, &gone.c.username));
            self.http.dirty = true;
            return Some(gone.c);
        }
        let i = self.forms.data.entries.iter().position(|f| f.id == id)?;
        self.forms.purge();
        let gone = self.forms.data.entries.remove(i).c;
        self.forms.forget(CREDENTIAL, format!("{}\t{}", gone.origin, gone.username));
        self.forms.dirty = true;
        Some(gone)
    }

    /// Anade o actualiza (importacion). `false` si no cabe o no es valida.
    pub fn upsert(&mut self, origin: &Origin, username: &str, password: &str) -> bool {
        if self.blocked() || origin.is_opaque() || password.is_empty() || password.len() > MAX_VALUE || username.len() > MAX_VALUE {
            return false;
        }
        let offer = Offer::Save { origin: origin.serialize(), username: clean(username.trim()), password: clean(password) };
        let entries = &self.forms.data.entries;
        if entries.len() >= MAX_CREDENTIALS && !entries.iter().any(|f| f.is(offer.origin(), offer.username())) {
            return false;
        }
        let never = self.forms.data.never.clone();
        self.accept(&offer);
        // Importar no quita el «nunca», tampoco el que aun no se ha leido.
        self.forms.data.never = never;
        true
    }

    /// Borra todo (borrar datos de navegacion con contrasenas), tambien lo que no se ha leido.
    pub fn clear(&mut self) {
        self.forms.clear();
        self.http.clear();
    }
}

/// Sitio tal como se muestra: el host sin `https://`.
pub fn display_origin(origin: &str) -> String {
    origin.strip_prefix("https://").unwrap_or(origin).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_url::Url;

    fn origin(u: &str) -> Origin {
        Url::parse(u).unwrap().origin()
    }

    fn form(kind: FormKind, user: &str, pass: &str, old: &str) -> SubmittedForm {
        SubmittedForm { kind, username: user.into(), password: pass.into(), old_password: old.into() }
    }

    #[test]
    fn save_update_and_never() {
        let mut s = PasswordStore::memory();
        let o = origin("https://example.org/login");
        let offer = s.offer(&o, &form(FormKind::Login, "ana", "uno", "")).unwrap();
        assert_eq!(offer, Offer::Save { origin: "https://example.org".into(), username: "ana".into(), password: "uno".into() });
        s.accept(&offer);
        // La misma: nada que ofrecer.
        assert_eq!(s.offer(&o, &form(FormKind::Login, "ana", "uno", "")), None);
        // Otra contrasena: actualizar.
        let up = s.offer(&o, &form(FormKind::Login, "ana", "dos", "")).unwrap();
        assert!(matches!(up, Offer::Update { .. }));
        s.accept(&up);
        assert_eq!(s.all()[0].password, "dos");
        assert_eq!(s.len(), 1);
        // Cambio de contrasena sin usuario: se encuentra por la anterior.
        let ch = s.offer(&o, &form(FormKind::Change, "", "tres", "dos")).unwrap();
        assert_eq!(ch, Offer::Update { origin: "https://example.org".into(), username: "ana".into(), password: "tres".into() });
        // Nunca para este sitio.
        s.set_never("https://example.org", true);
        assert_eq!(s.offer(&o, &form(FormKind::Login, "luis", "x", "")), None);
        // Origen exacto: otro esquema, subdominio o puerto son otros sitios.
        assert!(s.for_origin(&origin("http://example.org/")).is_empty());
        assert!(s.for_origin(&origin("https://www.example.org/")).is_empty());
        assert!(s.for_origin(&origin("https://example.org:8443/")).is_empty());
        assert_eq!(s.for_origin(&origin("https://example.org/otra")).len(), 1);
        assert!(s.offer(&Origin::new_opaque(), &form(FormKind::Login, "a", "b", "")).is_none());
    }

    #[test]
    fn edit_remove_and_search() {
        let mut s = PasswordStore::memory();
        s.upsert(&origin("https://b.example/"), "zoe", "1");
        s.upsert(&origin("https://a.example/"), "ana", "2");
        s.upsert(&origin("https://a.example/"), "luis", "3");
        assert_eq!(s.search("").iter().map(|&i| s.get(i).unwrap().username.as_str()).collect::<Vec<_>>(), ["ana", "luis", "zoe"]);
        assert_eq!(s.search("").iter().collect::<std::collections::HashSet<_>>().len(), 3, "cada una con su numero");
        assert_eq!(s.search("ZO").len(), 1);
        let i = s.search("luis")[0];
        assert!(!s.edit(i, "ana", "x"), "usuario repetido en el sitio");
        assert!(!s.edit(i, "luis", ""), "sin contrasena");
        assert!(s.edit(i, "luisa", "nueva"));
        assert_eq!(s.get(i).unwrap().username, "luisa");
        s.remove(i);
        assert_eq!(s.len(), 2);
    }

    /// Lo que senalaba a una entrada no senala a otra cuando la lista cambia, y con la entrada ya
    /// quitada no hace nada.
    #[test]
    fn an_entry_keeps_its_number_and_a_removed_one_points_at_nothing() {
        let mut s = PasswordStore::memory();
        let o = origin("https://example.org/");
        let offer = s.offer_http(&o, "casa", "ana", "uno").unwrap();
        s.accept(&offer);
        let http = s.http_for(&o, "casa").unwrap();
        // Anadir una de formulario no mueve la HTTP.
        s.upsert(&o, "eva", "dos");
        assert_eq!(s.get(http).unwrap().username, "ana");
        assert_eq!(s.form(http), None, "una HTTP no es de formulario");
        let form = s.for_origin(&o)[0];
        assert_eq!((s.form(form).unwrap().username.as_str(), s.realm(form)), ("eva", None));
        assert!(s.remove(form).is_some());
        assert_eq!(s.get(form), None);
        // Quitada, nada de lo que se haga con su numero toca a las demas.
        assert!(!s.edit(form, "intruso", "x"));
        assert_eq!(s.remove(form), None);
        s.used(form);
        let kept = s.get(http).unwrap();
        assert_eq!((kept.username.as_str(), kept.password.as_str(), kept.times_used, s.len()), ("ana", "uno", 0, 1));
        // Ni la que se vuelve a guardar igual hereda el numero.
        s.upsert(&o, "eva", "dos");
        assert_ne!(s.for_origin(&o)[0], form);
        // Otro almacen tampoco repite los de este.
        let mut t = PasswordStore::memory();
        t.upsert(&o, "eva", "dos");
        assert_eq!(s.get(t.for_origin(&o)[0]), None);
    }

    const HTTP_FILE: &str = <Logins as Kept>::FILE;

    /// Con las HTTP aparte, `contrasenas.bin` es el de la primera version publicada: una anterior lo
    /// lee entero.
    #[test]
    fn the_forms_file_keeps_the_published_layout() {
        crate::seal_for_tests();
        let d = std::env::temp_dir().join(format!("sillar-contrasenas-formato-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut s = PasswordStore::open(Some(&d));
        let o = origin("https://example.org/");
        s.upsert(&o, "eva", "formulario");
        s.set_never("https://nunca.example", true);
        let login = s.offer_http(&o, "casa", "ana", "uno").unwrap();
        s.accept(&login);
        s.set_never(&never_key("https://example.org", "sotano"), true);
        assert_eq!(s.never_list(), ["https://nunca.example", "https://example.org\tsotano"]);
        assert!(s.save());
        let data = profile::load_file(&d.join("contrasenas.bin"), Some(b"sillar-contrasenas-v1")).unwrap();
        // Como lee la version publicada: credenciales y «nunca» por trozos, preferencias y nada mas.
        let mut r = Reader::new(&data);
        let mut users = Vec::new();
        for _ in 0..r.u32().unwrap() {
            users.extend(Vec::<Credential>::get(&mut r).unwrap().into_iter().map(|c| c.username));
        }
        let mut never = Vec::new();
        for _ in 0..r.u32().unwrap() {
            never.append(&mut Vec::<String>::get(&mut r).unwrap());
        }
        assert_eq!(r.u32().unwrap(), DEFAULT_PREFS);
        r.finish().unwrap();
        assert_eq!((users, never), (vec!["eva".to_string()], vec!["https://nunca.example".to_string()]));
        let t = PasswordStore::open(Some(&d));
        assert!(t.is_never("https://example.org\tsotano") && t.is_never("https://nunca.example"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn clearing_everything_takes_the_http_logins_too() {
        crate::seal_for_tests();
        let d = std::env::temp_dir().join(format!("sillar-contrasenas-todo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut s = PasswordStore::open(Some(&d));
        let o = origin("https://example.org/");
        s.upsert(&o, "eva", "formulario");
        let login = s.offer_http(&o, "casa", "ana", "uno").unwrap();
        s.accept(&login);
        s.set_never(&never_key("https://example.org", "sotano"), true);
        s.set_pref(PREF_ADDRESSES, true);
        assert!(s.save());
        s.clear();
        assert!(s.is_empty() && s.never_list().is_empty());
        assert!(s.save());
        let t = PasswordStore::open(Some(&d));
        assert!(t.is_empty() && t.never_list().is_empty() && t.pref(PREF_ADDRESSES));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Lo HTTP guardado mientras no se podia leer lo de antes sirve en el arranque siguiente y se
    /// junta con ello: no se pierde ni lo uno ni lo otro.
    #[cfg(windows)]
    #[test]
    fn http_logins_saved_while_unread_join_what_there_was() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("sillar-contrasenas-http-juntar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut s = PasswordStore::open(Some(&d));
        let o = origin("https://example.org/");
        let login = |s: &mut PasswordStore, realm: &str, user: &str, pass: &str| {
            let offer = s.offer_http(&o, realm, user, pass).unwrap();
            s.accept(&offer);
        };
        login(&mut s, "casa", "ana", "uno");
        assert!(s.save());
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(d.join(HTTP_FILE)).unwrap();
        let mut s = PasswordStore::open(Some(&d));
        assert!(s.unread() && s.is_empty());
        login(&mut s, "casa", "luis", "dos");
        s.set_never(&never_key("https://example.org", "sotano"), true);
        assert!(s.save(), "al lado");
        // Otro arranque, todavia tomado: lo de al lado esta.
        let mut s = PasswordStore::open(Some(&d));
        assert_eq!(saved_http(&s), [("casa", "luis", "dos")]);
        assert!(s.is_never("https://example.org\tsotano"));
        assert!(s.save());
        drop(held);
        let mut s = PasswordStore::open(Some(&d));
        assert!(!s.unread());
        assert_eq!(saved_http(&s), [("casa", "ana", "uno"), ("casa", "luis", "dos")]);
        assert!(s.is_never("https://example.org\tsotano"));
        assert!(s.save());
        assert!(!d.join(format!("{HTTP_FILE}.entretanto")).exists(), "ya esta junto");
        assert_eq!(saved_http(&PasswordStore::open(Some(&d))).len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Cambiar el usuario de una HTTP sin haber leido lo de antes no deja volver al anterior.
    #[cfg(windows)]
    #[test]
    fn an_http_login_renamed_while_unread_does_not_come_back_twice() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("sillar-contrasenas-http-nombre-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut s = PasswordStore::open(Some(&d));
        let o = origin("https://example.org/");
        let offer = s.offer_http(&o, "casa", "ana", "uno").unwrap();
        s.accept(&offer);
        assert!(s.save());
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(d.join(HTTP_FILE)).unwrap();
        let mut s = PasswordStore::open(Some(&d));
        let offer = s.offer_http(&o, "casa", "ana", "dos").unwrap();
        s.accept(&offer);
        let id = s.http_for(&o, "casa").unwrap();
        assert!(s.edit(id, "nueva", "tres"));
        assert!(s.save());
        drop(held);
        assert_eq!(saved_http(&PasswordStore::open(Some(&d))), [("casa", "nueva", "tres")]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// El usuario no se repite dentro de un origen y un `realm`; en otro `realm`, o en los
    /// formularios, si.
    #[test]
    fn an_http_user_may_repeat_in_another_realm() {
        let mut s = PasswordStore::memory();
        let o = origin("https://example.org/");
        for (realm, user) in [("a", "ana"), ("b", "eva"), ("b", "luis")] {
            let offer = s.offer_http(&o, realm, user, "x").unwrap();
            s.accept(&offer);
        }
        s.upsert(&o, "zoe", "formulario");
        let eva = s.search("eva")[0];
        assert!(!s.edit(eva, "luis", "x"), "ya esta en ese ambito");
        assert!(s.edit(eva, "ana", "x"), "esta en otro ambito");
        assert!(s.edit(eva, "zoe", "x"), "esta en los formularios");
        assert!(s.edit(s.for_origin(&o)[0], "ana", "formulario"));
    }

    /// Lo que no se puede escribir se dice, y sigue pendiente.
    #[test]
    fn a_failed_save_is_told_and_retried() {
        crate::seal_for_tests();
        let d = std::env::temp_dir().join(format!("sillar-contrasenas-fallo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut s = PasswordStore::open(Some(&d));
        assert!(s.save(), "sin cambios no hay nada que escribir");
        let o = origin("https://example.org/");
        let offer = s.offer_http(&o, "casa", "ana", "uno").unwrap();
        s.accept(&offer);
        // Una carpeta donde iria cada archivo: no hay donde escribirlo.
        let taken = [d.join(HTTP_FILE), sillar_sys::replace::beside(&d.join(HTTP_FILE))];
        for path in &taken {
            std::fs::create_dir_all(path.join("dentro")).unwrap();
        }
        assert!(!s.save());
        for path in &taken {
            std::fs::remove_dir_all(path).unwrap();
        }
        assert!(s.save());
        assert_eq!(saved_http(&PasswordStore::open(Some(&d))), [("casa", "ana", "uno")]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn printing_what_holds_a_password_does_not_show_it() {
        let mut s = PasswordStore::memory();
        let o = origin("https://example.org/");
        let form_offer = s.offer(&o, &form(FormKind::Login, "ana", "SECRETO-1", "")).unwrap();
        s.accept(&form_offer);
        let http_offer = s.offer_http(&o, "casa", "eva", "SECRETO-2").unwrap();
        let change = s.offer(&o, &form(FormKind::Login, "ana", "SECRETO-3", "")).unwrap();
        let shown = format!("{form_offer:?} {http_offer:?} {change:?} {:?}", s.all());
        for word in ["Save", "Http", "Update", "Credential", "example.org", "ana", "eva"] {
            assert!(shown.contains(word), "{word}: {shown}");
        }
        assert!(!shown.contains("SECRETO"), "{shown}");
    }

    fn saved_http(s: &PasswordStore) -> Vec<(&str, &str, &str)> {
        s.http().map(|(r, c)| (r, c.username.as_str(), c.password.as_str())).collect()
    }

    #[test]
    fn http_logins_go_by_origin_and_realm_apart_from_forms() {
        crate::seal_for_tests();
        let d = std::env::temp_dir().join(format!("sillar-contrasenas-http-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut s = PasswordStore::open(Some(&d));
        let o = origin("https://example.org/panel");
        let offer = s.offer_http(&o, "casa", "ana", "uno").unwrap();
        assert!(!offer.is_update());
        s.accept(&offer);
        assert_eq!(s.offer_http(&o, "casa", "ana", "uno"), None);
        // Ni en formularios, ni en otro ambito, ni en otro esquema, puerto o subdominio.
        assert!(s.for_origin(&o).is_empty() && s.all().is_empty());
        assert_eq!(s.http_for(&o, "otro"), None);
        for other in ["http://example.org/", "https://example.org:8443/", "https://www.example.org/"] {
            assert_eq!(s.http_for(&origin(other), "casa"), None, "{other}");
        }
        assert_eq!(s.http_for(&Origin::new_opaque(), "casa"), None);
        // Y la de un formulario no sale en el cuadro.
        s.upsert(&o, "eva", "formulario");
        let i = s.http_for(&o, "casa").unwrap();
        assert_eq!((s.get(i).unwrap().username.as_str(), s.realm(i)), ("ana", Some("casa")));
        let up = s.offer_http(&o, "casa", "ana", "dos").unwrap();
        assert!(up.is_update());
        s.accept(&up);
        // «Nunca» es de ese ambito: no de los demas ni de los formularios.
        let never = s.offer_http(&o, "sotano", "ana", "x").unwrap();
        s.set_never(&never.never_key(), true);
        assert_eq!(s.offer_http(&o, "sotano", "ana", "x"), None);
        assert!(s.offer_http(&o, "casa", "luis", "x").is_some());
        assert!(s.offer(&o, &form(FormKind::Login, "z", "y", "")).is_some());
        // Sin contrasena, o con algo que no se guardaria tal cual, nada.
        assert_eq!(s.offer_http(&o, "casa", "a", ""), None);
        assert_eq!(s.offer_http(&o, "casa", "a", "b\tc"), None);
        assert_eq!(s.offer_http(&o, "casa", "a", &"c".repeat(MAX_VALUE + 1)), None);
        s.save();
        let raw = std::fs::read(d.join(HTTP_FILE)).unwrap();
        assert!(!raw.windows(4).any(|w| w == b"casa"));
        let mut t = PasswordStore::open(Some(&d));
        assert_eq!(saved_http(&t), [("casa", "ana", "dos")]);
        assert_eq!((t.all().len(), t.len()), (1, 2));
        // Se buscan, se editan y se borran como las demas.
        let i = t.search("ana")[0];
        assert!(t.edit(i, "ana", "tres"));
        assert_eq!(saved_http(&t), [("casa", "ana", "tres")]);
        t.remove(i);
        assert!(saved_http(&t).is_empty() && t.all().len() == 1);
        t.save();
        assert!(saved_http(&PasswordStore::open(Some(&d))).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Una HTTP quitada sin haber leido lo de antes no vuelve al juntarlo, y las demas siguen.
    #[cfg(windows)]
    #[test]
    fn an_http_login_removed_while_unread_stays_removed() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("sillar-contrasenas-http-quitada-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut s = PasswordStore::open(Some(&d));
        let o = origin("https://example.org/");
        for (user, pass) in [("ana", "uno"), ("eva", "tres")] {
            let offer = s.offer_http(&o, "casa", user, pass).unwrap();
            s.accept(&offer);
        }
        s.save();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(d.join(HTTP_FILE)).unwrap();
        let mut s = PasswordStore::open(Some(&d));
        assert!(s.unread() && !s.blocked());
        let offer = s.offer_http(&o, "casa", "ana", "dos").unwrap();
        s.accept(&offer);
        s.remove(s.search("ana")[0]);
        s.save();
        drop(held);
        assert_eq!(saved_http(&PasswordStore::open(Some(&d))), [("casa", "eva", "tres")]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Con el archivo tomado no se escribe encima: lo nuevo va al lado y, en cuanto se puede, se
    /// junta con lo que habia.
    #[cfg(windows)]
    #[test]
    fn sin_poder_leer_no_se_pisa_y_se_reintenta() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("sillar-contrasenas-tomado-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut s = PasswordStore::open(Some(&d));
        s.upsert(&origin("https://example.org/"), "ana", "uno");
        s.save();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(d.join(FILE)).unwrap();
        let mut s = PasswordStore::open(Some(&d));
        assert!(s.unread() && s.is_empty());
        assert!(s.upsert(&origin("https://otra.example/"), "luis", "x"));
        s.set_never("https://nunca.example", true);
        s.save();
        assert!(s.unread() && d.join(format!("{FILE}.entretanto")).exists());
        drop(held);
        let mut s = PasswordStore::open(Some(&d));
        assert!(!s.unread());
        assert_eq!(s.all().iter().map(|c| (c.username.as_str(), c.password.as_str())).collect::<Vec<_>>(), [("ana", "uno"), ("luis", "x")]);
        assert!(s.is_never("https://nunca.example"));
        s.save();
        assert!(!d.join(format!("{FILE}.entretanto")).exists(), "ya esta junto");
        // «Borrar todo» se cumple sin haberlo leido.
        let held = std::fs::OpenOptions::new().read(true).share_mode(4).open(d.join(FILE)).unwrap();
        let mut s = PasswordStore::open(Some(&d));
        assert!(s.unread());
        s.clear();
        assert!(!s.unread());
        s.save();
        drop(held);
        assert!(PasswordStore::open(Some(&d)).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Una contrasena quitada sin haber leido lo de antes no vuelve al juntarlo.
    #[cfg(windows)]
    #[test]
    fn lo_quitado_sin_leer_no_vuelve() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("sillar-contrasenas-quitada-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut s = PasswordStore::open(Some(&d));
        s.upsert(&origin("https://example.org/"), "ana", "uno");
        s.upsert(&origin("https://example.org/"), "eva", "tres");
        s.save();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(d.join(FILE)).unwrap();
        let mut s = PasswordStore::open(Some(&d));
        s.upsert(&origin("https://example.org/"), "ana", "dos");
        s.remove(s.search("ana")[0]);
        s.save();
        drop(held);
        let s = PasswordStore::open(Some(&d));
        assert_eq!(s.all().iter().map(|c| c.username.as_str()).collect::<Vec<_>>(), ["eva"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// «Borrar todo» sin leerlas y sin que se dejen borrar: el reintento borra en vez de leer,
    /// tambien tras reiniciar.
    #[cfg(windows)]
    #[test]
    fn borrar_todo_que_no_se_deja_se_cumple_despues() {
        use std::os::windows::fs::OpenOptionsExt;
        for reinicia in [false, true] {
            let d = std::env::temp_dir().join(format!("sillar-contrasenas-borrar-{reinicia}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            let mut s = PasswordStore::open(Some(&d));
            s.upsert(&origin("https://example.org/"), "ana", "uno");
            s.save();
            let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(d.join(FILE)).unwrap();
            let mut s = PasswordStore::open(Some(&d));
            // Con una carpeta donde iria la marca de borrado, tampoco se puede dejar.
            let aside = d.join(format!("{FILE}.nuevo"));
            std::fs::create_dir(&aside).unwrap();
            s.clear();
            assert!(s.unread(), "no se ha podido borrar");
            drop(held);
            std::fs::remove_dir(&aside).unwrap();
            if reinicia {
                s = PasswordStore::open(Some(&d));
            } else {
                s.save();
            }
            assert!(!s.unread() && s.is_empty(), "han vuelto (reinicia: {reinicia})");
            s.save();
            assert!(PasswordStore::open(Some(&d)).is_empty());
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn encrypted_on_disk() {
        crate::seal_for_tests();
        let d = std::env::temp_dir().join(format!("sillar-contrasenas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut s = PasswordStore::open(Some(&d));
        s.upsert(&origin("https://example.org/"), "ana", "SECRETO-123");
        s.set_never("https://nunca.example", true);
        s.set_pref(PREF_ADDRESSES, true);
        s.save();
        let raw = std::fs::read(d.join(FILE)).unwrap();
        assert!(!raw.windows(11).any(|w| w == b"SECRETO-123"));
        assert!(!raw.windows(7).any(|w| w == b"example"));
        let t = PasswordStore::open(Some(&d));
        assert_eq!(t.all()[0].password, "SECRETO-123");
        assert!(t.is_never("https://nunca.example"));
        assert!(t.pref(PREF_ADDRESSES) && t.pref(PREF_OFFER_SAVE) && !t.pref(PREF_INCOGNITO));
        // Archivo danado: empieza vacio, sin fallar, y lo que habia queda aparte.
        std::fs::write(d.join(FILE), b"basura").unwrap();
        assert!(PasswordStore::open(Some(&d)).is_empty() && !d.join(FILE).exists());
        assert_eq!(std::fs::read(d.join("contrasenas.bin.apartado")).unwrap(), b"basura");
        let _ = std::fs::remove_dir_all(&d);
    }
}
