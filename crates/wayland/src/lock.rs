//! El puntero encerrado en una ventana (`pointer-constraints`) y su movimiento relativo (`relative-pointer`).
//! Se suelta al perder el teclado, al ocultar la ventana y al destruirla.

use crate::Error;
use crate::client::{Client, Event, Platform};
use crate::conn::{Object, Role};
use crate::proto::{self, Kind};
use crate::scale::UNIT;
use crate::wire::{Arg, Reader};

/// `lifetime`: el compositor lo vuelve a poner si lo quita sin que la ventana pierda el teclado.
const PERSISTENT: u32 = 2;

struct Held {
    window: u32,
    lock: u32,
    relative: u32,
    /// El compositor lo tiene puesto.
    engaged: bool,
    unadjusted: bool,
    /// Las fracciones de pixel aun sin contar.
    rest: (f64, f64),
}

#[derive(Default)]
pub(crate) struct Lock {
    pub constraints: Option<u32>,
    pub relatives: Option<u32>,
    held: Option<Held>,
}

impl<P: Platform> Client<P> {
    /// Pide encerrar el puntero; `unadjusted`: el movimiento sin la aceleracion del sistema. `false` si no se
    /// puede pedir (sin las extensiones, o sin el puntero y el teclado en la ventana). El compositor contesta
    /// despues: [`Self::pointer_locked`] tras pasar una [`Self::fence`].
    pub fn lock_pointer(&mut self, window: u32, unadjusted: bool) -> Result<bool, Error> {
        self.alive()?;
        self.release_lock()?;
        // Lo que quede por contar de un encierro anterior no habla de este.
        self.events.retain(|e| !matches!(e, Event::PointerUnlocked { window: w } if *w == window));
        let (Some(constraints), Some(relatives)) = (self.lock.constraints, self.lock.relatives) else { return Ok(false) };
        let Some(pointer) = self.seat.as_ref().and_then(|s| s.pointer) else { return Ok(false) };
        let ours = self.input.pointer == Some(window) && self.input.keyboard == Some(window);
        let Some(surface) = self.windows.get(&window).filter(|w| ours && w.popup.is_none()).map(|w| w.surface) else { return Ok(false) };
        let lock = self.conn.create(Kind::LockedPointer, 1, Role::Window(window))?;
        let args = [Arg::Uint(lock), Arg::Uint(surface), Arg::Uint(pointer), Arg::Uint(0), Arg::Uint(PERSISTENT)];
        self.conn.request(constraints, proto::constraints::LOCK_POINTER, &args)?;
        let relative = self.conn.create(Kind::RelativePointer, 1, Role::Window(window))?;
        self.conn.request(relatives, proto::relative_manager::GET_RELATIVE_POINTER, &[Arg::Uint(relative), Arg::Uint(pointer)])?;
        self.conn.request(surface, proto::surface::COMMIT, &[])?;
        self.input.disarm();
        self.lock.held = Some(Held { window, lock, relative, engaged: false, unadjusted, rest: (0.0, 0.0) });
        Ok(true)
    }

    pub fn pointer_locked(&self, window: u32) -> bool {
        self.lock.held.as_ref().is_some_and(|h| h.window == window && h.engaged)
    }

    /// Suelta el puntero si lo tiene esa ventana.
    pub fn unlock_pointer(&mut self, window: u32) -> Result<(), Error> {
        if self.lock.held.as_ref().is_some_and(|h| h.window == window) {
            self.release_lock()?;
        }
        Ok(())
    }

    fn release_lock(&mut self) -> Result<(), Error> {
        let Some(held) = self.lock.held.take() else { return Ok(()) };
        if self.broken() {
            return Ok(());
        }
        for (object, opcode) in [(held.lock, proto::locked_pointer::DESTROY), (held.relative, proto::relative_pointer::DESTROY)] {
            self.conn.request(object, opcode, &[])?;
            self.conn.retire(object);
        }
        self.apply_cursor()
    }

    /// Sin el teclado o sin puntero en el asiento, no sigue encerrado.
    pub(crate) fn release_unfocused(&mut self) -> Result<(), Error> {
        let keyboard = self.input.keyboard;
        let pointer = self.seat.as_ref().and_then(|s| s.pointer);
        match &self.lock.held {
            Some(h) if keyboard != Some(h.window) || pointer.is_none() => self.release_lock(),
            _ => Ok(()),
        }
    }

    pub(crate) fn on_locked(&mut self, id: u32, opcode: u16) -> Result<(), Error> {
        let Some(held) = self.lock.held.as_mut().filter(|h| h.lock == id) else { return Ok(()) };
        let was = std::mem::replace(&mut held.engaged, opcode == proto::locked_pointer::LOCKED);
        held.rest = (0.0, 0.0);
        if was && !held.engaged {
            self.events.push_back(Event::PointerUnlocked { window: held.window });
        }
        self.apply_cursor()
    }

    pub(crate) fn on_relative(&mut self, id: u32, object: Object, r: &mut Reader<'_>) -> Result<(), Error> {
        // La hora, en dos mitades.
        r.uint()?;
        r.uint()?;
        let accelerated = (r.fixed()?, r.fixed()?);
        let raw = (r.fixed()?, r.fixed()?);
        let Role::Window(window) = object.role else { return Ok(()) };
        let scale = self.windows.get(&window).map_or(UNIT, |w| w.scale);
        let Some(held) = self.lock.held.as_mut().filter(|h| h.relative == id && h.engaged) else { return Ok(()) };
        // Acelerado viene en unidades de la superficie; sin acelerar, en las del raton.
        let factor = f64::from(scale) / f64::from(UNIT);
        let (dx, dy) = if held.unadjusted { raw } else { (accelerated.0 * factor, accelerated.1 * factor) };
        let (x, y) = (held.rest.0 + dx, held.rest.1 + dy);
        let whole = (x.trunc(), y.trunc());
        held.rest = (x - whole.0, y - whole.1);
        if whole != (0.0, 0.0) {
            self.events.push_back(Event::RelativeMotion { window, dx: whole.0 as i32, dy: whole.1 as i32 });
        }
        Ok(())
    }
}
