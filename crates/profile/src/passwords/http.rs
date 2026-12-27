//! Las contrasenas del cuadro de usuario y contrasena (HTTP `Basic`), por origen y `realm`, en su
//! propio archivo: `contrasenas.bin` se queda como lo entienden las versiones anteriores.

use super::EntryId;
use super::sealed::{Kept, get_list, put_list};
use super::store::{Credential, MAX_CREDENTIALS, MAX_NEVER};
use crate::pending::Note;
use sillar_protocol::wire::{Reader, Wire, Writer};

/// Clases de borrado apuntado: una credencial (origen, `realm` y usuario) y un ambito de «nunca».
pub(super) const LOGIN: u8 = 1;
pub(super) const NEVER: u8 = 2;

pub(super) struct Http {
    pub id: EntryId,
    pub realm: String,
    pub c: Credential,
}

impl Http {
    pub fn new(realm: String, c: Credential) -> Http {
        Http { id: EntryId::new(), realm, c }
    }

    pub fn is(&self, origin: &str, realm: &str, username: &str) -> bool {
        self.c.origin == origin && self.realm == realm && self.c.username == username
    }

    /// Con que se apunta que se ha quitado.
    pub fn note(origin: &str, realm: &str, username: &str) -> String {
        format!("{origin}\t{realm}\t{username}")
    }
}

#[derive(Default)]
pub(super) struct Logins {
    pub entries: Vec<Http>,
    /// `origen<tab>realm`: un origen no lleva tabuladores.
    pub never: Vec<String>,
}

impl Kept for Logins {
    const FILE: &'static str = "contrasenas-http.bin";
    const ENTROPY: &'static [u8] = b"sillar-contrasenas-http-v1";
    type Saved = Logins;

    fn decode(data: &[u8]) -> Option<Logins> {
        let mut r = Reader::new(data);
        let n = r.u32().ok()? as usize;
        let mut entries = Vec::new();
        for _ in 0..n.min(MAX_CREDENTIALS) {
            entries.push(Http::new(String::get(&mut r).ok()?, Credential::get(&mut r).ok()?));
        }
        let never = get_list(&mut r, MAX_NEVER).ok()?;
        r.finish().ok()?;
        Some(Logins { entries, never })
    }

    fn encode(&self, w: &mut Writer) {
        w.u32(self.entries.len() as u32);
        for h in &self.entries {
            h.realm.put(w);
            h.c.put(w);
        }
        put_list(w, &self.never);
    }

    fn take(&mut self, saved: Logins) {
        *self = saved;
    }

    fn join(&mut self, mut saved: Logins, gone: &[Note]) {
        let was = |kind: u8, what: &str| gone.iter().any(|n| n.kind == kind && n.what == what);
        saved.entries.retain(|h| !was(LOGIN, &Http::note(&h.c.origin, &h.realm, &h.c.username)));
        saved.never.retain(|o| !was(NEVER, o));
        // Lo de ahora manda, y sigue con su numero: hay pantallas que lo senalan.
        for h in std::mem::replace(&mut self.entries, saved.entries) {
            match self.entries.iter().position(|d| d.is(&h.c.origin, &h.realm, &h.c.username)) {
                Some(i) => self.entries[i] = h,
                None if self.entries.len() < MAX_CREDENTIALS => self.entries.push(h),
                None => {}
            }
        }
        for o in std::mem::replace(&mut self.never, saved.never) {
            if !self.never.contains(&o) && self.never.len() < MAX_NEVER {
                self.never.push(o);
            }
        }
    }

    fn wipe(&mut self) {
        self.entries.clear();
        self.never.clear();
    }
}
