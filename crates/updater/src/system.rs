//! Donde las actualizaciones llegan con el sistema: la interfaz lo dice y nada mas.

use crate::view::{Status, View};

pub struct Updates;

impl Updates {
    pub fn start(_test_mode: bool, _profile: Option<&std::path::Path>) -> Updates {
        Updates
    }

    pub fn view(&self) -> View {
        View { status: Status::System, ..View::default() }
    }

    pub fn take_changed(&self) -> bool {
        false
    }

    pub fn set_enabled(&self, _on: bool) {}

    pub fn check_now(&self) {}

    pub fn download_now(&self) {}

    pub fn notice_painted(&self) {}

    pub fn dismiss_notice(&self) {}
}
