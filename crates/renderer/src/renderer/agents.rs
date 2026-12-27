//! Los agentes: las paginas de este proceso cuyos documentos comparten el runtime de
//! JavaScript porque el navegador dice que son de la misma pestana (o de ventanas de un mismo
//! grupo), origen y aislamiento.
//!
//! El numero de agente lo pone el navegador y aqui solo se le cree a medias: un documento cuyo
//! origen o aislamiento no coincida con el del agente no entra, aunque lo traiga.
//!
//! El runtime lo guarda el grupo. Para atender cualquier cosa de una de sus paginas se le presta
//! a ella, y a las demas, su propio arbol y su vista, porque el codigo que corra puede leerlos y
//! cambiarlos; al devolverlos, cada una dice cuando hay que atender lo que le quedo pendiente.
//! Un agente de una sola pagina no tiene nada que prestar: su runtime sigue dentro de ella.

use super::Process;
use sillar_engine::AgentOrder;
use sillar_protocol::PageId;
use sillar_url::{Origin, Url};
use std::time::Instant;

/// Cuantas vueltas se dan a lo que aparece mientras se atiende lo apartado.
const ORDER_ROUNDS: usize = 8;

pub(super) struct Group {
    /// El numero que puso el navegador.
    id: u64,
    origin: Origin,
    isolated: bool,
    members: Vec<PageId>,
    /// Desde que hay un segundo documento: el runtime comun.
    agent: Option<sillar_webapi::Agent>,
    /// En que orden piden sus documentos.
    order: AgentOrder,
}

/// El agente del documento de una pagina. Se conserva mientras esta congelada fuera de el.
#[derive(Clone)]
pub(super) struct Membership {
    id: u64,
    origin: Origin,
    isolated: bool,
}

/// Lo que el navegador dijo del documento que una pagina va a cargar.
#[derive(Default)]
pub(super) struct Claim {
    /// (documento, agente, aislado).
    pub script: Option<(u64, u64, bool)>,
    /// (documento, origen) de un marco o de un `about:blank`: el que no sale de su URL.
    pub origin: Option<(u64, String)>,
    /// (documento, lo que trae `AdoptPopup`) del que sigue al inicial de una emergente.
    pub adopt: Option<(u64, Option<(PageId, u32)>)>,
}

impl Process {
    /// Apunta el agente del documento `doc` de `url` que la pagina va a cargar, si lo tiene, y la
    /// mete en el.
    pub(super) fn join_agent(&mut self, page: PageId, doc: u64, url: &str) {
        let Some(p) = self.pages.get_mut(&page) else { return };
        let claim = std::mem::take(&mut p.claim);
        let Some((_, id, isolated)) = claim.script.filter(|c| c.0 == doc && c.1 != 0) else { return };
        // El origen de un marco lo fija el navegador (puede ser opaco o el de quien lo
        // contiene), y el de un `about:blank` (el de quien lo pidio); el de los demas es el de su
        // URL.
        let from = claim.origin.filter(|f| f.0 == doc).map_or_else(|| url.to_string(), |f| f.1);
        let Some(origin) = Url::parse(&from).ok().map(|u| u.origin()).filter(|o| !o.is_opaque()) else { return };
        p.member = Some(Membership { id, origin, isolated });
        self.enter_agent(page);
        self.adopt_popup(page, claim.adopt.filter(|a| a.0 == doc).map(|a| a.1));
    }

    /// Lo que el documento de `page` toma del inicial de su emergente (ver `AdoptPopup`). El que
    /// creo otra pagina se le da si las dos son del mismo agente; si no, carga uno nuevo.
    fn adopt_popup(&mut self, page: PageId, from: Option<Option<(PageId, u32)>>) {
        let Some(group) = self.agents.iter_mut().find(|g| g.members.contains(&page)) else { return };
        let Some(agent) = group.agent.as_mut() else { return };
        agent.follows_initial(page, from == Some(None));
        let Some((opener, key)) = from.flatten().filter(|f| group.members.contains(&f.0)) else { return };
        let Some(services) = self.pages.get_mut(&page).and_then(|p| p.engine.script_services()) else { return };
        let Some(popup) = self.pages.get_mut(&opener).and_then(|o| o.engine.take_popup(agent, key, page, services)) else { return };
        if let Some(p) = self.pages.get_mut(&page) {
            p.engine.adopt_popup(popup);
        }
    }

    /// Mete la pagina en el agente apuntado para su documento, si coincide con el.
    pub(super) fn enter_agent(&mut self, page: PageId) {
        let Some(p) = self.pages.get_mut(&page) else { return };
        let Some(m) = p.member.clone().filter(|_| p.group.is_none()) else { return };
        let at = match self.agents.iter().position(|g| g.id == m.id) {
            Some(at) => {
                let g = &mut self.agents[at];
                if !g.origin.same_origin(&m.origin) || g.isolated != m.isolated {
                    p.ctx.warn_agent();
                    p.member = None;
                    return;
                }
                // El primero tenia su runtime para el solo: desde ahora es del grupo.
                if g.agent.is_none() {
                    let Some(&first) = g.members.first() else { return };
                    g.agent = self.pages.get_mut(&first).and_then(|f| f.engine.share(first));
                    if g.agent.is_none() {
                        // No ejecuta scripts: no hay nada que compartir con el.
                        g.members.clear();
                        if let Some(f) = self.pages.get_mut(&first) {
                            f.group = None;
                        }
                    }
                }
                at
            }
            None => {
                self.agents.push(Group { id: m.id, origin: m.origin, isolated: m.isolated, members: Vec::new(), agent: None, order: AgentOrder::default() });
                self.agents.len() - 1
            }
        };
        self.agents[at].members.push(page);
        if let Some(p) = self.pages.get_mut(&page) {
            p.group = Some(m.id);
        }
    }

    /// Saca la pagina de su agente; su documento ya no tiene que estar en el.
    pub(super) fn leave_agent(&mut self, page: PageId) {
        let Some(id) = self.pages.get_mut(&page).and_then(|p| p.group.take()) else { return };
        if let Some(at) = self.agents.iter().position(|g| g.id == id) {
            self.agents[at].members.retain(|m| *m != page);
            if self.agents[at].members.is_empty() {
                self.agents.swap_remove(at);
            }
        }
    }

    /// La pagina es la unica de su agente y el agente tiene su runtime.
    pub(super) fn alone_in_agent(&self, page: PageId) -> bool {
        self.group_of(page).is_some_and(|at| self.agents[at].members == [page])
    }

    fn group_of(&self, page: PageId) -> Option<usize> {
        let id = self.pages.get(&page)?.group?;
        self.agents.iter().position(|g| g.id == id && g.agent.is_some())
    }

    /// Deja la pagina lista para atender algo suyo. Lo que se presta vuelve con
    /// [`Process::give_back`].
    pub(super) fn lend(&mut self, page: PageId) {
        self.show_input(page);
        let Some(at) = self.group_of(page) else { return self.abandoned.runs(&[page]) };
        self.abandoned.runs(&self.agents[at].members);
        let order = self.agents[at].order.clone();
        for other in self.agents[at].members.iter().filter(|m| **m != page) {
            if let Some(p) = self.pages.get_mut(other) {
                p.engine.lend_peer(*other, &order);
            }
        }
        if let Some(p) = self.pages.get_mut(&page) {
            p.engine.lend_agent(&mut self.agents[at].agent, page, &order);
        }
    }

    /// Lo que corra ahora ve la entrada pendiente de su documento y de los de su agente, y de
    /// ninguno mas (`isInputPending`).
    fn show_input(&self, page: PageId) {
        let group = self.group_of(page).map(|at| &self.agents[at].members[..]);
        let members = group.unwrap_or(std::slice::from_ref(&page));
        sillar_webapi::pending_input::enter(members.iter().filter_map(|m| Some((*m, self.pages.get(m)?.ctx.doc))));
    }

    /// Devuelve lo prestado y atiende, en su orden, lo que se apartara mientras tanto.
    pub(super) fn give_back(&mut self, page: PageId) {
        if let Some(order) = self.return_lent(page) {
            self.send_in_order(page, &order);
        }
        self.abandoned.rest();
    }

    /// Lo que varios documentos del agente pidieron mientras se atendia algo de `current` sale en el
    /// orden en que lo pidieron (ver `sillar_engine::AgentOrder`), no cuando le toque a cada pagina.
    fn send_in_order(&mut self, current: PageId, order: &AgentOrder) {
        // Atenderlo puede ejecutar codigo que pida mas: se vuelve a mirar, con un tope para que un
        // vaiven sin fin no deje sin atender lo demas. Agotadas las vueltas, lo que quede sigue
        // apartado y sale en la siguiente del bucle principal sin que llegue nada del navegador: lo
        // pidio una pagina atendida aqui, que queda con `next_tick` en este instante, y toda vuelta
        // de una pagina del agente acaba volviendo por aqui.
        for _ in 0..ORDER_ROUNDS {
            let held = order.take(current);
            if held.is_empty() {
                return;
            }
            let now = Instant::now();
            for emitted in held {
                let page = emitted.page();
                let lends = emitted.needs_agent();
                if lends {
                    self.lend(page);
                }
                if let Some(p) = self.pages.get_mut(&page) {
                    p.engine.serve_emitted(&mut p.ctx, emitted);
                    // Lo que su motor dejo para despues de esto, en su siguiente vuelta.
                    p.next_tick = Some(p.next_tick.map_or(now, |t| t.min(now)));
                    Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
                }
                if lends {
                    self.return_lent(page);
                }
            }
        }
    }

    /// Recoge lo prestado con [`Process::lend`]; devuelve la lista de su agente.
    fn return_lent(&mut self, page: PageId) -> Option<AgentOrder> {
        sillar_webapi::pending_input::leave();
        let id = self.pages.get(&page).and_then(|p| p.group)?;
        let at = self.agents.iter().position(|g| g.id == id)?;
        let p = self.pages.get_mut(&page)?;
        p.engine.return_agent(&mut self.agents[at].agent);
        let now = Instant::now();
        for other in self.agents[at].members.iter().filter(|m| **m != page) {
            if let Some(p) = self.pages.get_mut(other) {
                if let Some(at) = p.engine.return_peer(&mut p.ctx, now) {
                    p.next_tick = Some(p.next_tick.map_or(at, |t| t.min(at)));
                }
                Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
            }
        }
        Some(self.agents[at].order.clone())
    }

    /// El documento de la pagina se va: si comparte el runtime, sus oyentes de salida corren
    /// dentro de su agente; despues deja de ser de el.
    pub(super) fn retire_from_agent(&mut self, page: PageId) {
        if self.group_of(page).is_none() {
            self.leave_agent(page);
            if let Some(p) = self.pages.get_mut(&page) {
                p.member = None;
            }
            return;
        }
        self.lend(page);
        if let Some(p) = self.pages.get_mut(&page)
            && !p.frozen
        {
            p.engine.unload_document(&mut p.ctx);
            Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
        }
        self.give_back(page);
        self.leave_agent(page);
        if let Some(p) = self.pages.get_mut(&page) {
            p.member = None;
        }
    }
}
