//! `Abandon`: cortar el script que este corriendo en una pagina que el navegador deja atras.
//!
//! El hilo principal puede estar dentro de ese script, asi que lo decide el hilo que lee del
//! canal: el principal le dice de quien es lo que corre ([`Abandoned::runs`]) y el lector, si todas
//! las paginas que comparten ese runtime se van, le pone plazo. Lo siguiente que el principal
//! empiece lo retira: solo se corta lo que corria al pedirse, nunca los oyentes de salida, que van
//! despues. Que paginas se van y en cuanto lo decide el navegador; aqui solo se obedece.

use sillar_engine::Cutoff;
use sillar_protocol::PageId;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

#[derive(Default)]
struct State {
    /// Las paginas que comparten el runtime de lo que corre; vacia si no corre nada de ninguna.
    running: Vec<PageId>,
    /// Las que se van, con su plazo en milisegundos.
    leaving: HashMap<PageId, u32>,
    /// Aquellas a las que se les corto un script.
    cut: HashSet<PageId>,
}

#[derive(Default)]
pub(crate) struct Abandoned {
    cutoff: Cutoff,
    state: Mutex<State>,
}

impl Abandoned {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Lo llama el hilo principal: los scripts que corran en el obedecen a estos plazos.
    pub fn govern_this_thread(&self) {
        self.cutoff.govern_this_thread();
    }

    /// Lo llama el hilo lector: `page` se va. El runtime de lo que corre solo se corta si no queda
    /// en el ninguna pagina que se quede (un marco que se quita, una emergente que sigue abierta).
    pub fn abandon(&self, page: PageId, after_ms: u32) {
        let mut s = self.state();
        s.leaving.entry(page).or_insert(after_ms);
        if let Some(ms) = after(&s.running, &s.leaving) {
            self.cutoff.cut_after(Duration::from_millis(ms.into()));
        }
    }

    fn end(&self, s: &mut State) {
        if self.cutoff.disarm() {
            let State { running, cut, .. } = s;
            cut.extend(running.iter().copied());
        }
        s.running.clear();
    }

    /// Empieza algo del runtime que comparten `pages`.
    pub fn runs(&self, pages: &[PageId]) {
        let mut s = self.state();
        self.end(&mut s);
        s.running.extend_from_slice(pages);
    }

    /// No corre nada que se pueda cortar.
    pub fn rest(&self) {
        let mut s = self.state();
        self.end(&mut s);
    }

    /// A `page` se le corto un script: su documento quedo a medias.
    pub fn was_cut(&self, page: PageId) -> bool {
        let s = self.state();
        s.cut.contains(&page)
    }

    /// `page` se cerro, tiene otro documento o sigue con este: lo dicho de ella ya no vale.
    pub fn forget(&self, page: PageId) {
        let mut s = self.state();
        s.leaving.remove(&page);
        s.cut.remove(&page);
    }
}

/// El plazo que toca a lo que corre: ninguno si no corre nada o queda una pagina que se quede; con
/// todas yendose, el mas largo de los suyos.
fn after(running: &[PageId], leaving: &HashMap<PageId, u32>) -> Option<u32> {
    running.iter().try_fold(0, |most, p| leaving.get(p).map(|&ms| most.max(ms))).filter(|_| !running.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runtime_is_cut_only_when_every_page_that_shares_it_leaves() {
        let leaving = HashMap::from([(1, 1000), (2, 5000)]);
        assert_eq!(after(&[1], &leaving), Some(1000));
        assert_eq!(after(&[1, 2], &leaving), Some(5000), "el plazo mas largo");
        assert_eq!(after(&[1, 3], &leaving), None, "la tercera se queda");
        assert_eq!(after(&[3], &leaving), None);
        assert_eq!(after(&[], &leaving), None, "no corre nada");
    }
}
