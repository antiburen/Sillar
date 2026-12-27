//! Los documentos del disco (`file:`): que carpeta lee cada uno y que archivo responde a cada
//! peticion. El renderer no dice nada de esto: solo pide una URL, y aqui se mira contra lo que el
//! navegador apunto al cargar su documento. Que se puede leer esta en `sillar-fsaccess`
//! (`Places::local_file`); Chrome deja leer todo el disco y aqui no.

use std::sync::Arc;

use sillar_fsaccess::{Folder, Kind, Places};
use sillar_net::{LocalFolder, LocalRead, ResponseHead};
use sillar_url::Url;

use crate::host::{DocContext, Processes};

/// Lo que puede leer un documento del disco.
#[derive(Clone, Debug)]
pub struct LocalDoc {
    places: Arc<Places>,
    folder: Arc<LocalFolder>,
}

impl LocalDoc {
    /// La de un documento que abrio el usuario en `url`: su carpeta (la propia, si es un listado).
    /// `None`: de ella no se lee nada.
    fn opened(places: Arc<Places>, url: &Url) -> Option<LocalDoc> {
        let path = sillar_net::file_path(url).ok()?;
        let shown = if url.path().ends_with('/') { path } else { path.parent()?.to_path_buf() };
        let Folder { root, deep, lent } = places.local_folder(&shown).ok()?;
        Some(LocalDoc { folder: Arc::new(LocalFolder { shown, root, deep, lent }), places })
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
        let file = self.places.local_file(&folder, &f.shown, &path, kind, directory).ok()?;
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
        match &head.local {
            Some(folder) => Some(LocalDoc { places, folder: folder.clone() }),
            None => LocalDoc::opened(places, &head.url),
        }
    }
}

#[cfg(test)]
mod tests;
