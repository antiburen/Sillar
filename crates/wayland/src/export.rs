//! El identificador de una ventana para otro proceso (`xdg-foreign`): con el, los dialogos del portal salen
//! sobre ella.

use crate::Error;
use crate::client::{Client, Platform};
use crate::conn::{Object, Role};
use crate::proto::{self, Kind};
use crate::wire::{Arg, Reader};

/// Bytes de un identificador; uno mas largo o raro no se usa.
pub const MAX_HANDLE: usize = 64;

impl<P: Platform> Client<P> {
    /// Pide el identificador de la ventana, si no lo tiene ya. `false`: no se puede. Llega despues:
    /// [`Self::exported_handle`] tras pasar una [`Self::fence`].
    pub fn export(&mut self, window: u32) -> Result<bool, Error> {
        self.alive()?;
        let Some(exporter) = self.exporter else { return Ok(false) };
        let Some(w) = self.windows.get(&window).filter(|w| w.popup.is_none()) else { return Ok(false) };
        if w.exported.is_some() {
            return Ok(true);
        }
        let surface = w.surface;
        let exported = self.conn.create(Kind::Exported, 1, Role::Window(window))?;
        self.conn.request(exporter, proto::exporter::EXPORT_TOPLEVEL, &[Arg::Uint(exported), Arg::Uint(surface)])?;
        if let Some(w) = self.windows.get_mut(&window) {
            w.exported = Some((exported, String::new()));
        }
        Ok(true)
    }

    pub fn exported_handle(&self, window: u32) -> Option<&str> {
        let handle = &self.windows.get(&window)?.exported.as_ref()?.1;
        (!handle.is_empty()).then_some(handle)
    }

    pub(crate) fn drop_export(&mut self, exported: Option<(u32, String)>) -> Result<(), Error> {
        if let Some((object, _)) = exported {
            self.conn.request(object, proto::exported::DESTROY, &[])?;
            self.conn.retire(object);
        }
        Ok(())
    }

    pub(crate) fn on_exported(&mut self, object: Object, r: &mut Reader<'_>) -> Result<(), Error> {
        let handle = r.string()?;
        let Role::Window(window) = object.role else { return Ok(()) };
        let usable = handle.len() <= MAX_HANDLE && handle.bytes().all(|b| b.is_ascii_graphic());
        if usable && let Some(exported) = self.windows.get_mut(&window).and_then(|w| w.exported.as_mut()) {
            exported.1 = handle.to_string();
        }
        Ok(())
    }
}
