//! Los documentos del disco (`file:`): que lee cada uno y que archivo responde a cada peticion. El
//! renderer no dice nada de esto: solo pide una URL, y aqui se mira contra lo que el navegador apunto
//! al cargar su documento y contra el ajuste del usuario. Que se puede leer esta en
//! `sillar-fsaccess`: su carpeta (`Places::local_file`) o, si el usuario lo pide, todo el disco
//! (`Places::disk_file`), como Chrome.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sillar_fsaccess::{Folder, Kind, Places};
use sillar_net::{LocalFolder, LocalRead, ResponseHead};
use sillar_url::Url;

use crate::host::{DocContext, Processes};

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

/// Lo que puede leer un documento del disco.
#[derive(Clone, Debug)]
pub struct LocalDoc {
    places: Arc<Places>,
    folder: Arc<LocalFolder>,
    /// Cuando se cargo, el ajuste era «todo el disco».
    all_disk: bool,
    /// El ajuste de ahora: quitarlo vale tambien para lo que ya esta abierto.
    setting: Arc<AtomicBool>,
}

impl LocalDoc {
    /// La de un documento cargado en `url` cuya carpeta es `folder` (la de quien lo pidio; con
    /// `None`, lo abrio el usuario y es la suya, o el mismo si es un listado). `None`: de el no se
    /// lee nada (red, dispositivo o algo que no se resuelve).
    fn loaded(places: Arc<Places>, setting: Arc<AtomicBool>, url: &Url, folder: Option<Arc<LocalFolder>>) -> Option<LocalDoc> {
        let folder = match folder {
            Some(folder) => folder,
            None => {
                let path = sillar_net::file_path(url).ok()?;
                let shown = if url.path().ends_with('/') { path } else { path.parent()?.to_path_buf() };
                let Folder { root, deep, lent } = places.folder_of(&shown).ok()?;
                Arc::new(LocalFolder { shown, root, deep, lent })
            }
        };
        let all_disk = setting.load(Ordering::Relaxed);
        Some(LocalDoc { places, folder, all_disk, setting })
    }

    /// El archivo que responde a `url` pedida para `kind`, si este documento puede leerlo.
    pub(crate) fn read(&self, url: &Url, kind: Kind) -> Option<LocalRead> {
        if url.scheme() != "file" {
            return None;
        }
        let path = sillar_net::file_path(url).ok()?;
        let directory = kind == Kind::Document && url.path().ends_with('/');
        let f = &self.folder;
        let folder = Folder { root: f.root.clone(), deep: f.deep, lent: f.lent };
        let file = if self.all_disk && self.setting.load(Ordering::Relaxed) {
            self.places.disk_file(&folder, &f.shown, &path, kind, directory, sillar_sys::system::on_fixed_drive)
        } else {
            self.places.local_file(&folder, &f.shown, &path, kind, directory)
        };
        let file = file.ok()?;
        Some(LocalRead { file, folder: f.clone() })
    }
}

impl DocContext {
    /// El archivo al que este documento puede llevar una ventana o un marco con `url`.
    pub(crate) fn local_target(&self, url: &Url) -> Option<LocalRead> {
        self.local.as_ref()?.read(url, Kind::Document)
    }
}

impl Processes {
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
