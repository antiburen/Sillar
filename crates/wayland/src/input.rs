//! Puntero y teclado: la barra propia (mover, redimensionar, menu, minimizar, maximizar y cerrar), los clics
//! repetidos, la rueda, y las teclas tal como llegan (las traduce quien tiene el mapa).

use crate::Error;
use crate::client::{Client, Event, MAX_KEYMAP, Platform};
use crate::proto;
use crate::scale::{UNIT, pixels, points, signed};
use crate::window::{Rect, State};
use crate::wire::{Arg, Reader};

/// Regiones de una prueba de impacto.
pub const MAX_REGIONS: usize = 256;
/// Franja de cada lado que redimensiona, por dentro de la ventana.
const BORDER: i32 = 5;
/// Cuanto de cada lado, junto a una esquina, tira de las dos direcciones.
const CORNER: i32 = 16;
/// Milisegundos y pixeles dentro de los que otra pulsacion cuenta como clic repetido.
const DOUBLE_CLICK_MS: u32 = 400;
const SLOP: i32 = 4;
/// Pixeles de desplazamiento continuo que valen una muesca.
const PIXELS_PER_NOTCH: f64 = 100.0;

/// Los lados de `xdg_toplevel.resize`, que se combinan sumando.
pub mod edge {
    pub const TOP: u32 = 1;
    pub const BOTTOM: u32 = 2;
    pub const LEFT: u32 = 4;
    pub const RIGHT: u32 = 8;
}

/// Que hay bajo el puntero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Client,
    /// Arrastrar mueve, dos clics maximizan y el boton derecho abre el menu de la ventana.
    Caption,
    Minimize,
    Maximize,
    Close,
    /// Borde que redimensiona, con los lados de [`edge`].
    Border(u32),
}

/// La barra propia, en pixeles de la ventana.
#[derive(Clone, Debug, Default)]
pub struct HitTest {
    /// Alto de la barra de titulo: lo que no cubra una region es [`Area::Caption`].
    pub caption_height: i32,
    /// En orden. Lo mas [`MAX_REGIONS`].
    pub regions: Vec<(Rect, Area)>,
}

impl HitTest {
    /// Como [`Self::scaled_area`] a escala 1.
    #[cfg(test)]
    pub(crate) fn area(&self, x: i32, y: i32, size: (u32, u32), resizable: bool) -> Area {
        self.scaled_area(x, y, size, resizable, UNIT)
    }

    /// Con `resizable`, los bordes mandan sobre las regiones. Crecen con la escala, en 120avos.
    pub(crate) fn scaled_area(&self, x: i32, y: i32, (width, height): (u32, u32), resizable: bool, scale: u32) -> Area {
        let (width, height) = (width as i32, height as i32);
        let (border, corner) = (pixels(BORDER as u32, scale) as i32, pixels(CORNER as u32, scale) as i32);
        if resizable && (x < border || y < border || x >= width - border || y >= height - border) {
            let row = y < border || y >= height - border;
            let column = x < border || x >= width - border;
            let reach = |along: bool| if along { corner } else { border };
            let mut edges = 0;
            if x < reach(row) {
                edges |= edge::LEFT;
            } else if x >= width - reach(row) {
                edges |= edge::RIGHT;
            }
            if y < reach(column) {
                edges |= edge::TOP;
            } else if y >= height - reach(column) {
                edges |= edge::BOTTOM;
            }
            return Area::Border(edges);
        }
        let region = self.regions.iter().find(|(r, _)| r.contains(x, y));
        region.map_or(if y < self.caption_height { Area::Caption } else { Area::Client }, |r| r.1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl Button {
    /// De los codigos `BTN_*` de evdev.
    fn from_code(code: u32) -> Option<Button> {
        match code {
            0x110 => Some(Button::Left),
            0x111 => Some(Button::Right),
            0x112 => Some(Button::Middle),
            0x113 | 0x116 => Some(Button::Back),
            0x114 | 0x115 => Some(Button::Forward),
            _ => None,
        }
    }
}

struct Click {
    window: u32,
    button: Button,
    time: u32,
    x: i32,
    y: i32,
    count: u32,
}

/// Un eje de la rueda dentro de un grupo `wl_pointer.frame`.
#[derive(Clone, Copy, Default)]
struct Axis {
    value: f64,
    discrete: i32,
    value120: i32,
}

impl Axis {
    /// Muescas y si el dispositivo da pasos finos.
    fn notches(self) -> (f32, bool) {
        if self.value120 != 0 {
            (self.value120 as f32 / 120.0, self.value120 % 120 != 0)
        } else if self.discrete != 0 {
            (self.discrete as f32, false)
        } else {
            ((self.value / PIXELS_PER_NOTCH) as f32, true)
        }
    }
}

#[derive(Default)]
pub(crate) struct Input {
    /// La ventana bajo el puntero.
    pub pointer: Option<u32>,
    x: i32,
    y: i32,
    click: Option<Click>,
    /// Boton de la barra pulsado, que actua si se suelta encima.
    armed: Option<(u32, Area)>,
    /// Pulsacion en la barra que sera un arrastre si se mueve: ventana, serie y punto.
    drag: Option<(u32, u32, i32, i32)>,
    axes: [Axis; 2],
    /// La ventana con el foco del teclado.
    pub keyboard: Option<u32>,
    /// La ventana que ha pedido moverse, redimensionarse o su menu: el compositor se lleva el teclado.
    grab: Option<u32>,
    /// La que lo ha cedido asi y sigue teniendo el foco.
    held: Option<u32>,
    /// La serie del ultimo suceso que ha causado el usuario.
    serial: u32,
}

impl Input {
    /// Lo pulsado en la barra ya no vale.
    pub fn disarm(&mut self) {
        (self.armed, self.drag, self.click) = (None, None, None);
    }

    /// La serie con la que pedir algo que solo se concede a quien tiene el teclado; `None` sin el.
    pub fn focused(&self) -> Option<u32> {
        self.keyboard.or(self.held).map(|_| self.serial)
    }
}

/// De coma fija a pixel. Un compositor no manda nada lejos de la ventana.
fn pixel(v: f64) -> i32 {
    v.floor().clamp(-1e6, 1e6) as i32
}

impl<P: Platform> Client<P> {
    pub(crate) fn window_of_surface(&self, surface: u32) -> Option<u32> {
        self.windows.iter().find(|(_, w)| w.surface == surface && surface != 0).map(|(&id, _)| id)
    }

    pub(crate) fn area_at(&self, window: u32) -> Area {
        let (x, y) = (self.input.x, self.input.y);
        self.windows.get(&window).map_or(Area::Client, |w| w.hit.scaled_area(x, y, w.size(), w.resizable(), w.scale))
    }

    fn motion(&mut self) {
        let Some(window) = self.input.pointer else { return };
        let (x, y, area) = (self.input.x, self.input.y, self.area_at(window));
        self.events.push_back(Event::Motion { window, x, y, area });
    }

    pub(crate) fn pointer_gone(&mut self) {
        self.input.armed = None;
        self.input.drag = None;
        self.input.axes = Default::default();
        if let Some(window) = self.input.pointer.take() {
            self.events.push_back(Event::Leave { window });
        }
    }

    pub(crate) fn keyboard_gone(&mut self) {
        self.input.grab = None;
        for window in [self.input.keyboard.take(), self.input.held.take()].into_iter().flatten() {
            self.events.push_back(Event::Focus { window, focused: false });
        }
    }

    /// Ya no es la ventana activa: el arrastre que se llevo el teclado no se lo va a devolver.
    pub(crate) fn deactivated(&mut self, id: u32) {
        if self.input.held == Some(id) {
            self.input.held = None;
            self.events.push_back(Event::Focus { window: id, focused: false });
        }
    }

    /// La superficie de una emergente se va; la ventana sigue.
    pub(crate) fn surface_gone(&mut self, id: u32) {
        if self.input.pointer == Some(id) {
            self.pointer_gone();
        }
    }

    pub(crate) fn window_gone(&mut self, id: u32) {
        let input = &mut self.input;
        input.pointer = input.pointer.filter(|&w| w != id);
        input.keyboard = input.keyboard.filter(|&w| w != id);
        input.armed = input.armed.filter(|a| a.0 != id);
        input.drag = input.drag.filter(|d| d.0 != id);
        input.grab = input.grab.filter(|&w| w != id);
        input.held = input.held.filter(|&w| w != id);
        self.events.retain(|e| match e {
            Event::Resized { window, .. }
            | Event::Scale { window, .. }
            | Event::Suspended { window, .. }
            | Event::Redraw { window }
            | Event::Close { window }
            | Event::PopupDone { window }
            | Event::Drop { window, .. }
            | Event::Focus { window, .. }
            | Event::Motion { window, .. }
            | Event::Leave { window }
            | Event::Button { window, .. }
            | Event::Wheel { window, .. }
            | Event::Key { window, .. }
            | Event::Ime { window, .. }
            | Event::RelativeMotion { window, .. }
            | Event::PointerUnlocked { window } => *window != id,
            Event::Keymap(_) | Event::Modifiers { .. } | Event::RepeatInfo { .. } | Event::KeysReleased => true,
        });
    }

    pub(crate) fn on_pointer(&mut self, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        match opcode {
            proto::pointer::ENTER => {
                let (serial, surface) = (r.uint()?, r.uint()?);
                let at = (r.fixed()?, r.fixed()?);
                self.input.pointer = self.window_of_surface(surface);
                self.point_at(at);
                // El puntero entra sin forma: hay que ponerla.
                (self.cursor.serial, self.cursor.applied) = (serial, None);
                self.apply_cursor()?;
                self.motion();
            }
            proto::pointer::LEAVE => {
                r.uint()?;
                r.uint()?;
                self.cursor.applied = None;
                self.pointer_gone();
            }
            proto::pointer::MOTION => {
                r.uint()?;
                let at = (r.fixed()?, r.fixed()?);
                self.point_at(at);
                self.apply_cursor()?;
                self.motion();
                self.drag()?;
            }
            proto::pointer::BUTTON => {
                let (serial, time, code, state) = (r.uint()?, r.uint()?, r.uint()?, r.uint()?);
                self.input.serial = serial;
                if let Some(button) = Button::from_code(code) {
                    self.button(button, state == 1, serial, time)?;
                }
            }
            proto::pointer::AXIS => {
                r.uint()?;
                let (axis, value) = (r.uint()?, r.fixed()?);
                if let Some(a) = self.input.axes.get_mut(axis as usize) {
                    a.value += value;
                }
            }
            proto::pointer::FRAME => self.wheel(),
            proto::pointer::AXIS_SOURCE => {
                r.uint()?;
            }
            proto::pointer::AXIS_STOP => {
                r.uint()?;
                r.uint()?;
            }
            proto::pointer::AXIS_DISCRETE | proto::pointer::AXIS_VALUE120 => {
                let (axis, steps) = (r.uint()?, r.int()?);
                if let Some(a) = self.input.axes.get_mut(axis as usize) {
                    let sum = if opcode == proto::pointer::AXIS_DISCRETE { &mut a.discrete } else { &mut a.value120 };
                    *sum = sum.saturating_add(steps);
                }
            }
            // axis_relative_direction: version 9, que no se enlaza.
            _ => return Err(Error::Protocol("suceso de puntero desconocido")),
        }
        Ok(())
    }

    /// De las unidades de la superficie a pixeles de la ventana.
    fn point_at(&mut self, (x, y): (f64, f64)) {
        let scale = self.input.pointer.and_then(|w| self.windows.get(&w)).map_or(UNIT, |w| w.scale);
        let factor = f64::from(scale) / f64::from(UNIT);
        (self.input.x, self.input.y) = (pixel(x * factor), pixel(y * factor));
    }

    fn wheel(&mut self) {
        let [vertical, horizontal] = std::mem::take(&mut self.input.axes);
        let Some(window) = self.input.pointer else { return };
        let ((down, fine_y), (dx, fine_x)) = (vertical.notches(), horizontal.notches());
        if down == 0.0 && dx == 0.0 {
            return;
        }
        // En Wayland lo positivo es hacia abajo.
        let precise = (down != 0.0 && fine_y) || (dx != 0.0 && fine_x);
        let dy = if down == 0.0 { 0.0 } else { -down };
        self.events.push_back(Event::Wheel { window, x: self.input.x, y: self.input.y, dx, dy, precise });
    }

    /// Una pulsacion en la barra que se mueve: el compositor arrastra la ventana.
    fn drag(&mut self) -> Result<(), Error> {
        let Some((window, serial, x, y)) = self.input.drag else { return Ok(()) };
        let slop = self.slop(window);
        if (self.input.x - x).abs() <= slop && (self.input.y - y).abs() <= slop {
            return Ok(());
        }
        self.input.drag = None;
        // Un arrastre no es la primera mitad de un doble clic.
        self.input.click = None;
        let (Some(w), Some(seat)) = (self.windows.get(&window), &self.seat) else { return Ok(()) };
        self.input.grab = Some(window);
        self.conn.request(w.toplevel, proto::toplevel::MOVE, &[Arg::Uint(seat.id), Arg::Uint(serial)])
    }

    /// Los pixeles de holgura de un clic, a la escala de la ventana.
    fn slop(&self, window: u32) -> i32 {
        signed(SLOP, self.windows.get(&window).map_or(UNIT, |w| w.scale), pixels)
    }

    fn button(&mut self, button: Button, pressed: bool, serial: u32, time: u32) -> Result<(), Error> {
        let Some(window) = self.input.pointer else { return Ok(()) };
        // Encerrado, el puntero no se ve: un clic es de lo de dentro.
        let locked = self.pointer_locked(window);
        let (x, y, area) = (self.input.x, self.input.y, if locked { Area::Client } else { self.area_at(window) });
        let slop = self.slop(window);
        let clicks = if pressed {
            // Una pulsacion nueva: el arrastre que se pidiera ya no esta en marcha.
            self.input.grab = None;
            let again = self.input.click.as_ref().is_some_and(|c| {
                c.window == window && c.button == button && time.wrapping_sub(c.time) <= DOUBLE_CLICK_MS && (x - c.x).abs() <= slop && (y - c.y).abs() <= slop
            });
            let count = match &self.input.click {
                Some(c) if again => c.count.saturating_add(1),
                _ => 1,
            };
            self.input.click = Some(Click { window, button, time, x, y, count });
            count
        } else {
            1
        };
        self.events.push_back(Event::Button { window, button, pressed, x, y, area, clicks });
        // Una emergente no tiene barra ni bordes propios del compositor.
        let (Some(w), Some(seat)) = (self.windows.get(&window).filter(|w| w.popup.is_none()), &self.seat) else { return Ok(()) };
        let (toplevel, seat, maximized, scale) = (w.toplevel, seat.id, w.state == State::Maximized, w.scale);
        let toggle = if maximized { proto::toplevel::UNSET_MAXIMIZED } else { proto::toplevel::SET_MAXIMIZED };
        match (pressed, button, area) {
            (true, Button::Left, Area::Border(edges)) => {
                self.input.grab = Some(window);
                self.conn.request(toplevel, proto::toplevel::RESIZE, &[Arg::Uint(seat), Arg::Uint(serial), Arg::Uint(edges)])?;
            }
            (true, Button::Left, Area::Caption) => {
                if clicks == 2 {
                    self.input.click = None;
                    self.conn.request(toplevel, toggle, &[])?;
                } else {
                    self.input.drag = Some((window, serial, x, y));
                }
            }
            (true, Button::Right, Area::Caption) => {
                self.input.grab = Some(window);
                // En unidades de la superficie, no en pixeles.
                let args = [Arg::Uint(seat), Arg::Uint(serial), Arg::Int(signed(x, scale, points)), Arg::Int(signed(y, scale, points))];
                self.conn.request(toplevel, proto::toplevel::SHOW_WINDOW_MENU, &args)?;
            }
            (true, Button::Left, Area::Minimize | Area::Maximize | Area::Close) => self.input.armed = Some((window, area)),
            (false, Button::Left, _) => {
                self.input.drag = None;
                if self.input.armed.take() == Some((window, area)) {
                    match area {
                        Area::Minimize => self.conn.request(toplevel, proto::toplevel::SET_MINIMIZED, &[])?,
                        Area::Maximize => self.conn.request(toplevel, toggle, &[])?,
                        Area::Close => self.events.push_back(Event::Close { window }),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(crate) fn on_keyboard(&mut self, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        match opcode {
            proto::keyboard::KEYMAP => {
                let (format, size) = (r.uint()?, r.uint()? as usize);
                let fd = self.conn.take_fd()?;
                if format != proto::keyboard::FORMAT_XKB_V1 {
                    return Ok(());
                }
                if size > MAX_KEYMAP {
                    return Err(Error::Protocol("mapa de teclado demasiado grande"));
                }
                let map = self.platform.read_file(fd, size)?;
                // Solo interesa el ultimo.
                self.events.retain(|e| !matches!(e, Event::Keymap(_)));
                self.events.push_back(Event::Keymap(map));
            }
            proto::keyboard::ENTER => {
                let (serial, surface) = (r.uint()?, r.uint()?);
                self.input.serial = serial;
                r.array()?;
                let entered = self.window_of_surface(surface);
                // Vuelve a quien se lo habia cedido: no ha pasado nada.
                if entered.is_some() && self.input.held == entered {
                    (self.input.keyboard, self.input.held, self.input.grab) = (entered, None, None);
                    return Ok(());
                }
                self.keyboard_gone();
                if let Some(window) = entered {
                    self.input.keyboard = Some(window);
                    self.events.push_back(Event::Focus { window, focused: true });
                }
            }
            proto::keyboard::LEAVE => {
                r.uint()?;
                r.uint()?;
                let grabbed = self.input.grab.filter(|&w| self.input.keyboard == Some(w));
                match grabbed.filter(|w| self.windows.get(w).is_some_and(|w| w.activated)) {
                    // Se lo lleva el arrastre que la ventana ha pedido y sigue siendo la activa.
                    Some(window) => {
                        (self.input.keyboard, self.input.held) = (None, Some(window));
                        self.events.push_back(Event::KeysReleased);
                    }
                    None => self.keyboard_gone(),
                }
            }
            proto::keyboard::KEY => {
                let (serial, _time, code, state) = (r.uint()?, r.uint()?, r.uint()?, r.uint()?);
                self.input.serial = serial;
                if let Some(window) = self.input.keyboard {
                    self.input.grab = None;
                    self.events.push_back(Event::Key { window, code, pressed: state == 1 });
                }
            }
            proto::keyboard::MODIFIERS => {
                r.uint()?;
                let (depressed, latched, locked, group) = (r.uint()?, r.uint()?, r.uint()?, r.uint()?);
                self.events.push_back(Event::Modifiers { depressed, latched, locked, group });
            }
            proto::keyboard::REPEAT_INFO => {
                let (rate, delay) = (r.int()?, r.int()?);
                self.events.push_back(Event::RepeatInfo { rate, delay });
            }
            _ => return Err(Error::Protocol("suceso de teclado desconocido")),
        }
        self.release_unfocused()
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn borders_beat_regions_only_when_the_window_can_be_resized() {
        let hit = HitTest { caption_height: 40, regions: vec![(Rect::new(760, 0, 40, 30), Area::Close), (Rect::new(0, 8, 200, 32), Area::Client)] };
        let at = |x, y| hit.area(x, y, (800, 600), true);
        assert_eq!(at(0, 0), Area::Border(edge::LEFT | edge::TOP));
        assert_eq!(at(10, 0), Area::Border(edge::LEFT | edge::TOP));
        assert_eq!(at(0, 10), Area::Border(edge::LEFT | edge::TOP));
        assert_eq!(at(400, 0), Area::Border(edge::TOP));
        assert_eq!(at(799, 599), Area::Border(edge::RIGHT | edge::BOTTOM));
        assert_eq!(at(799, 300), Area::Border(edge::RIGHT));
        assert_eq!(at(400, 599), Area::Border(edge::BOTTOM));
        assert_eq!(at(780, 10), Area::Close);
        assert_eq!(at(100, 20), Area::Client);
        assert_eq!(at(500, 20), Area::Caption);
        assert_eq!(at(500, 40), Area::Client);
        // Maximizada: sin bordes.
        assert_eq!(hit.area(799, 0, (800, 600), false), Area::Close);
        assert_eq!(hit.area(400, 0, (800, 600), false), Area::Caption);
    }

    #[test]
    fn the_wheel_prefers_the_finest_step_the_compositor_gives() {
        assert_eq!(Axis { value: 15.0, discrete: 1, value120: 120 }.notches(), (1.0, false));
        assert_eq!(Axis { value: 2.0, discrete: 0, value120: 30 }.notches(), (0.25, true));
        assert_eq!(Axis { value: -10.0, discrete: -1, value120: 0 }.notches(), (-1.0, false));
        assert_eq!(Axis { value: 25.0, discrete: 0, value120: 0 }.notches(), (0.25, true));
    }
}
