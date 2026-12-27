//! Almacen de contrasenas: solo en el proceso navegador y, en disco, cifrado con DPAPI (la clave
//! del usuario de Windows) dentro del perfil. Las credenciales son de un origen exacto
//! (esquema, host y puerto), como en Chrome: una de `https://a.example` no vale en
//! `https://b.a.example` ni en `http://a.example`.
//!
//! Las del cuadro de usuario y contrasena del navegador (HTTP `Basic`) van aparte, por origen y
//! `realm`: no se ofrecen en formularios ni las de formularios en ese cuadro.
//!
//! Cada entrada se senala por su [`EntryId`], nunca por su puesto: anadir, quitar o juntar lo no
//! leido no hace que lo ya pintado senale a otra.

use super::EntryId;
use crate::pending::{self, Backoff, Note, Notes};
use crate::profile;
use sillar_protocol::autofill::{FormKind, MAX_VALUE, SubmittedForm};
use sillar_protocol::wire::{Reader, Wire, Writer};
use sillar_protocol::wire_struct;
use sillar_sys::replace::Stored;
use sillar_url::Origin;
use std::path::{Path, PathBuf};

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
/// Clases de borrado apuntado: una credencial (origen y usuario), un sitio de «nunca» y una
/// credencial HTTP (origen, `realm` y usuario).
const CREDENTIAL: u8 = 1;
const NEVER: u8 = 2;
const HTTP: u8 = 3;

wire_struct! {
    pub struct Credential {
        /// Origen serializado (`https://example.org`).
        pub origin: String,
        pub username: String,
        pub password: String,
        pub created: i64,
        pub last_used: i64,
        pub times_used: u32,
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

/// Una credencial HTTP.
struct Http {
    id: EntryId,
    realm: String,
    c: Credential,
}

impl Http {
    fn is(&self, origin: &str, realm: &str, username: &str) -> bool {
        self.c.origin == origin && self.realm == realm && self.c.username == username
    }

    fn note(&self) -> String {
        format!("{}\t{}\t{}", self.c.origin, self.realm, self.c.username)
    }
}

/// Con que se apunta en «nunca» lo de un `realm`; un origen no lleva tabuladores.
fn never_key(origin: &str, realm: &str) -> String {
    format!("{origin}\t{}", clean(realm))
}

struct Saved {
    credentials: Vec<Form>,
    http: Vec<Http>,
    never: Vec<String>,
    prefs: u32,
}

/// Lo que se ofrece tras enviar un formulario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    /// Guardar una credencial nueva.
    Save { origin: String, username: String, password: String },
    /// Cambiar la contrasena de una guardada.
    Update { origin: String, username: String, password: String },
    /// Guardar o cambiar (`update`) la de un `realm` HTTP.
    Http { origin: String, realm: String, username: String, password: String, update: bool },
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

pub struct PasswordStore {
    entries: Vec<Form>,
    http: Vec<Http>,
    never: Vec<String>,
    dir: Option<PathBuf>,
    /// Bits `PREF_*`.
    pub prefs: u32,
    pub dirty: bool,
    /// Con `Some`, lo guardado esta y no se ha podido leer: no se escribe encima, y lo nuevo se
    /// guarda al lado hasta poder juntarlo.
    unread: Option<Notes>,
    /// Hay algo guardado al lado.
    beside: bool,
    /// Lo de al lado esta y tampoco se puede leer: no se ofrece nada ni se guarda.
    blocked: bool,
    retry: Backoff,
}

impl Default for PasswordStore {
    fn default() -> PasswordStore {
        PasswordStore {
            entries: Vec::new(),
            http: Vec::new(),
            never: Vec::new(),
            dir: None,
            prefs: DEFAULT_PREFS,
            dirty: false,
            unread: None,
            beside: false,
            blocked: false,
            retry: Backoff::default(),
        }
    }
}

impl PasswordStore {
    /// Sin disco (pruebas).
    pub fn memory() -> PasswordStore {
        PasswordStore::default()
    }

    pub fn pref(&self, bit: u32) -> bool {
        self.prefs & bit != 0
    }

    /// Lo guardado no se ha podido leer (todavia).
    pub fn unread(&self) -> bool {
        self.unread.is_some()
    }

    /// No se puede leer ni guardar nada: tampoco lo de al lado.
    pub fn blocked(&self) -> bool {
        self.unread.is_some() && self.blocked
    }

    /// Apunta que se ha quitado algo que puede estar en lo que no se ha leido.
    fn forget(&mut self, kind: u8, what: String) {
        if let Some(notes) = &mut self.unread {
            notes.add(Note { kind, what, since: 0 });
        }
    }

    pub fn set_pref(&mut self, bit: u32, on: bool) {
        self.prefs = if on { self.prefs | bit } else { self.prefs & !bit };
        self.dirty = true;
    }

    /// Lee el almacen del perfil; si falta, empieza vacio; si esta danado, lo aparta.
    pub fn open(dir: Option<&Path>) -> PasswordStore {
        let mut s = PasswordStore { dir: dir.map(Path::to_path_buf), ..PasswordStore::default() };
        s.read_beside();
        s.read(true);
        s
    }

    fn read_beside(&mut self) {
        let Some(path) = self.dir.as_ref().map(|d| d.join(FILE)) else { return };
        let (saved, blocked) = pending::read_beside(&path, ENTROPY, |d| read_saved(&mut Reader::new(d)).ok());
        self.blocked = blocked;
        if let Some(saved) = saved {
            self.entries = saved.credentials;
            self.http = saved.http;
            self.never = saved.never;
            self.prefs = saved.prefs;
            self.beside = true;
        }
    }

    /// Junta lo leido, menos lo que se ha quitado desde entonces, con lo de ahora, que manda.
    fn join(&mut self, mut saved: Saved, gone: &[Note]) {
        let was = |kind: u8, what: &str| gone.iter().any(|n| n.kind == kind && n.what == what);
        saved.credentials.retain(|f| !was(CREDENTIAL, &format!("{}\t{}", f.c.origin, f.c.username)));
        saved.never.retain(|o| !was(NEVER, o));
        saved.credentials.truncate(MAX_CREDENTIALS);
        // Lo de ahora manda, y sigue con su numero: hay pantallas que lo senalan.
        for f in std::mem::replace(&mut self.entries, saved.credentials) {
            match self.entries.iter().position(|d| d.is(&f.c.origin, &f.c.username)) {
                Some(i) => self.entries[i] = f,
                None if self.entries.len() < MAX_CREDENTIALS => self.entries.push(f),
                None => {}
            }
        }
        saved.http.retain(|h| !was(HTTP, &h.note()));
        for h in std::mem::replace(&mut self.http, saved.http) {
            match self.http.iter().position(|d| d.is(&h.c.origin, &h.realm, &h.c.username)) {
                Some(i) => self.http[i] = h,
                None if self.http.len() < MAX_CREDENTIALS => self.http.push(h),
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
        self.dirty |= !gone.is_empty();
    }

    /// Lee lo guardado (`patient`: esperando a quien lo tenga); lo que se mando borrar entero no se
    /// lee, se borra.
    fn read(&mut self, patient: bool) {
        let Some(path) = self.dir.as_ref().map(|d| d.join(FILE)) else { return };
        let mut notes = self.unread.take().unwrap_or_else(|| Notes::open(&path));
        if !notes.ready(patient) {
            self.unread = Some(notes);
            return;
        }
        if notes.all() {
            if notes.erase(&path) {
                notes.done();
                // Lo anadido despues de borrar se ha ido con lo de al lado.
                self.dirty |= self.beside;
            } else {
                self.unread = Some(notes);
            }
            return;
        }
        let read = if patient { profile::read_file } else { profile::read_file_now };
        let damaged = match read(&path, Some(ENTROPY)) {
            Stored::Unread => {
                self.unread = Some(notes);
                return;
            }
            Stored::Value(data) => match read_saved(&mut Reader::new(&data)) {
                Ok(saved) => {
                    self.join(saved, notes.list());
                    false
                }
                Err(_) => true,
            },
            Stored::Damaged => true,
            Stored::Missing => false,
        };
        if damaged && !pending::set_aside(&path) {
            self.unread = Some(notes);
            return;
        }
        notes.done();
        self.dirty |= self.beside;
    }

    /// Escribe si hubo cambios. Sin haber leido lo que habia, vuelve a intentarlo.
    pub fn save(&mut self) {
        if self.unread.is_some() && self.retry.ready() {
            self.read(false);
        }
        if !self.dirty || self.blocked() {
            return;
        }
        let Some(d) = self.dir.clone() else {
            self.dirty = false;
            return;
        };
        let mut w = Writer::new();
        write_saved(&mut w, &self.entries, &self.never, self.prefs, &self.http);
        let file = d.join(FILE);
        let side = sillar_sys::replace::beside(&file);
        let target = if self.unread.is_some() { &side } else { &file };
        if std::fs::create_dir_all(&d).is_ok() && profile::save_file(target, Some(ENTROPY), &w.buf).is_ok() {
            self.dirty = false;
            if self.unread.is_some() {
                self.beside = true;
            } else if !self.blocked && sillar_sys::replace::remove(&side).is_ok() {
                self.beside = false;
            }
        }
    }

    /// Las de formularios.
    pub fn all(&self) -> Vec<&Credential> {
        self.entries.iter().map(|f| &f.c).collect()
    }

    /// Las HTTP, con su `realm`.
    pub fn http(&self) -> impl Iterator<Item = (&str, &Credential)> {
        self.http.iter().map(|h| (h.realm.as_str(), &h.c))
    }

    pub fn len(&self) -> usize {
        self.entries.len() + self.http.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// La credencial `id`, de formulario o HTTP. `None` si ya no esta.
    pub fn get(&self, id: EntryId) -> Option<&Credential> {
        self.form(id).or_else(|| self.http.iter().find(|h| h.id == id).map(|h| &h.c))
    }

    /// La de formulario `id`: lo unico que puede ir a una pagina.
    pub fn form(&self, id: EntryId) -> Option<&Credential> {
        self.entries.iter().find(|f| f.id == id).map(|f| &f.c)
    }

    fn get_mut(&mut self, id: EntryId) -> Option<&mut Credential> {
        match self.entries.iter_mut().find(|f| f.id == id) {
            Some(f) => Some(&mut f.c),
            None => self.http.iter_mut().find(|h| h.id == id).map(|h| &mut h.c),
        }
    }

    /// El `realm` de la credencial `id`, si es HTTP.
    pub fn realm(&self, id: EntryId) -> Option<&str> {
        self.http.iter().find(|h| h.id == id).map(|h| h.realm.as_str())
    }

    /// La HTTP de `realm` en ese origen exacto que se uso por ultima vez.
    pub fn http_for(&self, origin: &Origin, realm: &str) -> Option<EntryId> {
        if origin.is_opaque() {
            return None;
        }
        let (o, realm) = (origin.serialize(), clean(realm));
        let mine = self.http.iter().filter(|h| h.c.origin == o && h.realm == realm);
        mine.max_by_key(|h| h.c.last_used).map(|h| h.id)
    }

    /// La HTTP que ya es esta, para anotar que se uso.
    pub fn http_same(&self, origin: &Origin, realm: &str, username: &str, password: &str) -> Option<EntryId> {
        let (o, realm) = (origin.serialize(), clean(realm));
        self.http.iter().find(|h| h.is(&o, &realm, username) && h.c.password == password).map(|h| h.id)
    }

    /// Que ofrecer cuando el servidor acepta lo contestado a `realm`. `None`: ya guardada igual,
    /// «nunca», sin contrasena o con algo que no se guardaria tal cual.
    pub fn offer_http(&self, origin: &Origin, realm: &str, username: &str, password: &str) -> Option<Offer> {
        let as_is = |s: &str| clean(s) == s;
        if self.blocked() || origin.is_opaque() || password.is_empty() || !as_is(username) || !as_is(password) {
            return None;
        }
        let (origin_text, realm) = (origin.serialize(), clean(realm));
        if self.is_never(&never_key(&origin_text, &realm)) || self.http_same(origin, &realm, username, password).is_some() {
            return None;
        }
        let update = self.http.iter().any(|h| h.is(&origin_text, &realm, username));
        Some(Offer::Http { origin: origin_text, realm, username: username.into(), password: password.into(), update })
    }

    /// Las credenciales de formulario de un origen exacto, las mas usadas primero.
    pub fn for_origin(&self, origin: &Origin) -> Vec<EntryId> {
        if origin.is_opaque() {
            return Vec::new();
        }
        let o = origin.serialize();
        let mut v: Vec<&Form> = self.entries.iter().filter(|f| f.c.origin == o).collect();
        v.sort_by(|a, b| {
            let (x, y) = (&a.c, &b.c);
            y.times_used.cmp(&x.times_used).then(y.last_used.cmp(&x.last_used)).then(x.username.cmp(&y.username))
        });
        v.into_iter().map(|f| f.id).collect()
    }

    /// Las credenciales cuyo sitio o usuario contiene `query` (sin distinguir mayusculas), por sitio.
    pub fn search(&self, query: &str) -> Vec<EntryId> {
        let q = query.trim().to_lowercase();
        let all = self.entries.iter().map(|f| (f.id, &f.c)).chain(self.http.iter().map(|h| (h.id, &h.c)));
        let mut v: Vec<(EntryId, &Credential)> =
            all.filter(|(_, c)| q.is_empty() || c.origin.to_lowercase().contains(&q) || c.username.to_lowercase().contains(&q)).collect();
        v.sort_by(|(_, x), (_, y)| display_origin(&x.origin).cmp(&display_origin(&y.origin)).then(x.username.cmp(&y.username)));
        v.into_iter().map(|x| x.0).collect()
    }

    pub fn is_never(&self, origin: &str) -> bool {
        self.never.iter().any(|o| o == origin)
    }

    pub fn never_list(&self) -> &[String] {
        &self.never
    }

    pub fn set_never(&mut self, origin: &str, never: bool) {
        if !never {
            self.forget(NEVER, origin.to_string());
        }
        self.never.retain(|o| o != origin);
        if never && self.never.len() < MAX_NEVER {
            self.never.push(origin.to_string());
        }
        self.dirty = true;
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
        let mine: Vec<&Credential> = self.entries.iter().map(|f| &f.c).filter(|c| c.origin == o).collect();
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
        match offer {
            Offer::Http { origin, realm, username, password, .. } => {
                if let Some(h) = self.http.iter_mut().find(|h| h.is(origin, realm, username)) {
                    h.c.password = password.clone();
                    h.c.last_used = now;
                } else if self.http.len() < MAX_CREDENTIALS {
                    let c = Credential {
                        origin: origin.clone(),
                        username: username.clone(),
                        password: password.clone(),
                        created: now,
                        last_used: now,
                        times_used: 0,
                    };
                    self.http.push(Http { id: EntryId::new(), realm: realm.clone(), c });
                }
            }
            Offer::Save { origin, username, password } | Offer::Update { origin, username, password } => {
                if let Some(f) = self.entries.iter_mut().find(|f| f.is(origin, username)) {
                    f.c.password = password.clone();
                    f.c.last_used = now;
                } else if self.entries.len() < MAX_CREDENTIALS {
                    let c = Credential {
                        origin: origin.clone(),
                        username: username.clone(),
                        password: password.clone(),
                        created: now,
                        last_used: now,
                        times_used: 0,
                    };
                    self.entries.push(Form::new(c));
                }
            }
        }
        let key = offer.never_key();
        self.never.retain(|o| *o != key);
        self.forget(NEVER, key);
        self.dirty = true;
    }

    /// Anota que se uso una credencial para rellenar.
    pub fn used(&mut self, id: EntryId) {
        if let Some(c) = self.get_mut(id) {
            c.times_used = c.times_used.saturating_add(1);
            c.last_used = profile::now();
            self.dirty = true;
        }
    }

    /// Cambia usuario y contrasena. `false` si ya no esta, o si ya hay otra con ese usuario en el
    /// sitio (y el ambito).
    pub fn edit(&mut self, id: EntryId, username: &str, password: &str) -> bool {
        let (u, p) = (clean(username.trim()), clean(password));
        let Some((origin, old)) = self.get(id).map(|c| (c.origin.clone(), c.username.clone())) else { return false };
        let realm = self.realm(id);
        let taken = match realm {
            Some(r) => self.http.iter().any(|h| h.id != id && h.is(&origin, r, &u)),
            None => self.entries.iter().any(|f| f.id != id && f.is(&origin, &u)),
        };
        if p.is_empty() || taken {
            return false;
        }
        if old != u {
            match realm.map(str::to_string) {
                Some(r) => self.forget(HTTP, format!("{origin}\t{r}\t{old}")),
                None => self.forget(CREDENTIAL, format!("{origin}\t{old}")),
            }
        }
        let Some(c) = self.get_mut(id) else { return false };
        c.username = u;
        c.password = p;
        self.dirty = true;
        true
    }

    /// Quita la credencial `id`; `None` si ya no esta, y entonces no se toca nada.
    pub fn remove(&mut self, id: EntryId) -> Option<Credential> {
        self.get(id)?;
        self.purge();
        self.dirty = true;
        if let Some(j) = self.http.iter().position(|h| h.id == id) {
            let gone = self.http.remove(j);
            self.forget(HTTP, gone.note());
            return Some(gone.c);
        }
        let i = self.entries.iter().position(|f| f.id == id)?;
        let gone = self.entries.remove(i).c;
        self.forget(CREDENTIAL, format!("{}\t{}", gone.origin, gone.username));
        Some(gone)
    }

    /// Anade o actualiza (importacion). `false` si no cabe o no es valida.
    pub fn upsert(&mut self, origin: &Origin, username: &str, password: &str) -> bool {
        if self.blocked() || origin.is_opaque() || password.is_empty() || password.len() > MAX_VALUE || username.len() > MAX_VALUE {
            return false;
        }
        let offer = Offer::Save { origin: origin.serialize(), username: clean(username.trim()), password: clean(password) };
        if self.entries.len() >= MAX_CREDENTIALS && !self.entries.iter().any(|f| f.is(offer.origin(), offer.username())) {
            return false;
        }
        let never = self.never.clone();
        self.accept(&offer);
        // Importar no quita el «nunca», tampoco el que aun no se ha leido.
        self.never = never;
        true
    }

    /// Lo apartado puede tener lo que se esta borrando.
    fn purge(&self) {
        if let Some(d) = &self.dir {
            sillar_sys::replace::purge(&d.join(FILE));
        }
    }

    /// Borra todo (borrar datos de navegacion con contrasenas), tambien lo que no se ha leido.
    pub fn clear(&mut self) {
        self.purge();
        if let Some(d) = &self.dir
            && let Some(mut notes) = self.unread.take()
        {
            if notes.erase(&d.join(FILE)) {
                notes.done();
            } else {
                self.unread = Some(notes);
            }
        }
        self.entries.clear();
        self.http.clear();
        self.never.clear();
        self.dirty = true;
    }
}

/// Sitio tal como se muestra: el host sin `https://`.
pub fn display_origin(origin: &str) -> String {
    origin.strip_prefix("https://").unwrap_or(origin).to_string()
}

fn write_saved(w: &mut Writer, entries: &[Form], never: &[String], prefs: u32, http: &[Http]) {
    // Por trozos: las listas del cable tienen un maximo por lista.
    let chunks: Vec<&[Form]> = entries.chunks(sillar_protocol::wire::MAX_LIST).collect();
    w.u32(chunks.len() as u32);
    for c in chunks {
        c.iter().map(|f| f.c.clone()).collect::<Vec<_>>().put(w);
    }
    let chunks: Vec<&[String]> = never.chunks(sillar_protocol::wire::MAX_LIST).collect();
    w.u32(chunks.len() as u32);
    for c in chunks {
        c.to_vec().put(w);
    }
    w.u32(prefs);
    // Al final y solo si las hay: sin ellas el archivo es el de antes.
    if !http.is_empty() {
        w.u32(http.len() as u32);
        for h in http {
            h.realm.put(w);
            h.c.put(w);
        }
    }
}

fn read_saved(r: &mut Reader<'_>) -> Result<Saved, sillar_protocol::DecodeError> {
    let mut credentials = Vec::new();
    let n = r.u32()? as usize;
    for _ in 0..n.min(MAX_CREDENTIALS / sillar_protocol::wire::MAX_LIST + 1) {
        credentials.extend(Vec::<Credential>::get(r)?.into_iter().map(Form::new));
    }
    let mut never = Vec::new();
    let n = r.u32()? as usize;
    for _ in 0..n.min(MAX_NEVER / sillar_protocol::wire::MAX_LIST + 1) {
        never.append(&mut Vec::<String>::get(r)?);
    }
    let prefs = r.u32()?;
    let mut http = Vec::new();
    if r.remaining() > 0 {
        let n = r.u32()? as usize;
        for _ in 0..n.min(MAX_CREDENTIALS) {
            http.push(Http { id: EntryId::new(), realm: String::get(r)?, c: Credential::get(r)? });
        }
    }
    r.finish()?;
    Ok(Saved { credentials, http, never, prefs })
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

    fn saved_http(s: &PasswordStore) -> Vec<(&str, &str, &str)> {
        s.http().map(|(r, c)| (r, c.username.as_str(), c.password.as_str())).collect()
    }

    #[test]
    fn http_logins_go_by_origin_and_realm_apart_from_forms() {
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
        let raw = std::fs::read(d.join(FILE)).unwrap();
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
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(d.join(FILE)).unwrap();
        let mut s = PasswordStore::open(Some(&d));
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
