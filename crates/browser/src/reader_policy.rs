//! Lo que el lector no puede hacer el solo: aflojar una proteccion, conceder acceso ni sacar o
//! entregar datos guardados (cualquier programa puede hacer de lector). Cada `match` nombra todas
//! las variantes: una nueva obliga a decidir. Al negarse, el foco va al control para hacerlo con el
//! teclado, que sigue su camino de siempre.

use crate::app::Shared;
use crate::app::cmd::{Cmd, PageAction, SettingChange};
use crate::app::window::*;
use crate::autofill_ui::{EditTarget, PwAction};
use crate::dialogs::Stop;
use crate::host::storage_access as sa;
use crate::passwords::store::{PREF_ADDRESSES, PREF_INCOGNITO};
use crate::strings as s;
use sillar_net::cookies::{CookieJar, SiteRule};
use sillar_protocol::EditCommand;

impl BrowserWindow {
    pub(crate) fn reader_refuses(&self, sh: &Shared, hit: Hit) -> bool {
        let refused = |c: Option<Cmd>| c.is_some_and(|c| self.cmd_refused(sh, &c));
        match hit {
            Hit::PermAllow | Hit::PermOnce | Hit::DownloadsAllow | Hit::Popup | Hit::Autofill(_) => true,
            Hit::DialogOk => self.dialog_needs_hand(),
            // Tocar un campo mueve la parada: con algo guardado, el Intro siguiente lo entregaria.
            Hit::DialogField | Hit::DialogSecret => self.dialog_filled(),
            Hit::MenuItem(i) => match &self.overlay {
                Some(Overlay::Menu(m)) => refused(m.items.get(i).and_then(|it| it.cmd.clone())),
                _ => false,
            },
            Hit::BubbleAction(i) => refused(self.bubble_cmd(i)),
            Hit::PwBubble(a) => refused(Some(Cmd::PasswordBubble(a))),
            Hit::Page(i) => self.page_actions.get(i).is_none_or(|a| self.page_refused(sh, a)),
            Hit::Tab(_)
            | Hit::TabClose(_)
            | Hit::TabSound(_)
            | Hit::NewTab
            | Hit::Back
            | Hit::Forward
            | Hit::Reload
            | Hit::Home
            | Hit::Omnibox
            | Hit::SiteInfo
            | Hit::Star
            | Hit::Zoom
            | Hit::ThirdParty
            | Hit::Recording
            | Hit::Downloads
            | Hit::AppMenu
            | Hit::Bookmark(_)
            | Hit::Content
            | Hit::RetrySettings
            | Hit::UpdateNoticeOk
            | Hit::UpdateNoticeSettings
            | Hit::RestoreSession
            | Hit::FindField
            | Hit::FindPrev
            | Hit::FindNext
            | Hit::FindClose
            | Hit::ZoomOut
            | Hit::ZoomIn
            | Hit::ZoomFull
            | Hit::Suggestion(_)
            | Hit::PageField
            | Hit::SiteField
            | Hit::DialogCancel
            | Hit::DialogMute
            | Hit::PermBlock
            | Hit::DownloadsBlock
            | Hit::HangKill
            | Hit::HangWait
            | Hit::BubbleClose
            | Hit::Overlay
            | Hit::Caption(_) => false,
        }
    }

    /// Las ordenes de los menus y de las burbujas.
    fn cmd_refused(&self, sh: &Shared, c: &Cmd) -> bool {
        let tab = self.tab();
        let jar = sh.ctx(self.incognito).client.cookies();
        let web = tab.url().filter(|u| matches!(u.scheme(), "http" | "https"));
        match c {
            Cmd::PermissionReply(allow) | Cmd::DownloadsReply(allow) => *allow,
            Cmd::PermissionOnce | Cmd::OpenPopup | Cmd::Autofill(_) | Cmd::Paste => true,
            Cmd::Edit(e) => *e == EditCommand::Paste,
            Cmd::DialogReply { accepted, .. } => *accepted && self.dialog_needs_hand(),
            // Guardar una nueva o «Nunca», si; cambiar la contrasena guardada, no.
            Cmd::PasswordBubble(a) => *a == 0 && sh.autofill.bubbles.get(&tab.id).is_some_and(|o| o.is_update()),
            Cmd::Page(a) => self.page_refused(sh, a),
            Cmd::ToggleSiteScripts => web.is_some_and(|u| !sh.procs.scripts.allows_in(u, self.incognito)),
            Cmd::ToggleThirdPartyCookies => web.is_some_and(|u| !jar.third_party_allowed(&sillar_url::Site::from_url(u))),
            Cmd::SiteCookieRule(rule) => web.and_then(|u| u.host_str().and_then(sillar_net::cookies::rule_host)).is_some_and(|host| {
                let same = jar.site_rules().iter().any(|r| r.0 == host && r.1 == *rule);
                rule_loosens(jar, &host, (!same).then_some(*rule))
            }),
            // Los dos olvidan tambien lo que se le habia bloqueado.
            Cmd::ResetPermissions | Cmd::ClearSiteData => tab.url().is_some_and(|u| {
                let origin = u.origin().serialize();
                let listed = crate::app::permissions::listed(&sh.profile.settings, &sh.incog_permissions, self.incognito, &origin);
                listed.iter().any(|(_, granted)| !granted)
            }),
            Cmd::TabInto(_)
            | Cmd::AskPage(_)
            | Cmd::RetrySettings
            | Cmd::NewTab
            | Cmd::NewWindow
            | Cmd::NewIncognito
            | Cmd::CloseTab(_)
            | Cmd::MuteTab(_)
            | Cmd::StopCapture
            | Cmd::BlockCapture
            | Cmd::ForgetCapture
            | Cmd::ReopenClosed
            | Cmd::SelectTab(_)
            | Cmd::NextTab
            | Cmd::PrevTab
            | Cmd::LastTab
            | Cmd::MoveTab(..)
            | Cmd::MoveActive(_)
            | Cmd::Back
            | Cmd::Forward
            | Cmd::Reload
            | Cmd::HardReload
            | Cmd::Stop
            | Cmd::Home
            | Cmd::Go(..)
            | Cmd::OpenUrl(_)
            | Cmd::OpenInNewTab(..)
            | Cmd::OpenInNewWindow(..)
            | Cmd::Search(_)
            | Cmd::ToggleBookmark
            | Cmd::ToggleBookmarksBar
            | Cmd::Show(_)
            | Cmd::Find { .. }
            | Cmd::StopFind
            | Cmd::ZoomIn
            | Cmd::ZoomOut
            | Cmd::ZoomReset
            | Cmd::Fullscreen
            | Cmd::ExitPageFullscreen
            | Cmd::ReleasePointer
            | Cmd::EscapePointer
            | Cmd::Exit
            | Cmd::Print
            | Cmd::CloseWindow
            | Cmd::MediaMenu(..)
            | Cmd::PageInput(_)
            | Cmd::CopyText(_)
            | Cmd::PinTab(_)
            | Cmd::DuplicateTab(_)
            | Cmd::GoToEntry(..)
            | Cmd::ReloadTab(_)
            | Cmd::CloseOthers(_)
            | Cmd::CloseRight(_)
            | Cmd::NewTabRight(_)
            | Cmd::QuestionDismiss
            | Cmd::KillHung
            | Cmd::WaitHung
            | Cmd::RemoveHistory(_) => false,
        }
    }

    /// El dialogo de la pestana se relleno con un acceso guardado.
    fn dialog_filled(&self) -> bool {
        self.tab().dialog.as_ref().is_some_and(|d| d.auth.as_ref().is_some_and(|a| a.filled()))
    }

    /// Dar archivos, reenviar un formulario o entregar algo guardado de un acceso.
    fn dialog_needs_hand(&self) -> bool {
        self.tab()
            .dialog
            .as_ref()
            .is_some_and(|d| d.upload.is_some_and(|chooser| chooser != 0) || d.resend.is_some() || d.auth.as_ref().is_some_and(|a| a.holds_saved(&d.edit.text)))
    }

    fn page_refused(&self, sh: &Shared, a: &PageAction) -> bool {
        let jar = sh.ctx(self.incognito).client.cookies();
        match a {
            PageAction::Setting(c) => setting_refused(sh, c),
            // Reiniciar cierra todo y pone otro programa: solo a mano.
            PageAction::ContinueHttp | PageAction::Restart => true,
            // «Ajustes de sitios»: se lleva lo bloqueado.
            PageAction::DoClear => self.page_ui.clear_flags & 16 != 0,
            PageAction::RemoveCookieSetting(key) => removing_loosens(jar, key),
            PageAction::AddSiteRule(rule) => sillar_net::cookies::rule_host(&self.page_ui.site.text).is_some_and(|host| rule_loosens(jar, &host, Some(*rule))),
            PageAction::Pw(p) => match p {
                PwAction::Reveal(id) => !sh.autofill.revealed.contains(id),
                PwAction::Copy(_) | PwAction::Export | PwAction::Import | PwAction::RemoveNever(_) => true,
                PwAction::ExportAsk => !sh.autofill.export_warning,
                PwAction::EditField(n) => self.shows_saved_password(*n),
                PwAction::Pref(bit) => matches!(*bit, PREF_INCOGNITO | PREF_ADDRESSES) && !sh.autofill.store.pref(*bit),
                // Cambiar el usuario de un acceso guardado, no; escribir una direccion, si.
                PwAction::SaveEdit => matches!(self.page_ui.editing, Some(EditTarget::Credential(_))),
                PwAction::Edit(_) | PwAction::Delete(_) | PwAction::CancelEdit | PwAction::AddAddress | PwAction::RemoveAddress(_) => false,
            },
            PageAction::Open(_)
            | PageAction::OpenNewTab(_)
            | PageAction::RemoveHistory(_)
            | PageAction::RemoveBookmark(_)
            | PageAction::FocusOmnibox
            | PageAction::Reload
            | PageAction::Back
            | PageAction::ToggleAdvanced
            | PageAction::ClearRange(_)
            | PageAction::ClearFlag(_)
            | PageAction::CancelDownload(_)
            | PageAction::ResumeDownload(_)
            | PageAction::ClearDownloads
            | PageAction::ChooseDownloadDir
            | PageAction::FocusSearch
            | PageAction::CopyText(_)
            | PageAction::CheckUpdates
            | PageAction::DownloadUpdate
            | PageAction::GetUpdate
            | PageAction::Notice(_) => false,
        }
    }

    /// El campo `n` es el de una contrasena guardada: con el foco, se ve en claro.
    fn shows_saved_password(&self, n: usize) -> bool {
        n == 1 && matches!(self.page_ui.editing, Some(EditTarget::Credential(_)))
    }

    /// Al negarse: el foco va al control, si el teclado llega a el y el usuario no esta
    /// escribiendo, y se devuelve que decir.
    pub(crate) fn reader_hand_over(&mut self, sh: &Shared, hit: Hit, rect: [f32; 4]) -> &'static s::Text {
        match hit {
            // En las preguntas el foco no se mueve.
            Hit::PermAllow | Hit::PermOnce | Hit::DownloadsAllow => return s::A11Y_ANSWER_KEYS,
            // La parada no se toca: el usuario va a ella con el tabulador.
            Hit::DialogOk | Hit::DialogField | Hit::DialogSecret if self.dialog_filled() => return s::A11Y_BY_KEYBOARD,
            Hit::Page(i) => {
                // El foco en ese campo ya ensenaria la contrasena.
                let edit = |a: &PageAction| matches!(a, PageAction::Pw(PwAction::EditField(n)) if self.shows_saved_password(*n));
                if self.page_actions.get(i).is_some_and(edit) || !self.lend_keyboard(sh.clock.now()) {
                    return s::A11Y_BY_KEYBOARD;
                }
                (self.focus, self.page_focus) = (Focus::Content, Some(i));
                self.reader_reveal(rect);
            }
            Hit::DialogOk => {
                if !self.lend_keyboard(sh.clock.now()) {
                    return s::A11Y_BY_KEYBOARD;
                }
                self.focus = Focus::Dialog;
                if let Some(d) = &mut self.tab_mut().dialog {
                    d.stop = Stop::Ok;
                }
            }
            Hit::MenuItem(i) => {
                if !self.lend_keyboard(sh.clock.now()) {
                    return s::A11Y_BY_KEYBOARD;
                }
                if let Some(Overlay::Menu(m)) = &mut self.overlay {
                    m.selected = Some(i);
                }
            }
            // Las burbujas, el autorrelleno y los indicadores de la barra no tienen teclado.
            _ => return s::A11Y_BY_MOUSE,
        }
        self.blur_omnibox();
        self.redraw();
        s::A11Y_BY_KEYBOARD
    }
}

/// Permitir mas de lo que ya se permite, o apagar algo que protege.
fn setting_refused(sh: &Shared, c: &SettingChange) -> bool {
    use SettingChange as C;
    match c {
        C::Javascript(on) | C::Webm(on) | C::Gpu(on) | C::LocalFiles(on) | C::OpenPdf(on) | C::FormText(on) => *on,
        C::AskDownload(on) | C::ClearOnExit(on) | C::Updates(on) => !*on,
        C::Startup(v) => *v == crate::profile::STARTUP_CONTINUE,
        // De menos a mas permisivo: bloquear, solo en incognito, permitir.
        C::ThirdPartyCookies(v) => *v > sa::third_party_setting(&sh.profile.settings.permissions),
        C::Theme(_) | C::BookmarksBar(_) | C::HomeButton(_) | C::Engine(_) | C::Language(_) => false,
    }
}

/// Si dejar a `host` con la regla `new` (`None`: quitarle la suya) protege menos que ahora.
fn rule_loosens(jar: &CookieJar, host: &str, new: Option<SiteRule>) -> bool {
    match new {
        None => jar.site_rules().iter().any(|r| r.0 == host && r.1 != SiteRule::Allow),
        Some(SiteRule::Block) => false,
        Some(SiteRule::Allow) => true,
        // «Borrar al cerrar» deja usarlas, tambien como tercero.
        Some(SiteRule::ClearOnExit) => match jar.site_rule(host) {
            Some(SiteRule::Block) => true,
            Some(SiteRule::Allow | SiteRule::ClearOnExit) => false,
            None => jar.blocks_third_party(),
        },
    }
}

/// «Quitar» de los ajustes: una regla, una excepcion de terceros o un acceso ya decidido.
fn removing_loosens(jar: &CookieJar, key: &str) -> bool {
    if let Some(host) = key.strip_prefix(sa::RULE_PREFIX) {
        rule_loosens(jar, host, None)
    } else if let Some(pair) = key.strip_prefix(sa::ACCESS_PREFIX) {
        jar.storage_access_decisions().iter().any(|(e, top, granted)| !granted && format!("{e} {top}") == pair)
    } else {
        !key.starts_with(sa::EXCEPTION_PREFIX)
    }
}
