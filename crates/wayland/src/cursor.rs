//! La forma del puntero: con `cursor-shape-v1` la pone el compositor; sin el, una superficie nuestra con la
//! imagen de un tema. Hay que pedirla otra vez cada vez que el puntero entra en una ventana.

use crate::Error;
use crate::client::{Client, Platform};
use crate::conn::Role;
use crate::input::{Area, edge};
use crate::proto::{self, Kind};
use crate::scale::UNIT;
use crate::wire::Arg;
use std::collections::HashMap;

/// Imagenes que se guardan subidas; con mas, las que faltan se quedan como esta el puntero.
const MAX_BUFFERS: usize = 128;

/// La forma del puntero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shape {
    #[default]
    Default,
    Text,
    Pointer,
    Wait,
    Progress,
    Crosshair,
    Move,
    NsResize,
    EwResize,
    NwseResize,
    NeswResize,
    NotAllowed,
    Help,
    Hidden,
    /// Las de cada borde de la ventana.
    N,
    S,
    E,
    W,
    Ne,
    Nw,
    Se,
    Sw,
}

impl Shape {
    /// El valor en `wp_cursor_shape_device_v1.shape`.
    pub(crate) fn code(self) -> u32 {
        match self {
            Shape::Default | Shape::Hidden => 1,
            Shape::Help => 3,
            Shape::Pointer => 4,
            Shape::Progress => 5,
            Shape::Wait => 6,
            Shape::Crosshair => 8,
            Shape::Text => 9,
            Shape::Move => 13,
            Shape::NotAllowed => 15,
            Shape::E => 18,
            Shape::N => 19,
            Shape::Ne => 20,
            Shape::Nw => 21,
            Shape::S => 22,
            Shape::Se => 23,
            Shape::Sw => 24,
            Shape::W => 25,
            Shape::EwResize => 26,
            Shape::NsResize => 27,
            Shape::NeswResize => 28,
            Shape::NwseResize => 29,
        }
    }

    /// Como se llama en los temas: el nombre de CSS y los antiguos de X.
    pub fn names(self) -> &'static [&'static str] {
        match self {
            Shape::Default | Shape::Hidden => &["default", "left_ptr"],
            Shape::Text => &["text", "xterm"],
            Shape::Pointer => &["pointer", "hand2", "hand1"],
            Shape::Wait => &["wait", "watch"],
            Shape::Progress => &["progress", "left_ptr_watch", "half-busy"],
            Shape::Crosshair => &["crosshair", "cross"],
            Shape::Move => &["move", "fleur", "all-scroll"],
            Shape::NsResize => &["ns-resize", "sb_v_double_arrow", "size_ver"],
            Shape::EwResize => &["ew-resize", "sb_h_double_arrow", "size_hor"],
            Shape::NwseResize => &["nwse-resize", "bd_double_arrow", "size_fdiag"],
            Shape::NeswResize => &["nesw-resize", "fd_double_arrow", "size_bdiag"],
            Shape::NotAllowed => &["not-allowed", "crossed_circle"],
            Shape::Help => &["help", "question_arrow"],
            Shape::N => &["n-resize", "top_side"],
            Shape::S => &["s-resize", "bottom_side"],
            Shape::E => &["e-resize", "right_side"],
            Shape::W => &["w-resize", "left_side"],
            Shape::Ne => &["ne-resize", "top_right_corner"],
            Shape::Nw => &["nw-resize", "top_left_corner"],
            Shape::Se => &["se-resize", "bottom_right_corner"],
            Shape::Sw => &["sw-resize", "bottom_left_corner"],
        }
    }

    /// Sobre un borde que redimensiona manda el borde.
    pub(crate) fn over(self, area: Area) -> Shape {
        let Area::Border(edges) = area else { return self };
        match (edges & (edge::TOP | edge::BOTTOM), edges & (edge::LEFT | edge::RIGHT)) {
            (edge::TOP, edge::LEFT) => Shape::Nw,
            (edge::TOP, edge::RIGHT) => Shape::Ne,
            (edge::TOP, _) => Shape::N,
            (edge::BOTTOM, edge::LEFT) => Shape::Sw,
            (edge::BOTTOM, edge::RIGHT) => Shape::Se,
            (edge::BOTTOM, _) => Shape::S,
            (_, edge::LEFT) => Shape::W,
            _ => Shape::E,
        }
    }
}

/// Una imagen ya subida: su `wl_buffer`, lo que mide y donde senala.
#[derive(Clone, Copy)]
struct Uploaded {
    buffer: u32,
    /// Lo que mide el bufer, y el punto en unidades de la superficie.
    size: (u32, u32),
    hot: (u32, u32),
    /// La escala del bufer.
    integer: u32,
}

pub(crate) struct Cursor<Pool> {
    /// La serie de la ultima entrada del puntero.
    pub serial: u32,
    /// `wp_cursor_shape_device_v1`.
    pub device: Option<u32>,
    /// La superficie de la imagen.
    surface: Option<u32>,
    /// Lo ultimo que se ha puesto: forma y escala.
    pub applied: Option<(Shape, u32)>,
    images: HashMap<(Shape, u32), Option<Uploaded>>,
    /// La memoria de las imagenes subidas, que no se vuelve a escribir.
    pools: Vec<Pool>,
}

impl<Pool> Default for Cursor<Pool> {
    fn default() -> Self {
        Cursor { serial: 0, device: None, surface: None, applied: None, images: HashMap::new(), pools: Vec::new() }
    }
}

impl<P: Platform> Client<P> {
    /// La forma del puntero sobre la ventana (en sus bordes, la de redimensionar).
    pub fn set_cursor(&mut self, window: u32, shape: Shape) -> Result<(), Error> {
        let Some(w) = self.windows.get_mut(&window) else { return Ok(()) };
        w.cursor = shape;
        self.apply_cursor()
    }

    /// Pone la forma que toque en la ventana bajo el puntero, si ha cambiado.
    pub(crate) fn apply_cursor(&mut self) -> Result<(), Error> {
        let Some(window) = self.input.pointer else { return Ok(()) };
        let area = self.area_at(window);
        let Some(w) = self.windows.get(&window) else { return Ok(()) };
        let shape = if self.pointer_locked(window) { Shape::Hidden } else { w.cursor.over(area) };
        let scale = w.scale;
        let Some(pointer) = self.seat.as_ref().and_then(|s| s.pointer) else { return Ok(()) };
        if self.cursor.applied == Some((shape, scale)) || self.broken() {
            return Ok(());
        }
        self.cursor.applied = Some((shape, scale));
        let serial = self.cursor.serial;
        if shape == Shape::Hidden {
            let args = [Arg::Uint(serial), Arg::Uint(0), Arg::Int(0), Arg::Int(0)];
            return self.conn.request(pointer, proto::pointer::SET_CURSOR, &args);
        }
        if let Some(device) = self.cursor.device {
            return self.conn.request(device, proto::shape_device::SET_SHAPE, &[Arg::Uint(serial), Arg::Uint(shape.code())]);
        }
        let Some(image) = self.uploaded(shape, scale)? else { return Ok(()) };
        let surface = self.cursor_surface()?;
        let args = [Arg::Uint(serial), Arg::Uint(surface), Arg::Int(image.hot.0 as i32), Arg::Int(image.hot.1 as i32)];
        self.conn.request(pointer, proto::pointer::SET_CURSOR, &args)?;
        self.conn.request(surface, proto::surface::SET_BUFFER_SCALE, &[Arg::Int(image.integer as i32)])?;
        self.conn.request(surface, proto::surface::ATTACH, &[Arg::Uint(image.buffer), Arg::Int(0), Arg::Int(0)])?;
        let all = [Arg::Int(0), Arg::Int(0), Arg::Int(image.size.0 as i32), Arg::Int(image.size.1 as i32)];
        self.conn.request(surface, proto::surface::DAMAGE_BUFFER, &all)?;
        self.conn.request(surface, proto::surface::COMMIT, &[])
    }

    fn cursor_surface(&mut self) -> Result<u32, Error> {
        if let Some(made) = self.cursor.surface {
            return Ok(made);
        }
        let surface = self.conn.create(Kind::Surface, self.compositor.1, Role::None)?;
        self.conn.request(self.compositor.0, proto::compositor::CREATE_SURFACE, &[Arg::Uint(surface)])?;
        self.cursor.surface = Some(surface);
        Ok(surface)
    }

    /// La imagen de esa forma a esa escala, subida al compositor. `None` si el tema no la tiene.
    ///
    /// Con escala de bufer entera, redondeada hacia arriba, y sin `viewporter`: hay compositores que no lo miran
    /// en la superficie del puntero y lo ensenan escalado dos veces.
    fn uploaded(&mut self, shape: Shape, scale: u32) -> Result<Option<Uploaded>, Error> {
        let whole = scale.div_ceil(UNIT).max(1);
        if let Some(&known) = self.cursor.images.get(&(shape, whole)) {
            return Ok(known);
        }
        if self.cursor.images.len() >= MAX_BUFFERS {
            return Ok(None);
        }
        let Some(image) = self.platform.cursor(shape.names(), whole.saturating_mul(UNIT)) else {
            self.cursor.images.insert((shape, whole), None);
            return Ok(None);
        };
        let row = image.width as usize * 4;
        if row == 0 || image.base == 0 || image.pixels.len() != row * image.height as usize {
            return Ok(None);
        }
        // La escala que deja la imagen mas cerca de su tamano: el tema puede no tener una tan grande.
        let integer = (image.nominal.saturating_add(image.base / 2) / image.base).clamp(1, whole);
        // Con escala entera, el bufer tiene que medir un multiplo de ella.
        let size = (image.width.next_multiple_of(integer), image.height.next_multiple_of(integer));
        let stride = size.0 as usize * 4;
        let mut pixels = vec![0; stride * size.1 as usize];
        for (to, from) in pixels.chunks_exact_mut(stride).zip(image.pixels.chunks_exact(row)) {
            to[..row].copy_from_slice(from);
        }
        let (memory, fd) = self.platform.create_pool(pixels.len())?;
        self.platform.write_pool(&memory, 0, &pixels)?;
        let pool = self.conn.create(Kind::ShmPool, self.shm.1, Role::None)?;
        self.conn.request(self.shm.0, proto::shm::CREATE_POOL, &[Arg::Uint(pool), Arg::Int(pixels.len() as i32)])?;
        self.conn.attach_fd(fd);
        let buffer = self.conn.create(Kind::Buffer, 1, Role::None)?;
        let args = [Arg::Uint(buffer), Arg::Int(0), Arg::Int(size.0 as i32), Arg::Int(size.1 as i32), Arg::Int(stride as i32), Arg::Uint(proto::shm::ARGB8888)];
        self.conn.request(pool, proto::shm_pool::CREATE_BUFFER, &args)?;
        // El bufer mantiene viva la memoria.
        self.conn.request(pool, proto::shm_pool::DESTROY, &[])?;
        self.conn.retire(pool);
        self.cursor.pools.push(memory);
        let uploaded = Uploaded { buffer, size, hot: (image.hot_x / integer, image.hot_y / integer), integer };
        self.cursor.images.insert((shape, whole), Some(uploaded));
        Ok(Some(uploaded))
    }
}
