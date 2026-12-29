//! Portapapeles (`wl_data_device`), seleccion primaria y archivos soltados. Lo que ofrece otra aplicacion es
//! dato ajeno: topes en los tipos y en los bytes y tuberias sin bloqueo con plazo. Aqui no se espera a nadie:
//! quien usa el cliente vigila [`Client::pipes`] y llama a [`Client::pump`] con su reloj.

use crate::Error;
use crate::client::{Client, Event, Platform};
use crate::conn::{Object, Role};
use crate::formats::{self, HTML, META, PNG, SECRET, TEXT, URI_LIST};
use crate::proto::{self, Kind, data_device, data_offer, data_source, primary_device, primary_offer, primary_source};
use crate::scale::signed;
use crate::wire::{Arg, Reader};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Tipos que se apuntan de una oferta; los demas se ignoran.
pub const MAX_MIME_TYPES: usize = 64;
/// Bytes del nombre de un tipo; uno mas largo se ignora.
pub const MAX_MIME: usize = 256;
/// Bytes de un texto, un HTML o una lista de archivos ajenos.
pub const MAX_TEXT: usize = 32 << 20;
/// Entregas a otras aplicaciones, y archivos soltados a medias, a la vez.
pub const MAX_TRANSFERS: usize = 16;
/// Lo que tiene quien nos pide datos para leerlos, y quien los suelta para darlos.
const SEND_PATIENCE: Duration = Duration::from_secs(30);
const DROP_PATIENCE: Duration = Duration::from_secs(10);
const CHUNK: usize = 1 << 16;
/// Lecturas o escrituras seguidas de una tuberia en una pasada: una que no calle no deja sin turno al resto.
const BURST: usize = 64;

/// Cual de las dos selecciones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Clipboard,
    /// La de «seleccionar y pulsar la rueda».
    Primary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavor {
    Text,
    Html,
}

/// Lo que se copia.
#[derive(Clone, Debug, Default)]
pub struct Contents<'a> {
    pub text: Option<&'a str>,
    pub html: Option<&'a str>,
    pub png: Option<Vec<u8>>,
    /// Una contrasena: se marca para que los gestores del portapapeles no la guarden.
    pub secret: bool,
}

/// Como va una lectura.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fetch {
    /// No hay nada de ese tipo.
    Absent,
    Ready(String),
    /// Se ha pedido a otra aplicacion: [`Client::fetched`] con este numero.
    Pending(u32),
}

#[derive(Default)]
struct Offer {
    types: Vec<String>,
    /// La accion de arrastre que ha elegido el compositor.
    action: u32,
}

struct Source {
    id: u32,
    data: Vec<(&'static str, Rc<[u8]>)>,
}

#[derive(Default)]
struct Side {
    manager: Option<u32>,
    device: Option<u32>,
    version: u32,
    /// La oferta recien presentada, que aun no se ha dicho de que es.
    introduced: Option<u32>,
    /// La oferta de la seleccion actual.
    current: Option<u32>,
    /// Lo que tenemos copiado nosotros, mientras nadie lo sustituya.
    source: Option<Source>,
}

struct Drag {
    offer: u32,
    window: u32,
    accepted: bool,
    x: i32,
    y: i32,
}

enum Purpose {
    Fetch { latin1: bool },
    Drop { offer: u32, window: u32, x: i32, y: i32 },
}

struct Incoming<Pipe> {
    id: u32,
    /// `None` cuando ha terminado.
    pipe: Option<Pipe>,
    bytes: Vec<u8>,
    failed: Option<io::ErrorKind>,
    deadline: Instant,
    purpose: Purpose,
}

struct Outgoing<Pipe> {
    pipe: Pipe,
    data: Rc<[u8]>,
    at: usize,
    deadline: Option<Instant>,
}

pub(crate) struct Data<Pipe> {
    sides: [Side; 2],
    offers: HashMap<u32, Offer>,
    drag: Option<Drag>,
    incoming: Vec<Incoming<Pipe>>,
    outgoing: Vec<Outgoing<Pipe>>,
    next: u32,
    changes: u32,
}

impl<Pipe> Data<Pipe> {
    /// Las dos selecciones, sin compositor: se piden como siempre y la conexion muda las calla.
    pub(crate) fn offline_selections(&mut self) {
        self.sides.iter_mut().for_each(|s| (s.manager, s.device) = (Some(0), Some(0)));
    }
}

impl<Pipe> Default for Data<Pipe> {
    fn default() -> Self {
        Data { sides: Default::default(), offers: HashMap::new(), drag: None, incoming: Vec::new(), outgoing: Vec::new(), next: 1, changes: 1 }
    }
}

const SELECTIONS: [Selection; 2] = [Selection::Clipboard, Selection::Primary];

fn unavailable(kind: io::ErrorKind, what: &'static str) -> Error {
    Error::Io(io::Error::new(kind, what))
}

impl<P: Platform> Client<P> {
    /// Enlaza los gestores que haya (opcionales) y pide sus dispositivos para el `wl_seat`.
    pub(crate) fn data_devices(&mut self) -> Result<(), Error> {
        let Some(seat) = self.seat.as_ref().map(|s| s.id) else { return Ok(()) };
        for (i, (interface, manager_kind, device_kind, max)) in [
            ("wl_data_device_manager", Kind::DataManager, Kind::DataDevice, 3),
            ("zwp_primary_selection_device_manager_v1", Kind::PrimaryManager, Kind::PrimaryDevice, 1),
        ]
        .into_iter()
        .enumerate()
        {
            if self.data.sides[i].manager.is_none()
                && let Some((id, version)) = self.optional_versioned(interface, manager_kind, max)?
            {
                (self.data.sides[i].manager, self.data.sides[i].version) = (Some(id), version);
            }
            let side = &self.data.sides[i];
            if let (Some(manager), None) = (side.manager, side.device) {
                let device = self.conn.create(device_kind, side.version, Role::None)?;
                self.data.sides[i].device = Some(device);
                self.conn.request(manager, proto::data_manager::GET_DEVICE, &[Arg::Uint(device), Arg::Uint(seat)])?;
            }
        }
        Ok(())
    }

    /// El `wl_seat` desaparece: sus dispositivos y todo lo que se sabia por ellos.
    pub(crate) fn data_gone(&mut self) -> Result<(), Error> {
        for id in self.data.offers.keys().copied().collect::<Vec<_>>() {
            self.destroy_offer(id)?;
        }
        for selection in SELECTIONS {
            self.drop_source(selection)?;
            let side = &mut self.data.sides[selection as usize];
            (side.introduced, side.current) = (None, None);
            if let Some(device) = side.device.take() {
                match selection {
                    Selection::Clipboard if side.version >= 2 => self.conn.request(device, data_device::RELEASE, &[])?,
                    Selection::Clipboard => {}
                    Selection::Primary => self.conn.request(device, primary_device::DESTROY, &[])?,
                }
                self.conn.retire(device);
            }
        }
        self.data.drag = None;
        self.data.incoming.clear();
        self.data.changes = self.data.changes.wrapping_add(1);
        Ok(())
    }

    /// Lo que se estaba soltando sobre una ventana que se va.
    pub(crate) fn data_window_gone(&mut self, id: u32) -> Result<(), Error> {
        if self.data.drag.as_ref().is_some_and(|d| d.window == id) {
            self.leave_drag()?;
        }
        Ok(())
    }

    fn destroy_offer(&mut self, id: u32) -> Result<(), Error> {
        if self.data.offers.remove(&id).is_none() {
            return Ok(());
        }
        let Some(object) = self.conn.object(id) else { return Ok(()) };
        let opcode = if object.kind == Kind::DataOffer { data_offer::DESTROY } else { primary_offer::DESTROY };
        self.conn.request(id, opcode, &[])?;
        self.conn.retire(id);
        Ok(())
    }

    fn drop_source(&mut self, selection: Selection) -> Result<(), Error> {
        if let Some(source) = self.data.sides[selection as usize].source.take() {
            let opcode = if selection == Selection::Clipboard { data_source::DESTROY } else { primary_source::DESTROY };
            self.conn.request(source.id, opcode, &[])?;
            self.conn.retire(source.id);
        }
        Ok(())
    }

    /// El compositor solo cuenta y deja cambiar la seleccion a quien tiene el teclado, con la serie de un
    /// suceso suyo.
    fn focused_serial(&self) -> Result<u32, Error> {
        // Sin compositor el portapapeles es solo nuestro: no hace falta ni el foco.
        if self.offline.is_some() {
            return Ok(0);
        }
        match self.input.focused() {
            Some(serial) => Ok(serial),
            None => Err(unavailable(io::ErrorKind::WouldBlock, "sin el foco del teclado no se puede usar el portapapeles")),
        }
    }

    /// Copia `contents`; sin nada que copiar, vacia.
    pub fn copy(&mut self, selection: Selection, contents: Contents<'_>) -> Result<(), Error> {
        self.alive()?;
        let mut data: Vec<(&'static str, Rc<[u8]>)> = Vec::new();
        // Lo mas rico primero: algunos cogen el primer tipo que entienden.
        if let Some(png) = contents.png {
            data.push((PNG, png.into()));
        }
        if let Some(html) = contents.html {
            data.push((HTML[0], [META, html].concat().into_bytes().into()));
        }
        if let Some(text) = contents.text {
            let bytes: Rc<[u8]> = text.as_bytes().into();
            data.extend(TEXT.iter().map(|&t| (t, Rc::clone(&bytes))));
        }
        if data.is_empty() {
            return self.clear_selection(selection);
        }
        if contents.secret {
            data.push((SECRET, b"secret".as_slice().into()));
        }
        let serial = self.focused_serial()?;
        let side = &self.data.sides[selection as usize];
        let (Some(manager), Some(device)) = (side.manager, side.device) else {
            return Err(unavailable(io::ErrorKind::Unsupported, "el compositor no tiene esa seleccion"));
        };
        let (kind, offer, set) = match selection {
            Selection::Clipboard => (Kind::DataSource, data_source::OFFER, data_device::SET_SELECTION),
            Selection::Primary => (Kind::PrimarySource, primary_source::OFFER, primary_device::SET_SELECTION),
        };
        let source = self.conn.create(kind, side.version, Role::None)?;
        self.conn.request(manager, proto::data_manager::CREATE_SOURCE, &[Arg::Uint(source)])?;
        for &(mime, _) in &data {
            self.conn.request(source, offer, &[Arg::Str(mime)])?;
        }
        self.conn.request(device, set, &[Arg::Uint(source), Arg::Uint(serial)])?;
        // La anterior, despues: destruirla antes dejaria que el compositor repusiera su copia.
        self.drop_source(selection)?;
        self.data.sides[selection as usize].source = Some(Source { id: source, data });
        self.changed(selection);
        Ok(())
    }

    /// Vacia la seleccion, sea de quien sea. Sin foco no se puede (`WouldBlock`).
    pub fn clear_selection(&mut self, selection: Selection) -> Result<(), Error> {
        self.alive()?;
        let serial = self.focused_serial()?;
        let Some(device) = self.data.sides[selection as usize].device else {
            return Err(unavailable(io::ErrorKind::Unsupported, "el compositor no tiene esa seleccion"));
        };
        // Primero la fuente: el compositor puede guardar una copia, y esto ultimo la vacia.
        self.drop_source(selection)?;
        let set = if selection == Selection::Clipboard { data_device::SET_SELECTION } else { primary_device::SET_SELECTION };
        self.conn.request(device, set, &[Arg::Uint(0), Arg::Uint(serial)])?;
        // Lo que se ofrecia antes ya no vale, aunque el compositor aun no haya dicho que no queda nada.
        if let Some(old) = self.data.sides[selection as usize].current.take() {
            self.destroy_offer(old)?;
        }
        self.changed(selection);
        Ok(())
    }

    fn changed(&mut self, selection: Selection) {
        if selection == Selection::Clipboard {
            self.data.changes = self.data.changes.wrapping_add(1);
        }
    }

    /// Cambia cada vez que cambia lo que hay en el portapapeles, hasta donde se sabe: sin foco, el compositor
    /// solo cuenta que lo nuestro ya no esta.
    pub fn clipboard_changes(&self) -> u32 {
        self.data.changes
    }

    /// Si lo copiado en `selection` es nuestro.
    pub fn owns(&self, selection: Selection) -> bool {
        self.data.sides[selection as usize].source.is_some()
    }

    /// Los tipos de lo que hay; con lo ajeno hace falta el foco.
    fn types(&self, selection: Selection) -> Result<Vec<&str>, Error> {
        let side = &self.data.sides[selection as usize];
        if let Some(source) = &side.source {
            return Ok(source.data.iter().map(|d| d.0).collect());
        }
        self.focused_serial()?;
        let offer = side.current.and_then(|id| self.data.offers.get(&id));
        Ok(offer.map_or_else(Vec::new, |o| o.types.iter().map(String::as_str).collect()))
    }

    /// Si lo que hay es (tambien) una imagen.
    pub fn offers_image(&self, selection: Selection) -> Result<bool, Error> {
        Ok(self.types(selection)?.iter().any(|t| t.starts_with("image/")))
    }

    /// Lee el texto o el HTML de `selection`. Lo nuestro se contesta de memoria (leerlo por una tuberia en el
    /// mismo hilo se bloquearia); lo ajeno se pide, con `deadline` como plazo.
    pub fn fetch(&mut self, selection: Selection, flavor: Flavor, deadline: Instant) -> Result<Fetch, Error> {
        self.alive()?;
        let wanted: &[&str] = match flavor {
            Flavor::Text => &TEXT,
            Flavor::Html => &HTML,
        };
        let types = self.types(selection)?;
        let Some(&mime) = wanted.iter().find(|w| types.contains(w)) else { return Ok(Fetch::Absent) };
        let side = &self.data.sides[selection as usize];
        if let Some(source) = &side.source {
            let data = source.data.iter().find(|d| d.0 == mime).map_or(&[][..], |d| &d.1);
            let text = String::from_utf8_lossy(data);
            return Ok(Fetch::Ready(if flavor == Flavor::Html { text.strip_prefix(META).unwrap_or(&text).into() } else { text.into_owned() }));
        }
        let Some(offer) = side.current else { return Ok(Fetch::Absent) };
        let id = self.receive_from(offer, mime, Purpose::Fetch { latin1: mime == "STRING" }, deadline)?;
        Ok(Fetch::Pending(id))
    }

    /// El resultado de un [`Fetch::Pending`], una vez: `None` mientras no haya terminado.
    pub fn fetched(&mut self, id: u32) -> Option<io::Result<String>> {
        let at = self.data.incoming.iter().position(|i| i.id == id && i.pipe.is_none())?;
        let done = self.data.incoming.remove(at);
        let latin1 = matches!(done.purpose, Purpose::Fetch { latin1: true });
        Some(match done.failed {
            Some(kind) => Err(io::Error::new(kind, "quien ofrece lo copiado no lo ha dado entero")),
            None => Ok(formats::decode(&done.bytes, latin1)),
        })
    }

    fn receive_from(&mut self, offer: u32, mime: &str, purpose: Purpose, deadline: Instant) -> Result<u32, Error> {
        if self.data.incoming.len() >= MAX_TRANSFERS {
            return Err(unavailable(io::ErrorKind::ResourceBusy, "demasiadas lecturas a medias"));
        }
        let (pipe, fd) = self.platform.pipe()?;
        let Some(object) = self.conn.object(offer) else { return Err(Error::Protocol("oferta desconocida")) };
        let opcode = if object.kind == Kind::DataOffer { data_offer::RECEIVE } else { primary_offer::RECEIVE };
        self.conn.request(offer, opcode, &[Arg::Str(mime)])?;
        self.conn.attach_fd(fd);
        let id = self.data.next;
        self.data.next = self.data.next.wrapping_add(1);
        self.data.incoming.push(Incoming { id, pipe: Some(pipe), bytes: Vec::new(), failed: None, deadline, purpose });
        Ok(id)
    }

    /// Las tuberias que hay que vigilar; `true`: para escribir.
    pub fn pipes(&self) -> impl Iterator<Item = (&P::Pipe, bool)> {
        let reading = self.data.incoming.iter().filter_map(|i| i.pipe.as_ref().map(|p| (p, false)));
        reading.chain(self.data.outgoing.iter().map(|o| (&o.pipe, true)))
    }

    /// Cuando hay que volver a llamar a [`Self::pump`] aunque ninguna tuberia se mueva.
    pub fn transfer_deadline(&self) -> Option<Instant> {
        let reading = self.data.incoming.iter().filter(|i| i.pipe.is_some()).map(|i| i.deadline);
        reading.chain(self.data.outgoing.iter().filter_map(|o| o.deadline)).chain(self.offline_frame_due()).min()
    }

    /// Lee y escribe lo que las tuberias admitan sin esperar y abandona las que hayan pasado su plazo.
    pub fn pump(&mut self, now: Instant) -> Result<(), Error> {
        self.offline_frames(now);
        let mut chunk = vec![0; if self.data.incoming.is_empty() { 0 } else { CHUNK }];
        for incoming in &mut self.data.incoming {
            let Some(pipe) = &mut incoming.pipe else { continue };
            let mut over = None;
            for _ in 0..BURST {
                match pipe.read(&mut chunk) {
                    Ok(0) => over = Some(None),
                    Ok(n) if incoming.bytes.len() + n > MAX_TEXT => over = Some(Some(io::ErrorKind::FileTooLarge)),
                    Ok(n) => incoming.bytes.extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => over = Some(Some(e.kind())),
                }
                if over.is_some() {
                    break;
                }
            }
            if over.is_none() && now >= incoming.deadline {
                over = Some(Some(io::ErrorKind::TimedOut));
            }
            if let Some(failed) = over {
                incoming.pipe = None;
                incoming.failed = failed;
                if failed.is_some() {
                    incoming.bytes = Vec::new();
                }
            }
        }
        self.data.outgoing.retain_mut(|out| {
            let deadline = *out.deadline.get_or_insert(now + SEND_PATIENCE);
            for _ in 0..BURST {
                match out.pipe.write(&out.data[out.at..]) {
                    Ok(0) => return false,
                    Ok(n) => out.at += n,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => return false,
                }
                if out.at >= out.data.len() {
                    return false;
                }
            }
            now < deadline
        });
        self.finish_drops()
    }

    /// Los archivos soltados cuya lista ya ha llegado.
    fn finish_drops(&mut self) -> Result<(), Error> {
        while let Some(at) = self.data.incoming.iter().position(|i| i.pipe.is_none() && matches!(i.purpose, Purpose::Drop { .. })) {
            let done = self.data.incoming.remove(at);
            let Purpose::Drop { offer, window, x, y } = done.purpose else { continue };
            if done.failed.is_none() {
                let paths = formats::paths(&done.bytes);
                if !paths.is_empty() && self.windows.contains_key(&window) {
                    self.events.push_back(Event::Drop { window, x, y, paths });
                }
                // `finish` solo vale tras una accion elegida: pedirlo sin ella corta la conexion.
                let finishes = self.data.offers.get(&offer).is_some_and(|o| o.action != 0);
                if finishes && self.data.sides[0].version >= 3 {
                    self.conn.request(offer, data_offer::FINISH, &[])?;
                }
            }
            self.destroy_offer(offer)?;
        }
        Ok(())
    }

    /// Si la ventana acepta que le suelten archivos.
    pub fn set_accepts_files(&mut self, id: u32, accepts: bool) {
        if let Some(w) = self.windows.get_mut(&id) {
            w.accepts_files = accepts;
        }
    }

    pub(crate) fn on_data_device(&mut self, object: Object, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        let selection = if object.kind == Kind::DataDevice { Selection::Clipboard } else { Selection::Primary };
        let opcode = match selection {
            Selection::Clipboard => opcode,
            // La primaria solo tiene `data_offer` y `selection`.
            Selection::Primary if opcode == primary_device::SELECTION => data_device::SELECTION,
            Selection::Primary => opcode,
        };
        match opcode {
            data_device::DATA_OFFER => {
                let id = r.uint()?;
                if let Some(old) = self.data.sides[selection as usize].introduced.take() {
                    self.destroy_offer(old)?;
                }
                let kind = if selection == Selection::Clipboard { Kind::DataOffer } else { Kind::PrimaryOffer };
                self.conn.adopt(id, kind, object.version)?;
                self.data.offers.insert(id, Offer::default());
                self.data.sides[selection as usize].introduced = Some(id);
            }
            data_device::SELECTION => {
                let id = self.introduced(selection, r.uint()?)?;
                let side = &mut self.data.sides[selection as usize];
                let old = std::mem::replace(&mut side.current, id);
                if let Some(old) = old.filter(|&old| Some(old) != id) {
                    self.destroy_offer(old)?;
                }
                // La nuestra ya se conto al ponerla, y el compositor la repite al devolvernos el foco.
                if !self.owns(selection) {
                    self.changed(selection);
                }
            }
            data_device::ENTER => {
                let (serial, surface) = (r.uint()?, r.uint()?);
                let at = (r.fixed()?, r.fixed()?);
                let offer = self.introduced(selection, r.uint()?)?;
                self.leave_drag()?;
                let (Some(offer), Some(window)) = (offer, self.window_of_surface(surface)) else {
                    return offer.map_or(Ok(()), |id| self.destroy_offer(id));
                };
                let accepted = self.windows.get(&window).is_some_and(|w| w.accepts_files)
                    && self.data.offers.get(&offer).is_some_and(|o| o.types.iter().any(|t| t == URI_LIST));
                let mime = if accepted { Arg::Str(URI_LIST) } else { Arg::Uint(0) };
                self.conn.request(offer, data_offer::ACCEPT, &[Arg::Uint(serial), mime])?;
                if object.version >= 3 {
                    let action = if accepted { data_offer::COPY } else { 0 };
                    self.conn.request(offer, data_offer::SET_ACTIONS, &[Arg::Uint(action), Arg::Uint(action)])?;
                }
                self.data.drag = Some(Drag { offer, window, accepted, x: 0, y: 0 });
                self.drag_at(at);
            }
            data_device::LEAVE => self.leave_drag()?,
            data_device::MOTION => {
                r.uint()?;
                let at = (r.fixed()?, r.fixed()?);
                self.drag_at(at);
            }
            data_device::DROP => {
                let Some(drag) = self.data.drag.take() else { return Ok(()) };
                let purpose = Purpose::Drop { offer: drag.offer, window: drag.window, x: drag.x, y: drag.y };
                let room = drag.accepted && self.data.incoming.len() < MAX_TRANSFERS;
                if room {
                    self.receive_from(drag.offer, URI_LIST, purpose, Instant::now() + DROP_PATIENCE)?;
                } else {
                    self.destroy_offer(drag.offer)?;
                }
            }
            _ => return Err(Error::Protocol("suceso de datos desconocido")),
        }
        Ok(())
    }

    /// La oferta que nombra un suceso (0, ninguna): tiene que ser una presentada.
    fn introduced(&mut self, selection: Selection, id: u32) -> Result<Option<u32>, Error> {
        if id == 0 {
            return Ok(None);
        }
        let side = &mut self.data.sides[selection as usize];
        if side.introduced == Some(id) {
            side.introduced = None;
        } else if side.current != Some(id) {
            return Err(Error::Protocol("oferta que no se ha presentado"));
        }
        Ok(Some(id))
    }

    fn drag_at(&mut self, (x, y): (f64, f64)) {
        let Some(drag) = &mut self.data.drag else { return };
        let scale = self.windows.get(&drag.window).map_or(crate::scale::UNIT, |w| w.scale);
        let pixel = |v: f64| signed(v.floor().clamp(-1e6, 1e6) as i32, scale, crate::scale::pixels);
        (drag.x, drag.y) = (pixel(x), pixel(y));
    }

    fn leave_drag(&mut self) -> Result<(), Error> {
        match self.data.drag.take() {
            // La de la seleccion no es del arrastre.
            Some(drag) if self.data.sides[0].current != Some(drag.offer) => self.destroy_offer(drag.offer),
            _ => Ok(()),
        }
    }

    pub(crate) fn on_data_offer(&mut self, id: u32, object: Object, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        if opcode == data_offer::OFFER {
            let name = r.foreign_string()?;
            let text = std::str::from_utf8(name).ok().filter(|t| !t.is_empty() && t.len() <= MAX_MIME && !t.chars().any(char::is_control));
            if let (Some(text), Some(offer)) = (text, self.data.offers.get_mut(&id))
                && offer.types.len() < MAX_MIME_TYPES
            {
                offer.types.push(text.to_string());
            }
            return Ok(());
        }
        let value = r.uint()?;
        if object.kind == Kind::DataOffer
            && opcode == data_offer::ACTION
            && let Some(offer) = self.data.offers.get_mut(&id)
        {
            offer.action = value;
        }
        Ok(())
    }

    pub(crate) fn on_data_source(&mut self, id: u32, object: Object, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        let primary = object.kind == Kind::PrimarySource;
        let selection = if primary { Selection::Primary } else { Selection::Clipboard };
        let (send, cancelled) = if primary { (primary_source::SEND, primary_source::CANCELLED) } else { (data_source::SEND, data_source::CANCELLED) };
        if opcode == send {
            let mime = r.foreign_string()?;
            let fd = self.conn.take_fd()?;
            let source = self.data.sides[selection as usize].source.as_ref().filter(|s| s.id == id);
            let data = source.and_then(|s| s.data.iter().find(|d| d.0.as_bytes() == mime)).map(|d| Rc::clone(&d.1));
            // Sin datos de ese tipo, o sin sitio, se cierra sin escribir nada.
            if let Some(data) = data
                && self.data.outgoing.len() < MAX_TRANSFERS
                && let Ok(pipe) = self.platform.writer(fd)
            {
                self.data.outgoing.push(Outgoing { pipe, data, at: 0, deadline: None });
            }
        } else if opcode == cancelled {
            if self.data.sides[selection as usize].source.as_ref().is_some_and(|s| s.id == id) {
                self.drop_source(selection)?;
                self.changed(selection);
            }
        } else if opcode == 0 {
            // `target` y lo demas del arrastre: no se empieza ninguno.
            r.foreign_string()?;
        } else if opcode == 5 {
            r.uint()?;
        }
        Ok(())
    }
}
