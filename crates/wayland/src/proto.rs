//! Las interfaces que se usan, con sus codigos (de `wayland.xml`, `xdg-shell.xml`, `viewporter.xml`,
//! `fractional-scale-v1.xml`, `cursor-shape-v1.xml`, `primary-selection-unstable-v1.xml`,
//! `text-input-unstable-v3.xml`, `pointer-constraints-unstable-v1.xml`, `relative-pointer-unstable-v1.xml` y
//! `xdg-foreign-unstable-v2.xml`).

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
    Positioner,
    Popup,
    Region,
    Viewporter,
    Viewport,
    ScaleManager,
    FractionalScale,
    ShapeManager,
    ShapeDevice,
    Activation,
    DataManager,
    DataDevice,
    DataSource,
    DataOffer,
    PrimaryManager,
    PrimaryDevice,
    PrimarySource,
    PrimaryOffer,
    TextManager,
    TextInput,
    Constraints,
    LockedPointer,
    RelativeManager,
    RelativePointer,
    Exporter,
    Exported,
}

impl Kind {
    /// Cuantos sucesos tiene la interfaz en esa version: un codigo mayor es desconocido.
    pub fn events(self, version: u32) -> u16 {
        let at = |since: u32, with: u16, without: u16| if version >= since { with } else { without };
        match self {
            Kind::Display => 2,
            Kind::Registry => 2,
            Kind::Callback | Kind::Shm | Kind::Buffer | Kind::WmBase | Kind::XdgSurface | Kind::FractionalScale => 1,
            Kind::Compositor | Kind::ShmPool | Kind::Positioner | Kind::Region => 0,
            Kind::Viewporter | Kind::Viewport | Kind::ScaleManager | Kind::ShapeManager | Kind::ShapeDevice | Kind::Activation => 0,
            Kind::DataManager | Kind::PrimaryManager => 0,
            Kind::TextManager | Kind::Constraints | Kind::RelativeManager | Kind::Exporter => 0,
            Kind::RelativePointer | Kind::Exported => 1,
            Kind::LockedPointer => 2,
            Kind::TextInput => 6,
            Kind::PrimaryDevice | Kind::PrimarySource => 2,
            Kind::PrimaryOffer => 1,
            Kind::DataDevice => 6,
            Kind::DataSource => at(3, 6, 3),
            Kind::DataOffer => at(3, 3, 1),
            Kind::Popup => at(3, 3, 2),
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
    pub const CREATE_REGION: u16 = 1;
}
pub mod region {
    pub const DESTROY: u16 = 0;
}
pub mod shm {
    pub const CREATE_POOL: u16 = 0;
    pub const ARGB8888: u32 = 0;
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
    pub const SET_INPUT_REGION: u16 = 5;
    pub const COMMIT: u16 = 6;
    pub const SET_BUFFER_SCALE: u16 = 8;
    pub const DAMAGE_BUFFER: u16 = 9;
    pub const ENTER: u16 = 0;
    pub const LEAVE: u16 = 1;
    pub const PREFERRED_BUFFER_SCALE: u16 = 2;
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
    pub const SET_CURSOR: u16 = 0;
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
    pub const GEOMETRY: u16 = 0;
    pub const MODE: u16 = 1;
    pub const DONE: u16 = 2;
    pub const SCALE: u16 = 3;
    pub const MODE_CURRENT: u32 = 1;
}
pub mod wm_base {
    pub const CREATE_POSITIONER: u16 = 1;
    pub const GET_XDG_SURFACE: u16 = 2;
    pub const PONG: u16 = 3;
    pub const PING: u16 = 0;
}
pub mod xdg_surface {
    pub const DESTROY: u16 = 0;
    pub const GET_TOPLEVEL: u16 = 1;
    pub const GET_POPUP: u16 = 2;
    pub const ACK_CONFIGURE: u16 = 4;
    pub const CONFIGURE: u16 = 0;
}
pub mod activation {
    pub const DESTROY: u16 = 0;
    pub const ACTIVATE: u16 = 2;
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
    pub const SET_FULLSCREEN: u16 = 11;
    pub const UNSET_FULLSCREEN: u16 = 12;
    pub const SET_MINIMIZED: u16 = 13;
    pub const CONFIGURE: u16 = 0;
    pub const CLOSE: u16 = 1;
    pub const CONFIGURE_BOUNDS: u16 = 2;
    pub const STATE_MAXIMIZED: u32 = 1;
    pub const STATE_FULLSCREEN: u32 = 2;
    pub const STATE_RESIZING: u32 = 3;
    pub const STATE_ACTIVATED: u32 = 4;
    pub const STATE_SUSPENDED: u32 = 9;
}
pub mod positioner {
    pub const DESTROY: u16 = 0;
    pub const SET_SIZE: u16 = 1;
    pub const SET_ANCHOR_RECT: u16 = 2;
    pub const SET_ANCHOR: u16 = 3;
    pub const SET_GRAVITY: u16 = 4;
    pub const SET_CONSTRAINT_ADJUSTMENT: u16 = 5;
    pub const SET_OFFSET: u16 = 6;
    /// Los valores de `anchor` y `gravity`.
    pub const TOP_LEFT: u32 = 5;
    pub const BOTTOM_RIGHT: u32 = 8;
    /// Deslizar en los dos ejes si no cabe.
    pub const SLIDE: u32 = 1 | 2;
}
pub mod popup {
    pub const DESTROY: u16 = 0;
    pub const CONFIGURE: u16 = 0;
    pub const POPUP_DONE: u16 = 1;
    pub const REPOSITIONED: u16 = 2;
}
pub mod viewporter {
    pub const GET_VIEWPORT: u16 = 1;
}
pub mod viewport {
    pub const DESTROY: u16 = 0;
    pub const SET_DESTINATION: u16 = 2;
}
pub mod scale_manager {
    pub const GET_FRACTIONAL_SCALE: u16 = 1;
}
pub mod fractional_scale {
    pub const DESTROY: u16 = 0;
    pub const PREFERRED_SCALE: u16 = 0;
}
pub mod shape_manager {
    pub const GET_POINTER: u16 = 1;
}
pub mod shape_device {
    pub const DESTROY: u16 = 0;
    pub const SET_SHAPE: u16 = 1;
}
/// `wl_data_device_manager` y `zwp_primary_selection_device_manager_v1`: las mismas peticiones.
pub mod data_manager {
    pub const CREATE_SOURCE: u16 = 0;
    pub const GET_DEVICE: u16 = 1;
}
pub mod data_device {
    pub const SET_SELECTION: u16 = 1;
    pub const RELEASE: u16 = 2;
    pub const DATA_OFFER: u16 = 0;
    pub const ENTER: u16 = 1;
    pub const LEAVE: u16 = 2;
    pub const MOTION: u16 = 3;
    pub const DROP: u16 = 4;
    pub const SELECTION: u16 = 5;
}
pub mod data_source {
    pub const OFFER: u16 = 0;
    pub const DESTROY: u16 = 1;
    pub const SEND: u16 = 1;
    pub const CANCELLED: u16 = 2;
}
pub mod data_offer {
    pub const ACCEPT: u16 = 0;
    pub const RECEIVE: u16 = 1;
    pub const DESTROY: u16 = 2;
    pub const FINISH: u16 = 3;
    pub const SET_ACTIONS: u16 = 4;
    pub const OFFER: u16 = 0;
    pub const SOURCE_ACTIONS: u16 = 1;
    pub const ACTION: u16 = 2;
    pub const COPY: u32 = 1;
}
pub mod primary_device {
    pub const SET_SELECTION: u16 = 0;
    pub const DESTROY: u16 = 1;
    pub const DATA_OFFER: u16 = 0;
    pub const SELECTION: u16 = 1;
}
pub mod primary_source {
    pub const OFFER: u16 = 0;
    pub const DESTROY: u16 = 1;
    pub const SEND: u16 = 0;
    pub const CANCELLED: u16 = 1;
}
pub mod primary_offer {
    pub const RECEIVE: u16 = 0;
    pub const DESTROY: u16 = 1;
    pub const OFFER: u16 = 0;
}
pub mod text_manager {
    pub const GET_TEXT_INPUT: u16 = 1;
}
pub mod text_input {
    pub const DESTROY: u16 = 0;
    pub const ENABLE: u16 = 1;
    pub const DISABLE: u16 = 2;
    pub const SET_SURROUNDING_TEXT: u16 = 3;
    pub const SET_CONTENT_TYPE: u16 = 5;
    pub const SET_CURSOR_RECTANGLE: u16 = 6;
    pub const COMMIT: u16 = 7;
    pub const ENTER: u16 = 0;
    pub const LEAVE: u16 = 1;
    pub const PREEDIT_STRING: u16 = 2;
    pub const COMMIT_STRING: u16 = 3;
    pub const DELETE_SURROUNDING_TEXT: u16 = 4;
    pub const DONE: u16 = 5;
}
pub mod constraints {
    pub const LOCK_POINTER: u16 = 1;
}
pub mod locked_pointer {
    pub const DESTROY: u16 = 0;
    pub const LOCKED: u16 = 0;
    pub const UNLOCKED: u16 = 1;
}
pub mod relative_manager {
    pub const GET_RELATIVE_POINTER: u16 = 1;
}
pub mod relative_pointer {
    pub const DESTROY: u16 = 0;
    pub const RELATIVE_MOTION: u16 = 0;
}
pub mod exporter {
    pub const EXPORT_TOPLEVEL: u16 = 1;
}
pub mod exported {
    pub const DESTROY: u16 = 0;
    pub const HANDLE: u16 = 0;
}
