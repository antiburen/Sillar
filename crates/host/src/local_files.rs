//! Los documentos del disco (`file:`): que lee cada uno y que archivo responde a cada peticion. El
//! renderer no dice nada de esto: solo pide una URL, y aqui se mira contra lo que el navegador apunto
//! al cargar su documento y contra el ajuste del usuario. Que se puede leer esta en
//! `sillar-fsaccess`: su carpeta (`Places::local_file`) o, si el usuario lo pide, todo el disco
//! (`Places::disk_file`), como Chrome.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sillar_fsaccess::{Folder, Kind, Places};
use sillar_net::{LocalFolder, LocalRead, Request, ResponseHead};
use sillar_protocol::PageId;
use sillar_url::{Origin, Url};

use crate::Asked;
use crate::host::{DocContext, Processes};
use sillar_protocol::sandbox;

/// El ajuste «que pueden leer los archivos locales». Sin la clave, o con otro valor que 1, solo su
/// carpeta.
pub const ALL_DISK_KEY: &str = "sistema:archivos-todo-el-disco";

/// Si el usuario ha pedido que los archivos locales lean todo el disco.
pub fn all_disk_setting(permissions: &[(String, u32)]) -> bool {
    permissions.iter().any(|(k, v)| k == ALL_DISK_KEY && *v == 1)
}

pub fn set_all_disk_setting(permissions: &mut Vec<(String, u32)>, on: bool) {
    permissions.retain(|(k, _)| k != ALL_DISK_KEY);
    if on {
        permissions.push((ALL_DISK_KEY.into(), 1));
    }
}

/// Con que se guardan `localStorage`, `sessionStorage` e IndexedDB del documento de `url`: la ruta
/// de verdad de su archivo (ver [`sillar_fsaccess::storage_key`]). El renderer no la manda ni la
/// elige. `None`: no guarda.
fn store_key(url: &Url) -> Option<Arc<str>> {
    if url.scheme() != "file" || url.path().ends_with('/') {
        return None;
    }
    sillar_fsaccess::storage_key(&sillar_net::file_path(url).ok()?).map(Into::into)
}

/// Lo que puede leer un documento del disco.
#[derive(Clone, Debug)]
pub struct LocalDoc {
    places: Arc<Places>,
    folder: Arc<LocalFolder>,
    /// Cuando se cargo, el ajuste era «todo el disco».
    all_disk: bool,
    /// El ajuste de ahora: quitarlo vale tambien para lo que ya esta abierto.
    setting: Arc<AtomicBool>,
    /// Lo abrio el usuario: volver a pedirlo es volver a abrirlo.
    by_hand: bool,
    /// Con que se guarda lo suyo (ver [`store_key`]) y, arriba, lo de sus marcos.
    pub(crate) store: Option<Arc<str>>,
}

impl LocalDoc {
    /// La de un documento cargado en `url` cuya carpeta es `folder` (la de quien lo pidio; con
    /// `None`, lo abrio el usuario y es la suya, o el mismo si es un listado). `None`: de el no se
    /// lee ni guarda nada (red, dispositivo, algo que no se resuelve, o lo abierto es un enlace a
    /// otra carpeta).
    pub(crate) fn loaded(places: Arc<Places>, setting: Arc<AtomicBool>, url: &Url, folder: Option<Arc<LocalFolder>>) -> Option<LocalDoc> {
        let by_hand = folder.is_none();
        let folder = match folder {
            Some(folder) => folder,
            None => {
                let path = sillar_net::file_path(url).ok()?;
                let listing = url.path().ends_with('/');
                // Con un enlace, la carpeta seria la suya y lo guardado el del destino: ni una ni otro.
                if !listing && !sillar_fsaccess::lives_where_named(&path) {
                    return None;
                }
                let shown = if listing { path } else { path.parent()?.to_path_buf() };
                let Folder { root, deep, lent } = places.folder_of(&shown).ok()?;
                Arc::new(LocalFolder { shown, root, deep, lent })
            }
        };
        let all_disk = setting.load(Ordering::Relaxed);
        // La suya, no la de quien lo pidio.
        let store = store_key(url);
        Some(LocalDoc { places, folder, all_disk, setting, by_hand, store })
    }

    /// El archivo que responde a `url` pedida para `kind`, si este documento puede leerlo.
    pub(crate) fn read(&self, url: &Url, kind: Kind) -> Option<LocalRead> {
        let all_disk = self.all_disk && self.setting.load(Ordering::Relaxed);
        grant(&self.places, &self.folder, all_disk, url, kind)
    }

    /// La carpeta por la que se leyo; `None` si lo abrio el usuario.
    pub(crate) fn asked_folder(&self) -> Option<Arc<LocalFolder>> {
        (!self.by_hand).then(|| self.folder.clone())
    }
}

/// El archivo que responde a `url` pedida para `kind` a quien lee de la carpeta `f`; con `all_disk`,
/// esta donde este.
fn grant(places: &Places, f: &Arc<LocalFolder>, all_disk: bool, url: &Url, kind: Kind) -> Option<LocalRead> {
    if url.scheme() != "file" {
        return None;
    }
    let path = sillar_net::file_path(url).ok()?;
    let directory = kind == Kind::Document && url.path().ends_with('/');
    let folder = Folder { root: f.root.clone(), deep: f.deep, lent: f.lent };
    let file = if all_disk {
        places.disk_file(&folder, &f.shown, &path, kind, directory, sillar_sys::system::on_fixed_drive)
    } else {
        places.local_file(&folder, &f.shown, &path, kind, directory)
    };
    Some(LocalRead { file: file.ok()?, folder: f.clone() })
}

impl DocContext {
    /// La clave con la que se guarda lo de un documento del disco, o de uno que el escribio, que
    /// conserva su origen: aislado sin `allow-same-origin`, no guarda.
    pub(crate) fn file_store(&self) -> Option<&Arc<str>> {
        let kept = self.origin.is_opaque() && sandbox::allows(self.sandbox, sandbox::SAME_ORIGIN);
        self.local.as_ref()?.store.as_ref().filter(|_| kept)
    }

    /// El origen con el que se guardan `localStorage`, `sessionStorage` e IndexedDB del documento:
    /// el suyo, o la clave de su archivo. `None`: no tiene.
    pub(crate) fn store_origin(&self) -> Option<String> {
        match self.origin.is_opaque() {
            true => self.file_store().map(|k| k.to_string()),
            false => Some(self.origin.serialize()),
        }
    }

    /// Lo del disco que recibe un documento que este escribe (`about:blank`, `srcdoc`): puede
    /// guardar solo si quien lo escribe puede.
    pub(crate) fn lent_local(&self) -> Option<LocalDoc> {
        let kept = self.file_store().is_some();
        self.local.clone().map(|mut l| {
            l.store = l.store.filter(|_| kept);
            l
        })
    }

    /// El archivo al que este documento puede llevar una ventana o un marco con `url`.
    pub(crate) fn local_target(&self, url: &Url) -> Option<LocalRead> {
        self.local.as_ref()?.read(url, Kind::Document)
    }
}

impl Processes {
    /// La clave con la que guarda el documento de `page`, si es del disco.
    pub fn file_store_of(&self, page: PageId) -> Option<String> {
        Some(self.pages.get(&page)?.ctx.as_ref()?.file_store()?.to_string())
    }

    /// Pone en `r` lo de la peticion con la que llego el documento de una entrada. El permiso sobre
    /// un archivo no se guarda ni se repone: se calcula ahora, con la carpeta de entonces y el ajuste
    /// de ahora. `false`: ya no puede leerse, y `r` queda como la peticion de una pagina sin archivo.
    pub fn repeat(&mut self, asked: &Asked, r: &mut Request) -> bool {
        asked.repeat(r);
        let Some(folder) = &asked.local else { return true };
        r.local = self.regrant(folder, &r.url);
        if r.local.is_none() {
            r.initiator.get_or_insert_with(Origin::new_opaque);
        }
        r.local.is_some()
    }

    /// El documento `url` para quien lo leyo por la carpeta `folder`, si todavia puede.
    fn regrant(&mut self, folder: &Arc<LocalFolder>, url: &Url) -> Option<LocalRead> {
        grant(&self.places(), folder, self.fs.all_disk.load(Ordering::Relaxed), url, Kind::Document)
    }

    /// Lo que puede leer el documento de `head`: lo de quien lo pidio, si fue un documento del
    /// disco, o, si lo abrio el usuario, su carpeta.
    pub(crate) fn local_document(&mut self, head: &ResponseHead) -> Option<LocalDoc> {
        if head.url.scheme() != "file" {
            return None;
        }
        let places = self.places();
        LocalDoc::loaded(places, self.fs.all_disk.clone(), &head.url, head.local.clone())
    }

    /// El ajuste «que pueden leer los archivos locales». Para lo que se cargue desde ahora; al
    /// quitarlo, tambien para lo abierto. Lo heredan las ventanas de incognito.
    pub fn set_all_disk(&mut self, on: bool) {
        self.fs.all_disk.store(on, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests;
