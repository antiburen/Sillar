//! Ventanas en Linux: un cliente de Wayland (`sillar_wayland`) sobre el socket del compositor, con el mapa de
//! teclado de `sillar_xkb`. Aqui esta la interfaz de ventanas; el socket, los pasos del bucle y la traduccion de
//! los sucesos, en `display`. Las coordenadas son pixeles y las ventanas no tienen posicion en pantalla: la de
//! una emergente va respecto a su duena. Lo que falta (el dialogo de aviso, ventanas flotantes, panel de medios)
//! contesta «no disponible» o no hace nada, segun permita la firma.

use crate::display::{self, PATIENCE, Shared, System, Timer, Wake, dpi, region, shown_state};
use crate::ipc::loops;
use crate::process::{Process, ProcessAccess};
use crate::window::{
    Cursor, Event, Frame, FrameOptions, HitArea, HitTestConfig, Image, MAX_HIT_REGIONS, MAX_SURFACE_SIDE, MIN_TIMER, Modifiers, PanelButton, PanelState, Rect,
    SizeState, TimerId, WindowAttributes, WindowEvent, WindowId,
};
use sillar_desktop::bus;
use sillar_sys_ffi::linux as libc;
use sillar_wayland as wl;
use std::cell::{Cell, RefCell};
use std::io::{self, Write};
use std::marker::PhantomData;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// Bytes maximos de un mensaje de [`send_to_loop`].
pub const MAX_LOOP_MESSAGE: usize = 64 * 1024;

/// Con lo que el escritorio agrupa las ventanas del programa.
const APP_ID: &str = "sillar";
/// Con mas zonas de dano que estas, [`Window::present`] copia el marco entero.
const MAX_DAMAGE: usize = 32;
/// Lo que se espera a que el compositor conteste al pedir el puntero.
const LOCK: Duration = Duration::from_secs(1);

fn missing() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "no disponible en las ventanas de Linux")
}

thread_local! {
    static LOOP_ON_THREAD: Cell<bool> = const { Cell::new(false) };
    /// El bucle del hilo, para lo que no recibe ninguna ventana (el portapapeles).
    static CURRENT: RefCell<Weak<Shared>> = const { RefCell::new(Weak::new()) };
}

impl Shared {
    /// Con un dialogo delante, de la cola se quitan las teclas, el raton y los avisos repetidos. `true` si
    /// piden cerrar `owner`.
    fn set_aside(&self, owner: Option<u32>) -> bool {
        let mut queue = self.queue.borrow_mut();
        let mut seen: Vec<Event> = Vec::new();
        queue.retain(|event| match event {
            Event::Window {
                event:
                    WindowEvent::Key(_)
                    | WindowEvent::Text(_)
                    | WindowEvent::MouseMove { .. }
                    | WindowEvent::MouseMotion { .. }
                    | WindowEvent::MouseDown { .. }
                    | WindowEvent::MouseUp { .. }
                    | WindowEvent::Wheel { .. }
                    | WindowEvent::DroppedFiles { .. },
                ..
            } => false,
            Event::Timer(_) | Event::Wake | Event::Window { event: WindowEvent::RedrawRequested, .. } => {
                let new = !seen.contains(event);
                if new {
                    seen.push(event.clone());
                }
                new
            }
            _ => true,
        });
        let closes = |e: &Event| matches!(e, Event::Window { id, event: WindowEvent::CloseRequested } if Some(id.0 as u32) == owner);
        queue.iter().any(closes)
    }
}

/// Bucle de eventos del hilo actual (uno por hilo).
pub struct EventLoop {
    shared: Rc<Shared>,
}

/// Despierta el bucle desde cualquier hilo. Varios `wake` antes de que el bucle los atienda producen un solo
/// [`Event::Wake`].
#[derive(Clone)]
pub struct EventLoopProxy {
    wake: Arc<Wake>,
}

impl std::fmt::Debug for EventLoopProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EventLoopProxy")
    }
}

impl EventLoopProxy {
    pub fn wake(&self) -> io::Result<()> {
        if !self.wake.alive.load(Ordering::Acquire) {
            return Err(io::Error::new(io::ErrorKind::NotConnected, "bucle terminado"));
        }
        if self.wake.pending.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        (&self.wake.write).write_all(&[0])
    }
}

impl EventLoop {
    pub fn new() -> io::Result<EventLoop> {
        let el = EventLoop::over(display::connect)?;
        let wake = Arc::clone(&el.shared.wake);
        // Sin `pending`: no es un `Wake` de nadie. Si no cabe, el bucle ya tiene con que despertar.
        let watcher = bus::Watcher::start(libc::geteuid(), move || drop((&wake.write).write(&[0])));
        *el.shared.desktop.borrow_mut() = watcher;
        Ok(el)
    }

    fn over(socket: impl FnOnce() -> io::Result<UnixStream>) -> io::Result<EventLoop> {
        if LOOP_ON_THREAD.with(|c| c.replace(true)) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "ya hay un bucle en este hilo"));
        }
        let shared = socket().and_then(Shared::connect);
        if shared.is_err() {
            LOOP_ON_THREAD.with(|c| c.set(false));
        }
        let shared = Rc::new(shared?);
        CURRENT.with(|c| *c.borrow_mut() = Rc::downgrade(&shared));
        Ok(EventLoop { shared })
    }

    /// Desde ahora otros procesos del usuario pueden encontrar este bucle por `name` y enviarle datos, que
    /// llegan como [`Event::Message`] (ver [`send_to_loop`]). Solo quien tiene `name` para si. Sin
    /// `XDG_RUNTIME_DIR` cerrada al usuario no se escucha, y se dice.
    pub fn listen(&self, name: &str) {
        let (messages, received) = std::sync::mpsc::channel();
        let wake = Arc::clone(&self.shared.wake);
        let deliver = move |m| {
            let sent = wake.alive.load(Ordering::Acquire) && messages.send(m).is_ok();
            // Sin `pending`: no es un `Wake` de nadie. Si no cabe, el bucle ya tiene con que despertar.
            let _ = (&wake.write).write(&[0]);
            sent
        };
        match loops::listen(name, MAX_LOOP_MESSAGE, deliver) {
            Ok(listener) => *self.shared.listening.borrow_mut() = Some((listener, received)),
            Err(e) => eprintln!("sillar: otro arranque no podra pasarle nada a este: {e}"),
        }
    }

    /// Deja de aceptar datos: quien los envie despues recibe un error.
    pub fn stop_listening(&self) {
        self.shared.listening.take();
    }

    pub fn proxy(&self) -> EventLoopProxy {
        EventLoopProxy { wake: Arc::clone(&self.shared.wake) }
    }

    /// Ejecuta el bucle hasta [`exit`](Self::exit). Un error del protocolo o el corte del compositor terminan
    /// con error.
    pub fn run<F: FnMut(Event)>(&self, mut handler: F) -> io::Result<()> {
        let shared = &*self.shared;
        if shared.running.replace(true) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "run reentrante"));
        }
        struct Clear<'a>(&'a Cell<bool>);
        impl Drop for Clear<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let _clear = Clear(&shared.running);
        loop {
            shared.translate();
            loop {
                let next = shared.queue.borrow_mut().pop_front();
                let Some(event) = next else { break };
                handler(event);
            }
            if shared.quit.replace(false) {
                return shared.flush();
            }
            shared.step(true, None)?;
        }
    }

    /// Atiende lo pendiente sin esperar ni llamar a ningun manejador (los eventos se descartan), para quien
    /// tiene ventanas abiertas pero no usa [`Self::run`]: sin contestar a sus avisos el compositor daria las
    /// ventanas por colgadas.
    pub fn pump(&self) {
        let shared = &*self.shared;
        if !shared.running.get() {
            // Un fallo de la conexion lo dira el siguiente `run`.
            let _ = shared.step(false, None);
            shared.queue.borrow_mut().clear();
        }
    }

    /// Pide terminar `run` al volver al bucle.
    pub fn exit(&self) {
        self.shared.quit.set(true);
    }

    /// Temporizador periodico. Genera [`Event::Timer`] hasta [`kill_timer`](Self::kill_timer).
    pub fn set_timer(&self, interval: Duration) -> io::Result<TimerId> {
        let interval = interval.max(MIN_TIMER);
        let due = Instant::now().checked_add(interval).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "intervalo demasiado largo"))?;
        let id = self.shared.next_timer.get();
        self.shared.next_timer.set(id + 1);
        self.shared.timers.borrow_mut().push(Timer { id, interval, due });
        Ok(TimerId(id))
    }

    pub fn kill_timer(&self, id: TimerId) {
        self.shared.timers.borrow_mut().retain(|t| t.id != id.0);
        self.shared.queue.borrow_mut().retain(|e| !matches!(e, Event::Timer(t) if *t == id));
    }

    /// Los fotogramas llegan como [`RedrawRequested`](super::WindowEvent::RedrawRequested); no hay espera que bloquee el hilo.
    pub fn wait_for_vblank(&self) -> io::Result<()> {
        Err(missing())
    }
}

impl Drop for EventLoop {
    fn drop(&mut self) {
        self.shared.wake.alive.store(false, Ordering::Release);
        self.stop_listening();
        self.shared.desktop.take();
        LOOP_ON_THREAD.with(|c| c.set(false));
    }
}

pub fn visible_window_titles(_patterns: &[&str]) -> io::Result<Vec<String>> {
    Err(missing())
}

pub fn wait_for_vblank() -> io::Result<()> {
    Err(missing())
}

/// Lo que dice el escritorio; falso hasta que lo diga (hace falta un [`EventLoop`] en el proceso).
pub fn prefers_reduced_motion() -> bool {
    bus::reduced_motion()
}

/// Envia `data` al bucle que escucha con `name` en otro proceso del usuario, con el testigo de activacion
/// (`XDG_ACTIVATION_TOKEN`) con el que arranco este, y espera como mucho `wait` a que lo recoja.
pub fn send_to_loop(name: &str, data: &[u8], wait: Duration) -> io::Result<()> {
    if data.len() > MAX_LOOP_MESSAGE {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "mensaje demasiado grande"));
    }
    loops::send(name, data, wait)
}

/// Termina el proceso dueno del bucle que escucha con ese `name`, solo si ejecuta `exe`, y espera a que
/// acabe. Para un navegador colgado.
pub fn end_loop_owner(name: &str, exe: &Path) -> io::Result<()> {
    let pid = loops::owner(name)?;
    let process = Process::open(pid, ProcessAccess::Manage)?;
    if pid == crate::process::current_pid() || std::fs::canonicalize(process.image_path()?)? != std::fs::canonicalize(exe)? {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "no es este programa"));
    }
    process.terminate(Duration::from_secs(20))
}

/// Wayland no deja ver las ventanas de otros, y no hay versiones publicadas que no se anunciaran.
pub fn silent_browser_running(_exes: &[&str]) -> bool {
    false
}

/// Ventana propia.
pub struct Window {
    shared: Rc<Shared>,
    id: u32,
    /// El tamano de lo ultimo que pinto quien la usa; `(0, 0)` si no hay superficie suya.
    drawn: Cell<(u32, u32)>,
    background: u32,
    /// El tema que pide la ventana en vez del del escritorio.
    dark: Cell<Option<bool>>,
    _not_send: PhantomData<Rc<()>>,
}

impl std::fmt::Debug for Window {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Window").field("id", &self.id).finish_non_exhaustive()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // Con la conexion rota no queda nada que deshacer.
        self.send(|c, id| c.destroy_window(id));
        // Sin la ventana no queda quien atienda al panel.
        let _ = self.shared.set_media(self.id, None);
        let id = WindowId(self.id as usize);
        self.shared.queue.borrow_mut().retain(|e| !matches!(e, Event::Window { id: of, .. } if *of == id));
        if self.shared.focus.get() == Some(self.id) {
            self.shared.focus.set(None);
        }
    }
}

impl Window {
    /// Crea la ventana y espera a que el compositor diga su tamano. Si es visible sale ya con el color de fondo.
    pub fn new(el: &EventLoop, attrs: &WindowAttributes) -> io::Result<Window> {
        let shared = Rc::clone(&el.shared);
        let wanted = wl::Attributes { title: &attrs.title, app_id: APP_ID, size: attrs.size, min_size: attrs.min_size, visible: attrs.visible };
        let id = shared.client.borrow_mut().create_window(&wanted)?;
        shared.client.borrow_mut().set_accepts_files(id, attrs.accept_files);
        let dark = Cell::new(attrs.frame.dark);
        let window = Window { shared, id, drawn: Cell::new((0, 0)), background: attrs.background, dark, _not_send: PhantomData };
        let deadline = Instant::now() + PATIENCE;
        while !window.info().is_some_and(|i| i.configured) {
            window.shared.wait_for(deadline)?;
        }
        if attrs.visible {
            window.fill(attrs.background)?;
        }
        Ok(window)
    }

    /// Una emergente sin foco, oculta hasta [`show`](Self::show). `rect` va en pixeles respecto a `owner`.
    pub fn new_popup(el: &EventLoop, owner: &Window, rect: Rect, background: u32) -> io::Result<Window> {
        Window::popup(el, owner, rect, background, true)
    }

    /// Como [`new_popup`](Self::new_popup), sin recibir el puntero: lo que se hace encima llega a lo de debajo.
    pub fn new_tooltip(el: &EventLoop, owner: &Window, rect: Rect, background: u32) -> io::Result<Window> {
        Window::popup(el, owner, rect, background, false)
    }

    fn popup(el: &EventLoop, owner: &Window, rect: Rect, background: u32, input: bool) -> io::Result<Window> {
        let shared = Rc::clone(&el.shared);
        let id = shared.client.borrow_mut().create_popup(owner.id, region(&rect), input)?;
        Ok(Window { shared, id, drawn: Cell::new((0, 0)), background, dark: Cell::new(None), _not_send: PhantomData })
    }

    /// Donde esta una emergente respecto a su duena.
    fn placed(&self) -> Option<wl::Rect> {
        self.shared.client.borrow().popup_rect(self.id)
    }

    /// Una ventana aparte, oculta hasta [`show`](Self::show), del tamano de `rect`. Wayland no deja ponerla
    /// encima de las demas (`topmost`) ni elegir su sitio.
    pub fn new_floating(el: &EventLoop, title: &str, rect: Rect, min_size: (u32, u32), _topmost: bool) -> io::Result<Window> {
        let attrs = WindowAttributes { title: title.into(), min_size, visible: false, ..Default::default() };
        let window = Window::new(el, &attrs)?;
        window.set_outer_rect(rect);
        Ok(window)
    }

    fn info(&self) -> Option<wl::Info> {
        self.shared.client.borrow().info(self.id)
    }

    /// Una peticion y lo que quepa al socket. Si falla porque la conexion se ha roto, lo dira `run`.
    fn send(&self, request: impl FnOnce(&mut wl::Client<System>, u32) -> Result<(), wl::Error>) {
        let done = request(&mut self.shared.client.borrow_mut(), self.id);
        if done.is_ok() {
            let _ = self.shared.flush();
        }
    }

    fn fill(&self, color: u32) -> io::Result<()> {
        let (width, height) = self.inner_size();
        let mut canvas = self.shared.client.borrow_mut().take_canvas(self.id, width, height)?;
        if color != 0 {
            canvas.as_chunks_mut::<4>().0.iter_mut().for_each(|p| *p = color.to_le_bytes());
        }
        self.commit(canvas, width, height, None)
    }

    fn commit(&self, canvas: Vec<u8>, width: u32, height: u32, changed: Option<&[wl::Rect]>) -> io::Result<()> {
        self.shared.client.borrow_mut().commit_canvas(self.id, canvas, width, height, changed)?;
        self.shared.flush()
    }

    pub fn id(&self) -> WindowId {
        WindowId(self.id as usize)
    }

    pub fn set_title(&self, title: &str) {
        self.send(|c, id| c.set_title(id, title));
    }

    /// Wayland no deja que una ventana se de el foco: `activate` no hace nada.
    pub fn show(&self, _activate: bool) {
        // Una emergente sin nada pintado sale con su color.
        if self.placed().is_some() && self.drawn.get() == (0, 0) {
            // Con la conexion rota lo dira `run`.
            let _ = self.fill(self.background);
        }
        self.send(|c, id| c.set_visible(id, true));
    }

    pub fn hide(&self) {
        self.send(|c, id| c.set_visible(id, false));
    }

    pub fn minimize(&self) {
        self.send(|c, id| c.set_minimized(id));
    }

    /// Para las pruebas: ademas espera a que el compositor lo cuente y adelanta sus avisos a lo que ya
    /// esperaba en la cola, como en Windows. Un compositor que no lo cuente agota el plazo y se sigue.
    pub fn minimize_without_activating(&self) {
        self.minimize();
        let deadline = Instant::now() + PATIENCE;
        while !self.is_minimized() && self.shared.wait_for(deadline).is_ok() {}
        let mut queue = self.shared.queue.borrow_mut();
        let mine = |e: &Event| matches!(e, Event::Window { id, .. } if id.0 == self.id as usize);
        let (first, rest): (Vec<_>, Vec<_>) = queue.drain(..).partition(mine);
        queue.extend(first.into_iter().chain(rest));
    }

    /// Para las pruebas. En Wayland una ventana minimizada solo la devuelve el usuario desde el escritorio:
    /// se pide con un testigo inventado, que un compositor de verdad ignora y el de pruebas atiende por el.
    pub fn restore_as_the_user_would(&self) {
        self.send(|c, id| c.activate(id, "prueba").map(drop));
    }

    pub fn maximize(&self) {
        self.send(|c, id| c.set_maximized(id, true));
    }

    /// Quita el maximizado. Una ventana que no se ve solo la puede recuperar el usuario, y se queda como esta:
    /// volvera maximizada si lo estaba.
    pub fn restore(&self) {
        if !self.is_minimized() {
            self.send(|c, id| c.set_maximized(id, false));
        }
    }

    /// Wayland solo deja traer una ventana al frente con el testigo de quien lo pide (`xdg-activation-v1`): el
    /// que trajo el ultimo mensaje de otro proceso. Sin el, o sin el protocolo, no pasa nada.
    pub fn activate(&self) {
        if let Some(token) = self.shared.activation.take() {
            self.send(|c, id| c.activate(id, &token).map(drop));
        }
    }

    pub fn is_maximized(&self) -> bool {
        self.info().is_some_and(|i| i.state == wl::State::Maximized)
    }

    /// Lo que el compositor dice que no se ve (`suspended`, `xdg_wm_base` 6): minimizada o no. Uno anterior no
    /// lo cuenta.
    pub fn is_minimized(&self) -> bool {
        self.state() == SizeState::Minimized
    }

    pub fn is_visible(&self) -> bool {
        self.info().is_some_and(|i| i.visible)
    }

    pub fn state(&self) -> SizeState {
        self.info().map_or(SizeState::Normal, |i| shown_state(&i))
    }

    pub fn inner_size(&self) -> (u32, u32) {
        self.info().map_or((0, 0), |i| i.size)
    }

    /// La ventana entera es el area de contenido, y solo la de una emergente tiene posicion.
    pub fn outer_rect(&self) -> Rect {
        if let Some(r) = self.placed() {
            return Rect::new(r.x, r.y, r.width, r.height);
        }
        let (width, height) = self.inner_size();
        Rect::new(0, 0, width as i32, height as i32)
    }

    pub fn normal_placement(&self) -> (Rect, bool) {
        let (width, height) = self.info().map_or((0, 0), |i| i.floating);
        (Rect::new(0, 0, width as i32, height as i32), self.is_maximized())
    }

    /// Una emergente se mueve; de las demas, solo el tamano y mientras no esten maximizadas.
    pub fn set_outer_rect(&self, r: Rect) {
        if self.placed().is_some() {
            return self.send(|c, id| c.place_popup(id, region(&r)));
        }
        let side = |v: i32| u32::try_from(v).unwrap_or(0);
        self.send(|c, id| c.set_size(id, (side(r.width), side(r.height))));
    }

    /// Sin posiciones en pantalla, las del area de contenido de la ventana (de la duena, en una emergente).
    pub fn client_to_screen(&self, x: i32, y: i32) -> (i32, i32) {
        self.placed().map_or((x, y), |r| (r.x.saturating_add(x), r.y.saturating_add(y)))
    }

    pub fn dpi(&self) -> u32 {
        dpi(self.scale())
    }

    pub fn scale_factor(&self) -> f32 {
        self.scale() as f32 / wl::UNIT as f32
    }

    fn scale(&self) -> u32 {
        self.info().map_or(wl::UNIT, |i| i.scale)
    }

    pub fn is_dark(&self) -> bool {
        self.dark.get().unwrap_or_else(bus::dark)
    }

    pub fn frame_rect(&self) -> Rect {
        self.outer_rect()
    }

    fn output(&self) -> Option<wl::Output> {
        self.shared.client.borrow().output_of(self.id)
    }

    /// Todo ceros si el compositor no lo ha dicho.
    pub fn monitor_rect(&self) -> Rect {
        let (width, height) = self.output().map_or((0, 0), |o| o.size);
        Rect::new(0, 0, width as i32, height as i32)
    }

    pub fn monitor_work_area(&self) -> Rect {
        match self.info().and_then(|i| i.bounds) {
            Some((width, height)) => Rect::new(0, 0, width as i32, height as i32),
            None => self.monitor_rect(),
        }
    }

    pub fn refresh_rate(&self) -> Option<u32> {
        self.output().map(|o| o.refresh_mhz.saturating_add(500) / 1000).filter(|&hz| hz > 0)
    }

    pub fn request_redraw(&self) {
        self.shared.client.borrow_mut().request_redraw(self.id);
    }

    pub fn present(&self, frame: &Frame<'_>, damage: &[Rect]) -> io::Result<()> {
        let (width, height) = (frame.width, frame.height);
        if width == 0 || height == 0 || width > MAX_SURFACE_SIDE || height > MAX_SURFACE_SIDE || frame.stride < width as usize {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "marco invalido"));
        }
        let needed = frame.stride.checked_mul(height as usize - 1).and_then(|v| v.checked_add(width as usize));
        if needed.is_none_or(|n| frame.pixels.len() < n) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "bufer de pixeles corto"));
        }
        let fresh = self.drawn.get() != (width, height);
        let bounds = Rect::new(0, 0, width as i32, height as i32);
        let whole = fresh || damage.is_empty() || damage.len() > MAX_DAMAGE;
        let rects: Vec<Rect> = if whole { vec![bounds] } else { damage.iter().filter_map(|r| r.intersect(&bounds)).collect() };
        self.draw(width, height, &rects, |canvas| {
            for r in &rects {
                for row in r.y as usize..(r.y + r.height) as usize {
                    let (x, n) = (r.x as usize, r.width as usize);
                    let from = &frame.pixels[row * frame.stride + x..][..n];
                    let to = &mut canvas[(row * width as usize + x) * 4..][..n * 4];
                    to.as_chunks_mut::<4>().0.iter_mut().zip(from).for_each(|(to, from)| *to = from.to_le_bytes());
                }
            }
        })
    }

    pub fn has_surface(&self, width: u32, height: u32) -> bool {
        self.drawn.get() == (width, height) && self.shared.client.borrow().canvas(self.id).is_some_and(|c| (c.1, c.2) == (width, height))
    }

    /// Suelta la sombra y la memoria compartida. Lo ya ensenado lo conserva el compositor.
    pub fn release_surface(&self, _keep_screen: bool) {
        self.drawn.set((0, 0));
        self.send(|c, id| c.release_surface(id));
    }

    pub fn surface_bytes(&self) -> usize {
        self.shared.client.borrow().surface_bytes(self.id)
    }

    /// Como en los demas sistemas: `paint` recibe los pixeles (BGRX, filas seguidas de `width` pixeles) y
    /// `changed` son las zonas que va a cambiar. Sin [`Self::has_surface`] empieza en negro y se muestra entera.
    pub fn draw(&self, width: u32, height: u32, changed: &[Rect], paint: impl FnOnce(&mut [u8])) -> io::Result<()> {
        let mut canvas = self.shared.client.borrow_mut().take_canvas(self.id, width, height)?;
        let fresh = self.drawn.get() != (width, height);
        if fresh {
            canvas.fill(0);
        }
        paint(&mut canvas);
        self.drawn.set((width, height));
        let changed: Vec<wl::Rect> = changed.iter().map(region).collect();
        self.commit(canvas, width, height, (!fresh).then_some(&changed[..]))
    }

    /// Lo ultimo pintado (no se lee la pantalla).
    pub fn capture(&self) -> io::Result<Image> {
        let client = self.shared.client.borrow();
        let Some((bytes, width, height)) = client.canvas(self.id) else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "la ventana no tiene superficie"));
        };
        Ok(Image { width, height, pixels: bytes.as_chunks::<4>().0.iter().map(|p| u32::from_le_bytes(*p)).collect() })
    }

    pub fn set_hit_test(&self, cfg: HitTestConfig) {
        let area = |a| match a {
            HitArea::Client => wl::Area::Client,
            HitArea::Caption => wl::Area::Caption,
            HitArea::Minimize => wl::Area::Minimize,
            HitArea::Maximize => wl::Area::Maximize,
            HitArea::Close => wl::Area::Close,
            HitArea::Border => wl::Area::Border(wl::edge::TOP),
        };
        let regions = cfg.regions.iter().take(MAX_HIT_REGIONS).map(|(r, a)| (region(r), area(*a))).collect();
        let hit = wl::HitTest { caption_height: cfg.caption_height, regions };
        self.shared.client.borrow_mut().set_hit_test(self.id, hit);
    }

    pub fn set_cursor(&self, c: Cursor) {
        let shape = match c {
            Cursor::Arrow => wl::Shape::Default,
            Cursor::Text => wl::Shape::Text,
            Cursor::Hand => wl::Shape::Pointer,
            Cursor::Wait => wl::Shape::Wait,
            Cursor::Progress => wl::Shape::Progress,
            Cursor::Crosshair => wl::Shape::Crosshair,
            Cursor::Move => wl::Shape::Move,
            Cursor::ResizeNS => wl::Shape::NsResize,
            Cursor::ResizeEW => wl::Shape::EwResize,
            Cursor::ResizeNWSE => wl::Shape::NwseResize,
            Cursor::ResizeNESW => wl::Shape::NeswResize,
            Cursor::NotAllowed => wl::Shape::NotAllowed,
            Cursor::Help => wl::Shape::Help,
            Cursor::Hidden => wl::Shape::Hidden,
        };
        self.send(|c, id| c.set_cursor(id, shape));
    }

    /// Aqui empieza sin permitir: sin decirlo, las teclas llegan sin metodo de entrada.
    pub fn set_ime_allowed(&self, allowed: bool) {
        self.send(|c, id| c.set_ime_allowed(id, allowed));
    }

    pub fn set_ime_cursor_area(&self, area: Rect) {
        self.send(|c, id| c.set_ime_cursor_area(id, region(&area)));
    }

    pub fn cancel_ime(&self) {
        self.send(|c, id| c.cancel_ime(id));
    }

    /// Lo que tiene el teclado es una contrasena: no hay metodo de entrada.
    pub fn set_ime_password(&self, password: bool) {
        self.send(|c, id| c.set_ime_secret(id, password));
    }

    /// El texto de alrededor del cursor, con este y el otro extremo de la seleccion en bytes: sin el, el metodo
    /// de entrada no pide borrar ([`WindowEvent::ImeDelete`]).
    pub fn set_ime_surrounding(&self, around: Option<(&str, usize, usize)>) {
        self.send(|c, id| c.set_ime_surrounding(id, around));
    }

    /// Que se escribe (un `content_purpose` de text-input-v3) y si es sensible (incognito).
    pub fn set_ime_content(&self, purpose: u8, sensitive: bool) {
        self.send(|c, id| c.set_ime_content(id, purpose, sensitive));
    }

    /// Sin marco del sistema solo cuenta `dark`.
    pub fn set_frame_options(&self, f: FrameOptions) {
        self.dark.set(f.dark);
    }

    pub fn set_min_size(&self, w: u32, h: u32) {
        self.send(|c, id| c.set_min_size(id, (w, h)));
    }

    pub fn is_fullscreen(&self) -> bool {
        self.state() == SizeState::Fullscreen
    }

    /// El estado cambia cuando el compositor lo confirma, con un `Resized`.
    pub fn set_fullscreen(&self, on: bool) {
        self.send(|c, id| c.set_fullscreen(id, on));
    }

    pub fn set_aspect(&self, _aspect: (u32, u32)) {}

    /// Como si el raton se moviera ahi: el suceso llega por el bucle. Para las pruebas.
    pub fn simulate_mouse_move(&self, x: i32, y: i32) {
        let event = WindowEvent::MouseMove { x, y, area: HitArea::Client, mods: Modifiers::default() };
        self.shared.queue.borrow_mut().push_back(Event::Window { id: WindowId(self.id as usize), event });
    }

    /// Encierra el puntero en la ventana y lo esconde; `unadjusted`: sin la aceleracion del sistema. `false`
    /// si no puede (sin las extensiones, o sin el puntero y el teclado en ella) o el compositor no lo pone.
    pub fn lock_pointer(&self, unadjusted: bool) -> bool {
        let shared = &self.shared;
        let asked = shared.client.borrow_mut().lock_pointer(self.id, unadjusted);
        if !asked.unwrap_or(false) {
            return false;
        }
        let fence = shared.client.borrow_mut().fence();
        if let Ok(fence) = fence {
            let deadline = Instant::now() + LOCK;
            while !shared.client.borrow().passed(fence) && shared.wait_for(deadline).is_ok() {}
        }
        let locked = shared.client.borrow().pointer_locked(self.id);
        if !locked {
            self.unlock_pointer();
        }
        locked
    }

    pub fn unlock_pointer(&self) {
        self.send(|c, id| c.unlock_pointer(id));
    }

    /// El panel de medios del escritorio (MPRIS). Sin bus de sesion, error.
    pub fn set_media_panel(&self, state: Option<&PanelState>) -> io::Result<()> {
        self.shared.set_media(self.id, state)
    }

    /// Si el panel se queda las teclas multimedia ademas de darlas a la ventana, como en Windows. Aqui no: las
    /// que el escritorio atiende no llegan a la ventana, y las que llegan son para ella.
    pub fn has_media_panel(&self) -> bool {
        false
    }

    pub fn take_media_buttons(&self) -> Vec<PanelButton> {
        self.shared.media_buttons(self.id)
    }
}

/// Dialogo de comprobacion de identidad.
pub mod auth {
    use super::{Window, missing};
    pub use crate::window::data::{Reauth, ReauthPrompt};
    use std::io;

    /// El sistema no ofrece el dialogo.
    pub fn available() -> bool {
        false
    }

    impl ReauthPrompt {
        pub fn show(&self, _owner: Option<&Window>) -> io::Result<Reauth> {
            Err(missing())
        }
    }
}

/// Portapapeles y seleccion primaria. Hacen falta el bucle en el hilo y, para lo ajeno y para escribir, el
/// foco del teclado (`WouldBlock` sin el).
pub mod clipboard {
    use super::{CURRENT, Image};
    use crate::display::Shared;
    pub use crate::window::data::Contents;
    use sillar_wayland::{self as wl, Fetch, Flavor, Selection};
    use std::io;
    use std::time::{Duration, Instant};

    /// Lo que se espera a quien tiene lo copiado.
    const PATIENCE: Duration = Duration::from_secs(3);

    fn with<T>(run: impl FnOnce(&Shared) -> io::Result<T>) -> io::Result<T> {
        let missing = || io::Error::new(io::ErrorKind::Unsupported, "el portapapeles se usa desde el hilo del bucle de eventos");
        let shared = CURRENT.with(|c| c.borrow().upgrade()).ok_or_else(missing)?;
        // Al dia: quien tiene el foco y que se ofrece.
        shared.step(false, None)?;
        run(&shared)
    }

    fn read(selection: Selection, flavor: Flavor) -> io::Result<Option<String>> {
        with(|s| {
            let deadline = Instant::now() + PATIENCE;
            let id = match s.client.borrow_mut().fetch(selection, flavor, deadline)? {
                Fetch::Absent => return Ok(None),
                Fetch::Ready(text) => return Ok(Some(text)),
                Fetch::Pending(id) => id,
            };
            loop {
                if let Some(done) = s.client.borrow_mut().fetched(id) {
                    return done.map(Some);
                }
                s.step(true, Some(deadline))?;
            }
        })
    }

    fn write(selection: Selection, contents: wl::Contents<'_>) -> io::Result<()> {
        with(|s| {
            s.client.borrow_mut().copy(selection, contents)?;
            s.flush()
        })
    }

    pub fn sequence_number() -> io::Result<u32> {
        with(|s| Ok(s.client.borrow().clipboard_changes()))
    }

    pub fn get_text() -> io::Result<Option<String>> {
        read(Selection::Clipboard, Flavor::Text)
    }

    pub fn set_text(text: &str) -> io::Result<()> {
        write(Selection::Clipboard, wl::Contents { text: Some(text), ..Default::default() })
    }

    /// La seleccion primaria (lo que pega la rueda): solo existe en Linux.
    pub fn get_primary_text() -> io::Result<Option<String>> {
        read(Selection::Primary, Flavor::Text)
    }

    pub fn set_primary_text(text: &str) -> io::Result<()> {
        write(Selection::Primary, wl::Contents { text: Some(text), ..Default::default() })
    }

    /// Marcada para que los gestores del portapapeles que lo respetan no la guarden.
    pub fn set_secret_text(text: &str) -> io::Result<u32> {
        write(Selection::Clipboard, wl::Contents { text: Some(text), secret: true, ..Default::default() })?;
        sequence_number()
    }

    /// Sin foco no se puede (`WouldBlock`): quien lo necesite lo reintenta.
    pub fn clear() -> io::Result<()> {
        with(|s| {
            s.client.borrow_mut().clear_selection(Selection::Clipboard)?;
            s.flush()
        })
    }

    pub fn get_html() -> io::Result<Option<String>> {
        read(Selection::Clipboard, Flavor::Html)
    }

    pub fn set_html(fragment: &str, alt_text: Option<&str>) -> io::Result<()> {
        write(Selection::Clipboard, wl::Contents { text: alt_text, html: Some(fragment), ..Default::default() })
    }

    /// La que hemos copiado nosotros, si sigue ahi.
    fn own_image(s: &Shared) -> Option<Image> {
        let client = s.client.borrow();
        let kept = s.image.borrow();
        kept.as_ref().filter(|k| client.owns(Selection::Clipboard) && k.0 == client.clipboard_changes()).map(|k| k.1.clone())
    }

    /// La de otra aplicacion llega codificada y aqui no se decodifica: `Unsupported`.
    pub fn get_image() -> io::Result<Option<Image>> {
        with(|s| match own_image(s) {
            None if s.client.borrow().offers_image(Selection::Clipboard)? => Err(super::missing()),
            image => Ok(image),
        })
    }

    pub fn set_image(img: &Image) -> io::Result<()> {
        set_contents(&Contents { image: Some(img.clone()), ..Contents::default() })
    }

    /// La imagen, solo si es la nuestra (ver [`get_image`]).
    pub fn get_contents(image: bool) -> io::Result<Contents> {
        Ok(Contents { text: get_text()?, html: get_html()?, image: if image { with(|s| Ok(own_image(s)))? } else { None } })
    }

    pub fn set_contents(contents: &Contents) -> io::Result<()> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "imagen invalida");
        let png = contents.image.as_ref().map(|i| wl::formats::png(i.width, i.height, &i.pixels).ok_or_else(invalid)).transpose()?;
        write(Selection::Clipboard, wl::Contents { text: contents.text.as_deref(), html: contents.html.as_deref(), png, secret: false })?;
        with(|s| {
            *s.image.borrow_mut() = contents.image.clone().map(|i| (s.client.borrow().clipboard_changes(), i));
            Ok(())
        })
    }
}

/// Dialogos del sistema. Los de archivos son los del portal `FileChooser` del escritorio; el de aviso no lo hay.
pub mod dialog {
    use super::{CURRENT, Window};
    pub use crate::window::data::{Buttons, FileFilter};
    use sillar_desktop::portal::{Ask, Chooser, FileKind};
    use sillar_sys_ffi::linux as libc;
    use sillar_wayland as wl;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    /// Lo que se espera al compositor el identificador de la ventana duena.
    const EXPORT: Duration = Duration::from_secs(1);
    /// Cada cuanto se mira la cola con un dialogo delante.
    const TICK: Duration = Duration::from_secs(1);

    /// No se ensena nada, asi que nadie dice que si.
    pub fn message(_title: &str, _text: &str, _buttons: Buttons) -> bool {
        false
    }

    fn ask(kind: FileKind, owner: DialogOwner, title: &str, filters: &[FileFilter], name: &str, folder: Option<&Path>) -> Ask {
        Ask {
            kind,
            parent: String::from_utf8_lossy(&owner.handle[..owner.len]).into_owned(),
            title: title.into(),
            filters: filters.iter().map(|f| (f.name.clone(), f.patterns.clone())).collect(),
            name: name.into(),
            folder: folder.map(Path::to_path_buf),
        }
    }

    /// El dialogo desde el hilo del bucle: se atiende al compositor mientras tanto y lo que pasa queda para
    /// despues, como en los demas sistemas, sin las teclas ni el raton. Que pidan cerrar la duena lo cancela.
    fn modal(owner: Option<&Window>, kind: FileKind, title: &str, filters: &[FileFilter], name: &str, folder: Option<&Path>) -> io::Result<Vec<PathBuf>> {
        let missing = || io::Error::new(io::ErrorKind::Unsupported, "sin ventana duena, los dialogos se abren desde el hilo del bucle de eventos");
        let shared = owner.map(|w| w.shared.clone()).or_else(|| CURRENT.with(|c| c.borrow().upgrade())).ok_or_else(missing)?;
        let parent = owner.map_or(DialogOwner::NONE, DialogOwner::of);
        let wake = std::sync::Arc::clone(&shared.wake);
        let ask = ask(kind, parent, title, filters, name, folder);
        // Sin `pending`: solo despierta la espera.
        let chooser = Chooser::open(libc::geteuid(), ask, move || drop(io::Write::write(&mut &wake.write, &[0])))?;
        let before = std::mem::take(&mut *shared.queue.borrow_mut());
        let chosen = loop {
            if let Some(chosen) = chooser.answer() {
                break chosen;
            }
            if let Err(e) = shared.step(true, Some(Instant::now() + TICK)) {
                break Err(e);
            }
            if shared.set_aside(owner.map(|w| w.id)) {
                break Ok(Vec::new());
            }
        };
        let during = std::mem::replace(&mut *shared.queue.borrow_mut(), before);
        shared.queue.borrow_mut().extend(during);
        chosen
    }

    pub fn open_files(owner: Option<&Window>, title: &str, filters: &[FileFilter], multiple: bool) -> io::Result<Vec<PathBuf>> {
        modal(owner, FileKind::Open { multiple }, title, filters, "", None)
    }

    pub fn save_file(owner: Option<&Window>, title: &str, filters: &[FileFilter], suggested_name: &str) -> io::Result<Option<PathBuf>> {
        save_file_in(owner, title, filters, suggested_name, None)
    }

    pub fn save_file_in(
        owner: Option<&Window>,
        title: &str,
        filters: &[FileFilter],
        suggested_name: &str,
        folder: Option<&Path>,
    ) -> io::Result<Option<PathBuf>> {
        Ok(modal(owner, FileKind::Save, title, filters, suggested_name, folder)?.into_iter().next())
    }

    pub fn pick_folder(owner: Option<&Window>, title: &str, initial: Option<&Path>) -> io::Result<Option<PathBuf>> {
        Ok(modal(owner, FileKind::Folder, title, &[], "", initial)?.into_iter().next())
    }

    /// Una ventana como duena de un dialogo que se muestra desde otro hilo: el identificador que le da el
    /// compositor (`xdg-foreign`), vacio si no lo da.
    #[derive(Clone, Copy, Debug)]
    pub struct DialogOwner {
        handle: [u8; wl::MAX_HANDLE],
        len: usize,
    }

    impl DialogOwner {
        const NONE: DialogOwner = DialogOwner { handle: [0; wl::MAX_HANDLE], len: 0 };

        pub fn of(w: &Window) -> DialogOwner {
            let shared = &w.shared;
            if !shared.client.borrow_mut().export(w.id).unwrap_or(false) {
                return DialogOwner::NONE;
            }
            let deadline = Instant::now() + EXPORT;
            loop {
                if let Some(handle) = shared.client.borrow().exported_handle(w.id) {
                    let mut owner = DialogOwner::NONE;
                    owner.len = handle.len().min(wl::MAX_HANDLE);
                    owner.handle[..owner.len].copy_from_slice(&handle.as_bytes()[..owner.len]);
                    return owner;
                }
                if shared.wait_for(deadline).is_err() {
                    return DialogOwner::NONE;
                }
            }
        }
    }

    /// El portal no deja pedir que lo elegido no quede en los recientes: `remember` no cambia nada.
    pub fn choose(owner: DialogOwner, title: &str, filters: &[FileFilter], multiple: bool, folder: bool, _remember: bool) -> io::Result<Vec<PathBuf>> {
        let kind = if folder { FileKind::Folder } else { FileKind::Open { multiple } };
        Chooser::open(libc::geteuid(), ask(kind, owner, title, filters, "", None), || {})?.wait()
    }

    pub fn choose_save(owner: DialogOwner, title: &str, filters: &[FileFilter], suggested_name: &str, _remember: bool) -> io::Result<Vec<PathBuf>> {
        Chooser::open(libc::geteuid(), ask(FileKind::Save, owner, title, filters, suggested_name, None), || {})?.wait()
    }
}

#[cfg(test)]
mod tests;
