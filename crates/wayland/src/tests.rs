//! El cliente contra el compositor de mentira, todo en memoria: los descriptores son vectores compartidos.

mod data;
mod extras;
mod hostile;
mod input;
mod screen;
mod vectors;
mod window;

use crate::fake::{Fake, Files};
use crate::{Attributes, Client, Error, Event, Platform};
use std::cell::RefCell;
use std::io;
use std::rc::Rc;

pub(super) type Memory = Rc<RefCell<Vec<u8>>>;

/// El lado del cliente.
#[derive(Default)]
pub(super) struct TestPlatform {
    pub pools: usize,
    /// Si hay tema de cursores, y lo que se le ha pedido.
    pub theme: bool,
    pub asked: Vec<(String, u32)>,
    /// El tema no tiene imagenes mas grandes que las de escala 1.
    pub small: bool,
    /// Lo que cabe en una tuberia en la que escribimos; `None`, todo.
    pub room: Option<usize>,
}

/// El extremo de una tuberia: se cierra cuando el otro suelta la memoria.
pub(super) struct Pipe {
    data: Memory,
    at: usize,
    room: Option<usize>,
}

impl io::Read for Pipe {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let data = self.data.borrow();
        let left = &data[self.at..];
        if left.is_empty() {
            return if Rc::strong_count(&self.data) == 1 { Ok(0) } else { Err(io::ErrorKind::WouldBlock.into()) };
        }
        let n = left.len().min(out.len());
        out[..n].copy_from_slice(&left[..n]);
        self.at += n;
        Ok(n)
    }
}

impl io::Write for Pipe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if Rc::strong_count(&self.data) == 1 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let mut data = self.data.borrow_mut();
        let n = bytes.len().min(self.room.map_or(usize::MAX, |room| room.saturating_sub(data.len())));
        if n == 0 && !bytes.is_empty() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        data.extend_from_slice(&bytes[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Platform for TestPlatform {
    type Fd = Memory;
    type Pool = Memory;
    type Pipe = Pipe;

    fn pipe(&mut self) -> io::Result<(Pipe, Memory)> {
        let data = Memory::default();
        Ok((Pipe { data: data.clone(), at: 0, room: None }, data))
    }

    fn writer(&mut self, data: Memory) -> io::Result<Pipe> {
        Ok(Pipe { data, at: 0, room: self.room })
    }

    fn create_pool(&mut self, len: usize) -> io::Result<(Memory, Memory)> {
        self.pools += 1;
        let memory = Rc::new(RefCell::new(vec![0; len]));
        Ok((memory.clone(), memory))
    }

    fn write_pool(&mut self, pool: &Memory, offset: usize, data: &[u8]) -> io::Result<()> {
        pool.borrow_mut()[offset..offset + data.len()].copy_from_slice(data);
        Ok(())
    }

    fn cursor(&mut self, names: &[&str], scale: u32) -> Option<crate::CursorImage> {
        self.asked.push((names[0].to_string(), scale));
        let side = if self.small { 24 } else { 24 * scale.div_ceil(120) };
        let pixels = vec![0x7F; (side * side * 4) as usize];
        self.theme.then_some(crate::CursorImage { width: side, height: side, hot_x: side / 2, hot_y: 2, nominal: side, base: 24, pixels })
    }

    fn read_file(&mut self, fd: Memory, len: usize) -> io::Result<Vec<u8>> {
        fd.borrow().get(..len).map(<[u8]>::to_vec).ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
    }
}

/// El lado del compositor.
pub(super) struct TestFiles;

impl Files for TestFiles {
    type Fd = Memory;

    fn file(&mut self, bytes: &[u8]) -> Memory {
        Rc::new(RefCell::new(bytes.to_vec()))
    }

    fn read(&mut self, fd: &Memory, offset: usize, len: usize) -> Vec<u8> {
        fd.borrow()[offset..offset + len].to_vec()
    }

    fn pipe(&mut self) -> (Memory, Memory) {
        let data = Memory::default();
        (data.clone(), data)
    }

    fn write(&mut self, fd: Memory, bytes: &[u8]) {
        fd.borrow_mut().extend_from_slice(bytes);
    }
}

pub(super) struct Rig {
    pub client: Client<TestPlatform>,
    pub fake: Fake<TestFiles>,
}

impl Rig {
    /// Sin arrancar: para cambiar antes lo que ofrece el compositor.
    pub fn cold() -> Rig {
        Rig { client: Client::new(TestPlatform::default()).unwrap(), fake: Fake::new(TestFiles) }
    }

    pub fn new() -> Rig {
        let mut rig = Rig::cold();
        rig.turn().unwrap();
        assert!(rig.client.ready());
        rig
    }

    /// Cruza lo pendiente en los dos sentidos hasta que ninguno tenga nada.
    pub fn turn(&mut self) -> Result<(), Error> {
        // Cada vuelta mueve mensajes; si no se acaba nunca, hay un bucle en el protocolo.
        for _ in 0..1000 {
            let (bytes, fds) = self.client.output();
            let (bytes, fds) = (bytes.to_vec(), fds.to_vec());
            self.client.sent(bytes.len(), fds.len());
            self.fake.feed(&bytes, fds);
            let (answer, fds) = self.fake.take_output();
            if answer.is_empty() && bytes.is_empty() {
                return Ok(());
            }
            self.client.receive(&answer, fds)?;
        }
        panic!("el dialogo no termina");
    }

    pub fn events(&mut self) -> Vec<Event> {
        self.turn().unwrap();
        std::iter::from_fn(|| self.client.poll_event()).collect()
    }

    pub fn window(&mut self, width: u32, height: u32) -> u32 {
        let attrs = Attributes { title: "prueba", app_id: "sillar", size: (width, height), min_size: (100, 80), visible: true };
        self.client.create_window(&attrs).unwrap()
    }

    /// Pinta `value` en `rect` de la sombra y presenta solo eso.
    pub fn draw(&mut self, window: u32, (width, height): (u32, u32), rect: crate::Rect, value: u8) {
        let mut canvas = self.client.take_canvas(window, width, height).unwrap();
        for y in rect.y..rect.y + rect.height {
            let at = (y as usize * width as usize + rect.x as usize) * 4;
            canvas[at..at + rect.width as usize * 4].fill(value);
        }
        self.client.commit_canvas(window, canvas, width, height, Some(&[rect])).unwrap();
        self.turn().unwrap();
    }

    /// Lo que ensena el compositor es lo que hay en la sombra.
    pub fn assert_screen(&self, surface: usize, window: u32) {
        let (canvas, width, height) = self.client.canvas(window).unwrap();
        assert_eq!(self.fake.surfaces[surface].size, (width, height));
        assert!(self.fake.surfaces[surface].screen == canvas, "la pantalla no es la sombra");
        self.assert_clean();
    }

    pub fn assert_clean(&self) {
        assert_eq!(self.fake.violations, Vec::<String>::new());
    }
}
