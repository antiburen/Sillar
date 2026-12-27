//! El sistema de archivos del origen (`navigator.storage.getDirectory`): cada peticion va a
//! `sillar_opfs` con el origen y la particion que fijo el navegador, y aqui se entregan las
//! respuestas. El disco lo toca su hilo.

use super::{PageEvent, Processes};
use crate::cache::SharedUsage;
use crate::delivery::Payer;
use crate::files::{Unsent, info};
use sillar_files::Source;
use sillar_opfs::{Answer, Client, Hub, OriginKey, Wake};
use sillar_protocol::{DocumentId, FsAnswer, FsCall, FsError, PageId, RequestId, ToRenderer, limits};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Bytes de respuestas sin salir hacia un renderer a partir de los que se le expulsa: un script
/// espera cada lectura, asi que solo llega uno que no lee.
const MAX_UNSENT: usize = 64 << 20;

/// `File` ya pedidos de un documento: por su camino, el permiso y lo que lee.
type Read = (PageId, DocumentId, Vec<String>);

/// Los archivos de los origenes de los dos perfiles.
#[derive(Default)]
pub struct OriginFiles {
    hub: Hub,
    reads: HashMap<Read, (u64, Arc<Source>)>,
    read_count: HashMap<(PageId, DocumentId), usize>,
    unsent: HashMap<u32, Arc<AtomicUsize>>,
}

impl OriginFiles {
    /// Con el uso de los demas almacenes de cada perfil (normal, incognito), que cuentan en la
    /// misma cuota del sitio; `wake` despierta al navegador cuando hay respuestas.
    pub(crate) fn new(usage: [SharedUsage; 2], wake: Wake) -> OriginFiles {
        let mut files = OriginFiles::default();
        files.hub.set_waker(wake);
        for (incognito, shared) in (0..).zip(usage) {
            let (mine, others) = (shared.clone(), shared);
            let sink = move |key: &OriginKey, bytes| mine.set_files(key, bytes);
            let site = move |origin: &str| {
                let site = sillar_cache::site_of(origin);
                others.idb_of_site(&site) + others.cache_of_site(origin) + others.sw_of_site(&site) + others.files_of_site(&site)
            };
            files.hub.set_usage(incognito == 1, Box::new(sink), Box::new(site));
        }
        files
    }

    /// El perfil normal guarda en `dir` (cifrado si `encrypt`).
    pub fn open_profile(&mut self, dir: &Path, encrypt: bool) {
        self.hub.open_profile(dir, encrypt);
    }

    /// Borra lo de un origen.
    pub fn forget(&mut self, incognito: bool, key: OriginKey) {
        self.hub.forget(incognito, key);
    }

    /// Borra los origenes que cumplen `goes` (particion, origen, segundo de su ultimo cambio).
    pub fn clear(&mut self, incognito: bool, goes: impl Fn(&str, &str, i64) -> bool + Send + 'static) {
        self.hub.clear(incognito, Some(Box::new(goes)));
    }

    /// Se cerro la sesion de incognito.
    pub fn forget_incognito(&mut self) {
        self.hub.forget_incognito();
    }

    /// El renderer `host` se fue.
    pub(super) fn gone_host(&mut self, host: u32) {
        self.hub.gone_host(host);
        self.unsent.remove(&host);
    }
}

impl Processes {
    /// Una peticion del sistema de archivos del origen.
    pub(crate) fn on_opfs(&mut self, host: u32, (page, doc, request): (PageId, DocumentId, RequestId), call: FsCall) {
        // Lo de un documento que ya no esta no bloquea al que viene.
        self.opfs_release();
        let Some(p) = self.pages.get(&page).filter(|p| p.doc == doc) else { return };
        let blocked = p.data_blocked;
        let Some(c) = p.ctx.as_ref().filter(|c| !c.origin.is_opaque() && !blocked) else {
            return self.opfs_fail((page, doc, request), FsError::Security);
        };
        let (key, incognito) = (super::idb::origin_key(c, &p.net), p.net.incognito);
        if !self.opfs.hub.call(incognito, Client { host, page, doc }, key, request, call) {
            self.opfs_fail((page, doc, request), FsError::InvalidState);
        }
    }

    fn opfs_fail(&mut self, (page, doc, request): (PageId, DocumentId, RequestId), why: FsError) {
        self.send_page(page, ToRenderer::FsAnswer { page, doc, request, answer: FsAnswer::Failed { why } });
    }

    /// Suelta lo que tenian abierto los documentos que se han ido.
    fn opfs_release(&mut self) {
        let pages = &self.pages;
        self.opfs.hub.retain(|c| pages.get(&c.page).is_some_and(|p| p.doc == c.doc));
    }

    /// Entrega lo que el hilo de los archivos haya contestado.
    pub(crate) fn deliver_opfs(&mut self, out: &mut Vec<PageEvent>) {
        self.opfs_release();
        let pages = &self.pages;
        let live = |page: &PageId, doc: &DocumentId| pages.get(page).is_some_and(|p| p.doc == *doc);
        self.opfs.reads.retain(|(page, doc, _), _| live(page, doc));
        self.opfs.read_count.retain(|(page, doc), _| live(page, doc));
        for r in self.opfs.hub.replies() {
            let c = r.client;
            if !self.pages.get(&c.page).is_some_and(|p| p.host == c.host && p.doc == c.doc) {
                continue;
            }
            let answer = match r.answer {
                Answer::Msg(answer) => answer,
                Answer::File { path, chosen } => self.opfs_file((c.page, c.doc, path), &chosen),
            };
            let bytes = match &answer {
                FsAnswer::Data { data } => data.0.len(),
                FsAnswer::Entries { entries, .. } => entries.iter().map(|e| e.name.len() + 32).sum(),
                _ => 0,
            };
            let message = ToRenderer::FsAnswer { page: c.page, doc: c.doc, request: r.request, answer };
            if bytes == 0 {
                self.send_page(c.page, message);
                continue;
            }
            let count = self.opfs.unsent.entry(c.host).or_default().clone();
            if count.load(Ordering::Relaxed) > MAX_UNSENT {
                self.violation(c.host, "archivos del origen: demasiadas respuestas sin recoger".into(), out);
                continue;
            }
            let wake = self.inbox.clone();
            let room = Unsent::new(count, bytes, move || wake.wake());
            self.deliver_credited(c.host, &message, Payer::Receiver(c.host), Some(Arc::new(room)));
        }
    }

    /// El permiso de lectura de lo que da `getFile()`.
    fn opfs_file(&mut self, key: Read, chosen: &sillar_files::Chosen) -> FsAnswer {
        let failed = FsAnswer::Failed { why: FsError::NotReadable };
        if chosen.name.len() > limits::MAX_FILE_NAME {
            return failed;
        }
        let owner = (key.0, key.1);
        // El de antes vale si el archivo no ha cambiado y sigue ahi.
        let old = self.opfs.reads.get(&key).map(|(id, source)| {
            let same = *source == chosen.source && source.content.as_ref().is_some_and(|c| c.unchanged());
            (*id, same)
        });
        let id = match old {
            Some((id, true)) => id,
            _ => {
                let count = self.opfs.read_count.entry(owner).or_default();
                match old {
                    Some((id, _)) => self.files.grants.remove(id),
                    None if *count >= sillar_files::MAX_FILES => return failed,
                    None => *count += 1,
                }
                self.files.holders.insert(owner);
                let id = self.files.grants.add(owner, chosen);
                self.opfs.reads.insert(key, (id, chosen.source.clone()));
                id
            }
        };
        FsAnswer::File { info: info(id, chosen) }
    }
}
