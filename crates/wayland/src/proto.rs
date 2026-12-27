//! Las interfaces que se usan, con sus codigos (de `wayland.xml` y `xdg-shell.xml`).

/// La interfaz de un objeto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Display,
    Registry,
    Callback,
    Compositor,
    Shm,
    ShmPool,
    Buffer,
    Surface,
    Seat,
    Pointer,
    Keyboard,
    Output,
    WmBase,
    XdgSurface,
    Toplevel,
}

impl Kind {
    /// Cuantos sucesos tiene la interfaz en esa version: un codigo mayor es desconocido.
    pub fn events(self, version: u32) -> u16 {
        let at = |since: u32, with: u16, without: u16| if version >= since { with } else { without };
        match self {
            Kind::Display => 2,
            Kind::Registry => 2,
            Kind::Callback | Kind::Shm | Kind::Buffer | Kind::WmBase | Kind::XdgSurface => 1,
            Kind::Compositor | Kind::ShmPool => 0,
            Kind::Surface => at(6, 4, 2),
            Kind::Seat => at(2, 2, 1),
            Kind::Pointer => at(9, 11, at(8, 10, at(5, 9, 5))),
            Kind::Keyboard => at(4, 6, 5),
            Kind::Output => at(4, 6, at(2, 4, 2)),
            Kind::Toplevel => at(5, 4, at(4, 3, 2)),
        }
    }
}

pub mod display {
    pub const SYNC: u16 = 0;
    pub const GET_REGISTRY: u16 = 1;
    pub const ERROR: u16 = 0;
    pub const DELETE_ID: u16 = 1;
}
pub mod registry {
    pub const BIND: u16 = 0;
    pub const GLOBAL: u16 = 0;
    pub const GLOBAL_REMOVE: u16 = 1;
}
pub mod compositor {
    pub const CREATE_SURFACE: u16 = 0;
}
pub mod shm {
    pub const CREATE_POOL: u16 = 0;
    pub const XRGB8888: u32 = 1;
}
pub mod shm_pool {
    pub const CREATE_BUFFER: u16 = 0;
    pub const DESTROY: u16 = 1;
}
pub mod buffer {
    pub const DESTROY: u16 = 0;
    pub const RELEASE: u16 = 0;
}
pub mod surface {
    pub const DESTROY: u16 = 0;
    pub const ATTACH: u16 = 1;
    pub const FRAME: u16 = 3;
    pub const COMMIT: u16 = 6;
    pub const DAMAGE_BUFFER: u16 = 9;
    pub const ENTER: u16 = 0;
    pub const LEAVE: u16 = 1;
}
pub mod seat {
    pub const GET_POINTER: u16 = 0;
    pub const GET_KEYBOARD: u16 = 1;
    pub const RELEASE: u16 = 3;
    pub const CAPABILITIES: u16 = 0;
    pub const HAS_POINTER: u32 = 1;
    pub const HAS_KEYBOARD: u32 = 2;
}
pub mod pointer {
    pub const RELEASE: u16 = 1;
    pub const ENTER: u16 = 0;
    pub const LEAVE: u16 = 1;
    pub const MOTION: u16 = 2;
    pub const BUTTON: u16 = 3;
    pub const AXIS: u16 = 4;
    pub const FRAME: u16 = 5;
    pub const AXIS_SOURCE: u16 = 6;
    pub const AXIS_STOP: u16 = 7;
    pub const AXIS_DISCRETE: u16 = 8;
    pub const AXIS_VALUE120: u16 = 9;
}
pub mod keyboard {
    pub const RELEASE: u16 = 0;
    pub const KEYMAP: u16 = 0;
    pub const ENTER: u16 = 1;
    pub const LEAVE: u16 = 2;
    pub const KEY: u16 = 3;
    pub const MODIFIERS: u16 = 4;
    pub const REPEAT_INFO: u16 = 5;
    pub const FORMAT_XKB_V1: u32 = 1;
}
pub mod output {
    pub const RELEASE: u16 = 0;
    pub const MODE: u16 = 1;
    pub const MODE_CURRENT: u32 = 1;
}
pub mod wm_base {
    pub const GET_XDG_SURFACE: u16 = 2;
    pub const PONG: u16 = 3;
    pub const PING: u16 = 0;
}
pub mod xdg_surface {
    pub const DESTROY: u16 = 0;
    pub const GET_TOPLEVEL: u16 = 1;
    pub const ACK_CONFIGURE: u16 = 4;
    pub const CONFIGURE: u16 = 0;
}
pub mod toplevel {
    pub const DESTROY: u16 = 0;
    pub const SET_TITLE: u16 = 2;
    pub const SET_APP_ID: u16 = 3;
    pub const SHOW_WINDOW_MENU: u16 = 4;
    pub const MOVE: u16 = 5;
    pub const RESIZE: u16 = 6;
    pub const SET_MIN_SIZE: u16 = 8;
    pub const SET_MAXIMIZED: u16 = 9;
    pub const UNSET_MAXIMIZED: u16 = 10;
    pub const SET_MINIMIZED: u16 = 13;
    pub const CONFIGURE: u16 = 0;
    pub const CLOSE: u16 = 1;
    pub const CONFIGURE_BOUNDS: u16 = 2;
    pub const STATE_MAXIMIZED: u32 = 1;
    pub const STATE_FULLSCREEN: u32 = 2;
    pub const STATE_RESIZING: u32 = 3;
}
