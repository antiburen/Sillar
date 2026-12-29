//! El arranque (registro y globales), el reparto de sucesos y lo que no es de una ventana.

use crate::Error;
use crate::conn::{Connection, DISPLAY, Object, Role};
use crate::cursor::Cursor;
use crate::data::Data;
use crate::headless::{Offline, SCREEN};
use crate::input::{Area, Button, Input};
use crate::lock::Lock;
use crate::proto::{self, Kind};
use crate::text::{Ime, TextInput};
use crate::window::{State, Window};
use crate::wire::{self, Arg, Reader};
use crate::xcursor::CursorImage;
use std::collections::{BTreeMap, VecDeque};
use std::io;

/// Globales anunciados a la vez.
pub const MAX_GLOBALS: usize = 512;
/// Salidas que se siguen; las demas se ignoran.
pub const MAX_OUTPUTS: usize = 32;
/// Lo mas que mide un mapa de teclado.
pub const MAX_KEYMAP: usize = 1 << 20;

/// Lo que pone el sistema operativo.
pub trait Platform {
    /// Un descriptor que viaja por el socket.
    type Fd;
    /// Memoria compartida con el compositor.
    type Pool;
    /// Nuestro extremo de una tuberia con otra aplicacion, siempre sin bloqueo.
    type Pipe: io::Read + io::Write;
    /// Una tuberia nueva: nuestro extremo de lectura y el de escritura, que se manda.
    fn pipe(&mut self) -> io::Result<(Self::Pipe, Self::Fd)>;
    /// Un extremo de escritura que ha llegado.
    fn writer(&mut self, fd: Self::Fd) -> io::Result<Self::Pipe>;
    /// `len` bytes a cero y un descriptor de ellos para el compositor.
    fn create_pool(&mut self, len: usize) -> io::Result<(Self::Pool, Self::Fd)>;
    fn write_pool(&mut self, pool: &Self::Pool, offset: usize, data: &[u8]) -> io::Result<()>;
    /// Los `len` primeros bytes de un archivo regular recibido (nunca un `mmap`: quien lo recorte mataria al
    /// que lo lee).
    fn read_file(&mut self, fd: Self::Fd, len: usize) -> io::Result<Vec<u8>>;
    /// La imagen del primero de esos cursores que tenga el tema, para la escala `scale` (en 120avos). Solo se
    /// pide si el compositor no tiene `cursor-shape-v1`.
    fn cursor(&mut self, _names: &[&str], _scale: u32) -> Option<CursorImage> {
        None
    }
}

/// Lo que el compositor cuenta, ya validado. Las coordenadas son pixeles de la ventana.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Resized {
        window: u32,
        width: u32,
        height: u32,
        state: State,
    },
    /// La escala ha cambiado, en 120avos; le sigue un `Resized`.
    Scale {
        window: u32,
        scale: u32,
    },
    /// El compositor avisa de que ha dejado de verse o de que vuelve a verse.
    Suspended {
        window: u32,
        suspended: bool,
    },
    /// El teclado se va un momento a un arrastre que ha pedido la ventana, que no pierde el foco: no queda
    /// nada pulsado.
    KeysReleased,
    /// Hay que pintar: tamano nuevo o [`Client::request_redraw`], al ritmo de los fotogramas.
    Redraw {
        window: u32,
    },
    Close {
        window: u32,
    },
    /// El compositor ha cerrado una emergente, que queda oculta.
    PopupDone {
        window: u32,
    },
    /// Han soltado archivos sobre la ventana: sus rutas, en bytes, y donde.
    Drop {
        window: u32,
        x: i32,
        y: i32,
        paths: Vec<Vec<u8>>,
    },
    Focus {
        window: u32,
        focused: bool,
    },
    Motion {
        window: u32,
        x: i32,
        y: i32,
        area: Area,
    },
    Leave {
        window: u32,
    },
    Button {
        window: u32,
        button: Button,
        pressed: bool,
        x: i32,
        y: i32,
        area: Area,
        clicks: u32,
    },
    /// En muescas; positivo es arriba y a la derecha.
    Wheel {
        window: u32,
        x: i32,
        y: i32,
        dx: f32,
        dy: f32,
        precise: bool,
    },
    /// El mapa de teclado, tal como llega (texto XKB, quiza con su NUL).
    Keymap(Vec<u8>),
    Modifiers {
        depressed: u32,
        latched: u32,
        locked: u32,
        group: u32,
    },
    /// `code` es el de evdev.
    Key {
        window: u32,
        code: u32,
        pressed: bool,
    },
    RepeatInfo {
        rate: i32,
        delay: i32,
    },
    /// Lo que hace el metodo de entrada.
    Ime {
        window: u32,
        ime: Ime,
    },
    /// Con el puntero encerrado: cuanto se ha movido, en pixeles.
    RelativeMotion {
        window: u32,
        dx: i32,
        dy: i32,
    },
    /// El compositor ha soltado el puntero que tenia encerrado. Sigue pedido (lo vuelve a poner el
    /// solo) mientras no se llame a [`Client::unlock_pointer`].
    PointerUnlocked {
        window: u32,
    },
}

/// Un monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    /// Pixeles del modo en uso, ya girado; `(0, 0)` mientras no se sepa.
    pub size: (u32, u32),
    /// En milesimas de hercio; 0 sin dato.
    pub refresh_mhz: u32,
    /// La escala entera que anuncia.
    pub scale: u32,
}

impl Default for Output {
    fn default() -> Output {
        Output { size: (0, 0), refresh_mhz: 0, scale: 1 }
    }
}

pub(crate) struct OutputObject {
    pub name: u32,
    pub id: u32,
    version: u32,
    /// El giro pone el ancho del modo a lo alto.
    turned: bool,
    pub data: Output,
}

pub(crate) struct Seat {
    name: u32,
    pub id: u32,
    version: u32,
    pub pointer: Option<u32>,
    keyboard: Option<u32>,
}

struct Global {
    name: u32,
    interface: String,
    version: u32,
}

/// Un objeto enlazado: identificador y version.
pub(crate) type Bound = (u32, u32);

pub struct Client<P: Platform> {
    pub(crate) conn: Connection<P::Fd>,
    pub(crate) platform: P,
    registry: u32,
    globals: Vec<Global>,
    pub(crate) compositor: Bound,
    pub(crate) shm: Bound,
    pub(crate) wm_base: Bound,
    pub(crate) seat: Option<Seat>,
    pub(crate) outputs: Vec<OutputObject>,
    pub(crate) scale_manager: Option<u32>,
    pub(crate) viewporter: Option<u32>,
    shape_manager: Option<u32>,
    pub(crate) activation: Option<u32>,
    pub(crate) cursor: Cursor<P::Pool>,
    ready: bool,
    broken: bool,
    pub(crate) windows: BTreeMap<u32, Window<P::Pool>>,
    pub(crate) next_window: u32,
    pub(crate) events: VecDeque<Event>,
    pub(crate) input: Input,
    pub(crate) data: Data<P::Pipe>,
    pub(crate) text: TextInput,
    pub(crate) lock: Lock,
    pub(crate) exporter: Option<u32>,
    /// Las vallas pedidas y las ya pasadas.
    fences: (u32, u32),
    /// Sin compositor (ver [`Client::headless`]).
    pub(crate) offline: Option<Offline>,
}

impl<P: Platform> Client<P> {
    /// Deja pedidos el registro y la primera ida y vuelta.
    pub fn new(platform: P) -> Result<Client<P>, Error> {
        let mut conn = Connection::new();
        let registry = conn.create(Kind::Registry, 1, Role::None)?;
        conn.request(DISPLAY, proto::display::GET_REGISTRY, &[Arg::Uint(registry)])?;
        let mut client = Client::blank(platform, conn, registry);
        client.sync(0)?;
        Ok(client)
    }

    /// Un cliente sin compositor: no manda nada y el mismo se contesta lo que aquel contestaria. Las ventanas
    /// quedan en memoria, con el tamano pedido y escala 1, en un monitor inventado; el portapapeles, tambien.
    pub fn headless(platform: P) -> Client<P> {
        let mut conn = Connection::new();
        conn.mute();
        let mut client = Client::blank(platform, conn, 0);
        client.ready = true;
        client.offline = Some(Offline::default());
        (client.compositor, client.shm, client.wm_base) = ((0, 1), (0, 1), (0, 1));
        let data = Output { size: SCREEN, refresh_mhz: 60_000, scale: 1 };
        client.outputs.push(OutputObject { name: 0, id: 0, version: 1, turned: false, data });
        client.data.offline_selections();
        client
    }

    fn blank(platform: P, conn: Connection<P::Fd>, registry: u32) -> Client<P> {
        Client {
            conn,
            platform,
            registry,
            globals: Vec::new(),
            compositor: (0, 0),
            shm: (0, 0),
            wm_base: (0, 0),
            seat: None,
            outputs: Vec::new(),
            scale_manager: None,
            viewporter: None,
            shape_manager: None,
            activation: None,
            cursor: Cursor::default(),
            ready: false,
            broken: false,
            windows: BTreeMap::new(),
            next_window: 1,
            events: VecDeque::new(),
            input: Input::default(),
            data: Data::default(),
            text: TextInput::default(),
            lock: Lock::default(),
            exporter: None,
            fences: (0, 0),
            offline: None,
        }
    }

    /// Los globales estan enlazados y ya se pueden crear ventanas.
    pub fn ready(&self) -> bool {
        self.ready
    }

    /// La conexion se ha roto: ya no se procesa ni se pide nada.
    pub fn broken(&self) -> bool {
        self.broken
    }

    /// Procesa lo llegado. Un error rompe la conexion para siempre.
    pub fn receive(&mut self, bytes: &[u8], fds: impl IntoIterator<Item = P::Fd>) -> Result<(), Error> {
        self.alive()?;
        let done = self.conn.push_input(bytes, fds).and_then(|()| self.dispatch());
        self.broken |= done.is_err();
        done
    }

    /// Los bytes y descriptores que faltan por enviar.
    pub fn output(&self) -> (&[u8], &[P::Fd]) {
        self.conn.output()
    }

    pub fn sent(&mut self, bytes: usize, fds: usize) {
        self.conn.sent(bytes, fds);
    }

    pub fn poll_event(&mut self) -> Option<Event> {
        let event = self.events.pop_front()?;
        if let Event::Redraw { window } = event
            && let Some(w) = self.windows.get_mut(&window)
        {
            w.redraw_queued = false;
        }
        Some(event)
    }

    /// Objetos del protocolo vivos o a la espera de `delete_id` (para las pruebas de topes).
    pub fn object_count(&self) -> usize {
        self.conn.objects()
    }

    pub(crate) fn alive(&self) -> Result<(), Error> {
        if self.broken { Err(Error::Protocol("la conexion ya esta rota")) } else { Ok(()) }
    }

    fn sync(&mut self, round: u8) -> Result<(), Error> {
        let callback = self.conn.create(Kind::Callback, 1, Role::Sync(round))?;
        self.conn.request(DISPLAY, proto::display::SYNC, &[Arg::Uint(callback)])
    }

    /// Pide una ida y vuelta: cuando [`Self::passed`] diga que si, el compositor ya ha visto todo lo pedido
    /// antes y ha contestado lo que tuviera que contestar.
    pub fn fence(&mut self) -> Result<u32, Error> {
        self.alive()?;
        let callback = self.conn.create(Kind::Callback, 1, Role::Fence)?;
        self.conn.request(DISPLAY, proto::display::SYNC, &[Arg::Uint(callback)])?;
        self.fences.0 += 1;
        Ok(self.fences.0)
    }

    pub fn passed(&self, fence: u32) -> bool {
        self.fences.1 >= fence
    }

    fn dispatch(&mut self) -> Result<(), Error> {
        let input = std::mem::take(&mut self.conn.input);
        let mut at = 0;
        let result = loop {
            let head = match wire::header(&input[at..]) {
                Ok(Some(head)) if input.len() - at >= head.size => head,
                Ok(_) => break Ok(()),
                Err(e) => break Err(e),
            };
            let body = &input[at + wire::HEADER..at + head.size];
            at += head.size;
            if let Err(e) = self.message(head.object, head.opcode, body) {
                break Err(e);
            }
        };
        // Lo que aun no esta entero.
        self.conn.input.extend_from_slice(&input[at..]);
        result
    }

    fn message(&mut self, id: u32, opcode: u16, body: &[u8]) -> Result<(), Error> {
        let object = self.conn.object(id).ok_or(Error::Protocol("suceso de un objeto desconocido"))?;
        if opcode >= object.kind.events(object.version) {
            return Err(Error::Protocol("suceso desconocido"));
        }
        if object.dead {
            // El descriptor llega igual: hay que recogerlo para no desordenar los siguientes.
            let carries = match object.kind {
                Kind::Keyboard => opcode == proto::keyboard::KEYMAP,
                Kind::DataSource => opcode == proto::data_source::SEND,
                Kind::PrimarySource => opcode == proto::primary_source::SEND,
                _ => false,
            };
            if carries {
                drop(self.conn.take_fd()?);
            }
            return Ok(());
        }
        let mut args = Reader::new(body);
        let r = &mut args;
        match object.kind {
            Kind::Display => self.on_display(opcode, r)?,
            Kind::Registry => self.on_registry(opcode, r)?,
            Kind::Callback => self.on_callback(id, object, r)?,
            // Los formatos: XRGB8888 es obligatorio en todo compositor.
            Kind::Shm => {
                r.uint()?;
            }
            Kind::WmBase => {
                let serial = r.uint()?;
                self.conn.request(id, proto::wm_base::PONG, &[Arg::Uint(serial)])?;
            }
            Kind::Seat => self.on_seat(opcode, r)?,
            Kind::Pointer => self.on_pointer(opcode, r)?,
            Kind::Keyboard => self.on_keyboard(opcode, r)?,
            Kind::Output => self.on_output(object, opcode, r)?,
            Kind::Buffer => self.on_release(object)?,
            Kind::Surface => self.on_surface(object, opcode, r)?,
            Kind::XdgSurface => self.on_xdg_surface(object, r)?,
            Kind::Toplevel => self.on_toplevel(object, opcode, r)?,
            Kind::Popup => self.on_popup(object, opcode, r)?,
            Kind::FractionalScale => {
                let scale = r.uint()?;
                if let Role::Window(window) = object.role {
                    self.on_fraction(window, scale)?;
                }
            }
            Kind::DataDevice | Kind::PrimaryDevice => self.on_data_device(object, opcode, r)?,
            Kind::DataOffer | Kind::PrimaryOffer => self.on_data_offer(id, object, opcode, r)?,
            Kind::DataSource | Kind::PrimarySource => self.on_data_source(id, object, opcode, r)?,
            Kind::TextInput => self.on_text(opcode, r)?,
            Kind::LockedPointer => self.on_locked(id, opcode)?,
            Kind::RelativePointer => self.on_relative(id, object, r)?,
            Kind::Exported => self.on_exported(object, r)?,
            // Las demas no tienen sucesos: un codigo suyo ya se ha rechazado.
            _ => return Err(Error::Protocol("suceso desconocido")),
        }
        args.end()
    }

    fn on_display(&mut self, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        if opcode == proto::display::ERROR {
            let (object, code, message) = (r.uint()?, r.uint()?, r.string()?);
            return Err(Error::Server { object, code, message: message.chars().take(200).collect() });
        }
        self.conn.deleted(r.uint()?)
    }

    fn on_registry(&mut self, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        let name = r.uint()?;
        if opcode == proto::registry::GLOBAL_REMOVE {
            return self.removed(name);
        }
        let (interface, version) = (r.string()?, r.uint()?);
        if self.globals.len() >= MAX_GLOBALS {
            return Err(Error::Protocol("demasiados globales"));
        }
        self.globals.push(Global { name, interface: interface.to_string(), version });
        // Lo que se enchufa despues del arranque.
        if self.ready {
            match interface {
                "wl_output" => self.bind_output(name, version)?,
                "wl_seat" if self.seat.is_none() && version >= 5 => self.bind_seat(name, version)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn removed(&mut self, name: u32) -> Result<(), Error> {
        self.globals.retain(|g| g.name != name);
        if self.seat.as_ref().is_some_and(|s| s.name == name) {
            self.data_gone()?;
            self.text_gone()?;
            self.set_capabilities(0)?;
            if let Some(seat) = self.seat.take() {
                self.conn.request(seat.id, proto::seat::RELEASE, &[])?;
                self.conn.retire(seat.id);
            }
        }
        if let Some(i) = self.outputs.iter().position(|o| o.name == name) {
            let out = self.outputs.remove(i);
            if out.version >= 3 {
                self.conn.request(out.id, proto::output::RELEASE, &[])?;
            }
            self.conn.retire(out.id);
            for w in self.windows.values_mut() {
                w.outputs.retain(|&o| o != out.id);
            }
            self.rescale_all()?;
        }
        Ok(())
    }

    /// Enlaza el global `name` con la interfaz y version dadas.
    fn bind(&mut self, name: u32, interface: &str, kind: Kind, version: u32) -> Result<u32, Error> {
        let id = self.conn.create(kind, version, Role::Global(name))?;
        let args = [Arg::Uint(name), Arg::Str(interface), Arg::Uint(version), Arg::Uint(id)];
        self.conn.request(self.registry, proto::registry::BIND, &args)?;
        Ok(id)
    }

    fn require(&mut self, interface: &str, kind: Kind, min: u32, max: u32, missing: &'static str) -> Result<(u32, Bound), Error> {
        let global = self.globals.iter().find(|g| g.interface == interface && g.version >= min);
        let (name, version) = global.map(|g| (g.name, g.version.min(max))).ok_or(Error::Unsupported(missing))?;
        Ok((name, (self.bind(name, interface, kind, version)?, version)))
    }

    fn bind_globals(&mut self) -> Result<(), Error> {
        self.compositor = self.require("wl_compositor", Kind::Compositor, 4, 6, "falta wl_compositor 4")?.1;
        self.shm = self.require("wl_shm", Kind::Shm, 1, 1, "falta wl_shm")?.1;
        self.wm_base = self.require("xdg_wm_base", Kind::WmBase, 2, 6, "falta xdg_wm_base 2")?.1;
        let (name, (id, version)) = self.require("wl_seat", Kind::Seat, 5, 8, "falta wl_seat 5")?;
        self.seat = Some(Seat { name, id, version, pointer: None, keyboard: None });
        let outputs: Vec<(u32, u32)> = self.globals.iter().filter(|g| g.interface == "wl_output").map(|g| (g.name, g.version)).collect();
        for (name, version) in outputs {
            self.bind_output(name, version)?;
        }
        // Lo que puede faltar.
        self.scale_manager = self.optional("wp_fractional_scale_manager_v1", Kind::ScaleManager)?;
        self.viewporter = self.optional("wp_viewporter", Kind::Viewporter)?;
        self.shape_manager = self.optional("wp_cursor_shape_manager_v1", Kind::ShapeManager)?;
        self.text.manager = self.optional("zwp_text_input_manager_v3", Kind::TextManager)?;
        self.lock.constraints = self.optional("zwp_pointer_constraints_v1", Kind::Constraints)?;
        self.lock.relatives = self.optional("zwp_relative_pointer_manager_v1", Kind::RelativeManager)?;
        self.exporter = self.optional("zxdg_exporter_v2", Kind::Exporter)?;
        self.text_device()?;
        self.activation = self.optional("xdg_activation_v1", Kind::Activation)?;
        self.data_devices()
    }

    /// Enlaza en su version 1 lo que no es imprescindible.
    fn optional(&mut self, interface: &str, kind: Kind) -> Result<Option<u32>, Error> {
        Ok(self.optional_versioned(interface, kind, 1)?.map(|bound| bound.0))
    }

    /// Lo mismo, hasta la version `max`.
    pub(crate) fn optional_versioned(&mut self, interface: &str, kind: Kind, max: u32) -> Result<Option<Bound>, Error> {
        let Some(global) = self.globals.iter().find(|g| g.interface == interface && g.version >= 1) else { return Ok(None) };
        let (name, version) = (global.name, global.version.min(max));
        Ok(Some((self.bind(name, interface, kind, version)?, version)))
    }

    fn bind_seat(&mut self, name: u32, version: u32) -> Result<(), Error> {
        let version = version.min(8);
        let id = self.bind(name, "wl_seat", Kind::Seat, version)?;
        self.seat = Some(Seat { name, id, version, pointer: None, keyboard: None });
        self.text_device()?;
        self.data_devices()
    }

    fn bind_output(&mut self, name: u32, version: u32) -> Result<(), Error> {
        if self.outputs.len() >= MAX_OUTPUTS {
            return Ok(());
        }
        let version = version.min(4);
        let id = self.bind(name, "wl_output", Kind::Output, version)?;
        self.outputs.push(OutputObject { name, id, version, turned: false, data: Output::default() });
        Ok(())
    }

    fn on_callback(&mut self, id: u32, object: Object, r: &mut Reader<'_>) -> Result<(), Error> {
        r.uint()?;
        self.conn.retire(id);
        match object.role {
            Role::Sync(0) => {
                self.bind_globals()?;
                self.sync(1)
            }
            Role::Sync(_) => {
                self.ready = true;
                Ok(())
            }
            Role::Window(window) => {
                self.on_frame(window, id);
                Ok(())
            }
            Role::Fence => {
                self.fences.1 += 1;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn on_seat(&mut self, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        if opcode == proto::seat::CAPABILITIES {
            let capabilities = r.uint()?;
            self.set_capabilities(capabilities)
        } else {
            r.string().map(drop)
        }
    }

    fn set_capabilities(&mut self, capabilities: u32) -> Result<(), Error> {
        let Some(seat) = &mut self.seat else { return Ok(()) };
        let (id, version) = (seat.id, seat.version);
        match (capabilities & proto::seat::HAS_POINTER != 0, seat.pointer) {
            (true, None) => {
                let pointer = self.conn.create(Kind::Pointer, version, Role::None)?;
                seat.pointer = Some(pointer);
                self.conn.request(id, proto::seat::GET_POINTER, &[Arg::Uint(pointer)])?;
                if let Some(manager) = self.shape_manager {
                    let device = self.conn.create(Kind::ShapeDevice, 1, Role::None)?;
                    self.conn.request(manager, proto::shape_manager::GET_POINTER, &[Arg::Uint(device), Arg::Uint(pointer)])?;
                    self.cursor.device = Some(device);
                }
            }
            (false, Some(pointer)) => {
                seat.pointer = None;
                if let Some(device) = self.cursor.device.take() {
                    self.conn.request(device, proto::shape_device::DESTROY, &[])?;
                    self.conn.retire(device);
                }
                self.conn.request(pointer, proto::pointer::RELEASE, &[])?;
                self.conn.retire(pointer);
                self.pointer_gone();
            }
            _ => {}
        }
        let Some(seat) = &mut self.seat else { return Ok(()) };
        match (capabilities & proto::seat::HAS_KEYBOARD != 0, seat.keyboard) {
            (true, None) => {
                let keyboard = self.conn.create(Kind::Keyboard, version, Role::None)?;
                seat.keyboard = Some(keyboard);
                self.conn.request(id, proto::seat::GET_KEYBOARD, &[Arg::Uint(keyboard)])?;
            }
            (false, Some(keyboard)) => {
                seat.keyboard = None;
                self.conn.request(keyboard, proto::keyboard::RELEASE, &[])?;
                self.conn.retire(keyboard);
                self.keyboard_gone();
            }
            _ => {}
        }
        self.release_unfocused()
    }

    fn on_output(&mut self, object: Object, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        let Role::Global(name) = object.role else { return Ok(()) };
        let side = |v: i32| u32::try_from(v).ok().filter(|v| (1..=65_535).contains(v));
        let out = self.outputs.iter_mut().find(|o| o.name == name);
        match opcode {
            proto::output::GEOMETRY => {
                for _ in 0..5 {
                    r.int()?;
                }
                r.string()?;
                r.string()?;
                let transform = r.int()?;
                if let Some(out) = out {
                    out.turned = transform & 1 != 0;
                }
            }
            proto::output::MODE => {
                let (flags, width, height, refresh) = (r.uint()?, r.int()?, r.int()?, r.int()?);
                if flags & proto::output::MODE_CURRENT != 0
                    && let (Some(width), Some(height)) = (side(width), side(height))
                    && let Some(out) = out
                {
                    out.data.size = if out.turned { (height, width) } else { (width, height) };
                    out.data.refresh_mhz = u32::try_from(refresh).unwrap_or(0);
                }
            }
            proto::output::DONE => return self.rescale_all(),
            proto::output::SCALE => {
                let scale = side(r.int()?).filter(|&s| s <= crate::scale::MAX_SCALE / crate::scale::UNIT);
                if let (Some(scale), Some(out)) = (scale, out) {
                    out.data.scale = scale;
                }
            }
            // name, description
            _ => {
                r.string()?;
            }
        }
        Ok(())
    }
}
