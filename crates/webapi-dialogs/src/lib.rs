//! Dialogos, popover, `CloseWatcher` y botones con `commandfor` (HTML): lo que abren y cierran, y
//! lo que cierra Escape o un clic fuera. El nucleo y los formularios los alcanzan por los enganches
//! de `sillar_webapi_core::areas::Forms` que pone [`hooks`].

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod closewatch;
mod command;
mod dialog;
mod popover;
mod watcher;

use sillar_js::Runtime;
use sillar_webapi_core::areas::Forms;
use sillar_webapi_core::bind::Reg;
use sillar_webapi_core::cx::{Cx, Res};
use std::rc::Rc;

/// `CloseWatcher`, en las ventanas.
pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    watcher::register(cx, rt, reg)
}

/// `forms` con los enganches de este crate.
pub const fn hooks(forms: Forms) -> Forms {
    Forms {
        popover_members: popover::element_members,
        dialog_members: dialog::members,
        invoker_members: popover::invoker_members,
        button_members: command::button_members,
        button_type: command::button_type,
        activate_command: command::activate,
        invoke_popover: popover::invoke,
        close_dialog: dialog::close_dialog,
        light_dismiss: popover::light_dismiss,
        close_request: closewatch::close_request,
        popover_removed: popover::removed,
        popover_attribute: popover::attribute_changed,
        dialog_open: dialog::open_changed,
        hide_for_fullscreen: popover::hide_for_fullscreen,
        ..forms
    }
}
