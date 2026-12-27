//! El ajuste «que pueden leer los archivos locales», junto a los de privacidad y seguridad: las dos
//! opciones con su explicacion siempre a la vista.

use super::{Pg, section};
use crate::app::Shared;
use crate::app::cmd::{PageAction, SettingChange};
use crate::strings as s;
use sillar_gfx::Rect;

const LINE: f32 = 19.0;

pub(super) fn settings(g: &mut Pg, sh: &Shared, x: f32, cw: f32, y: &mut f32) {
    let t = g.t;
    let all = crate::host::all_disk_setting(&sh.profile.settings.permissions);
    let fonts = g.p.fonts;
    let height = |text: &str, inset: f32| crate::ui::wrap(fonts, text, 12.0, cw - inset - 16.0).len() as f32 * LINE;
    let options = [(false, s::SET_LOCAL_FOLDER, s::SET_LOCAL_FOLDER_TEXT), (true, s::SET_LOCAL_DISK, s::SET_LOCAL_DISK_TEXT)];
    let intro = height(s::SET_LOCAL_FILES_TEXT, 16.0) + 8.0;
    let rows: f32 = options.iter().map(|o| 36.0 + height(o.2, 46.0) + 4.0).sum();
    let inner = 8.0 + intro + rows + height(s::SET_LOCAL_NEVER_TEXT, 16.0) + 16.0;
    // En filas de las de `section`.
    let card = section(g, x, y, cw, s::SET_LOCAL_FILES, ((inner - 8.0) / 44.0).ceil() as usize);
    let mut ry = card.y + 8.0;
    g.p.paragraph(s::SET_LOCAL_FILES_TEXT, card.x + 16.0, ry, cw - 32.0, 12.0, t.text_dim, LINE);
    ry += intro;
    for (value, label, text) in options {
        g.radio(Rect::new(card.x, ry, cw, 36.0), label, all == value, PageAction::Setting(SettingChange::LocalFiles(value)));
        ry += 36.0;
        ry += g.p.paragraph(text, card.x + 46.0, ry, cw - 62.0, 12.0, t.text_dim, LINE) + 4.0;
    }
    g.p.paragraph(s::SET_LOCAL_NEVER_TEXT, card.x + 16.0, ry + 8.0, cw - 32.0, 12.0, t.text_dim, LINE);
}
