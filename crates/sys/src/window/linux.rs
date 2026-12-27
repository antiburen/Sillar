//! En Linux todavia no hay ventanas. No se puede crear un bucle de eventos, asi que ni el bucle
//! ni las ventanas pueden tener un valor.

use super::{Cursor, Event, Frame, FrameOptions, HitTestConfig, Image, PanelButton, PanelState, Rect, SizeState, TimerId, WindowAttributes, WindowId};
use std::io;
use std::marker::PhantomData;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

/// Bytes maximos de un mensaje de [`send_to_loop`].
pub const MAX_LOOP_MESSAGE: usize = 64 * 1024;

/// Sin valores: lo que lo contiene no existe.
#[derive(Clone, Debug)]
enum Never {}

/// Con `Drop`, como lo que sustituye: soltar a mano uno de estos tipos vale en todos los sistemas.
impl Drop for Never {
    fn drop(&mut self) {
        match *self {}
    }
}

fn missing() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "sin ventanas en Linux")
}

/// Bucle de eventos del hilo actual.
pub struct EventLoop {
    never: Never,
    _not_send: PhantomData<Rc<()>>,
}

/// Despierta el bucle desde cualquier hilo.
#[derive(Clone, Debug)]
pub struct EventLoopProxy {
    never: Never,
}

impl EventLoopProxy {
    pub fn wake(&self) -> io::Result<()> {
        match self.never {}
    }
}

impl EventLoop {
    pub fn new() -> io::Result<EventLoop> {
        Err(missing())
    }

    pub fn listen(&self, _name: &str) {
        match self.never {}
    }

    pub fn stop_listening(&self) {
        match self.never {}
    }

    pub fn proxy(&self) -> EventLoopProxy {
        match self.never {}
    }

    pub fn run<F: FnMut(Event)>(&self, _handler: F) -> io::Result<()> {
        match self.never {}
    }

    pub fn pump(&self) {
        match self.never {}
    }

    pub fn exit(&self) {
        match self.never {}
    }

    pub fn set_timer(&self, _interval: Duration) -> io::Result<TimerId> {
        match self.never {}
    }

    pub fn kill_timer(&self, _id: TimerId) {
        match self.never {}
    }

    pub fn wait_for_vblank(&self) -> io::Result<()> {
        match self.never {}
    }
}

pub fn visible_window_titles(_patterns: &[&str]) -> io::Result<Vec<String>> {
    Err(missing())
}

pub fn wait_for_vblank() -> io::Result<()> {
    Err(missing())
}

/// No hay de donde leer la preferencia: nadie ha pedido reducir el movimiento.
pub fn prefers_reduced_motion() -> bool {
    false
}

pub fn send_to_loop(_name: &str, _data: &[u8], _wait: Duration) -> io::Result<()> {
    Err(missing())
}

pub fn end_loop_owner(_name: &str, _exe: &Path) -> io::Result<()> {
    Err(missing())
}

/// No hay bucles que escuchen, ni por tanto un navegador sin ventana.
pub fn silent_browser_running(_exes: &[&str]) -> bool {
    false
}

/// Ventana propia.
#[derive(Debug)]
pub struct Window {
    never: Never,
    _not_send: PhantomData<Rc<()>>,
}

impl Window {
    pub fn new(_el: &EventLoop, _attrs: &WindowAttributes) -> io::Result<Window> {
        Err(missing())
    }

    pub fn new_popup(_el: &EventLoop, _owner: &Window, _rect: Rect, _background: u32) -> io::Result<Window> {
        Err(missing())
    }

    pub fn new_tooltip(_el: &EventLoop, _owner: &Window, _rect: Rect, _background: u32) -> io::Result<Window> {
        Err(missing())
    }

    pub fn new_floating(_el: &EventLoop, _title: &str, _rect: Rect, _min_size: (u32, u32), _topmost: bool) -> io::Result<Window> {
        Err(missing())
    }

    pub fn id(&self) -> WindowId {
        match self.never {}
    }

    pub fn set_title(&self, _title: &str) {
        match self.never {}
    }

    pub fn show(&self, _activate: bool) {
        match self.never {}
    }

    pub fn hide(&self) {
        match self.never {}
    }

    pub fn minimize(&self) {
        match self.never {}
    }

    pub fn minimize_without_activating(&self) {
        match self.never {}
    }

    pub fn maximize(&self) {
        match self.never {}
    }

    pub fn restore(&self) {
        match self.never {}
    }

    pub fn activate(&self) {
        match self.never {}
    }

    pub fn is_maximized(&self) -> bool {
        match self.never {}
    }

    pub fn is_minimized(&self) -> bool {
        match self.never {}
    }

    pub fn is_visible(&self) -> bool {
        match self.never {}
    }

    pub fn state(&self) -> SizeState {
        match self.never {}
    }

    pub fn inner_size(&self) -> (u32, u32) {
        match self.never {}
    }

    pub fn outer_rect(&self) -> Rect {
        match self.never {}
    }

    pub fn normal_placement(&self) -> (Rect, bool) {
        match self.never {}
    }

    pub fn set_outer_rect(&self, _r: Rect) {
        match self.never {}
    }

    pub fn client_to_screen(&self, _x: i32, _y: i32) -> (i32, i32) {
        match self.never {}
    }

    pub fn dpi(&self) -> u32 {
        match self.never {}
    }

    pub fn scale_factor(&self) -> f32 {
        match self.never {}
    }

    pub fn is_dark(&self) -> bool {
        match self.never {}
    }

    pub fn frame_rect(&self) -> Rect {
        match self.never {}
    }

    pub fn monitor_rect(&self) -> Rect {
        match self.never {}
    }

    pub fn monitor_work_area(&self) -> Rect {
        match self.never {}
    }

    pub fn refresh_rate(&self) -> Option<u32> {
        match self.never {}
    }

    pub fn request_redraw(&self) {
        match self.never {}
    }

    pub fn present(&self, _frame: &Frame<'_>, _damage: &[Rect]) -> io::Result<()> {
        match self.never {}
    }

    pub fn has_surface(&self, _width: u32, _height: u32) -> bool {
        match self.never {}
    }

    pub fn release_surface(&self, _keep_screen: bool) {
        match self.never {}
    }

    pub fn surface_bytes(&self) -> usize {
        match self.never {}
    }

    pub fn draw(&self, _width: u32, _height: u32, _changed: &[Rect], _paint: impl FnOnce(&mut [u8])) -> io::Result<()> {
        match self.never {}
    }

    pub fn capture(&self) -> io::Result<Image> {
        match self.never {}
    }

    pub fn set_hit_test(&self, _cfg: HitTestConfig) {
        match self.never {}
    }

    pub fn set_cursor(&self, _c: Cursor) {
        match self.never {}
    }

    pub fn set_ime_allowed(&self, _allowed: bool) {
        match self.never {}
    }

    pub fn set_ime_cursor_area(&self, _area: Rect) {
        match self.never {}
    }

    pub fn cancel_ime(&self) {
        match self.never {}
    }

    pub fn set_frame_options(&self, _f: FrameOptions) {
        match self.never {}
    }

    pub fn set_min_size(&self, _w: u32, _h: u32) {
        match self.never {}
    }

    pub fn is_fullscreen(&self) -> bool {
        match self.never {}
    }

    pub fn set_fullscreen(&self, _on: bool) {
        match self.never {}
    }

    pub fn set_aspect(&self, _aspect: (u32, u32)) {
        match self.never {}
    }

    pub fn simulate_mouse_move(&self, _x: i32, _y: i32) {
        match self.never {}
    }

    pub fn lock_pointer(&self, _unadjusted: bool) -> bool {
        match self.never {}
    }

    pub fn unlock_pointer(&self) {
        match self.never {}
    }

    pub fn set_media_panel(&self, _state: Option<&PanelState>) -> io::Result<()> {
        match self.never {}
    }

    pub fn has_media_panel(&self) -> bool {
        match self.never {}
    }

    pub fn take_media_buttons(&self) -> Vec<PanelButton> {
        match self.never {}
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

/// Portapapeles del sistema.
pub mod clipboard {
    use super::{Image, missing};
    pub use crate::window::data::Contents;
    use std::io;

    pub fn sequence_number() -> io::Result<u32> {
        Err(missing())
    }

    pub fn get_text() -> io::Result<Option<String>> {
        Err(missing())
    }

    pub fn set_text(_text: &str) -> io::Result<()> {
        Err(missing())
    }

    pub fn set_secret_text(_text: &str) -> io::Result<u32> {
        Err(missing())
    }

    pub fn clear() -> io::Result<()> {
        Err(missing())
    }

    pub fn get_html() -> io::Result<Option<String>> {
        Err(missing())
    }

    pub fn set_html(_fragment: &str, _alt_text: Option<&str>) -> io::Result<()> {
        Err(missing())
    }

    pub fn get_image() -> io::Result<Option<Image>> {
        Err(missing())
    }

    pub fn set_image(_img: &Image) -> io::Result<()> {
        Err(missing())
    }

    pub fn get_contents(_image: bool) -> io::Result<Contents> {
        Err(missing())
    }

    pub fn set_contents(_contents: &Contents) -> io::Result<()> {
        Err(missing())
    }
}

/// Dialogos del sistema.
pub mod dialog {
    use super::{Window, missing};
    pub use crate::window::data::{Buttons, FileFilter};
    use std::io;
    use std::path::{Path, PathBuf};

    /// No se ensena nada, asi que nadie dice que si.
    pub fn message(_title: &str, _text: &str, _buttons: Buttons) -> bool {
        false
    }

    pub fn open_files(_owner: Option<&Window>, _title: &str, _filters: &[FileFilter], _multiple: bool) -> io::Result<Vec<PathBuf>> {
        Err(missing())
    }

    pub fn save_file(_owner: Option<&Window>, _title: &str, _filters: &[FileFilter], _suggested_name: &str) -> io::Result<Option<PathBuf>> {
        Err(missing())
    }

    pub fn save_file_in(
        _owner: Option<&Window>,
        _title: &str,
        _filters: &[FileFilter],
        _suggested_name: &str,
        _folder: Option<&Path>,
    ) -> io::Result<Option<PathBuf>> {
        Err(missing())
    }

    pub fn pick_folder(_owner: Option<&Window>, _title: &str, _initial: Option<&Path>) -> io::Result<Option<PathBuf>> {
        Err(missing())
    }

    /// Una ventana como duena de un dialogo que se muestra desde otro hilo.
    #[derive(Clone, Copy, Debug)]
    pub struct DialogOwner(std::convert::Infallible);

    impl DialogOwner {
        pub fn of(w: &Window) -> DialogOwner {
            match w.never {}
        }
    }

    pub fn choose(_owner: DialogOwner, _title: &str, _filters: &[FileFilter], _multiple: bool, _folder: bool, _remember: bool) -> io::Result<Vec<PathBuf>> {
        Err(missing())
    }

    pub fn choose_save(_owner: DialogOwner, _title: &str, _filters: &[FileFilter], _suggested_name: &str, _remember: bool) -> io::Result<Vec<PathBuf>> {
        Err(missing())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_loop_is_created_and_nothing_is_claimed_to_be_there() {
        let kind = |e: io::Error| e.kind();
        assert_eq!(EventLoop::new().err().map(kind), Some(io::ErrorKind::Unsupported));
        assert_eq!(clipboard::get_text().err().map(kind), Some(io::ErrorKind::Unsupported));
        assert_eq!(dialog::open_files(None, "", &[], false).err().map(kind), Some(io::ErrorKind::Unsupported));
        assert!(!auth::available());
    }
}
