//! Compositor de mentira para las pruebas: el otro extremo del cable, sin hilos ni relojes. Contesta al
//! arranque como uno de verdad, manda lo que el guion diga y apunta en [`Fake::violations`] lo que el cliente
//! haga mal. La «pantalla» de cada superficie solo se actualiza en las zonas danadas, como la de un compositor:
//! un dano que se quede corto la deja distinta de la sombra.
//!
//! Comparte el codec con el cliente, asi que este se prueba ademas con vectores escritos a mano.

use crate::proto::{self, toplevel};
use crate::wire::{self, Arg, Reader};
use crate::{Error, Rect};
use std::collections::{HashMap, VecDeque};

/// Los descriptores del compositor: como fabrica un archivo para el cliente y como lee su memoria.
pub trait Files {
    type Fd;
    /// Un archivo regular con `bytes`.
    fn file(&mut self, bytes: &[u8]) -> Self::Fd;
    /// `len` bytes desde `offset` de una memoria que mando el cliente.
    fn read(&mut self, fd: &Self::Fd, offset: usize, len: usize) -> Vec<u8>;
    /// Una tuberia: el extremo del que lee el compositor y el de escribir que manda al cliente.
    fn pipe(&mut self) -> (Self::Fd, Self::Fd) {
        unimplemented!("estas pruebas no tienen tuberias")
    }
    /// Escribe en un extremo recibido y lo cierra.
    fn write(&mut self, _fd: Self::Fd, _bytes: &[u8]) {
        unimplemented!("estas pruebas no tienen tuberias")
    }
}

/// Lo que el cliente ha pedido y a las pruebas les interesa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Bind(String, u32),
    Title(String),
    AppId(String),
    MinSize(i32, i32),
    Maximize,
    Unmaximize,
    Minimize,
    Fullscreen,
    Unfullscreen,
    /// `wp_viewport.set_destination`: superficie y tamano logico.
    Destination(usize, i32, i32),
    BufferScale(usize, i32),
    /// Una superficie sin region de entrada.
    NoInput(usize),
    /// Una emergente: superficie, la de su duena, tamano, ancla y desplazamiento.
    Popup {
        surface: usize,
        parent: usize,
        size: (i32, i32),
        at: (i32, i32),
    },
    DestroyPopup(usize),
    /// `wl_pointer.set_cursor`: serie, superficie (si la hay) y punto.
    SetCursor {
        serial: u32,
        surface: Option<usize>,
        hot: (i32, i32),
    },
    SetShape {
        serial: u32,
        shape: u32,
    },
    Move {
        serial: u32,
    },
    Resize {
        serial: u32,
        edges: u32,
    },
    Menu {
        serial: u32,
        x: i32,
        y: i32,
    },
    Ack(u32),
    Pong(u32),
    CreatePool(i32),
    /// Un `commit` con bufer nuevo: tamano y zonas danadas.
    Present {
        width: u32,
        height: u32,
        damage: Vec<Rect>,
    },
    Detach,
    DestroyWindow,
    /// `wl_data_source.offer` y la de la seleccion primaria (`primary`).
    Offer {
        primary: bool,
        mime: String,
    },
    SetSelection {
        primary: bool,
        source: bool,
        serial: u32,
    },
    DestroySource {
        primary: bool,
    },
    Receive {
        primary: bool,
        mime: String,
    },
    Accept(Option<String>),
    Actions(u32, u32),
    Finish,
    DestroyOffer,
    /// Las del metodo de entrada (`zwp_text_input_v3`).
    ImeEnable,
    ImeDisable,
    ImeSurrounding(String, i32, i32),
    /// `content_hint` y `content_purpose`.
    ImeContent(u32, u32),
    ImeArea(i32, i32, i32, i32),
    ImeCommit,
    ImeDestroy,
    /// Encerrar el puntero: superficie y `lifetime`; y soltarlo.
    Lock(usize, u32),
    Unlock,
    RelativeDone,
    Export(usize),
    Unexport,
    /// `xdg_activation_v1.activate`: el testigo y la superficie.
    Activate {
        token: String,
        surface: usize,
    },
}

/// Lo que un escritorio hace por su cuenta, para quien lanza el programa entero contra este: el teclado y
/// el foco a la ventana mas nueva (y a la anterior cuando se va), y contestar a maximizar, pantalla completa,
/// minimizar (`suspended`) y activar.
#[derive(Default)]
struct Desktop {
    keymap: &'static [u8],
    /// Las ventanas a la vista, la del foco la ultima.
    stack: Vec<usize>,
    focused: Option<usize>,
}

/// El tamano de la pantalla, el mismo que anuncia `wl_output`.
const SCREEN: (u32, u32) = (1920, 1080);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Object {
    Display,
    Registry,
    Callback,
    Compositor,
    Shm,
    Pool,
    Buffer,
    Surface(usize),
    Seat,
    Pointer,
    Keyboard,
    Output,
    WmBase,
    XdgSurface(usize),
    Toplevel(usize),
    Popup(usize),
    Positioner,
    Region,
    Viewporter,
    Viewport(usize),
    ScaleManager,
    Fraction(usize),
    ShapeManager,
    ShapeDevice,
    /// Los tres llevan si son de la seleccion primaria.
    DataManager(bool),
    DataDevice(bool),
    DataSource(bool),
    DataOffer(bool),
    TextManager,
    TextInput,
    Constraints,
    Locked,
    RelativeManager,
    Relative,
    Exporter,
    Exported,
    Activation,
}

/// El primer identificador de los que reparte el servidor.
const SERVER_IDS: u32 = 0xFF00_0000;

/// Lo del portapapeles y el arrastre.
struct Transfers<Fd> {
    devices: [u32; 2],
    /// Las fuentes vivas y la que esta puesta en cada seleccion.
    sources: Vec<u32>,
    selection: [Option<u32>; 2],
    /// Lo pedido y sin contestar: el extremo en el que escribir.
    wanted: VecDeque<Fd>,
    /// La oferta de arrastre, lo que ha aceptado y la accion elegida.
    drag: u32,
    accepted: bool,
    action: u32,
}

/// Lo dicho a un `xdg_positioner`.
#[derive(Clone, Copy, Default)]
struct Place {
    size: (i32, i32),
    anchor: (i32, i32),
    offset: (i32, i32),
}

#[derive(Clone, Copy)]
struct Buffer {
    /// Cual de `memory`: sigue ahi aunque el `wl_shm_pool` se destruya y su numero se use de nuevo.
    memory: usize,
    offset: usize,
    width: u32,
    height: u32,
}

/// Una superficie, en el orden en que se crearon.
#[derive(Default)]
pub struct Surface {
    id: u32,
    xdg: u32,
    toplevel: u32,
    attach: Option<u32>,
    damage: Vec<Rect>,
    frame: Option<u32>,
    new_frame: Option<u32>,
    sent: Vec<(u32, u32, u32, bool)>,
    /// Del ultimo `configure` confirmado: tamano obligatorio, si lo hay.
    fixed: Option<(u32, u32)>,
    acked: Option<u32>,
    initial_commit: bool,
    /// El `xdg_popup`, si es una emergente.
    popup: u32,
    viewport: u32,
    fraction: u32,
    /// El tamano logico pedido al `viewport`.
    pub destination: Option<(i32, i32)>,
    pub buffer_scale: i32,
    pub gone: bool,
    /// Minimizada por el escritorio.
    suspended: bool,
    /// Bufer puesto.
    pub mapped: bool,
    /// Lo que se ve: BGRA, filas seguidas.
    pub screen: Vec<u8>,
    pub size: (u32, u32),
}

pub struct Fake<S: Files> {
    pub files: S,
    /// Lo que anuncia el registro: interfaz y version. Se cambia antes de que el cliente pida el registro.
    pub globals: Vec<(&'static str, u32)>,
    pub seat_capabilities: u32,
    /// Contesta `configure(0, 0)` al primer `commit` de una ventana.
    pub auto_configure: bool,
    /// Devuelve cada bufer en cuanto se entrega, como hace Mutter con memoria compartida.
    pub auto_release: bool,
    /// Pone el encierro del puntero en cuanto se pide.
    pub auto_lock: bool,
    /// El identificador que da a una ventana exportada.
    pub handle: &'static str,
    text: u32,
    /// Los `commit` de texto, que son la serie de su `done`.
    text_commits: u32,
    locked: u32,
    relative: u32,
    pub requests: Vec<Request>,
    pub violations: Vec<String>,
    objects: HashMap<u32, Object>,
    highest: u32,
    input: Vec<u8>,
    input_fds: VecDeque<S::Fd>,
    output: Vec<u8>,
    output_fds: Vec<S::Fd>,
    /// Cada `wl_shm_pool` vivo, por su numero, y la memoria de todos los que ha habido, con su tamano.
    pools: HashMap<u32, usize>,
    memory: Vec<(S::Fd, usize)>,
    buffers: HashMap<u32, Buffer>,
    places: HashMap<u32, Place>,
    /// Entregados y sin devolver: superficie, bufer y su contenido al entregarse.
    held: Vec<(usize, u32, Vec<u8>)>,
    pub surfaces: Vec<Surface>,
    seat: u32,
    pointer: u32,
    keyboard: u32,
    wm_base: u32,
    registry: u32,
    outputs: Vec<u32>,
    shape_device: u32,
    serial: u32,
    data: Transfers<S::Fd>,
    desktop: Option<Desktop>,
}

impl<S: Files> Fake<S> {
    pub fn new(files: S) -> Fake<S> {
        Fake {
            files,
            globals: vec![("wl_compositor", 6), ("wl_shm", 2), ("xdg_wm_base", 6), ("wl_seat", 8), ("wl_output", 4)],
            seat_capabilities: proto::seat::HAS_POINTER | proto::seat::HAS_KEYBOARD,
            auto_configure: true,
            auto_release: true,
            auto_lock: true,
            handle: "0b1c2d3e-4f50",
            text: 0,
            text_commits: 0,
            locked: 0,
            relative: 0,
            requests: Vec::new(),
            violations: Vec::new(),
            objects: HashMap::from([(1, Object::Display)]),
            highest: 1,
            input: Vec::new(),
            input_fds: VecDeque::new(),
            output: Vec::new(),
            output_fds: Vec::new(),
            pools: HashMap::new(),
            memory: Vec::new(),
            buffers: HashMap::new(),
            places: HashMap::new(),
            held: Vec::new(),
            surfaces: Vec::new(),
            seat: 0,
            pointer: 0,
            keyboard: 0,
            wm_base: 0,
            registry: 0,
            outputs: Vec::new(),
            shape_device: 0,
            serial: 100,
            data: Transfers { devices: [0; 2], sources: Vec::new(), selection: [None; 2], wanted: VecDeque::new(), drag: 0, accepted: false, action: 0 },
            desktop: None,
        }
    }

    /// Desde ahora se porta como un escritorio (`Desktop`), con `keymap` como mapa de teclado.
    pub fn act_as_desktop(&mut self, keymap: &'static [u8]) {
        self.globals.extend([("wl_data_device_manager", 3), ("wp_viewporter", 1), ("xdg_activation_v1", 1)]);
        self.desktop = Some(Desktop { keymap, ..Desktop::default() });
    }

    /// Si alguna ventana que se ve espera su aviso de fotograma.
    pub fn frame_wanted(&self) -> bool {
        (0..self.surfaces.len()).any(|i| self.surfaces[i].frame.is_some() && !self.surfaces[i].suspended)
    }

    /// Cumple los avisos de las ventanas que se ven.
    pub fn frames(&mut self) {
        for i in 0..self.surfaces.len() {
            if !self.surfaces[i].suspended {
                self.frame(i);
            }
        }
    }

    /// Pone `i` delante con el foco, o la saca de la pila si no `shown`.
    fn stacked(&mut self, i: usize, shown: bool) {
        let Some(desktop) = &mut self.desktop else { return };
        desktop.stack.retain(|&s| s != i);
        if shown {
            desktop.stack.push(i);
        }
        let (old, new) = (desktop.focused, desktop.stack.last().copied());
        if old == new || self.keyboard == 0 {
            return;
        }
        desktop.focused = new;
        if let Some(old) = old.filter(|&o| !self.surfaces[o].gone) {
            self.key_leave(old);
        }
        if let Some(new) = new {
            self.key_enter(new);
        }
    }

    /// La respuesta de un escritorio a lo que pide una ventana.
    fn answer_toplevel(&mut self, i: usize, request: &Request) {
        if self.desktop.is_none() {
            return;
        }
        let (size, state) = match request {
            Request::Maximize => (SCREEN, Some(toplevel::STATE_MAXIMIZED)),
            Request::Fullscreen => (SCREEN, Some(toplevel::STATE_FULLSCREEN)),
            Request::Unmaximize | Request::Unfullscreen => ((0, 0), None),
            Request::Minimize => {
                self.surfaces[i].suspended = true;
                self.stacked(i, false);
                self.configure(i, 0, 0, &[toplevel::STATE_SUSPENDED]);
                return;
            }
            _ => return,
        };
        let states: Vec<u32> = state.into_iter().chain([toplevel::STATE_ACTIVATED]).collect();
        self.configure(i, size.0, size.1, &states);
    }

    /// Lo llegado del cliente.
    pub fn feed(&mut self, bytes: &[u8], fds: impl IntoIterator<Item = S::Fd>) {
        self.input.extend_from_slice(bytes);
        self.input_fds.extend(fds);
        let input = std::mem::take(&mut self.input);
        let mut at = 0;
        while let Ok(Some(head)) = wire::header(&input[at..]) {
            if input.len() - at < head.size {
                break;
            }
            let body = &input[at + wire::HEADER..at + head.size];
            at += head.size;
            if let Err(e) = self.request(head.object, head.opcode, body) {
                self.violations.push(format!("peticion {} de {}: {e}", head.opcode, head.object));
            }
        }
        self.input.extend_from_slice(&input[at..]);
    }

    /// Lo que hay que entregar al cliente.
    pub fn take_output(&mut self) -> (Vec<u8>, Vec<S::Fd>) {
        (std::mem::take(&mut self.output), std::mem::take(&mut self.output_fds))
    }

    pub fn send(&mut self, object: u32, opcode: u16, args: &[Arg<'_>]) {
        if let Err(e) = wire::write(&mut self.output, object, opcode, args) {
            self.violations.push(format!("suceso imposible: {e}"));
        }
    }

    /// Bytes tal cual, para los mensajes rotos.
    pub fn send_raw(&mut self, bytes: &[u8]) {
        self.output.extend_from_slice(bytes);
    }

    fn next_serial(&mut self) -> u32 {
        self.serial += 1;
        self.serial
    }

    fn create(&mut self, id: u32, object: Object) {
        if self.objects.insert(id, object).is_some() || id > self.highest + 1 {
            self.violations.push(format!("identificador {id} mal repartido"));
        }
        self.highest = self.highest.max(id);
    }

    fn destroy(&mut self, id: u32) {
        self.objects.remove(&id);
        self.send(1, proto::display::DELETE_ID, &[Arg::Uint(id)]);
    }

    fn request(&mut self, id: u32, opcode: u16, body: &[u8]) -> Result<(), Error> {
        let object = *self.objects.get(&id).ok_or(Error::Protocol("objeto desconocido"))?;
        let mut r = Reader::new(body);
        match (object, opcode) {
            (Object::Display, proto::display::SYNC) => {
                let callback = r.uint()?;
                self.create(callback, Object::Callback);
                let serial = self.next_serial();
                self.send(callback, 0, &[Arg::Uint(serial)]);
                self.destroy(callback);
            }
            (Object::Display, proto::display::GET_REGISTRY) => {
                let registry = r.uint()?;
                self.create(registry, Object::Registry);
                self.registry = registry;
                for (i, (interface, version)) in self.globals.clone().into_iter().enumerate() {
                    self.send(registry, proto::registry::GLOBAL, &[Arg::Uint(i as u32 + 1), Arg::Str(interface), Arg::Uint(version)]);
                }
            }
            (Object::Registry, proto::registry::BIND) => self.bind(&mut r)?,
            (Object::Compositor, proto::compositor::CREATE_SURFACE) => {
                let surface = r.uint()?;
                self.create(surface, Object::Surface(self.surfaces.len()));
                self.surfaces.push(Surface { id: surface, ..Surface::default() });
            }
            (Object::Shm, proto::shm::CREATE_POOL) => {
                let (pool, size) = (r.uint()?, r.int()?);
                self.create(pool, Object::Pool);
                let fd = self.input_fds.pop_front().ok_or(Error::Protocol("memoria sin descriptor"))?;
                self.pools.insert(pool, self.memory.len());
                self.memory.push((fd, size.max(0) as usize));
                self.requests.push(Request::CreatePool(size));
            }
            (Object::Pool, proto::shm_pool::CREATE_BUFFER) => {
                let buffer = r.uint()?;
                let (offset, width, height, stride) = (r.int()?, r.int()?, r.int()?, r.int()?);
                let format = r.uint()?;
                self.create(buffer, Object::Buffer);
                let memory = *self.pools.get(&id).ok_or(Error::Protocol("memoria desconocida"))?;
                let size = self.memory[memory].1;
                let bytes = i64::from(stride) * i64::from(height) + i64::from(offset);
                let known = format == proto::shm::XRGB8888 || format == proto::shm::ARGB8888;
                if offset < 0 || width <= 0 || height <= 0 || stride != width.saturating_mul(4) || bytes > size as i64 || !known {
                    return Err(Error::Protocol("bufer fuera de su memoria"));
                }
                self.buffers.insert(buffer, Buffer { memory, offset: offset as usize, width: width as u32, height: height as u32 });
            }
            (Object::Pool, proto::shm_pool::DESTROY) => self.destroy(id),
            (Object::Buffer, proto::buffer::DESTROY) => {
                if self.held.iter().any(|h| h.1 == id) {
                    self.violations.push("destruye un bufer sin devolver".into());
                }
                self.destroy(id);
            }
            (Object::Surface(i), _) => self.surface_request(i, opcode, &mut r)?,
            (Object::Seat, proto::seat::GET_POINTER) => {
                self.pointer = r.uint()?;
                self.create(self.pointer, Object::Pointer);
            }
            (Object::Seat, proto::seat::GET_KEYBOARD) => {
                self.keyboard = r.uint()?;
                self.create(self.keyboard, Object::Keyboard);
                if let Some(text) = self.desktop.as_ref().map(|d| d.keymap) {
                    self.keymap(1, text, text.len() as u32);
                    self.repeat_info(0, 0);
                }
            }
            (Object::Seat, proto::seat::RELEASE) | (Object::Pointer, proto::pointer::RELEASE) => self.destroy(id),
            (Object::Keyboard, proto::keyboard::RELEASE) | (Object::Output, proto::output::RELEASE) => self.destroy(id),
            (Object::Pointer, proto::pointer::SET_CURSOR) => {
                let (serial, surface) = (r.uint()?, r.uint()?);
                let hot = (r.int()?, r.int()?);
                let surface = match self.objects.get(&surface) {
                    Some(Object::Surface(i)) => Some(*i),
                    _ if surface == 0 => None,
                    _ => return Err(Error::Protocol("cursor sin superficie")),
                };
                self.requests.push(Request::SetCursor { serial, surface, hot });
            }
            (Object::WmBase, proto::wm_base::CREATE_POSITIONER) => {
                let place = r.uint()?;
                self.create(place, Object::Positioner);
                self.places.insert(place, Place::default());
            }
            (Object::Positioner, _) => {
                let place = self.places.entry(id).or_default();
                match opcode {
                    proto::positioner::DESTROY => self.destroy(id),
                    proto::positioner::SET_SIZE => place.size = (r.int()?, r.int()?),
                    proto::positioner::SET_ANCHOR_RECT => {
                        place.anchor = (r.int()?, r.int()?);
                        if (r.int()?, r.int()?) != (1, 1) {
                            self.violations.push("ancla de otro tamano".into());
                        }
                    }
                    proto::positioner::SET_OFFSET => place.offset = (r.int()?, r.int()?),
                    proto::positioner::SET_ANCHOR | proto::positioner::SET_GRAVITY | proto::positioner::SET_CONSTRAINT_ADJUSTMENT => {
                        r.uint()?;
                    }
                    _ => return Err(Error::Protocol("peticion de posicionador desconocida")),
                }
            }
            (Object::XdgSurface(i), proto::xdg_surface::GET_POPUP) => {
                let (popup, parent, place) = (r.uint()?, r.uint()?, r.uint()?);
                let Some(Object::XdgSurface(parent)) = self.objects.get(&parent).copied() else { return Err(Error::Protocol("sin duena")) };
                if !self.surfaces[parent].mapped {
                    self.violations.push("emergente sobre una superficie sin bufer".into());
                }
                let place = self.places.get(&place).copied().unwrap_or_default();
                let held = &self.surfaces[parent];
                let factor = held.buffer_scale.max(1);
                let (width, height) = held.destination.unwrap_or((held.size.0 as i32 / factor, held.size.1 as i32 / factor));
                if !(0..width).contains(&place.anchor.0) || !(0..height).contains(&place.anchor.1) {
                    self.violations.push(format!("ancla fuera de su duena: {:?} en {width} x {height}", place.anchor));
                }
                self.create(popup, Object::Popup(i));
                self.surfaces[i].popup = popup;
                let at = (place.anchor.0 + place.offset.0, place.anchor.1 + place.offset.1);
                self.requests.push(Request::Popup { surface: i, parent, size: place.size, at });
            }
            (Object::Popup(i), proto::popup::DESTROY) => {
                self.requests.push(Request::DestroyPopup(i));
                self.destroy(id);
            }
            (Object::Compositor, proto::compositor::CREATE_REGION) => {
                let region = r.uint()?;
                self.create(region, Object::Region);
            }
            (Object::Region, proto::region::DESTROY) => self.destroy(id),
            (Object::Viewporter, proto::viewporter::GET_VIEWPORT) => {
                let (viewport, surface) = (r.uint()?, r.uint()?);
                let Some(Object::Surface(i)) = self.objects.get(&surface).copied() else { return Err(Error::Protocol("sin superficie")) };
                self.create(viewport, Object::Viewport(i));
                self.surfaces[i].viewport = viewport;
            }
            (Object::Viewport(i), proto::viewport::SET_DESTINATION) => {
                let (width, height) = (r.int()?, r.int()?);
                self.surfaces[i].destination = Some((width, height));
                self.requests.push(Request::Destination(i, width, height));
            }
            (Object::Viewport(_), proto::viewport::DESTROY) | (Object::Fraction(_), proto::fractional_scale::DESTROY) => self.destroy(id),
            (Object::ScaleManager, proto::scale_manager::GET_FRACTIONAL_SCALE) => {
                let (fraction, surface) = (r.uint()?, r.uint()?);
                let Some(Object::Surface(i)) = self.objects.get(&surface).copied() else { return Err(Error::Protocol("sin superficie")) };
                self.create(fraction, Object::Fraction(i));
                self.surfaces[i].fraction = fraction;
            }
            (Object::ShapeManager, proto::shape_manager::GET_POINTER) => {
                let device = r.uint()?;
                r.uint()?;
                self.shape_device = device;
                self.create(device, Object::ShapeDevice);
            }
            (Object::ShapeDevice, proto::shape_device::SET_SHAPE) => {
                let (serial, shape) = (r.uint()?, r.uint()?);
                self.requests.push(Request::SetShape { serial, shape });
            }
            (Object::ShapeDevice, proto::shape_device::DESTROY) => self.destroy(id),
            (Object::WmBase, proto::wm_base::GET_XDG_SURFACE) => {
                let (xdg, surface) = (r.uint()?, r.uint()?);
                let Some(Object::Surface(i)) = self.objects.get(&surface).copied() else { return Err(Error::Protocol("sin superficie")) };
                self.create(xdg, Object::XdgSurface(i));
                self.surfaces[i].xdg = xdg;
            }
            (Object::WmBase, proto::wm_base::PONG) => {
                let serial = r.uint()?;
                self.requests.push(Request::Pong(serial));
            }
            (Object::XdgSurface(i), proto::xdg_surface::GET_TOPLEVEL) => {
                let top = r.uint()?;
                self.create(top, Object::Toplevel(i));
                self.surfaces[i].toplevel = top;
            }
            (Object::XdgSurface(i), proto::xdg_surface::ACK_CONFIGURE) => {
                let serial = r.uint()?;
                let surface = &mut self.surfaces[i];
                let found = surface.sent.iter().find(|s| s.0 == serial).copied();
                if found.is_none() || surface.acked.is_some_and(|last| serial <= last) {
                    self.violations.push(format!("confirma la serie {serial}, que no toca"));
                } else if let Some((_, width, height, fixed)) = found {
                    surface.fixed = fixed.then_some((width, height));
                }
                surface.acked = Some(serial);
                self.requests.push(Request::Ack(serial));
            }
            (Object::XdgSurface(_), proto::xdg_surface::DESTROY) => self.destroy(id),
            (Object::Toplevel(i), _) => self.toplevel_request(id, i, opcode, &mut r)?,
            (Object::Activation, proto::activation::ACTIVATE) => {
                let token = r.string()?.to_string();
                let surface = r.uint()?;
                let Some(Object::Surface(i)) = self.objects.get(&surface).copied() else { return Err(Error::Protocol("sin superficie")) };
                self.requests.push(Request::Activate { token, surface: i });
                if std::mem::take(&mut self.surfaces[i].suspended) {
                    self.configure(i, 0, 0, &[toplevel::STATE_ACTIVATED]);
                }
                self.stacked(i, true);
            }
            (Object::Activation, proto::activation::DESTROY) => self.destroy(id),
            (Object::DataManager(..) | Object::DataDevice(_) | Object::DataSource(_) | Object::DataOffer(_), _) => {
                self.data_request(id, object, opcode, &mut r)?
            }
            (Object::TextManager | Object::TextInput | Object::Constraints | Object::Locked, _) => self.extra_request(id, object, opcode, &mut r)?,
            (Object::RelativeManager | Object::Relative | Object::Exporter | Object::Exported, _) => self.extra_request(id, object, opcode, &mut r)?,
            _ => return Err(Error::Protocol("peticion desconocida")),
        }
        r.end()
    }

    fn bind(&mut self, r: &mut Reader<'_>) -> Result<(), Error> {
        let (name, interface, version, id) = (r.uint()?, r.string()?, r.uint()?, r.uint()?);
        let offered = self.globals.get(name.wrapping_sub(1) as usize).copied();
        if offered.is_none_or(|(i, v)| i != interface || version == 0 || version > v) {
            self.violations.push(format!("enlaza {interface} {version}, que no se ofrece"));
        }
        self.requests.push(Request::Bind(interface.to_string(), version));
        match interface {
            "wl_compositor" => self.create(id, Object::Compositor),
            "wl_shm" => {
                self.create(id, Object::Shm);
                self.send(id, 0, &[Arg::Uint(proto::shm::XRGB8888)]);
            }
            "xdg_wm_base" => {
                self.create(id, Object::WmBase);
                self.wm_base = id;
            }
            "wl_seat" => {
                self.create(id, Object::Seat);
                self.seat = id;
                self.send(id, proto::seat::CAPABILITIES, &[Arg::Uint(self.seat_capabilities)]);
            }
            "wl_output" => {
                self.create(id, Object::Output);
                let mode = [Arg::Uint(proto::output::MODE_CURRENT), Arg::Int(1920), Arg::Int(1080), Arg::Int(60_000)];
                self.send(id, proto::output::MODE, &mode);
                self.outputs.push(id);
            }
            "wp_viewporter" => self.create(id, Object::Viewporter),
            "xdg_activation_v1" => self.create(id, Object::Activation),
            "wl_data_device_manager" => self.create(id, Object::DataManager(false)),
            "zwp_primary_selection_device_manager_v1" => self.create(id, Object::DataManager(true)),
            "wp_fractional_scale_manager_v1" => self.create(id, Object::ScaleManager),
            "wp_cursor_shape_manager_v1" => self.create(id, Object::ShapeManager),
            "zwp_text_input_manager_v3" => self.create(id, Object::TextManager),
            "zwp_pointer_constraints_v1" => self.create(id, Object::Constraints),
            "zwp_relative_pointer_manager_v1" => self.create(id, Object::RelativeManager),
            "zxdg_exporter_v2" => self.create(id, Object::Exporter),
            _ => return Err(Error::Protocol("enlace de algo que no se conoce")),
        }
        Ok(())
    }

    fn surface_request(&mut self, i: usize, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        match opcode {
            proto::surface::DESTROY => {
                self.held.retain(|h| h.0 != i);
                let id = self.surfaces[i].id;
                self.surfaces[i].mapped = false;
                self.surfaces[i].gone = true;
                self.stacked(i, false);
                // Los avisos de fotograma se van con su superficie.
                for callback in [self.surfaces[i].frame.take(), self.surfaces[i].new_frame.take()].into_iter().flatten() {
                    self.destroy(callback);
                }
                self.destroy(id);
            }
            proto::surface::ATTACH => {
                let buffer = r.uint()?;
                r.int()?;
                r.int()?;
                self.surfaces[i].attach = Some(buffer);
            }
            proto::surface::DAMAGE_BUFFER => {
                let rect = Rect::new(r.int()?, r.int()?, r.int()?, r.int()?);
                self.surfaces[i].damage.push(rect);
            }
            proto::surface::SET_INPUT_REGION => {
                r.uint()?;
                self.requests.push(Request::NoInput(i));
            }
            proto::surface::SET_BUFFER_SCALE => {
                let scale = r.int()?;
                self.surfaces[i].buffer_scale = scale;
                self.requests.push(Request::BufferScale(i, scale));
            }
            proto::surface::FRAME => {
                let callback = r.uint()?;
                self.create(callback, Object::Callback);
                self.surfaces[i].new_frame = Some(callback);
            }
            proto::surface::COMMIT => self.commit(i)?,
            _ => return Err(Error::Protocol("peticion de superficie desconocida")),
        }
        Ok(())
    }

    fn commit(&mut self, i: usize) -> Result<(), Error> {
        if let Some(frame) = self.surfaces[i].new_frame.take() {
            self.surfaces[i].frame = Some(frame);
        }
        let damage = std::mem::take(&mut self.surfaces[i].damage);
        match self.surfaces[i].attach.take() {
            Some(0) => {
                self.requests.push(Request::Detach);
                let s = &mut self.surfaces[i];
                (s.mapped, s.initial_commit, s.acked, s.fixed) = (false, false, None, None);
                s.sent.clear();
                self.held.retain(|h| h.0 != i);
                self.stacked(i, false);
            }
            Some(id) => self.present(i, id, damage)?,
            None => {
                let s = &mut self.surfaces[i];
                if !std::mem::replace(&mut s.initial_commit, true) && (s.toplevel != 0 || s.popup != 0) && self.auto_configure {
                    self.configure(i, 0, 0, &[]);
                }
            }
        }
        Ok(())
    }

    fn present(&mut self, i: usize, id: u32, damage: Vec<Rect>) -> Result<(), Error> {
        let buffer = *self.buffers.get(&id).ok_or(Error::Protocol("bufer desconocido"))?;
        let surface = &self.surfaces[i];
        let size = (buffer.width, buffer.height);
        if surface.acked.is_none() && surface.xdg != 0 {
            self.violations.push("pone un bufer sin haber confirmado".into());
        }
        // Con `viewport` o escala entera, lo que se compara es lo que ocupa.
        let shown = surface.destination.map(|d| (d.0 as u32, d.1 as u32));
        let factor = surface.buffer_scale.max(1) as u32;
        let shown = shown.unwrap_or((size.0 / factor, size.1 / factor));
        if size.0 % factor != 0 || size.1 % factor != 0 {
            self.violations.push(format!("bufer {size:?} que no es multiplo de su escala {factor}"));
        }
        if surface.fixed.is_some_and(|fixed| fixed != shown) {
            self.violations.push(format!("maximizada pide {:?} y llega {size:?}", surface.fixed));
        }
        if self.held.iter().any(|h| h.1 == id) {
            self.violations.push("vuelve a poner un bufer sin devolver".into());
        }
        let stride = buffer.width as usize * 4;
        let (fd, _) = &self.memory[buffer.memory];
        let pixels = self.files.read(fd, buffer.offset, stride * buffer.height as usize);
        let surface = &mut self.surfaces[i];
        if surface.size != size || !surface.mapped {
            surface.screen = pixels.clone();
            surface.size = size;
        } else {
            for r in &damage {
                if r.x < 0 || r.y < 0 || r.x + r.width > size.0 as i32 || r.y + r.height > size.1 as i32 {
                    self.violations.push(format!("dano fuera del bufer: {r:?}"));
                    continue;
                }
                for row in r.y..r.y + r.height {
                    let at = row as usize * stride + r.x as usize * 4;
                    let range = at..at + r.width as usize * 4;
                    surface.screen[range.clone()].copy_from_slice(&pixels[range]);
                }
            }
        }
        let first = !std::mem::replace(&mut surface.mapped, true);
        let window = surface.toplevel != 0 && !surface.suspended;
        self.requests.push(Request::Present { width: size.0, height: size.1, damage });
        if first && window {
            self.stacked(i, true);
        }
        self.held.push((i, id, pixels));
        if self.auto_release {
            self.release();
        }
        Ok(())
    }

    fn toplevel_request(&mut self, id: u32, i: usize, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        let request = match opcode {
            toplevel::DESTROY => {
                self.destroy(id);
                Request::DestroyWindow
            }
            toplevel::SET_TITLE => Request::Title(r.string()?.to_string()),
            toplevel::SET_APP_ID => Request::AppId(r.string()?.to_string()),
            toplevel::SET_MIN_SIZE => Request::MinSize(r.int()?, r.int()?),
            toplevel::SET_MAXIMIZED => Request::Maximize,
            toplevel::UNSET_MAXIMIZED => Request::Unmaximize,
            toplevel::SET_MINIMIZED => Request::Minimize,
            toplevel::SET_FULLSCREEN => {
                r.uint()?;
                Request::Fullscreen
            }
            toplevel::UNSET_FULLSCREEN => Request::Unfullscreen,
            toplevel::MOVE => {
                r.uint()?;
                Request::Move { serial: r.uint()? }
            }
            toplevel::RESIZE => {
                r.uint()?;
                Request::Resize { serial: r.uint()?, edges: r.uint()? }
            }
            toplevel::SHOW_WINDOW_MENU => {
                r.uint()?;
                Request::Menu { serial: r.uint()?, x: r.int()?, y: r.int()? }
            }
            _ => return Err(Error::Protocol("peticion de ventana desconocida")),
        };
        self.answer_toplevel(i, &request);
        self.requests.push(request);
        Ok(())
    }

    fn data_request(&mut self, id: u32, object: Object, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        match object {
            Object::DataManager(primary) => match opcode {
                proto::data_manager::CREATE_SOURCE => {
                    let source = r.uint()?;
                    self.create(source, Object::DataSource(primary));
                    self.data.sources.push(source);
                }
                proto::data_manager::GET_DEVICE => {
                    let device = r.uint()?;
                    r.uint()?;
                    self.create(device, Object::DataDevice(primary));
                    self.data.devices[usize::from(primary)] = device;
                }
                _ => return Err(Error::Protocol("peticion del gestor de datos desconocida")),
            },
            Object::DataDevice(primary) => {
                let set = if primary { proto::primary_device::SET_SELECTION } else { proto::data_device::SET_SELECTION };
                let release = if primary { proto::primary_device::DESTROY } else { proto::data_device::RELEASE };
                if opcode == set {
                    let (source, serial) = (r.uint()?, r.uint()?);
                    if (source != 0 && !self.data.sources.contains(&source)) || serial == 0 {
                        self.violations.push(format!("seleccion con la fuente {source} y la serie {serial}"));
                    }
                    self.data.selection[usize::from(primary)] = (source != 0).then_some(source);
                    self.requests.push(Request::SetSelection { primary, source: source != 0, serial });
                } else if opcode == release {
                    self.destroy(id);
                } else {
                    return Err(Error::Protocol("peticion del dispositivo de datos desconocida"));
                }
            }
            Object::DataSource(primary) => {
                let destroy = if primary { proto::primary_source::DESTROY } else { proto::data_source::DESTROY };
                if opcode == destroy {
                    self.data.sources.retain(|&s| s != id);
                    self.data.selection.iter_mut().filter(|s| **s == Some(id)).for_each(|s| *s = None);
                    self.requests.push(Request::DestroySource { primary });
                    self.destroy(id);
                } else if opcode == proto::data_source::OFFER {
                    let mime = r.string()?.to_string();
                    self.requests.push(Request::Offer { primary, mime });
                } else {
                    return Err(Error::Protocol("peticion de fuente desconocida"));
                }
            }
            Object::DataOffer(primary) => {
                let (receive, destroy) = if primary { (0, 1) } else { (1, 2) };
                if opcode == receive {
                    let mime = r.string()?.to_string();
                    let fd = self.input_fds.pop_front().ok_or(Error::Protocol("lectura sin descriptor"))?;
                    self.data.wanted.push_back(fd);
                    self.requests.push(Request::Receive { primary, mime });
                } else if opcode == destroy {
                    // Los de la mitad del servidor no llevan `delete_id`.
                    self.objects.remove(&id);
                    self.requests.push(Request::DestroyOffer);
                } else if opcode == proto::data_offer::ACCEPT && !primary {
                    r.uint()?;
                    let mime = r.foreign_string()?;
                    let mime = (!mime.is_empty()).then(|| String::from_utf8_lossy(mime).into_owned());
                    self.data.accepted = mime.is_some();
                    self.requests.push(Request::Accept(mime));
                } else if opcode == proto::data_offer::SET_ACTIONS && !primary {
                    self.requests.push(Request::Actions(r.uint()?, r.uint()?));
                } else if opcode == proto::data_offer::FINISH && !primary {
                    if !self.data.accepted || self.data.action == 0 {
                        self.violations.push("termina un arrastre que no habia aceptado".into());
                    }
                    self.requests.push(Request::Finish);
                } else {
                    return Err(Error::Protocol("peticion de oferta desconocida"));
                }
            }
            _ => return Err(Error::Protocol("peticion desconocida")),
        }
        Ok(())
    }

    /// Lo del metodo de entrada, el puntero encerrado y la exportacion.
    fn extra_request(&mut self, id: u32, object: Object, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        use proto::{constraints, exported, exporter, locked_pointer, relative_manager, relative_pointer, text_input, text_manager};
        let surface_of = |objects: &HashMap<u32, Object>, id: u32| match objects.get(&id) {
            Some(Object::Surface(i)) => Ok(*i),
            _ => Err(Error::Protocol("sin superficie")),
        };
        let request = match (object, opcode) {
            (Object::TextManager, text_manager::GET_TEXT_INPUT) => {
                self.text = r.uint()?;
                r.uint()?;
                self.text_commits = 0;
                self.create(self.text, Object::TextInput);
                return Ok(());
            }
            (Object::TextInput, text_input::DESTROY) => {
                self.destroy(id);
                Request::ImeDestroy
            }
            (Object::TextInput, text_input::ENABLE) => Request::ImeEnable,
            (Object::TextInput, text_input::DISABLE) => Request::ImeDisable,
            (Object::TextInput, text_input::SET_SURROUNDING_TEXT) => Request::ImeSurrounding(r.string()?.to_string(), r.int()?, r.int()?),
            (Object::TextInput, text_input::SET_CONTENT_TYPE) => Request::ImeContent(r.uint()?, r.uint()?),
            (Object::TextInput, text_input::SET_CURSOR_RECTANGLE) => Request::ImeArea(r.int()?, r.int()?, r.int()?, r.int()?),
            (Object::TextInput, text_input::COMMIT) => {
                self.text_commits += 1;
                Request::ImeCommit
            }
            (Object::Constraints, constraints::LOCK_POINTER) => {
                let (lock, surface, _pointer, region, lifetime) = (r.uint()?, r.uint()?, r.uint()?, r.uint()?, r.uint()?);
                let surface = surface_of(&self.objects, surface)?;
                if self.locked != 0 || region != 0 {
                    self.violations.push("encierra dos veces el puntero".into());
                }
                self.locked = lock;
                self.create(lock, Object::Locked);
                if self.auto_lock {
                    self.send(lock, locked_pointer::LOCKED, &[]);
                }
                Request::Lock(surface, lifetime)
            }
            (Object::Locked, locked_pointer::DESTROY) => {
                self.locked = 0;
                self.destroy(id);
                Request::Unlock
            }
            (Object::RelativeManager, relative_manager::GET_RELATIVE_POINTER) => {
                self.relative = r.uint()?;
                r.uint()?;
                self.create(self.relative, Object::Relative);
                return Ok(());
            }
            (Object::Relative, relative_pointer::DESTROY) => {
                self.relative = 0;
                self.destroy(id);
                Request::RelativeDone
            }
            (Object::Exporter, exporter::EXPORT_TOPLEVEL) => {
                let (exported, surface) = (r.uint()?, r.uint()?);
                let surface = surface_of(&self.objects, surface)?;
                self.create(exported, Object::Exported);
                self.send(exported, exported::HANDLE, &[Arg::Str(self.handle)]);
                Request::Export(surface)
            }
            (Object::Exported, exported::DESTROY) => {
                self.destroy(id);
                Request::Unexport
            }
            _ => return Err(Error::Protocol("peticion desconocida")),
        };
        self.requests.push(request);
        Ok(())
    }

    /// El foco del texto entra en una superficie o sale de ella.
    pub fn text_focus(&mut self, i: usize, entered: bool) {
        let opcode = if entered { proto::text_input::ENTER } else { proto::text_input::LEAVE };
        self.send(self.text, opcode, &[Arg::Uint(self.surfaces[i].id)]);
    }

    /// Un suceso cualquiera del texto.
    pub fn text_event(&mut self, opcode: u16, args: &[Arg<'_>]) {
        self.send(self.text, opcode, args);
    }

    /// Un grupo entero: borrado, texto confirmado y composicion (con el cursor), y su `done`.
    pub fn compose(&mut self, delete: (u32, u32), commit: Option<&str>, preedit: Option<(&str, i32)>) {
        use proto::text_input;
        if delete != (0, 0) {
            self.send(self.text, text_input::DELETE_SURROUNDING_TEXT, &[Arg::Uint(delete.0), Arg::Uint(delete.1)]);
        }
        if let Some(text) = commit {
            self.send(self.text, text_input::COMMIT_STRING, &[Arg::Str(text)]);
        }
        if let Some((text, cursor)) = preedit {
            self.send(self.text, text_input::PREEDIT_STRING, &[Arg::Str(text), Arg::Int(cursor), Arg::Int(cursor)]);
        }
        self.send(self.text, text_input::DONE, &[Arg::Uint(self.text_commits)]);
    }

    /// El compositor pone o quita el encierro.
    pub fn locked(&mut self, on: bool) {
        let opcode = if on { proto::locked_pointer::LOCKED } else { proto::locked_pointer::UNLOCKED };
        self.send(self.locked, opcode, &[]);
    }

    /// Un movimiento relativo: acelerado y sin acelerar, en 256avos.
    pub fn relative(&mut self, accelerated: (i32, i32), raw: (i32, i32)) {
        let args = [Arg::Uint(0), Arg::Uint(1), Arg::Int(accelerated.0), Arg::Int(accelerated.1), Arg::Int(raw.0), Arg::Int(raw.1)];
        self.send(self.relative, proto::relative_pointer::RELATIVE_MOTION, &args);
    }

    // ----- lo que manda el guion -----

    /// Presenta una oferta nueva con esos tipos, sin decir aun de que es. Usa el identificador libre mas bajo,
    /// como un servidor de verdad.
    pub fn introduce(&mut self, primary: bool, types: &[&[u8]]) -> u32 {
        let mut id = SERVER_IDS;
        while self.objects.contains_key(&id) {
            id += 1;
        }
        self.objects.insert(id, Object::DataOffer(primary));
        let device = self.data.devices[usize::from(primary)];
        self.send(device, proto::data_device::DATA_OFFER, &[Arg::Uint(id)]);
        for mime in types {
            // Con su NUL, como lo escribe un cliente; los bytes son los que sean.
            let bytes = [mime, &[0][..]].concat();
            self.send(id, proto::data_offer::OFFER, &[Arg::Array(&bytes)]);
        }
        id
    }

    /// La seleccion pasa a ser una oferta de otra aplicacion con esos tipos; sin tipos, ninguna.
    pub fn select(&mut self, primary: bool, types: &[&str]) {
        let bytes: Vec<&[u8]> = types.iter().map(|t| t.as_bytes()).collect();
        let id = if types.is_empty() { 0 } else { self.introduce(primary, &bytes) };
        let opcode = if primary { proto::primary_device::SELECTION } else { proto::data_device::SELECTION };
        self.send(self.data.devices[usize::from(primary)], opcode, &[Arg::Uint(id)]);
    }

    /// Un suceso cualquiera del dispositivo de datos.
    pub fn device_event(&mut self, primary: bool, opcode: u16, args: &[Arg<'_>]) {
        self.send(self.data.devices[usize::from(primary)], opcode, args);
    }

    /// Un suceso cualquiera de la fuente de lo copiado, si hay alguna.
    pub fn source_event(&mut self, primary: bool, opcode: u16, args: &[Arg<'_>]) {
        if let Some(source) = self.data.selection[usize::from(primary)] {
            self.send(source, opcode, args);
        }
    }

    /// Cuantas lecturas esperan respuesta.
    pub fn wanted(&self) -> usize {
        self.data.wanted.len()
    }

    /// Contesta la lectura mas antigua y cierra.
    pub fn answer(&mut self, bytes: &[u8]) {
        if let Some(fd) = self.data.wanted.pop_front() {
            self.files.write(fd, bytes);
        }
    }

    /// Otra aplicacion pega lo nuestro: devuelve el extremo del que leer.
    pub fn paste(&mut self, primary: bool, mime: &str) -> Option<S::Fd> {
        let source = self.data.selection[usize::from(primary)]?;
        let (read, write) = self.files.pipe();
        let opcode = if primary { proto::primary_source::SEND } else { proto::data_source::SEND };
        self.send(source, opcode, &[Arg::Str(mime)]);
        self.output_fds.push(write);
        Some(read)
    }

    /// Otra aplicacion copia algo: lo nuestro deja de estar.
    pub fn cancel(&mut self, primary: bool) {
        if let Some(source) = self.data.selection[usize::from(primary)].take() {
            let opcode = if primary { proto::primary_source::CANCELLED } else { proto::data_source::CANCELLED };
            self.send(source, opcode, &[]);
        }
    }

    pub fn drag_enter(&mut self, i: usize, x: i32, y: i32, types: &[&str]) -> u32 {
        let bytes: Vec<&[u8]> = types.iter().map(|t| t.as_bytes()).collect();
        let offer = self.introduce(false, &bytes);
        (self.data.drag, self.data.accepted, self.data.action) = (offer, false, 0);
        let serial = self.next_serial();
        let args = [Arg::Uint(serial), Arg::Uint(self.surfaces[i].id), Self::fixed(x), Self::fixed(y), Arg::Uint(offer)];
        self.send(self.data.devices[0], proto::data_device::ENTER, &args);
        offer
    }

    /// El compositor elige la accion del arrastre.
    pub fn drag_action(&mut self, action: u32) {
        self.data.action = action;
        self.send(self.data.drag, proto::data_offer::ACTION, &[Arg::Uint(action)]);
    }

    pub fn drag_motion(&mut self, x: i32, y: i32) {
        self.send(self.data.devices[0], proto::data_device::MOTION, &[Arg::Uint(0), Self::fixed(x), Self::fixed(y)]);
    }

    pub fn drag_leave(&mut self) {
        self.send(self.data.devices[0], proto::data_device::LEAVE, &[]);
    }

    pub fn drag_drop(&mut self) {
        self.send(self.data.devices[0], proto::data_device::DROP, &[]);
    }

    // ----- lo del puntero, el teclado y las pantallas -----

    /// El `xdg_toplevel` de una superficie y el `wl_seat` enlazado, para mandar sucesos a mano.
    pub fn toplevel_of(&self, i: usize) -> u32 {
        self.surfaces[i].toplevel
    }

    /// El `xdg_popup` y el `wp_fractional_scale_v1` de una superficie.
    pub fn popup_of(&self, i: usize) -> u32 {
        self.surfaces[i].popup
    }

    pub fn fraction_of(&self, i: usize) -> u32 {
        self.surfaces[i].fraction
    }

    pub fn seat(&self) -> u32 {
        self.seat
    }

    pub fn configure(&mut self, i: usize, width: u32, height: u32, states: &[u32]) -> u32 {
        let serial = self.next_serial();
        let words: Vec<u8> = states.iter().flat_map(|s| s.to_ne_bytes()).collect();
        let fixed = states.iter().any(|&s| s == toplevel::STATE_MAXIMIZED || s == toplevel::STATE_FULLSCREEN);
        let (top, popup, xdg) = (self.surfaces[i].toplevel, self.surfaces[i].popup, self.surfaces[i].xdg);
        // Lo que se exige a una ventana maximizada es el tamano logico.
        self.surfaces[i].sent.push((serial, width, height, fixed));
        if top != 0 {
            self.send(top, toplevel::CONFIGURE, &[Arg::Int(width as i32), Arg::Int(height as i32), Arg::Array(&words)]);
        } else {
            self.send(popup, proto::popup::CONFIGURE, &[Arg::Int(0), Arg::Int(0), Arg::Int(width as i32), Arg::Int(height as i32)]);
        }
        self.send(xdg, proto::xdg_surface::CONFIGURE, &[Arg::Uint(serial)]);
        serial
    }

    pub fn bounds(&mut self, i: usize, width: i32, height: i32) {
        self.send(self.surfaces[i].toplevel, toplevel::CONFIGURE_BOUNDS, &[Arg::Int(width), Arg::Int(height)]);
    }

    pub fn close(&mut self, i: usize) {
        self.send(self.surfaces[i].toplevel, toplevel::CLOSE, &[]);
    }

    /// Cumple el aviso de fotograma pendiente.
    pub fn frame(&mut self, i: usize) {
        if let Some(callback) = self.surfaces[i].frame.take() {
            self.send(callback, 0, &[Arg::Uint(0)]);
            self.destroy(callback);
        }
    }

    /// Devuelve el bufer entregado hace mas tiempo, tras comprobar que no se ha escrito en el.
    pub fn release(&mut self) {
        if self.held.is_empty() {
            return;
        }
        let (_, id, pixels) = self.held.remove(0);
        if let Some(buffer) = self.buffers.get(&id).copied()
            && let Some((fd, _)) = self.memory.get(buffer.memory)
            && self.files.read(fd, buffer.offset, pixels.len()) != pixels
        {
            self.violations.push("escribe en un bufer sin devolver".into());
        }
        self.send(id, proto::buffer::RELEASE, &[]);
    }

    pub fn popup_done(&mut self, i: usize) {
        self.send(self.surfaces[i].popup, proto::popup::POPUP_DONE, &[]);
    }

    pub fn preferred_scale(&mut self, i: usize, scale: u32) {
        self.send(self.surfaces[i].fraction, proto::fractional_scale::PREFERRED_SCALE, &[Arg::Uint(scale)]);
    }

    /// `wl_surface.preferred_buffer_scale`.
    pub fn preferred_buffer_scale(&mut self, i: usize, factor: i32) {
        self.send(self.surfaces[i].id, proto::surface::PREFERRED_BUFFER_SCALE, &[Arg::Int(factor)]);
    }

    /// La ventana entra en el monitor `output` (en el orden en que se enlazaron) o sale de el.
    pub fn surface_output(&mut self, i: usize, output: usize, entered: bool) {
        let opcode = if entered { proto::surface::ENTER } else { proto::surface::LEAVE };
        self.send(self.surfaces[i].id, opcode, &[Arg::Uint(self.outputs[output])]);
    }

    /// Escala entera, giro y modo de un monitor, con su `done`.
    pub fn output(&mut self, output: usize, scale: i32, transform: i32, (width, height): (i32, i32)) {
        let id = self.outputs[output];
        let geometry = [Arg::Int(0), Arg::Int(0), Arg::Int(0), Arg::Int(0), Arg::Int(0), Arg::Str("m"), Arg::Str("m"), Arg::Int(transform)];
        self.send(id, proto::output::GEOMETRY, &geometry);
        self.send(id, proto::output::MODE, &[Arg::Uint(proto::output::MODE_CURRENT), Arg::Int(width), Arg::Int(height), Arg::Int(75_000)]);
        self.send(id, proto::output::SCALE, &[Arg::Int(scale)]);
        self.send(id, proto::output::DONE, &[]);
    }

    /// Un global que desaparece, por su nombre.
    pub fn remove_global(&mut self, name: u32) {
        self.send(self.registry, proto::registry::GLOBAL_REMOVE, &[Arg::Uint(name)]);
    }

    /// Los `len` primeros bytes del bufer de la imagen que tiene puesta una superficie.
    pub fn pixels(&self, i: usize) -> &[u8] {
        &self.surfaces[i].screen
    }

    pub fn ping(&mut self) -> u32 {
        let serial = self.next_serial();
        self.send(self.wm_base, proto::wm_base::PING, &[Arg::Uint(serial)]);
        serial
    }

    fn fixed(v: i32) -> Arg<'static> {
        Arg::Int(v * 256)
    }

    pub fn pointer_enter(&mut self, i: usize, x: i32, y: i32) {
        let serial = self.next_serial();
        let surface = self.surfaces[i].id;
        self.send(self.pointer, proto::pointer::ENTER, &[Arg::Uint(serial), Arg::Uint(surface), Self::fixed(x), Self::fixed(y)]);
        self.pointer_frame();
    }

    pub fn pointer_leave(&mut self, i: usize) {
        let serial = self.next_serial();
        let surface = self.surfaces[i].id;
        self.send(self.pointer, proto::pointer::LEAVE, &[Arg::Uint(serial), Arg::Uint(surface)]);
        self.pointer_frame();
    }

    pub fn motion(&mut self, x: i32, y: i32) {
        self.send(self.pointer, proto::pointer::MOTION, &[Arg::Uint(0), Self::fixed(x), Self::fixed(y)]);
        self.pointer_frame();
    }

    /// `code`: `BTN_*` de evdev. Devuelve la serie.
    pub fn button(&mut self, code: u32, pressed: bool, time: u32) -> u32 {
        let serial = self.next_serial();
        let args = [Arg::Uint(serial), Arg::Uint(time), Arg::Uint(code), Arg::Uint(u32::from(pressed))];
        self.send(self.pointer, proto::pointer::BUTTON, &args);
        self.pointer_frame();
        serial
    }

    pub fn pointer_frame(&mut self) {
        self.send(self.pointer, proto::pointer::FRAME, &[]);
    }

    /// Un suceso cualquiera del puntero.
    pub fn pointer_event(&mut self, opcode: u16, args: &[Arg<'_>]) {
        self.send(self.pointer, opcode, args);
    }

    pub fn keymap(&mut self, format: u32, text: &[u8], size: u32) {
        let fd = self.files.file(text);
        self.send(self.keyboard, proto::keyboard::KEYMAP, &[Arg::Uint(format), Arg::Uint(size)]);
        self.output_fds.push(fd);
    }

    pub fn key_enter(&mut self, i: usize) {
        let serial = self.next_serial();
        let surface = self.surfaces[i].id;
        self.send(self.keyboard, proto::keyboard::ENTER, &[Arg::Uint(serial), Arg::Uint(surface), Arg::Array(&[])]);
    }

    pub fn key_leave(&mut self, i: usize) {
        let serial = self.next_serial();
        let surface = self.surfaces[i].id;
        self.send(self.keyboard, proto::keyboard::LEAVE, &[Arg::Uint(serial), Arg::Uint(surface)]);
    }

    pub fn key(&mut self, code: u32, pressed: bool) {
        let serial = self.next_serial();
        self.send(self.keyboard, proto::keyboard::KEY, &[Arg::Uint(serial), Arg::Uint(0), Arg::Uint(code), Arg::Uint(u32::from(pressed))]);
    }

    pub fn modifiers(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
        let serial = self.next_serial();
        let args = [Arg::Uint(serial), Arg::Uint(depressed), Arg::Uint(latched), Arg::Uint(locked), Arg::Uint(group)];
        self.send(self.keyboard, proto::keyboard::MODIFIERS, &args);
    }

    pub fn repeat_info(&mut self, rate: i32, delay: i32) {
        self.send(self.keyboard, proto::keyboard::REPEAT_INFO, &[Arg::Int(rate), Arg::Int(delay)]);
    }
}
