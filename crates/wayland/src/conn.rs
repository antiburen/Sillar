//! La conexion sin E/S: los objetos vivos, los bytes y descriptores llegados y los que faltan por salir.

use crate::Error;
use crate::proto::Kind;
use crate::wire::{self, Arg};
use std::collections::{HashMap, VecDeque};

/// Objetos a la vez.
pub const MAX_OBJECTS: usize = 4096;
/// Descriptores llegados sin suceso que los haya recogido.
pub const MAX_QUEUED_FDS: usize = 64;
/// Bytes por enviar: un compositor que no lee no puede hacernos crecer sin fin.
pub const MAX_OUTPUT: usize = 4 << 20;
/// El primer identificador que reparte el servidor: por debajo, los nuestros.
const SERVER_IDS: u32 = 0xFF00_0000;

/// De quien es un objeto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    None,
    /// Una de las dos idas y vueltas del arranque.
    Sync(u8),
    /// De una ventana: superficie, `xdg_surface`, `xdg_toplevel` o su aviso de fotograma.
    Window(u32),
    /// El bufer `slot` de una ventana.
    Buffer(u32, u8),
    /// Un global, por su nombre en el registro.
    Global(u32),
    /// La ida y vuelta de [`crate::Client::fence`].
    Fence,
}

#[derive(Clone, Copy, Debug)]
pub struct Object {
    pub kind: Kind,
    pub version: u32,
    pub role: Role,
    /// Destruido por nosotros y pendiente de `delete_id`: sus sucesos se ignoran.
    pub dead: bool,
}

/// El identificador de `wl_display`.
pub const DISPLAY: u32 = 1;

pub struct Connection<F> {
    objects: HashMap<u32, Object>,
    free: Vec<u32>,
    next: u32,
    pub(crate) input: Vec<u8>,
    pub(crate) input_fds: VecDeque<F>,
    output: Vec<u8>,
    output_fds: Vec<F>,
    /// No hay nadie al otro lado: ver [`Connection::mute`].
    mute: bool,
}

impl<F> Connection<F> {
    pub fn new() -> Connection<F> {
        let display = Object { kind: Kind::Display, version: 1, role: Role::None, dead: false };
        Connection {
            objects: HashMap::from([(DISPLAY, display)]),
            free: Vec::new(),
            next: DISPLAY + 1,
            input: Vec::new(),
            input_fds: VecDeque::new(),
            output: Vec::new(),
            output_fds: Vec::new(),
            mute: false,
        }
    }

    /// Desde ahora no se escribe nada y lo que se suelta queda libre ya: no habra `delete_id`.
    pub fn mute(&mut self) {
        self.mute = true;
    }

    pub fn object(&self, id: u32) -> Option<Object> {
        self.objects.get(&id).copied()
    }

    pub fn objects(&self) -> usize {
        self.objects.len()
    }

    /// Un identificador nuevo para un objeto que se va a pedir.
    pub fn create(&mut self, kind: Kind, version: u32, role: Role) -> Result<u32, Error> {
        if self.objects.len() >= MAX_OBJECTS {
            return Err(Error::Protocol("demasiados objetos"));
        }
        let id = match self.free.pop() {
            Some(id) => id,
            None if self.next < SERVER_IDS => {
                self.next += 1;
                self.next - 1
            }
            None => return Err(Error::Protocol("no quedan identificadores")),
        };
        self.objects.insert(id, Object { kind, version, role, dead: false });
        Ok(id)
    }

    /// Un objeto que crea el servidor, con un identificador de su mitad: libre o de uno ya destruido.
    pub fn adopt(&mut self, id: u32, kind: Kind, version: u32) -> Result<(), Error> {
        let taken = self.objects.get(&id).map(|o| !o.dead);
        if id < SERVER_IDS || taken == Some(true) {
            return Err(Error::Protocol("identificador del servidor que no vale"));
        }
        if taken.is_none() && self.objects.len() >= MAX_OBJECTS {
            return Err(Error::Protocol("demasiados objetos"));
        }
        self.objects.insert(id, Object { kind, version, role: Role::None, dead: false });
        Ok(())
    }

    /// Ya no interesa: el identificador sigue ocupado hasta que el servidor lo confirme.
    pub fn retire(&mut self, id: u32) {
        if self.mute {
            if self.objects.remove(&id).is_some() {
                self.free.push(id);
            }
        } else if let Some(o) = self.objects.get_mut(&id) {
            o.dead = true;
        }
    }

    /// `wl_display.delete_id`: el servidor suelta un identificador nuestro.
    pub fn deleted(&mut self, id: u32) -> Result<(), Error> {
        if id == DISPLAY || self.objects.remove(&id).is_none() {
            return Err(Error::Protocol("delete_id de un objeto desconocido"));
        }
        self.free.push(id);
        Ok(())
    }

    pub fn request(&mut self, object: u32, opcode: u16, args: &[Arg<'_>]) -> Result<(), Error> {
        if self.mute {
            return Ok(());
        }
        wire::write(&mut self.output, object, opcode, args)?;
        if self.output.len() > MAX_OUTPUT {
            return Err(Error::Protocol("el compositor no lee lo que se le envia"));
        }
        Ok(())
    }

    /// El descriptor del ultimo mensaje pedido.
    pub fn attach_fd(&mut self, fd: F) {
        if !self.mute {
            self.output_fds.push(fd);
        }
    }

    pub fn push_input(&mut self, bytes: &[u8], fds: impl IntoIterator<Item = F>) -> Result<(), Error> {
        self.input.extend_from_slice(bytes);
        for fd in fds {
            // Lo que sobra se cierra al soltarlo.
            if self.input_fds.len() >= MAX_QUEUED_FDS {
                return Err(Error::Protocol("descriptores de mas"));
            }
            self.input_fds.push_back(fd);
        }
        Ok(())
    }

    /// El descriptor que trae el suceso en curso.
    pub fn take_fd(&mut self) -> Result<F, Error> {
        self.input_fds.pop_front().ok_or(Error::Protocol("falta el descriptor de un suceso"))
    }

    /// Lo que falta por enviar. Los descriptores van con el primer byte que salga o antes.
    pub fn output(&self) -> (&[u8], &[F]) {
        (&self.output, &self.output_fds)
    }

    /// Han salido `bytes` bytes y `fds` descriptores.
    pub fn sent(&mut self, bytes: usize, fds: usize) {
        self.output.drain(..bytes.min(self.output.len()));
        self.output_fds.drain(..fds.min(self.output_fds.len()));
    }
}

impl<F> Default for Connection<F> {
    fn default() -> Self {
        Connection::new()
    }
}
