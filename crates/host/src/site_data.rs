//! `Clear-Site-Data`: lo que las respuestas piden borrar y no guarda la red. El hilo de red de cada
//! una espera a que esto pase, asi que su documento llega con lo viejo ya borrado y lo que escriba
//! despues se queda.

use crate::frames::storage_access::partition_of;
use crate::host::{DocContext, NetContext, Processes};
use crate::storage::LocalStorage;
use sillar_net::DataClear;
use sillar_url::Site;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct SiteData {
    /// Las redes de las que se recoge.
    sources: Vec<NetContext>,
    /// Lo ya borrado aqui que la interfaz tiene que seguir (ver [`Processes::take_site_data_clears`]).
    cleared: Vec<(bool, DataClear)>,
}

impl Processes {
    /// Desde ahora las respuestas de `net` con `Clear-Site-Data` esperan a que se borre.
    pub(crate) fn watch_data_clears(&mut self, net: &NetContext) {
        if self.site_data.sources.iter().any(|s| s.client.is_same(&net.client)) {
            return;
        }
        let inbox = Arc::downgrade(&self.inbox);
        net.client.on_data_clear(move || inbox.upgrade().map(|i| i.wake()).is_some());
        self.site_data.sources.push(net.clone());
    }

    /// Se cerro el perfil de incognito: su red no se retiene.
    pub(crate) fn forget_private_data_clears(&mut self) {
        self.site_data.sources.retain(|s| !s.incognito);
        self.site_data.cleared.retain(|c| !c.0);
    }

    /// Hace lo que las respuestas pidieron borrar y las deja seguir. Ya lo hace [`Processes::poll`];
    /// quien espere una respuesta en este mismo hilo, sin pasar por el, tiene que llamarlo mientras.
    pub fn apply_data_clears(&mut self) {
        for i in 0..self.site_data.sources.len() {
            let net = self.site_data.sources[i].clone();
            let asked = net.client.take_data_clears();
            if asked.is_empty() {
                continue;
            }
            for clear in asked.iter() {
                if clear.storage {
                    self.clear_origin_storage(&net, clear);
                }
                self.site_data.cleared.push((net.incognito, clear.clone()));
            }
            // Las copias de los renderers se vacian antes de que las respuestas sigan, que es al
            // soltar `asked`.
            self.storage_cleared();
        }
    }

    /// Lo que el origen guarda en la particion desde la que se pidio, y solo eso.
    fn clear_origin_storage(&mut self, net: &NetContext, clear: &DataClear) {
        let origin = clear.origin.serialize();
        let docs = self.pages.values().filter(|p| p.net.incognito == net.incognito).filter_map(|p| p.ctx.as_ref());
        // El `sessionStorage` de las pestanas con pagina; el de las demas, la interfaz.
        let (partition, session) = cleared_areas(clear, docs, net);
        net.storage.clear_area(&partition, &origin);
        let mut stores: Vec<&Arc<LocalStorage>> = Vec::new();
        for page in self.pages.values().filter(|p| p.net.incognito == net.incognito) {
            if let Some(store) = page.session_storage.as_ref().filter(|s| !stores.iter().any(|x| Arc::ptr_eq(x, s))) {
                store.clear_area(&session, &origin);
                stores.push(store);
            }
        }
        let key = (partition, origin);
        let usage = self.cache.usage(net.incognito);
        self.sw.forget_key(net.incognito, &key, &usage);
        self.sw_run(net.incognito);
        self.idb.forget(net.incognito, &key);
        self.opfs.forget(net.incognito, key.clone());
        self.cache.forget(net.incognito, key);
    }

    /// Lo borrado por `Clear-Site-Data` desde la ultima vez, con su perfil (`true`: incognito), para
    /// lo que guarda la interfaz: las pestanas sin pagina y las paginas para volver atras.
    pub fn take_site_data_clears(&mut self) -> Vec<(bool, DataClear)> {
        std::mem::take(&mut self.site_data.cleared)
    }
}

/// La particion de lo guardado y la del `sessionStorage` que toca un borrado. Bajo un documento
/// del disco (`docs` son los de arriba abiertos) van con la clave de su archivo: su sitio de arriba
/// es opaco, propio de ese documento, y por el se sabe cual es.
pub(crate) fn cleared_areas<'a>(clear: &DataClear, mut docs: impl Iterator<Item = &'a DocContext>, net: &NetContext) -> (String, String) {
    match docs.find(|c| c.top_site == clear.top).and_then(|c| c.top_file.as_ref()) {
        Some(file) => (file.to_string(), file.to_string()),
        None => (partition_of(&clear.origin, &clear.top, net), session_area(clear)),
    }
}

/// La particion del `sessionStorage` de una pestana que toca un borrado: la vacia para lo que es del
/// sitio de arriba (ver `storage_events::session_partition`).
pub fn session_area(clear: &DataClear) -> String {
    if Site::from_origin(&clear.origin) == clear.top { String::new() } else { clear.top.serialize() }
}
