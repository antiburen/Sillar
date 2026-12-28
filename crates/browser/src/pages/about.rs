//! «Acerca de Sillar»: la version y, de las actualizaciones, el estado, el boton y el interruptor.

use super::{Pg, section};
use crate::app::Shared;
use crate::app::cmd::{PageAction, SettingChange};
use crate::strings as s;
use sillar_gfx::Rect;
use sillar_updater::{Stage, Status};

const ROW: f32 = 44.0;
const BUTTON: f32 = 200.0;

pub(super) fn settings(g: &mut Pg, sh: &Shared, x: f32, cw: f32, y: &mut f32) {
    let t = g.t;
    let view = sh.updates.view();
    let card = section(g, x, y, cw, s::SET_ABOUT, if view.can_check { 4 } else { 2 });
    let line = |i: f32, w: f32| Rect::new(card.x + 16.0, card.y + 4.0 + i * ROW, w, ROW);
    g.text(&s::about(&sillar_upgrade::shown_version()), line(0.0, cw - 32.0), 13.0, t.text, false);
    let ready = sh.keeper.ready().is_some();
    let status = if ready && sh.keeper.warned() { s::UPDATE_RESTART_LOSES.get().to_string() } else { view.status_text() };
    g.text(&status, line(1.0, cw - BUTTON - 48.0), 13.0, t.text_dim, false);
    if !view.can_check {
        return;
    }
    let button = Rect::new(card.right() - BUTTON - 16.0, card.y + ROW + 11.0, BUTTON, 30.0);
    match view.status {
        _ if ready => {
            let label = if sh.keeper.warned() { s::UPDATE_RESTART_ANYWAY } else { s::UPDATE_RESTART };
            g.button(button, label, PageAction::Restart, true);
        }
        Status::Available { .. } | Status::Download { stage: Stage::Ready, .. } => g.button(button, s::UPDATE_GET, PageAction::GetUpdate, true),
        Status::Download { stage: Stage::Metered, .. } => g.button(button, s::UPDATE_DOWNLOAD, PageAction::DownloadUpdate, true),
        _ => g.button(button, s::UPDATE_CHECK, PageAction::CheckUpdates, false),
    }
    let row = Rect::new(card.x, card.y + 4.0 + 2.0 * ROW, cw, ROW);
    g.toggle(row, s::UPDATE_AUTO, view.enabled, PageAction::Setting(SettingChange::Updates(!view.enabled)));
    g.text(s::UPDATE_AUTO_HINT, line(3.0, cw - 32.0), 12.0, t.text_dim, false);
}
