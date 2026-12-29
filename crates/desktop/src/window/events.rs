//! El lado del compositor de las ventanas de Linux: su socket, lo que se pone al cliente de Wayland
//! (`sillar_wayland`: memoria compartida, el mapa de teclado y el tema de cursores), las tablas de Compose, los
//! pasos del bucle y la traduccion de lo que llega a los sucesos, con el teclado de `sillar_xkb`.

use super::kernel::{Inbox, Kernel, Memory};
use super::panel::MediaPanel;
use super::{Event, HitArea, Image, KeyEvent, Modifiers, MouseButton, Rect, SizeState, TimerId, WindowEvent, WindowId};
use crate::{bus, read_data, wayland_socket};
use sillar_wayland::{self as wl, Client, Platform};
use sillar_xkb::{Keyboard, Stroke};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Lo que se espera al compositor al conectar y al crear una ventana.
pub(crate) const PATIENCE: Duration = Duration::from_secs(10);
/// Bytes de una lectura y lecturas seguidas como mucho: un compositor que no calle no deja sin turno al resto.
const CHUNK: usize = 4096;
const READS: usize = 64;

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

pub(crate) struct System(&'static dyn Kernel);

impl Platform for System {
    type Fd = OwnedFd;
    type Pool = Box<dyn Memory>;
    type Pipe = File;

    fn pipe(&mut self) -> io::Result<(File, OwnedFd)> {
        let (read, write) = io::pipe()?;
        let read = OwnedFd::from(read);
        self.0.set_nonblocking(&read)?;
        Ok((read.into(), write.into()))
    }

    fn writer(&mut self, fd: OwnedFd) -> io::Result<File> {
        self.0.set_nonblocking(&fd)?;
        Ok(fd.into())
    }

    fn create_pool(&mut self, len: usize) -> io::Result<(Box<dyn Memory>, OwnedFd)> {
        self.0.create_memory(len)
    }

    fn write_pool(&mut self, pool: &Box<dyn Memory>, offset: usize, data: &[u8]) -> io::Result<()> {
        pool.write(offset, data)
    }

    fn read_file(&mut self, fd: OwnedFd, len: usize) -> io::Result<Vec<u8>> {
        let file = File::from(fd);
        // Con `pread` sobre un archivo: ni una tuberia puede dejar esperando ni un recorte mata al lector.
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "el mapa de teclado no es un archivo"));
        }
        let mut bytes = vec![0; len];
        file.read_exact_at(&mut bytes, 0)?;
        Ok(bytes)
    }

    fn cursor(&mut self, names: &[&str], scale: u32) -> Option<wl::CursorImage> {
        wl::xcursor::load(names, scale, &variable, &mut |path| read_data(path, wl::xcursor::MAX_CURSOR_FILE))
    }
}

/// El socket que dicen `WAYLAND_DISPLAY` (por defecto `wayland-0`) y `XDG_RUNTIME_DIR`.
pub(crate) fn connect() -> io::Result<UnixStream> {
    wayland_socket(|name| std::env::var_os(name))
}

/// Manda lo que quepa sin esperar. `true`: queda algo.
fn flush(kernel: &dyn Kernel, socket: &UnixStream, client: &RefCell<Client<System>>) -> io::Result<bool> {
    let mut client = client.borrow_mut();
    loop {
        let (bytes, fds) = client.output();
        if bytes.is_empty() {
            return Ok(false);
        }
        let count = fds.len().min(kernel.stream_fds());
        // Con mas descriptores de los que caben, poco texto por envio: ninguno puede llegar despues del
        // mensaje que lo usa.
        let len = if count < fds.len() { bytes.len().min(16) } else { bytes.len() };
        match kernel.send_stream(socket, &bytes[..len], &fds[..count]) {
            Ok(sent) => client.sent(sent, count),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(true),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// Lee lo que haya y se lo da al cliente. Un corte del compositor es un error, despues de atender lo que
/// dejo dicho.
fn read(kernel: &dyn Kernel, socket: &UnixStream, client: &RefCell<Client<System>>) -> io::Result<()> {
    let mut buf = [0; CHUNK];
    for _ in 0..READS {
        let mut fds = Vec::new();
        match kernel.receive_stream(socket, &mut buf, &mut fds) {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::BrokenPipe, "el compositor ha cerrado la conexion")),
            Ok(n) => client.borrow_mut().receive(&buf[..n], fds)?,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// El aviso de despertar: un byte en un socket propio, y solo uno sin atender.
pub(crate) struct Wake {
    pub(crate) write: UnixStream,
    pub(crate) pending: AtomicBool,
    pub(crate) alive: AtomicBool,
}

pub(crate) struct Timer {
    pub(crate) id: usize,
    pub(crate) interval: Duration,
    pub(crate) due: Instant,
}

/// Lo que comparten el bucle y sus ventanas. Ningun prestamo sigue abierto al llamar al manejador ni a quien
/// pinta: desde ellos se puede usar cualquier metodo.
pub(crate) struct Shared {
    pub(crate) kernel: &'static dyn Kernel,
    pub(crate) socket: UnixStream,
    /// Sin compositor, el otro extremo de `socket`: nadie escribe en el, y abierto no llega nunca nada.
    _unheard: Option<UnixStream>,
    pub(crate) client: RefCell<wl::Client<System>>,
    pub(crate) keyboard: RefCell<Keyboard>,
    /// Aun no se han buscado las tablas de Compose.
    pub(crate) compose_wanted: Cell<bool>,
    pub(crate) queue: RefCell<VecDeque<Event>>,
    pub(crate) timers: RefCell<Vec<Timer>>,
    pub(crate) next_timer: Cell<usize>,
    /// La ventana con el teclado.
    pub(crate) focus: Cell<Option<u32>>,
    pub(crate) wake: Arc<Wake>,
    pub(crate) woken: UnixStream,
    pub(crate) quit: Cell<bool>,
    pub(crate) running: Cell<bool>,
    /// La imagen que hemos copiado y el numero de cambio con el que quedo: leer una ajena no se sabe.
    pub(crate) image: RefCell<Option<(u32, Image)>>,
    /// Quien sigue los ajustes del escritorio.
    pub(crate) desktop: RefCell<Option<bus::Watcher>>,
    pub(crate) media: RefCell<MediaPanel>,
    /// El socket por el que otro proceso nos manda datos, y por donde los entrega su hilo.
    pub(crate) listening: RefCell<Option<Inbox>>,
    /// El testigo de activacion del ultimo mensaje, sin gastar.
    pub(crate) activation: RefCell<Option<String>>,
}

impl Shared {
    pub(crate) fn connect(kernel: &'static dyn Kernel, socket: UnixStream) -> io::Result<Shared> {
        let shared = Shared::over(kernel, socket, wl::Client::new(System(kernel))?, None)?;
        let deadline = Instant::now() + PATIENCE;
        while !shared.client.borrow().ready() {
            shared.wait_for(deadline)?;
        }
        Ok(shared)
    }

    pub(crate) fn headless(kernel: &'static dyn Kernel) -> io::Result<Shared> {
        let (socket, unheard) = UnixStream::pair()?;
        Shared::over(kernel, socket, wl::Client::headless(System(kernel)), Some(unheard))
    }

    fn over(kernel: &'static dyn Kernel, socket: UnixStream, client: wl::Client<System>, unheard: Option<UnixStream>) -> io::Result<Shared> {
        let (woken, write) = UnixStream::pair()?;
        woken.set_nonblocking(true)?;
        write.set_nonblocking(true)?;
        Ok(Shared {
            kernel,
            socket,
            _unheard: unheard,
            client: RefCell::new(client),
            keyboard: RefCell::new(Keyboard::new()),
            compose_wanted: Cell::new(true),
            queue: RefCell::default(),
            timers: RefCell::default(),
            next_timer: Cell::new(1),
            focus: Cell::new(None),
            wake: Arc::new(Wake { write, pending: AtomicBool::new(false), alive: AtomicBool::new(true) }),
            woken,
            quit: Cell::new(false),
            running: Cell::new(false),
            image: RefCell::default(),
            desktop: RefCell::default(),
            listening: RefCell::default(),
            activation: RefCell::default(),
            media: RefCell::default(),
        })
    }

    /// Manda lo que quepa sin esperar.
    pub(crate) fn flush(&self) -> io::Result<()> {
        flush(self.kernel, &self.socket, &self.client).map(drop)
    }

    /// Un paso esperando algo concreto del compositor, con un plazo por si no contesta.
    pub(crate) fn wait_for(&self, deadline: Instant) -> io::Result<()> {
        if Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "el compositor de Wayland no contesta"));
        }
        self.step(true, Some(deadline))
    }

    /// Manda lo pendiente, espera (con `block`, hasta el primer plazo), lee y deja en la cola lo que haya.
    pub(crate) fn step(&self, block: bool, limit: Option<Instant>) -> io::Result<()> {
        self.translate();
        if self.client.borrow().broken() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "la conexion con el compositor esta rota"));
        }
        let pending = match flush(self.kernel, &self.socket, &self.client) {
            Ok(pending) => pending,
            // Antes de cortar el compositor suele decir por que.
            Err(e) => return read(self.kernel, &self.socket, &self.client).and(Err(e)),
        };
        let pipes: Vec<(i32, bool)> = self.client.borrow().pipes().map(|(pipe, write)| (pipe.as_raw_fd(), write)).collect();
        let transfers = self.client.borrow().transfer_deadline();
        let due = self.timers.borrow().iter().map(|t| t.due).chain(self.keyboard.borrow().deadline()).chain(limit).chain(transfers).min();
        let idle = block && (limit.is_some() || self.queue.borrow().is_empty());
        let timeout = if idle { due.map(|d| d.saturating_duration_since(Instant::now())) } else { Some(Duration::ZERO) };
        let (readable, _, woken) = self.kernel.wait_stream(&self.socket, pending, &self.woken, &pipes, timeout)?;
        if readable {
            read(self.kernel, &self.socket, &self.client)?;
        }
        self.client.borrow_mut().pump(Instant::now())?;
        self.translate();
        if woken {
            let mut bytes = [0; 8];
            while matches!((&self.woken).read(&mut bytes), Ok(n) if n > 0) {}
            // Primero se vacia y luego se baja la marca: un `wake` entre medias queda cubierto por este.
            if self.wake.pending.swap(false, Ordering::AcqRel) {
                self.queue.borrow_mut().push_back(Event::Wake);
            }
        }
        if let Some((_, messages)) = &*self.listening.borrow() {
            for message in messages.try_iter() {
                self.activation.replace(message.token().map(String::from));
                self.queue.borrow_mut().push_back(Event::Message(message.take()));
            }
        }
        if self.desktop.borrow().as_ref().is_some_and(bus::Watcher::take_change) {
            // La preferencia del escritorio; lo que diga la ventana de si misma lo ensena `is_dark`.
            for window in self.client.borrow().toplevels() {
                self.emit(window, WindowEvent::ThemeChanged { dark: bus::dark() });
            }
        }
        self.expire(Instant::now());
        flush(self.kernel, &self.socket, &self.client)?;
        Ok(())
    }

    /// Temporizadores y repeticion de tecla que ya tocan.
    fn expire(&self, now: Instant) {
        for t in self.timers.borrow_mut().iter_mut().filter(|t| t.due <= now) {
            self.queue.borrow_mut().push_back(Event::Timer(TimerId(t.id)));
            // Tras un paron no se recuperan los perdidos.
            t.due = (t.due + t.interval).max(now);
        }
        let repeated = self.keyboard.borrow_mut().repeat(now);
        if let (Some(stroke), Some(window)) = (repeated, self.focus.get()) {
            self.typed(window, stroke);
        }
    }

    fn emit(&self, window: u32, event: WindowEvent) {
        self.queue.borrow_mut().push_back(Event::Window { id: WindowId(window as usize), event });
    }

    fn mods(&self) -> Modifiers {
        let m = self.keyboard.borrow().mods();
        Modifiers { shift: m.shift, ctrl: m.ctrl, alt: m.alt, win: m.logo }
    }

    fn typed(&self, window: u32, s: Stroke) {
        // Como en Windows, antes de AltGr va su Ctrl.
        for k in s.altgr_control().iter().chain([&s]) {
            let mods = Modifiers { shift: k.mods.shift, ctrl: k.mods.ctrl, alt: k.mods.alt, win: k.mods.logo };
            let key = KeyEvent { key: k.vk, scancode: k.scancode, extended: k.extended, pressed: k.pressed, repeat: k.repeat, mods };
            self.emit(window, WindowEvent::Key(key));
        }
        if let Some(text) = s.composed.or_else(|| s.text.map(String::from)) {
            self.emit(window, WindowEvent::Text(text));
        }
    }

    /// Un cambio de tamano o de estado; lo que no se ve cuenta como minimizado.
    fn resized(&self, window: u32) {
        let Some(info) = self.client.borrow().info(window) else { return };
        let ((width, height), state) = (info.size, shown_state(&info));
        // El cambio de tamano que llega con el aviso ya puede haberlo dicho.
        let last = self.queue.borrow().iter().rev().find_map(|e| match *e {
            Event::Window { id, event: WindowEvent::Resized { width, height, state } } if id.0 == window as usize => Some((width, height, state)),
            _ => None,
        });
        if last != Some((width, height, state)) {
            self.emit(window, WindowEvent::Resized { width, height, state });
        }
    }

    /// Lo que ha contado el cliente, a la cola de eventos.
    pub(crate) fn translate(&self) {
        loop {
            let Some(event) = self.client.borrow_mut().poll_event() else { return };
            match event {
                wl::Event::Resized { window, width, height, state } => {
                    let hidden = self.client.borrow().info(window).is_some_and(|i| i.suspended);
                    let state = if hidden { SizeState::Minimized } else { size_state(state) };
                    self.emit(window, WindowEvent::Resized { width, height, state });
                }
                wl::Event::Suspended { window, .. } => self.resized(window),
                // Como en Windows, la escala en puntos por pulgada: 96 es 1.
                wl::Event::Scale { window, scale } => self.emit(window, WindowEvent::ScaleChanged { dpi: dpi(scale) }),
                wl::Event::KeysReleased => self.keyboard.borrow_mut().release_all(),
                wl::Event::Redraw { window } => self.emit(window, WindowEvent::RedrawRequested),
                wl::Event::Close { window } | wl::Event::PopupDone { window } => self.emit(window, WindowEvent::CloseRequested),
                wl::Event::Focus { window, focused } => {
                    if focused {
                        self.focus.set(Some(window));
                    } else {
                        self.focus.set(None);
                        self.keyboard.borrow_mut().release_all();
                    }
                    self.emit(window, WindowEvent::Activated(focused));
                    self.emit(window, WindowEvent::Focused(focused));
                }
                wl::Event::Motion { window, x, y, area } => self.emit(window, WindowEvent::MouseMove { x, y, area: hit_area(area), mods: self.mods() }),
                wl::Event::Leave { window } => self.emit(window, WindowEvent::MouseLeave),
                wl::Event::Button { window, button, pressed, x, y, area, clicks } => {
                    let button = match button {
                        wl::Button::Left => MouseButton::Left,
                        wl::Button::Right => MouseButton::Right,
                        wl::Button::Middle => MouseButton::Middle,
                        wl::Button::Back => MouseButton::Back,
                        wl::Button::Forward => MouseButton::Forward,
                    };
                    let (area, mods) = (hit_area(area), self.mods());
                    let event =
                        if pressed { WindowEvent::MouseDown { button, x, y, area, clicks, mods } } else { WindowEvent::MouseUp { button, x, y, area, mods } };
                    self.emit(window, event);
                }
                wl::Event::Wheel { window, x, y, dx, dy, precise } => {
                    self.emit(window, WindowEvent::Wheel { x, y, delta_x: dx, delta_y: dy, precise, mods: self.mods() })
                }
                wl::Event::Drop { window, x, y, paths } => {
                    let paths = paths.into_iter().map(|p| OsString::from_vec(p).into()).collect();
                    self.emit(window, WindowEvent::DroppedFiles { paths, x, y });
                }
                wl::Event::Keymap(text) => {
                    if self.compose_wanted.replace(false) {
                        self.keyboard.borrow_mut().set_compose(crate::compose());
                    }
                    // Sin mapa no hay teclas; el resto de la ventana sigue valiendo.
                    if let Err(e) = self.keyboard.borrow_mut().set_keymap(&text) {
                        eprintln!("mapa de teclado que no se puede leer (linea {}: {}): no habra teclas", e.line, e.what);
                    }
                }
                wl::Event::Modifiers { depressed, latched, locked, group } => self.keyboard.borrow_mut().set_modifiers(depressed, latched, locked, group),
                wl::Event::Key { window, code, pressed } => {
                    let stroke = self.keyboard.borrow_mut().key(code, pressed, Instant::now());
                    if let Some(stroke) = stroke {
                        self.typed(window, stroke);
                    }
                }
                wl::Event::RepeatInfo { rate, delay } => self.keyboard.borrow_mut().set_repeat(rate, delay),
                wl::Event::RelativeMotion { window, dx, dy } => self.emit(window, WindowEvent::MouseMotion { dx, dy, mods: self.mods() }),
                wl::Event::PointerUnlocked { window } => self.emit(window, WindowEvent::PointerUnlocked),
                wl::Event::Ime { window, ime } => self.emit(window, ime_event(ime)),
            }
        }
    }
}

fn ime_event(ime: wl::Ime) -> WindowEvent {
    match ime {
        wl::Ime::Start => WindowEvent::ImeStart,
        wl::Ime::Preedit { text, cursor } => WindowEvent::ImePreedit { text, cursor },
        wl::Ime::Commit(text) => WindowEvent::ImeCommit(text),
        wl::Ime::Text(text) => WindowEvent::Text(text),
        wl::Ime::Delete { before, after } => WindowEvent::ImeDelete { before, after },
        wl::Ime::End => WindowEvent::ImeEnd,
    }
}

pub(crate) fn dpi(scale: u32) -> u32 {
    scale.saturating_mul(96).saturating_add(wl::UNIT / 2) / wl::UNIT
}

pub(crate) fn shown_state(info: &wl::Info) -> SizeState {
    if info.suspended { SizeState::Minimized } else { size_state(info.state) }
}

fn size_state(state: wl::State) -> SizeState {
    match state {
        wl::State::Normal => SizeState::Normal,
        wl::State::Maximized => SizeState::Maximized,
        wl::State::Fullscreen => SizeState::Fullscreen,
    }
}

fn hit_area(area: wl::Area) -> HitArea {
    match area {
        wl::Area::Client => HitArea::Client,
        wl::Area::Caption => HitArea::Caption,
        wl::Area::Minimize => HitArea::Minimize,
        wl::Area::Maximize => HitArea::Maximize,
        wl::Area::Close => HitArea::Close,
        wl::Area::Border(_) => HitArea::Border,
    }
}

pub(crate) fn region(rect: &Rect) -> wl::Rect {
    wl::Rect::new(rect.x, rect.y, rect.width, rect.height)
}
