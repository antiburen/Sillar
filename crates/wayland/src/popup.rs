//! Ventanas emergentes (`xdg_popup`): sin agarre ni foco, colocadas respecto a su duena. Sus objetos se crean al
//! ensenarlas y se destruyen al ocultarlas o moverlas; la sombra pintada se conserva.

use crate::Error;
use crate::client::{Client, Event, Platform};
use crate::conn::Role;
use crate::proto::{self, Kind, positioner};
use crate::scale::{points, signed};
use crate::window::{Rect, Window};
use crate::wire::Arg;

/// Emergentes unas encima de otras.
const MAX_NESTED: usize = 8;

pub(crate) struct Popup {
    pub parent: u32,
    /// Donde la quiere su duena, en pixeles de ella.
    pub rect: Rect,
    /// Si recibe el puntero; sin ello, lo que se hace encima llega a lo de debajo.
    pub input: bool,
}

impl<P: Platform> Client<P> {
    /// Una emergente de `parent`, oculta hasta [`Client::set_visible`].
    pub fn create_popup(&mut self, parent: u32, rect: Rect, input: bool) -> Result<u32, Error> {
        self.alive()?;
        let mut depth = 0;
        let mut above = Some(parent);
        while let Some(id) = above {
            depth += 1;
            let w = self.windows.get(&id).ok_or_else(crate::window::unknown)?;
            above = w.popup.as_ref().map(|p| p.parent);
            if depth > MAX_NESTED {
                return Err(Error::Protocol("demasiadas emergentes una sobre otra"));
            }
        }
        let scale = self.windows.get(&parent).map_or(crate::scale::UNIT, |w| w.scale);
        let id = self.next_window;
        self.next_window += 1;
        let mut window = Window::blank((1, 1), true, scale);
        window.popup = Some(Popup { parent, rect, input });
        self.windows.insert(id, window);
        self.place_popup(id, rect)?;
        Ok(id)
    }

    /// La mueve o cambia su tamano. A la vista, se vuelve a crear en el sitio nuevo.
    pub fn place_popup(&mut self, id: u32, rect: Rect) -> Result<(), Error> {
        let w = self.windows.get_mut(&id).ok_or_else(crate::window::unknown)?;
        let scale = w.scale;
        let Some(popup) = &mut w.popup else { return Ok(()) };
        let side = |v: i32| v.clamp(1, crate::window::MAX_SIDE as i32);
        let rect = Rect::new(rect.x, rect.y, side(rect.width), side(rect.height));
        let moved = popup.rect != rect;
        popup.rect = rect;
        w.size = (points(rect.width as u32, scale).max(1), points(rect.height as u32, scale).max(1));
        if moved && w.surface != 0 {
            self.unrealize(id)?;
            self.realize(id)?;
        }
        Ok(())
    }

    /// Donde esta, en pixeles de su duena.
    pub fn popup_rect(&self, id: u32) -> Option<Rect> {
        self.windows.get(&id)?.popup.as_ref().map(|p| p.rect)
    }

    /// Crea sus objetos si esta a la vista y su duena tambien.
    pub(crate) fn realize(&mut self, id: u32) -> Result<(), Error> {
        let Some(w) = self.windows.get(&id) else { return Ok(()) };
        let Some(popup) = &w.popup else { return Ok(()) };
        if w.hidden || w.surface != 0 {
            return Ok(());
        }
        let (rect, input, size, scale) = (popup.rect, popup.input, w.size, w.scale);
        let Some(parent) = self.windows.get(&popup.parent).filter(|p| p.has_content) else { return Ok(()) };
        let (parent_xdg, (pw, ph)) = (parent.xdg, parent.size);

        let role = Role::Window(id);
        let surface = self.conn.create(Kind::Surface, self.compositor.1, role)?;
        self.conn.request(self.compositor.0, proto::compositor::CREATE_SURFACE, &[Arg::Uint(surface)])?;
        let xdg = self.conn.create(Kind::XdgSurface, self.wm_base.1, role)?;
        self.conn.request(self.wm_base.0, proto::wm_base::GET_XDG_SURFACE, &[Arg::Uint(xdg), Arg::Uint(surface)])?;

        let place = self.conn.create(Kind::Positioner, self.wm_base.1, role)?;
        self.conn.request(self.wm_base.0, proto::wm_base::CREATE_POSITIONER, &[Arg::Uint(place)])?;
        let (width, height) = (size.0 as i32, size.1 as i32);
        // El ancla tiene que caer dentro de la duena, y la emergente, tocarla.
        let (x, y) = (signed(rect.x, scale, points), signed(rect.y, scale, points));
        let (x, y) = (x.clamp(-width, pw as i32), y.clamp(-height, ph as i32));
        let (ax, ay) = (x.clamp(0, pw as i32 - 1), y.clamp(0, ph as i32 - 1));
        self.conn.request(place, positioner::SET_SIZE, &[Arg::Int(width), Arg::Int(height)])?;
        self.conn.request(place, positioner::SET_ANCHOR_RECT, &[Arg::Int(ax), Arg::Int(ay), Arg::Int(1), Arg::Int(1)])?;
        self.conn.request(place, positioner::SET_ANCHOR, &[Arg::Uint(positioner::TOP_LEFT)])?;
        self.conn.request(place, positioner::SET_GRAVITY, &[Arg::Uint(positioner::BOTTOM_RIGHT)])?;
        self.conn.request(place, positioner::SET_CONSTRAINT_ADJUSTMENT, &[Arg::Uint(positioner::SLIDE)])?;
        self.conn.request(place, positioner::SET_OFFSET, &[Arg::Int(x - ax), Arg::Int(y - ay)])?;
        let role_object = self.conn.create(Kind::Popup, self.wm_base.1, role)?;
        let args = [Arg::Uint(role_object), Arg::Uint(parent_xdg), Arg::Uint(place)];
        self.conn.request(xdg, proto::xdg_surface::GET_POPUP, &args)?;
        self.conn.request(place, positioner::DESTROY, &[])?;
        self.conn.retire(place);

        if !input {
            // Una region sin rectangulos: el puntero la atraviesa.
            let region = self.conn.create(Kind::Region, 1, role)?;
            self.conn.request(self.compositor.0, proto::compositor::CREATE_REGION, &[Arg::Uint(region)])?;
            self.conn.request(surface, proto::surface::SET_INPUT_REGION, &[Arg::Uint(region)])?;
            self.conn.request(region, proto::region::DESTROY, &[])?;
            self.conn.retire(region);
        }
        let viewport = self.viewport_for(surface, role)?;
        let fraction = self.fraction_for(surface, role)?;
        self.conn.request(surface, proto::surface::COMMIT, &[])?;
        if let Some(w) = self.windows.get_mut(&id) {
            (w.surface, w.xdg, w.toplevel) = (surface, xdg, role_object);
            (w.viewport, w.fraction) = (viewport, fraction);
        }
        if self.offline.is_some() {
            self.offline_configure(id, crate::window::State::Normal)?;
        }
        Ok(())
    }

    /// Las emergentes de `parent`, de la ultima a la primera.
    pub(crate) fn popups_of(&self, parent: u32) -> Vec<u32> {
        self.windows.iter().rev().filter(|(_, w)| w.popup.as_ref().is_some_and(|p| p.parent == parent)).map(|(&id, _)| id).collect()
    }

    /// Quita sus objetos, los de las que tenga encima primero.
    pub(crate) fn unrealize(&mut self, id: u32) -> Result<(), Error> {
        for child in self.popups_of(id) {
            self.hide_popup(child)?;
        }
        let Some(w) = self.windows.get_mut(&id) else { return Ok(()) };
        if w.popup.is_none() || w.surface == 0 {
            return Ok(());
        }
        let (role_object, xdg, surface) = (std::mem::take(&mut w.toplevel), std::mem::take(&mut w.xdg), std::mem::take(&mut w.surface));
        let (viewport, fraction, frame) = (w.viewport.take(), w.fraction.take(), w.frame.take());
        let mut slots = std::mem::take(&mut w.slots);
        w.unmapped();
        self.surface_gone(id);
        if self.broken() {
            return Ok(());
        }
        self.drop_scaling(viewport, fraction)?;
        self.conn.request(role_object, proto::popup::DESTROY, &[])?;
        self.conn.request(xdg, proto::xdg_surface::DESTROY, &[])?;
        self.conn.request(surface, proto::surface::DESTROY, &[])?;
        for object in [role_object, xdg, surface] {
            self.conn.retire(object);
        }
        if let Some(frame) = frame {
            self.conn.retire(frame);
        }
        slots.iter_mut().try_for_each(|slot| self.drop_slot(slot))
    }

    /// El compositor la cierra: se avisa de ella y de las que tenga encima (como mucho [`MAX_NESTED`] niveles).
    pub(crate) fn dismiss_popup(&mut self, id: u32) -> Result<(), Error> {
        for child in self.popups_of(id) {
            self.dismiss_popup(child)?;
        }
        if self.windows.get(&id).is_some_and(|w| !w.hidden) {
            self.events.push_back(Event::PopupDone { window: id });
        }
        self.hide_popup(id)
    }

    pub(crate) fn hide_popup(&mut self, id: u32) -> Result<(), Error> {
        if let Some(w) = self.windows.get_mut(&id) {
            w.hidden = true;
        }
        self.unrealize(id)
    }
}
