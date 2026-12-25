//! La identidad de una ventana (`WindowProxy` en HTML): el objeto que la pagina tiene por
//! `window` es el mismo mientras dure su contexto de navegacion, aunque cambie el documento que
//! muestra.
//!
//! No hay un objeto que reenvie: el identificador es el del global que se ve, y lo que cambia es
//! lo que hay en el. Cuando deja de ser el de un realm, el global de este se muda a otro
//! identificador, donde su codigo sigue resolviendo los nombres sueltos; para el, `window`,
//! `this` y `globalThis` siguen siendo la identidad. Leer no cuesta nada mas que antes.
//!
//! Aqui no se sabe de origenes: quien llama responde de que un heap solo tiene realms que pueden
//! leerse entre si (el mismo origen exacto).

use crate::api::RealmId;
use crate::heap::{Kind, Object, ProtoRef, oflags};
use crate::runtime::{MAX_REALMS, RealmSlot, Res, Runtime};
use crate::value::{ObjId, PropKey, Value};
use std::rc::Rc;

type Len = dyn Fn(&mut Runtime) -> u32;
type Get = dyn Fn(&mut Runtime, u32) -> Result<Option<Value>, Value>;

/// Las propiedades indexadas del global de una ventana (ver [`Runtime::set_window_indices`]).
#[derive(Clone)]
pub(crate) struct WindowIndices {
    len: Rc<Len>,
    get: Rc<Get>,
}

/// `len` de un `Proxy` que hace de ventana de otro origen; los demas lo tienen a 0.
const FOREIGN: u32 = u32::MAX;
/// La vista de una ventana de otro origen que no ocupa el sitio de ninguna.
const VIEW: u32 = u32::MAX - 1;

impl Runtime {
    /// Da al global del realm activo, que es el de una ventana (ver [`Runtime::pin_window`]),
    /// propiedades propias indexadas: las `len` primeras existen, se enumeran antes que las demas
    /// y no se pueden escribir, definir ni borrar (WebIDL, `[Global]` con getter indexado).
    pub fn set_window_indices(
        &mut self,
        len: impl Fn(&mut Runtime) -> u32 + 'static,
        get: impl Fn(&mut Runtime, u32) -> Result<Option<Value>, Value> + 'static,
    ) {
        let realm = self.heap.realm;
        self.window_indices.insert(realm, WindowIndices { len: Rc::new(len), get: Rc::new(get) });
    }

    /// Las de `o` y su realm, si es el global de una ventana que las tiene.
    pub(crate) fn window_indexed(&self, o: ObjId) -> Option<(u16, WindowIndices)> {
        if self.window_indices.is_empty() || self.heap.obj(o).flags & oflags::PINNED == 0 {
            return None;
        }
        let realm =
            if o == self.global { self.heap.realm } else { self.realms.iter().position(|s| matches!(s, RealmSlot::Parked(st) if st.global == o))? as u16 };
        Some((realm, self.window_indices.get(&realm)?.clone()))
    }

    /// Cuantas propiedades indexadas tiene `o`; 0 si no es una ventana que las tenga.
    pub(crate) fn window_length(&mut self, o: ObjId) -> u32 {
        let Some((realm, at)) = self.window_indexed(o) else { return 0 };
        let prev = self.switch_realm(realm);
        let n = (at.len)(self);
        if let Ok(p) = prev {
            let _ = self.switch_realm(p);
        }
        n
    }

    /// La propiedad indexada `i` de la ventana `o`, si la tiene.
    pub(crate) fn window_index(&mut self, o: ObjId, key: PropKey) -> Res<Option<Value>> {
        let PropKey::Index(i) = key else { return Ok(None) };
        let Some((realm, at)) = self.window_indexed(o) else { return Ok(None) };
        let prev = self.switch_realm(realm);
        let v = (at.get)(self, i);
        if let Ok(p) = prev {
            let _ = self.switch_realm(p);
        }
        Ok(v?.map(|v| self.keep(v)))
    }

    /// Como [`Runtime::create_realm`], pero su global es `window`, la ventana de un contexto de
    /// navegacion que ya existe: lo que hubiera en ella se va. `None`, sin cambiar nada, si
    /// `window` no es un objeto o no caben mas realms.
    pub fn create_realm_in(&mut self, window: Value) -> Option<RealmId> {
        let w = window.as_obj()?;
        let free = self.realms.iter().enumerate().any(|(i, r)| matches!(r, RealmSlot::Gone) && self.realm_gens[i] < u16::MAX);
        if !free && self.realms.len() >= MAX_REALMS {
            return None;
        }
        self.new_realm(Some(w)).map(|r| self.realm_id(r))
    }

    /// Deja en `window` la ventana de otro origen que es `view`, un `Proxy` recien hecho cuyos
    /// metodos ya se dan a si mismos como `window`. El global que habia se resuelve aparte.
    /// `false`, sin cambiar nada, si no son dos objetos o `view` no es un `Proxy`.
    pub fn show_foreign_window(&mut self, window: Value, view: Value) -> bool {
        let (Some(w), Some(v)) = (window.as_obj(), view.as_obj()) else { return false };
        if w == v || !matches!(self.heap.obj(v).kind, Kind::Proxy(..)) {
            return false;
        }
        self.heap.obj_mut(v).len = FOREIGN;
        self.vacate(w, v);
        true
    }

    /// Como [`Runtime::show_foreign_window`] sin vista (no se pudo hacer): desde ahora todo lo que
    /// se pida a `window` falla. No puede fallar a medias: no ejecuta codigo.
    pub fn close_off_window(&mut self, window: Value) -> bool {
        let Some(w) = window.as_obj() else { return false };
        let revoked =
            Object { proto: ProtoRef::NONE, kind: Kind::Proxy(Value::NULL, Value::NULL), len: FOREIGN, flags: oflags::EXTENSIBLE, ..Object::default() };
        let v = self.heap.alloc_obj(revoked);
        self.vacate(w, v);
        true
    }

    /// `v` es un objeto de `realm` que no es un `Proxy`, y por tanto tampoco la ventana de otro
    /// origen: lo que un miembro de la plataforma atiende sin mirar mas. Es su camino caliente.
    #[inline]
    pub fn is_plain_of(&self, v: Value, realm: RealmId) -> bool {
        let Some(o) = v.as_obj() else { return false };
        // El global del realm activo, sin mirar el monton.
        let own = (o == self.global && self.heap.realm == realm.0) || {
            let o = self.heap.obj(o);
            o.realm == realm.0 && !matches!(o.kind, Kind::Proxy(..))
        };
        own && self.realm_gens.get(realm.0 as usize).copied().unwrap_or(0) == realm.1
    }

    /// Apunta que `view`, un `Proxy` del anfitrion, es como se ve una ventana de otro origen.
    pub fn mark_window_view(&mut self, view: Value) {
        if let Some(v) = view.as_obj()
            && matches!(self.heap.obj(v).kind, Kind::Proxy(..))
            && self.heap.obj(v).len != FOREIGN
        {
            self.heap.obj_mut(v).len = VIEW;
        }
    }

    /// `v` es una ventana de otro origen: la de un contexto que ahora lo muestra o una vista.
    pub(crate) fn is_window_view(&self, v: Value) -> bool {
        v.as_obj().is_some_and(|o| {
            let o = self.heap.obj(o);
            matches!(o.kind, Kind::Proxy(..)) && o.len >= VIEW
        })
    }

    /// `v` es una ventana que ahora muestra un documento de otro origen.
    #[inline]
    pub fn is_foreign_window(&self, v: Value) -> bool {
        v.as_obj().is_some_and(|o| {
            let o = self.heap.obj(o);
            matches!(o.kind, Kind::Proxy(..)) && o.len == FOREIGN
        })
    }

    /// Cambia lo que hay en `window` por lo que hay en `spare`; el realm cuyo global estaba en
    /// `window` lo tiene desde ahora en `spare`. Las entradas de cache caducan todas.
    pub(crate) fn vacate(&mut self, window: ObjId, spare: ObjId) {
        self.heap.exchange(window, spare);
        if self.global == window {
            self.global = spare;
        }
        for r in &mut self.realms {
            if let RealmSlot::Parked(state) = r
                && state.global == window
            {
                state.global = spare;
            }
        }
    }
}
