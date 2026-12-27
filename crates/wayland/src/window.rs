//! Las ventanas: `xdg_toplevel`, la sombra en memoria propia donde se pinta, dos bufers compartidos con su
//! dano pendiente y el ritmo de los fotogramas. Nunca se espera: sin bufer libre se presenta al soltarse uno.

use crate::Error;
use crate::client::{Client, Event, Output, Platform};
use crate::conn::{Object, Role};
use crate::input::HitTest;
use crate::proto::{self, Kind};
use crate::wire::{Arg, Reader};
use std::io;

/// Lado maximo de una ventana.
pub const MAX_SIDE: u32 = 16_384;
/// Bytes maximos de un bufer (4 por pixel).
pub const MAX_BUFFER_BYTES: usize = 256 << 20;
/// Rectangulos de dano que se guardan sueltos; con mas, su envolvente.
const MAX_DAMAGE: usize = 16;
/// Lo mas largo de un titulo, en bytes: un mensaje grande no lo admite cualquier compositor.
/// Cuantos tamanos ya cambiados se recuerdan.
const MAX_SUPERSEDED: usize = 8;
const MAX_TITLE: usize = 2048;

/// Rectangulo en pixeles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect { x, y, width, height }
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x.saturating_add(self.width) && y < self.y.saturating_add(self.height)
    }

    /// La parte que cae dentro de `width` x `height`, si la hay.
    fn clip(&self, width: u32, height: u32) -> Option<Rect> {
        let x0 = self.x.max(0);
        let y0 = self.y.max(0);
        let x1 = self.x.saturating_add(self.width).min(width as i32);
        let y1 = self.y.saturating_add(self.height).min(height as i32);
        (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }

    fn covers(&self, o: &Rect) -> bool {
        self.contains(o.x, o.y) && self.contains(o.x + o.width - 1, o.y + o.height - 1)
    }

    fn union(&self, o: &Rect) -> Rect {
        let (x0, y0) = (self.x.min(o.x), self.y.min(o.y));
        let x1 = (self.x + self.width).max(o.x + o.width);
        let y1 = (self.y + self.height).max(o.y + o.height);
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
}

/// Rectangulos ya recortados a la ventana.
#[derive(Default)]
struct Damage(Vec<Rect>);

impl Damage {
    fn add(&mut self, r: Rect) {
        if self.0.iter().any(|old| old.covers(&r)) {
            return;
        }
        self.0.retain(|old| !r.covers(old));
        if self.0.len() < MAX_DAMAGE {
            self.0.push(r);
        } else {
            let all = self.0.iter().fold(r, |a, b| a.union(b));
            self.0 = vec![all];
        }
    }

    fn all(&mut self, (width, height): (u32, u32)) {
        self.0 = vec![Rect::new(0, 0, width as i32, height as i32)];
    }
}

/// Como esta la ventana segun el compositor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Normal,
    Maximized,
    Fullscreen,
}

/// Lo que se pide al crear una ventana.
#[derive(Clone, Copy, Debug)]
pub struct Attributes<'a> {
    pub title: &'a str,
    pub app_id: &'a str,
    pub size: (u32, u32),
    pub min_size: (u32, u32),
    pub visible: bool,
}

/// Como esta una ventana.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub size: (u32, u32),
    /// El tamano cuando no esta maximizada ni a pantalla completa.
    pub floating: (u32, u32),
    pub state: State,
    /// El compositor ya ha dicho su tamano.
    pub configured: bool,
    pub visible: bool,
    /// El area util que sugiere el compositor.
    pub bounds: Option<(u32, u32)>,
}

/// Una confirmacion que se le debe al compositor.
#[derive(Clone, Copy)]
struct Ack {
    serial: u32,
    size: (u32, u32),
    /// Maximizada o a pantalla completa: el tamano tiene que ser ese.
    fixed: bool,
    resizing: bool,
}

/// Un bufer y la memoria que lo respalda.
struct Slot<Pool> {
    /// La memoria, su `wl_shm_pool` y sus bytes.
    pool: Option<(Pool, u32, usize)>,
    /// El `wl_buffer` y su tamano.
    buffer: Option<(u32, (u32, u32))>,
    /// El compositor aun lo lee: ni se escribe ni se destruye.
    busy: bool,
    /// Lo que ha cambiado en la sombra desde que se copio en el.
    stale: Damage,
    /// Soltar cuando el compositor lo devuelva.
    discard: bool,
}

impl<Pool> Default for Slot<Pool> {
    fn default() -> Self {
        Slot { pool: None, buffer: None, busy: false, stale: Damage::default(), discard: false }
    }
}

pub(crate) struct Window<Pool> {
    pub surface: u32,
    xdg: u32,
    pub toplevel: u32,
    configured: bool,
    hidden: bool,
    /// Hay un bufer puesto en la superficie.
    has_content: bool,
    size: (u32, u32),
    floating: (u32, u32),
    /// Los tamanos que tenia antes de elegir otro ella sola. Un `configure` suelto que aun traiga uno de estos se
    /// mando antes de que el compositor viera el nuevo.
    superseded: Vec<(u32, u32)>,
    pub state: State,
    bounds: Option<(u32, u32)>,
    /// Lo que dice el ultimo `xdg_toplevel.configure`: tamano, estado y si se esta redimensionando.
    pending: ((u32, u32), State, bool),
    ack: Option<Ack>,
    committed: (u32, u32),
    /// La sombra: BGRA, filas seguidas. Vacia si se ha soltado.
    canvas: Vec<u8>,
    canvas_size: (u32, u32),
    /// Lo cambiado desde el ultimo `commit`.
    damage: Damage,
    slots: [Slot<Pool>; 2],
    frame: Option<u32>,
    redraw_wanted: bool,
    pub redraw_queued: bool,
    pub hit: HitTest,
    output: Option<u32>,
}

impl<Pool> Window<Pool> {
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    fn resizing(&self) -> bool {
        self.pending.2
    }
}

/// Lados dentro de los limites y bytes dentro del tope.
fn clamp((width, height): (u32, u32)) -> (u32, u32) {
    let width = width.clamp(1, MAX_SIDE);
    let rows = (MAX_BUFFER_BYTES / (width as usize * 4)) as u32;
    (width, height.clamp(1, MAX_SIDE).min(rows))
}

/// Cuanto reservar para `need` bytes. Mientras se redimensiona, con holgura para no crear memoria en cada paso.
fn capacity(need: usize, resizing: bool) -> usize {
    if resizing { (need + need / 4).next_multiple_of(1 << 20).min(MAX_BUFFER_BYTES) } else { need.next_multiple_of(4096) }
}

/// Si lo reservado sirve para `need` bytes sin desperdiciar mas de la mitad.
fn fits(have: usize, need: usize, resizing: bool) -> bool {
    have >= need && (resizing || have <= need.next_multiple_of(4096) * 2)
}

fn trimmed(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars().filter(|&c| c != '\0') {
        if out.len() + c.len_utf8() > MAX_TITLE {
            break;
        }
        out.push(c);
    }
    out
}

fn unknown() -> Error {
    Error::Io(io::Error::new(io::ErrorKind::NotFound, "no hay tal ventana"))
}

impl<P: Platform> Client<P> {
    /// Crea la ventana y la anuncia; el compositor contesta con su tamano (un [`Event::Resized`]).
    pub fn create_window(&mut self, attrs: &Attributes<'_>) -> Result<u32, Error> {
        self.alive()?;
        if !self.ready() {
            return Err(Error::Protocol("aun no se han enlazado los globales"));
        }
        let id = self.next_window;
        let surface = self.conn.create(Kind::Surface, self.compositor.1, Role::Window(id))?;
        self.conn.request(self.compositor.0, proto::compositor::CREATE_SURFACE, &[Arg::Uint(surface)])?;
        let xdg = self.conn.create(Kind::XdgSurface, self.wm_base.1, Role::Window(id))?;
        self.conn.request(self.wm_base.0, proto::wm_base::GET_XDG_SURFACE, &[Arg::Uint(xdg), Arg::Uint(surface)])?;
        let toplevel = self.conn.create(Kind::Toplevel, self.wm_base.1, Role::Window(id))?;
        self.conn.request(xdg, proto::xdg_surface::GET_TOPLEVEL, &[Arg::Uint(toplevel)])?;
        self.next_window += 1;
        let floating = clamp(attrs.size);
        self.windows.insert(
            id,
            Window {
                surface,
                xdg,
                toplevel,
                configured: false,
                hidden: !attrs.visible,
                has_content: false,
                size: floating,
                floating,
                superseded: Vec::new(),
                state: State::Normal,
                bounds: None,
                pending: ((0, 0), State::Normal, false),
                ack: None,
                committed: (0, 0),
                canvas: Vec::new(),
                canvas_size: (0, 0),
                damage: Damage::default(),
                slots: Default::default(),
                frame: None,
                redraw_wanted: false,
                redraw_queued: false,
                hit: HitTest::default(),
                output: None,
            },
        );
        self.set_title(id, attrs.title)?;
        self.conn.request(toplevel, proto::toplevel::SET_APP_ID, &[Arg::Str(attrs.app_id)])?;
        self.set_min_size(id, attrs.min_size)?;
        // Sin bufer: pide el primer `configure`.
        self.conn.request(surface, proto::surface::COMMIT, &[])?;
        Ok(id)
    }

    pub fn destroy_window(&mut self, id: u32) -> Result<(), Error> {
        let Some(mut w) = self.windows.remove(&id) else { return Ok(()) };
        self.window_gone(id);
        if self.broken() {
            return Ok(());
        }
        self.conn.request(w.toplevel, proto::toplevel::DESTROY, &[])?;
        self.conn.request(w.xdg, proto::xdg_surface::DESTROY, &[])?;
        self.conn.request(w.surface, proto::surface::DESTROY, &[])?;
        for id in [w.toplevel, w.xdg, w.surface] {
            self.conn.retire(id);
        }
        if let Some(frame) = w.frame {
            self.conn.retire(frame);
        }
        // Sin superficie nadie lee ya los bufers.
        for slot in &mut w.slots {
            self.drop_slot(slot)?;
        }
        Ok(())
    }

    fn drop_slot(&mut self, slot: &mut Slot<P::Pool>) -> Result<(), Error> {
        if let Some((buffer, _)) = slot.buffer.take() {
            self.conn.request(buffer, proto::buffer::DESTROY, &[])?;
            self.conn.retire(buffer);
        }
        if let Some((_, pool, _)) = slot.pool.take() {
            self.conn.request(pool, proto::shm_pool::DESTROY, &[])?;
            self.conn.retire(pool);
        }
        slot.busy = false;
        slot.discard = false;
        Ok(())
    }

    pub fn info(&self, id: u32) -> Option<Info> {
        let w = self.windows.get(&id)?;
        Some(Info { size: w.size, floating: w.floating, state: w.state, configured: w.configured, visible: !w.hidden, bounds: w.bounds })
    }

    /// El monitor en el que esta la ventana, o el primero.
    pub fn output_of(&self, id: u32) -> Option<Output> {
        let on = self.windows.get(&id).and_then(|w| w.output);
        let out = self.outputs.iter().find(|o| Some(o.id) == on).or_else(|| self.outputs.first())?;
        (out.data.size != (0, 0)).then_some(out.data)
    }

    pub fn set_title(&mut self, id: u32, title: &str) -> Result<(), Error> {
        self.alive()?;
        let toplevel = self.windows.get(&id).ok_or_else(unknown)?.toplevel;
        self.conn.request(toplevel, proto::toplevel::SET_TITLE, &[Arg::Str(&trimmed(title))])
    }

    pub fn set_min_size(&mut self, id: u32, (width, height): (u32, u32)) -> Result<(), Error> {
        self.alive()?;
        let toplevel = self.windows.get(&id).ok_or_else(unknown)?.toplevel;
        let side = |v: u32| Arg::Int(v.min(MAX_SIDE) as i32);
        self.conn.request(toplevel, proto::toplevel::SET_MIN_SIZE, &[side(width), side(height)])
    }

    pub fn set_maximized(&mut self, id: u32, on: bool) -> Result<(), Error> {
        self.alive()?;
        let toplevel = self.windows.get(&id).ok_or_else(unknown)?.toplevel;
        let opcode = if on { proto::toplevel::SET_MAXIMIZED } else { proto::toplevel::UNSET_MAXIMIZED };
        self.conn.request(toplevel, opcode, &[])
    }

    pub fn set_minimized(&mut self, id: u32) -> Result<(), Error> {
        self.alive()?;
        let toplevel = self.windows.get(&id).ok_or_else(unknown)?.toplevel;
        self.conn.request(toplevel, proto::toplevel::SET_MINIMIZED, &[])
    }

    /// El tamano que la propia ventana se pone cuando no lo fija el compositor.
    pub fn set_size(&mut self, id: u32, size: (u32, u32)) -> Result<(), Error> {
        self.alive()?;
        let w = self.windows.get_mut(&id).ok_or_else(unknown)?;
        let size = clamp(size);
        w.floating = size;
        if w.state != State::Normal || w.size == size {
            return Ok(());
        }
        w.superseded.truncate(MAX_SUPERSEDED - 1);
        w.superseded.insert(0, w.size);
        w.size = size;
        if let Some(ack) = &mut w.ack {
            ack.size = size;
        }
        self.events.push_back(Event::Resized { window: id, width: size.0, height: size.1, state: State::Normal });
        self.push_redraw(id);
        Ok(())
    }

    /// Ensenar u ocultar. Ocultar quita el bufer; al volver, el compositor configura otra vez.
    pub fn set_visible(&mut self, id: u32, visible: bool) -> Result<(), Error> {
        self.alive()?;
        let w = self.windows.get_mut(&id).ok_or_else(unknown)?;
        if w.hidden != visible {
            return Ok(());
        }
        w.hidden = !visible;
        let surface = w.surface;
        if visible {
            if w.configured {
                w.damage.all(w.canvas_size);
                return self.present(id);
            }
            return self.conn.request(surface, proto::surface::COMMIT, &[]);
        }
        if w.has_content {
            w.has_content = false;
            w.configured = false;
            w.ack = None;
            w.committed = (0, 0);
            if let Some(frame) = w.frame.take() {
                self.conn.retire(frame);
            }
            self.conn.request(surface, proto::surface::ATTACH, &[Arg::Uint(0), Arg::Int(0), Arg::Int(0)])?;
            self.conn.request(surface, proto::surface::COMMIT, &[])?;
        }
        Ok(())
    }

    pub fn set_hit_test(&mut self, id: u32, mut hit: HitTest) {
        hit.regions.truncate(crate::input::MAX_REGIONS);
        if let Some(w) = self.windows.get_mut(&id) {
            w.hit = hit;
        }
    }

    /// Un [`Event::Redraw`] ya si no hay un fotograma pendiente, o cuando lo haya pintado el compositor.
    pub fn request_redraw(&mut self, id: u32) {
        let Some(w) = self.windows.get_mut(&id) else { return };
        if w.frame.is_some() {
            w.redraw_wanted = true;
        } else {
            self.push_redraw(id);
        }
    }

    fn push_redraw(&mut self, id: u32) {
        let Some(w) = self.windows.get_mut(&id) else { return };
        w.redraw_wanted = false;
        if !std::mem::replace(&mut w.redraw_queued, true) {
            self.events.push_back(Event::Redraw { window: id });
        }
    }

    /// Saca la sombra para pintar en ella `width` x `height` pixeles BGRA. Con otro tamano que el anterior
    /// empieza en negro. Se devuelve con [`Client::commit_canvas`].
    pub fn take_canvas(&mut self, id: u32, width: u32, height: u32) -> Result<Vec<u8>, Error> {
        if width == 0 || height == 0 || clamp((width, height)) != (width, height) {
            return Err(Error::Io(io::Error::new(io::ErrorKind::InvalidInput, "tamano de superficie fuera de limites")));
        }
        let w = self.windows.get_mut(&id).ok_or_else(unknown)?;
        let need = width as usize * height as usize * 4;
        let mut canvas = std::mem::take(&mut w.canvas);
        if w.canvas_size != (width, height) {
            canvas.clear();
            w.canvas_size = (0, 0);
        }
        let resizing = w.resizing();
        if !fits(canvas.capacity(), need, resizing) {
            canvas = Vec::new();
            canvas.try_reserve_exact(capacity(need, resizing)).map_err(|_| Error::Io(io::ErrorKind::OutOfMemory.into()))?;
        }
        canvas.resize(need, 0);
        Ok(canvas)
    }

    /// Guarda la sombra pintada y presenta lo que ha cambiado (`None`: todo).
    pub fn commit_canvas(&mut self, id: u32, canvas: Vec<u8>, width: u32, height: u32, changed: Option<&[Rect]>) -> Result<(), Error> {
        let w = self.windows.get_mut(&id).ok_or_else(unknown)?;
        if canvas.len() != width as usize * height as usize * 4 {
            return Err(Error::Io(io::Error::new(io::ErrorKind::InvalidInput, "sombra de otro tamano")));
        }
        let fresh = w.canvas_size != (width, height);
        w.canvas = canvas;
        w.canvas_size = (width, height);
        match changed {
            Some(rects) if !fresh => {
                for r in rects.iter().filter_map(|r| r.clip(width, height)) {
                    w.damage.add(r);
                    w.slots.iter_mut().for_each(|s| s.stale.add(r));
                }
            }
            _ => {
                w.damage.all((width, height));
                w.slots.iter_mut().for_each(|s| s.stale.all((width, height)));
            }
        }
        self.alive()?;
        self.present(id)
    }

    /// Lo ultimo pintado: pixeles y tamano.
    pub fn canvas(&self, id: u32) -> Option<(&[u8], u32, u32)> {
        let w = self.windows.get(&id)?;
        (w.canvas_size != (0, 0)).then_some((&w.canvas[..], w.canvas_size.0, w.canvas_size.1))
    }

    /// Suelta la sombra y los bufers. Lo ya ensenado no cambia.
    pub fn release_surface(&mut self, id: u32) -> Result<(), Error> {
        let Some(w) = self.windows.get_mut(&id) else { return Ok(()) };
        w.canvas = Vec::new();
        w.canvas_size = (0, 0);
        w.damage = Damage::default();
        let mut slots = std::mem::take(&mut w.slots);
        for slot in &mut slots {
            if slot.busy {
                slot.discard = true;
            } else if !self.broken() {
                self.drop_slot(slot)?;
            }
        }
        if let Some(w) = self.windows.get_mut(&id) {
            w.slots = slots;
        }
        Ok(())
    }

    /// Bytes de la sombra y de la memoria compartida de la ventana.
    pub fn surface_bytes(&self, id: u32) -> usize {
        let Some(w) = self.windows.get(&id) else { return 0 };
        w.canvas.len() + w.slots.iter().filter_map(|s| s.pool.as_ref().map(|p| p.2)).sum::<usize>()
    }

    /// Copia lo que falta a un bufer libre y lo entrega. Sin bufer libre o sin poder todavia, no hace nada:
    /// vuelve a llamarse al soltarse un bufer o al llegar un `configure`.
    fn present(&mut self, id: u32) -> Result<(), Error> {
        let Some(w) = self.windows.get_mut(&id) else { return Ok(()) };
        if !w.configured || w.hidden || w.canvas_size == (0, 0) || w.damage.0.is_empty() {
            return Ok(());
        }
        let size = w.canvas_size;
        let ack = match w.ack {
            Some(a) if a.size == size || (!a.fixed && !a.resizing) => Some(a.serial),
            // Maximizada se espera al tamano exacto; y sin confirmar no se puede poner el primer bufer.
            Some(a) if a.fixed || !w.has_content => return Ok(()),
            _ => None,
        };
        let free = |s: &Slot<P::Pool>| !s.busy;
        let ready = w.slots.iter().position(|s| free(s) && s.buffer.is_some_and(|b| b.1 == size));
        let Some(index) = ready.or_else(|| w.slots.iter().position(free)) else { return Ok(()) };
        let (width, height) = size;
        let need = width as usize * height as usize * 4;
        let resizing = w.resizing();
        let slot = &mut w.slots[index];
        if slot.pool.as_ref().is_none_or(|p| !fits(p.2, need, resizing)) {
            if let Some((buffer, _)) = slot.buffer.take() {
                self.conn.request(buffer, proto::buffer::DESTROY, &[])?;
                self.conn.retire(buffer);
            }
            if let Some((_, pool, _)) = slot.pool.take() {
                self.conn.request(pool, proto::shm_pool::DESTROY, &[])?;
                self.conn.retire(pool);
            }
            let bytes = capacity(need, resizing);
            let (memory, fd) = self.platform.create_pool(bytes)?;
            let pool = self.conn.create(Kind::ShmPool, self.shm.1, Role::Window(id))?;
            self.conn.request(self.shm.0, proto::shm::CREATE_POOL, &[Arg::Uint(pool), Arg::Int(bytes as i32)])?;
            self.conn.attach_fd(fd);
            slot.pool = Some((memory, pool, bytes));
        }
        let Some((memory, pool, _)) = &slot.pool else { return Ok(()) };
        if slot.buffer.is_none_or(|b| b.1 != size) {
            if let Some((buffer, _)) = slot.buffer.take() {
                self.conn.request(buffer, proto::buffer::DESTROY, &[])?;
                self.conn.retire(buffer);
            }
            let buffer = self.conn.create(Kind::Buffer, 1, Role::Buffer(id, index as u8))?;
            let args =
                [Arg::Uint(buffer), Arg::Int(0), Arg::Int(width as i32), Arg::Int(height as i32), Arg::Int(width as i32 * 4), Arg::Uint(proto::shm::XRGB8888)];
            self.conn.request(*pool, proto::shm_pool::CREATE_BUFFER, &args)?;
            slot.buffer = Some((buffer, size));
            slot.stale.all(size);
        }
        let stride = width as usize * 4;
        for r in slot.stale.0.iter().filter_map(|r| r.clip(width, height)) {
            let (x, len) = (r.x as usize * 4, r.width as usize * 4);
            if len == stride {
                let at = r.y as usize * stride;
                self.platform.write_pool(memory, at, &w.canvas[at..at + r.height as usize * stride])?;
            } else {
                for row in r.y as usize..(r.y + r.height) as usize {
                    let at = row * stride + x;
                    self.platform.write_pool(memory, at, &w.canvas[at..at + len])?;
                }
            }
        }
        slot.stale.0.clear();
        let Some((buffer, _)) = slot.buffer else { return Ok(()) };
        slot.busy = true;
        slot.discard = false;
        let surface = w.surface;
        self.conn.request(surface, proto::surface::ATTACH, &[Arg::Uint(buffer), Arg::Int(0), Arg::Int(0)])?;
        for r in w.damage.0.drain(..) {
            let args = [Arg::Int(r.x), Arg::Int(r.y), Arg::Int(r.width), Arg::Int(r.height)];
            self.conn.request(surface, proto::surface::DAMAGE_BUFFER, &args)?;
        }
        if w.frame.is_none() {
            let frame = self.conn.create(Kind::Callback, 1, Role::Window(id))?;
            self.conn.request(surface, proto::surface::FRAME, &[Arg::Uint(frame)])?;
            w.frame = Some(frame);
        }
        if let Some(serial) = ack {
            self.conn.request(w.xdg, proto::xdg_surface::ACK_CONFIGURE, &[Arg::Uint(serial)])?;
            w.ack = None;
        }
        self.conn.request(surface, proto::surface::COMMIT, &[])?;
        w.has_content = true;
        w.committed = size;
        Ok(())
    }

    pub(crate) fn on_frame(&mut self, id: u32, callback: u32) {
        let Some(w) = self.windows.get_mut(&id) else { return };
        if w.frame != Some(callback) {
            return;
        }
        w.frame = None;
        if w.redraw_wanted {
            self.push_redraw(id);
        }
    }

    pub(crate) fn on_release(&mut self, object: Object) -> Result<(), Error> {
        let Role::Buffer(id, index) = object.role else { return Ok(()) };
        let Some(w) = self.windows.get_mut(&id) else { return Ok(()) };
        let Some(slot) = w.slots.get_mut(usize::from(index)) else { return Ok(()) };
        slot.busy = false;
        if slot.discard {
            let mut gone = std::mem::take(slot);
            self.drop_slot(&mut gone)?;
        }
        self.present(id)
    }

    pub(crate) fn on_surface(&mut self, object: Object, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        let value = r.uint()?;
        let Role::Window(id) = object.role else { return Ok(()) };
        if let Some(w) = self.windows.get_mut(&id) {
            match opcode {
                proto::surface::ENTER => w.output = Some(value),
                proto::surface::LEAVE if w.output == Some(value) => w.output = None,
                // Escala y giro preferidos: aun no se atienden.
                _ => {}
            }
        }
        Ok(())
    }

    pub(crate) fn on_toplevel(&mut self, object: Object, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        let Role::Window(id) = object.role else { return Err(Error::Protocol("toplevel sin ventana")) };
        let side = |v: i32| u32::try_from(v).map_err(|_| Error::Protocol("tamano negativo"));
        match opcode {
            proto::toplevel::CONFIGURE => {
                let size = (side(r.int()?)?, side(r.int()?)?);
                let states = r.array()?;
                let (words, rest) = states.as_chunks::<4>();
                if !rest.is_empty() {
                    return Err(Error::Protocol("lista de estados a medias"));
                }
                let has = |state: u32| words.iter().any(|w| u32::from_ne_bytes(*w) == state);
                let state = if has(proto::toplevel::STATE_FULLSCREEN) {
                    State::Fullscreen
                } else if has(proto::toplevel::STATE_MAXIMIZED) {
                    State::Maximized
                } else {
                    State::Normal
                };
                if let Some(w) = self.windows.get_mut(&id) {
                    w.pending = (size, state, has(proto::toplevel::STATE_RESIZING));
                }
            }
            proto::toplevel::CLOSE => self.events.push_back(Event::Close { window: id }),
            proto::toplevel::CONFIGURE_BOUNDS => {
                let (width, height) = (side(r.int()?)?, side(r.int()?)?);
                if let Some(w) = self.windows.get_mut(&id) {
                    w.bounds = (width > 0 && height > 0).then(|| clamp((width, height)));
                }
            }
            // wm_capabilities
            _ => {
                r.array()?;
            }
        }
        Ok(())
    }

    /// `xdg_surface.configure`: aplica lo acumulado.
    pub(crate) fn on_xdg_surface(&mut self, object: Object, r: &mut Reader<'_>) -> Result<(), Error> {
        let serial = r.uint()?;
        let Role::Window(id) = object.role else { return Err(Error::Protocol("xdg_surface sin ventana")) };
        let Some(w) = self.windows.get_mut(&id) else { return Ok(()) };
        let first = !w.configured;
        let ((mut width, mut height), state, resizing) = w.pending;
        // Cero: el tamano lo elige la ventana, dentro del area que se le sugiere.
        let bounds = w.bounds.filter(|_| first).unwrap_or((MAX_SIDE, MAX_SIDE));
        if width == 0 {
            width = w.floating.0.min(bounds.0);
        }
        if height == 0 {
            height = w.floating.1.min(bounds.1);
        }
        let mut size = clamp((width, height));
        if state == State::Normal && w.state == State::Normal && !resizing && w.superseded.contains(&size) {
            size = w.size;
        } else {
            w.superseded.clear();
        }
        if state == State::Normal {
            w.floating = size;
        }
        let changed = first || size != w.size || state != w.state;
        w.size = size;
        w.state = state;
        w.configured = true;
        w.ack = Some(Ack { serial, size, fixed: state != State::Normal, resizing });
        if !w.has_content && w.canvas_size == size {
            w.damage.all(size);
        }
        let current = w.has_content && w.committed == size;
        if changed {
            self.events.push_back(Event::Resized { window: id, width: size.0, height: size.1, state });
            self.push_redraw(id);
        }
        self.present(id)?;
        // Lo puesto ya tiene ese tamano y no habia nada que presentar: basta confirmar.
        let Some(w) = self.windows.get_mut(&id) else { return Ok(()) };
        if current && !w.hidden && w.ack.is_some() {
            let (xdg, surface) = (w.xdg, w.surface);
            w.ack = None;
            self.conn.request(xdg, proto::xdg_surface::ACK_CONFIGURE, &[Arg::Uint(serial)])?;
            self.conn.request(surface, proto::surface::COMMIT, &[])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn configure_sizes_stay_inside_the_limits() {
        assert_eq!(clamp((0, 0)), (1, 1));
        assert_eq!(clamp((u32::MAX, u32::MAX)), (MAX_SIDE, 4096));
        assert_eq!(clamp((1920, 1080)), (1920, 1080));
        let (w, h) = clamp((MAX_SIDE, MAX_SIDE));
        assert!(w as usize * h as usize * 4 <= MAX_BUFFER_BYTES);
    }

    #[test]
    fn damage_is_bounded_and_covers_everything_added() {
        let mut d = Damage::default();
        for i in 0..100 {
            d.add(Rect::new(i * 3, i * 2, 2, 1));
            assert!(d.0.len() <= MAX_DAMAGE);
        }
        for i in 0..100 {
            assert!(d.0.iter().any(|r| r.covers(&Rect::new(i * 3, i * 2, 2, 1))), "falta {i}");
        }
        d.add(Rect::new(0, 0, 1000, 1000));
        assert_eq!(d.0, [Rect::new(0, 0, 1000, 1000)]);
        d.add(Rect::new(5, 5, 5, 5));
        assert_eq!(d.0.len(), 1);
    }

    #[test]
    fn titles_are_cut_at_a_character_and_lose_their_nuls() {
        assert_eq!(trimmed("a\0b"), "ab");
        let long = "ñ".repeat(3000);
        assert_eq!(trimmed(&long), "ñ".repeat(MAX_TITLE / 2));
    }
}
