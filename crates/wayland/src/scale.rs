//! La escala de cada ventana, en 120avos como en `fractional-scale-v1`: el compositor trabaja en unidades
//! logicas y los bufers miden pixeles. Con `viewporter` cualquier escala vale; sin el, solo las enteras.

use crate::Error;
use crate::client::{Client, Event, MAX_OUTPUTS, Platform};
use crate::conn::Role;
use crate::proto::{self, Kind};
use crate::wire::Arg;

/// La escala 1.
pub const UNIT: u32 = 120;
/// La mayor que se admite.
pub const MAX_SCALE: u32 = 16 * UNIT;

/// De unidades logicas a pixeles, redondeando la mitad hacia fuera.
pub(crate) fn pixels(v: u32, scale: u32) -> u32 {
    ((u64::from(v) * u64::from(scale) + u64::from(UNIT / 2)) / u64::from(UNIT)).min(u64::from(u32::MAX)) as u32
}

/// De pixeles a unidades logicas, con el mismo redondeo.
pub(crate) fn points(v: u32, scale: u32) -> u32 {
    let scale = u64::from(scale.max(1));
    ((u64::from(v) * u64::from(UNIT) + scale / 2) / scale).min(u64::from(u32::MAX)) as u32
}

/// Lo mismo con signo, para posiciones.
pub(crate) fn signed(v: i32, scale: u32, to: fn(u32, u32) -> u32) -> i32 {
    let out = to(v.unsigned_abs(), scale).min(i32::MAX as u32) as i32;
    if v < 0 { -out } else { out }
}

impl<P: Platform> Client<P> {
    /// El `viewport` de una superficie, si el compositor los tiene.
    pub(crate) fn viewport_for(&mut self, surface: u32, role: Role) -> Result<Option<u32>, Error> {
        let Some(viewporter) = self.viewporter else { return Ok(None) };
        let id = self.conn.create(Kind::Viewport, 1, role)?;
        self.conn.request(viewporter, proto::viewporter::GET_VIEWPORT, &[Arg::Uint(id), Arg::Uint(surface)])?;
        Ok(Some(id))
    }

    /// El aviso de escala fraccionaria de una superficie. Sin `viewporter` no se podria cumplir.
    pub(crate) fn fraction_for(&mut self, surface: u32, role: Role) -> Result<Option<u32>, Error> {
        let (Some(manager), Some(_)) = (self.scale_manager, self.viewporter) else { return Ok(None) };
        let id = self.conn.create(Kind::FractionalScale, 1, role)?;
        self.conn.request(manager, proto::scale_manager::GET_FRACTIONAL_SCALE, &[Arg::Uint(id), Arg::Uint(surface)])?;
        Ok(Some(id))
    }

    /// Lo que dice el compositor manda: la fraccionaria, la entera de la superficie (`wl_surface` 6) o, en uno
    /// antiguo, la mayor de los monitores en los que esta. Sin noticias se queda la que hay.
    pub(crate) fn rescale(&mut self, id: u32) -> Result<(), Error> {
        let Some(w) = self.windows.get(&id) else { return Ok(()) };
        let mut scale = w.preferred_fraction.or(w.preferred_integer.map(|n| n * UNIT));
        if scale.is_none() && self.compositor.1 < 6 {
            let on = self.outputs.iter().filter(|o| w.outputs.contains(&o.id));
            scale = on.map(|o| o.data.scale * UNIT).max();
        }
        let Some(scale) = scale.filter(|&s| s != w.scale) else { return Ok(()) };
        let Some(w) = self.windows.get_mut(&id) else { return Ok(()) };
        w.scale = scale;
        let (size, state, configured, popup) = (w.physical(w.size), w.state, w.configured, w.popup.is_some());
        if !popup {
            self.events.push_back(Event::Scale { window: id, scale });
            if configured {
                self.events.push_back(Event::Resized { window: id, width: size.0, height: size.1, state });
            }
        }
        if configured {
            self.push_redraw(id);
        }
        self.apply_cursor()
    }

    pub(crate) fn rescale_all(&mut self) -> Result<(), Error> {
        let windows: Vec<u32> = self.windows.keys().copied().collect();
        windows.into_iter().try_for_each(|id| self.rescale(id))
    }

    pub(crate) fn on_surface_output(&mut self, id: u32, output: u32, entered: bool) -> Result<(), Error> {
        let Some(w) = self.windows.get_mut(&id) else { return Ok(()) };
        w.outputs.retain(|&o| o != output);
        if entered && w.outputs.len() < MAX_OUTPUTS {
            w.outputs.push(output);
        }
        self.rescale(id)
    }

    pub(crate) fn on_fraction(&mut self, id: u32, scale: u32) -> Result<(), Error> {
        if scale == 0 || scale > MAX_SCALE {
            return Err(Error::Protocol("escala fuera de limites"));
        }
        if let Some(w) = self.windows.get_mut(&id) {
            w.preferred_fraction = Some(scale);
        }
        self.rescale(id)
    }

    pub(crate) fn on_integer_scale(&mut self, id: u32, factor: i32) -> Result<(), Error> {
        let factor = u32::try_from(factor).ok().filter(|f| (1..=MAX_SCALE / UNIT).contains(f));
        let factor = factor.ok_or(Error::Protocol("escala fuera de limites"))?;
        if let Some(w) = self.windows.get_mut(&id) {
            w.preferred_integer = Some(factor);
        }
        self.rescale(id)
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn halves_round_away_from_zero_both_ways() {
        assert_eq!((pixels(100, UNIT), pixels(101, 150), pixels(2, 150), pixels(1, 180)), (100, 126, 3, 2));
        assert_eq!((points(126, 150), points(3, 150), points(3, 240)), (101, 2, 2));
        assert_eq!((signed(-2, 150, pixels), signed(-3, 240, points)), (-3, -2));
        assert_eq!(pixels(u32::MAX, MAX_SCALE), u32::MAX);
        assert_eq!(signed(i32::MIN, MAX_SCALE, pixels), -i32::MAX);
    }
}
