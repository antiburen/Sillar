//! Una navegacion que contesta 401 `Basic`: como Chrome, el navegador pregunta usuario y
//! contrasena con el origen a la vista, la pagina queda en blanco y la respuesta se aparta; al
//! cancelar, se ve. Las contrasenas se quedan en la red del navegador (`rsm_net`), en memoria.

use crate::app::App;
use crate::app::window::{BrowserWindow, Focus, Hit};
use crate::dialogs::{PageDialog, Stop};
use crate::strings as s;
use crate::ui::edit::TextEdit;
use crate::ui::{Align, Painter, origin, theme::Theme};
use rsm_gfx::{Color, Rect};
use rsm_net::{BodyTiming, Method, ResponseHead};
use rsm_url::{Site, Url};

/// Respuestas seguidas que un origen no acepta, y ambitos distintos que se preguntan, hasta que
/// el usuario vuelve a navegar: despues se ensena el 401. Lo que navega la pagina no lo repone.
const MAX_FAILURES: u8 = 3;
const MAX_ASKED: usize = 3;
/// Lo que se guarda del cuerpo de un 401 mientras se pregunta.
const MAX_BODY: usize = 4 << 20;

/// Lo que una pestana lleva preguntado.
#[derive(Default)]
pub(crate) struct AuthLog {
    /// Por origen, las respuestas del usuario aun sin aceptar.
    failures: Vec<(String, u8)>,
    /// Ambitos preguntados (origen y `realm`), y si el usuario cancelo.
    asked: Vec<(String, String, bool)>,
}

impl AuthLog {
    fn may_ask(&self, origin: &str, realm: &str) -> bool {
        let seen = self.asked.iter().find(|a| a.0 == origin && a.1 == realm);
        !self.failures.iter().any(|f| f.0 == origin && f.1 >= MAX_FAILURES) && seen.map_or(self.asked.len() < MAX_ASKED, |a| !a.2)
    }

    fn ask(&mut self, origin: &str, realm: &str) {
        if !self.asked.iter().any(|a| a.0 == origin && a.1 == realm) {
            self.asked.push((origin.into(), realm.into(), false));
        }
    }

    fn cancel(&mut self, origin: &str, realm: &str) {
        if let Some(a) = self.asked.iter_mut().find(|a| a.0 == origin && a.1 == realm) {
            a.2 = true;
        }
    }

    fn answer(&mut self, origin: &str) {
        match self.failures.iter_mut().find(|f| f.0 == origin) {
            Some(f) => f.1 = f.1.saturating_add(1),
            None => self.failures.push((origin.into(), 1)),
        }
    }

    /// El origen acepto lo contestado.
    pub(crate) fn accepted(&mut self, origin: &str) {
        self.failures.retain(|f| f.0 != origin);
    }
}

/// La respuesta apartada mientras se pregunta.
pub(crate) struct AuthWait {
    head: Box<ResponseHead>,
    realm: String,
    body: Vec<u8>,
    /// La respuesta ya acabo, con sus tiempos, o fallo.
    pub(crate) done: Option<Option<Box<BodyTiming>>>,
}

impl AuthWait {
    /// La URL que pregunta: tras redirecciones, no la que se pidio.
    pub(crate) fn url(&self) -> &Url {
        &self.head.url
    }

    pub(crate) fn push(&mut self, data: &[u8]) {
        let room = MAX_BODY.saturating_sub(self.body.len()).min(data.len());
        self.body.extend_from_slice(&data[..room]);
    }
}

/// Lo que el dialogo tiene ademas del campo de usuario (el de texto de los demas).
#[derive(Clone)]
pub(crate) struct Fields {
    pub(crate) password: TextEdit,
    /// Va por HTTP sin cifrar a otra maquina.
    unencrypted: bool,
}

/// Sin la contrasena: un `{:?}` del dialogo puede acabar en un registro.
impl std::fmt::Debug for Fields {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fields").field("unencrypted", &self.unencrypted).finish_non_exhaustive()
    }
}

impl App {
    /// La cabecera de la navegacion `nav` de la pestana pide usuario y contrasena: si se le van a
    /// preguntar, aparta la respuesta y abre el dialogo.
    pub(crate) fn ask_login(&mut self, w: usize, t: usize, head: &ResponseHead) -> bool {
        // Solo lo que contesta un servidor, no un service worker ni la cache.
        if head.status != 401 || head.remote_addr.is_none() || Self::should_download(head, self.s.procs.scripts.pdf_viewer) {
            return false;
        }
        let Some(realm) = rsm_net::basic_realm(&head.headers) else { return false };
        let at = head.url.origin().serialize();
        let tab = &mut self.windows[w].tabs[t];
        let Some(n) = tab.nav.as_mut() else { return false };
        let Some(sent) = n.request.as_deref() else { return false };
        // A un envio desde otro sitio la contrasena no lo acompana: no hay que preguntarla.
        if head.posted && sent.initiator.as_ref().is_some_and(|i| Site::from_origin(i) != Site::from_url(&head.url)) {
            return false;
        }
        if !tab.auth_log.may_ask(&at, &realm) {
            return false;
        }
        tab.auth_log.ask(&at, &realm);
        n.auth = Some(Box::new(AuthWait { head: Box::new(head.clone()), realm, body: Vec::new(), done: None }));
        self.drop_dialog(w, t);
        self.show_login(w, t);
        self.leave_page_fullscreen(w);
        self.windows[w].redraw();
        true
    }

    /// El dialogo de la navegacion que espera en la pestana, si no esta ya.
    pub(crate) fn show_login(&mut self, w: usize, t: usize) {
        let tab = &mut self.windows[w].tabs[t];
        let Some((id, wait)) = tab.nav.as_ref().and_then(|n| Some((n.id, n.auth.as_ref()?))) else { return };
        if tab.dialog.is_some() {
            return;
        }
        let at = wait.head.url.origin();
        let fields = Fields { password: TextEdit::new(""), unencrypted: !at.is_potentially_trustworthy() };
        let page = tab.page.unwrap_or_default();
        tab.dialog = Some(PageDialog::sign_in(page, id as u32, at.serialize(), fields));
    }

    /// El usuario contesto el dialogo de la pestana de delante.
    pub(crate) fn login_answered(&mut self, w: usize, accepted: bool, user: &str, fields: &Fields) {
        let t = self.windows[w].active;
        let incog = self.windows[w].incognito;
        let tab = &mut self.windows[w].tabs[t];
        let Some(n) = tab.nav.as_mut() else { return };
        let Some(wait) = n.auth.take() else { return };
        let at = wait.head.url.origin().serialize();
        let id = n.id;
        if accepted && let Some(mut r) = n.request.as_deref().cloned() {
            tab.auth_log.answer(&at);
            n.answered = Some(at.clone());
            // Lo que quede del 401 ya no interesa.
            if let Some(c) = n.cancel.take() {
                c.cancel();
            }
            self.s.ctx(incog).client.remember_login(&wait.head.url, &wait.realm, user, &fields.password.text);
            // Tras redirecciones se sigue desde la que pregunto, sin repetir las anteriores.
            if r.url != wait.head.url {
                r.url = wait.head.url.clone();
                if !wait.head.posted {
                    (r.method, r.body) = (Method::Get, rsm_net::Body::Empty);
                    r.headers.remove("content-type");
                }
            }
            return self.follow_redirect(w, t, r);
        }
        tab.auth_log.cancel(&at, &wait.realm);
        let tab_id = tab.id;
        self.on_nav_head(tab_id, id, *wait.head);
        let Some((w, t)) = self.find_tab(tab_id) else { return };
        let Some(n) = self.windows[w].tabs[t].nav.as_mut().filter(|n| n.id == id) else { return };
        if let Some((page, doc)) = crate::repost::received(n, &wait.body) {
            self.s.procs.document_data(page, doc, &wait.body);
        }
        match wait.done {
            Some(Some(timing)) => self.nav_done(w, t, &timing),
            Some(None) => self.on_nav_error(tab_id, id, rsm_net::NetError::ConnectionClosed),
            None => {}
        }
    }
}

impl BrowserWindow {
    /// El dialogo de usuario y contrasena: cuelga de la barra, sobre el borde del contenido,
    /// donde una pagina no puede pintar.
    pub(crate) fn paint_login(&self, p: &mut Painter<'_, Hit>, t: &Theme, c: Rect, d: &PageDialog, fields: &Fields) {
        let w = 400.0f32.min(c.w - 24.0);
        p.rect(c, Color::rgba(0, 0, 0, 0x30));
        p.hit(c, Hit::Overlay);
        let fonts = p.fonts;
        let title = origin::lines(&d.origin, s::sign_in_to, |l| fonts.measure(l, 15.0, true) <= w - 48.0);
        let extra = 22.0 * (title.len() - 1) as f32 + if fields.unencrypted { 22.0 } else { 0.0 };
        let r = Rect::new(c.x + (c.w - w) / 2.0, (c.y - 10.0).max(0.0), w, 236.0 + extra);
        p.shadow(r, 10.0, 18.0, t.shadow);
        p.rrect(r, 10.0, t.menu);
        p.hit(r, Hit::Overlay);
        let mut y = r.y + 16.0;
        for line in &title {
            p.text_in(line, Rect::new(r.x + 24.0, y, w - 48.0, 24.0), 15.0, t.text, true, Align::Left);
            y += 22.0;
        }
        if fields.unencrypted {
            p.text_in(s::SIGN_IN_UNENCRYPTED, Rect::new(r.x + 24.0, y + 4.0, w - 48.0, 19.0), 13.0, t.danger, false, Align::Left);
            y += 22.0;
        }
        let focused = self.focus == Focus::Dialog;
        let masked = "\u{2022}".repeat(fields.password.text.chars().count());
        for (label, text, stop, hit) in
            [(s::PW_USERNAME, &d.edit.text, Stop::Ok, Hit::DialogField), (s::PW_PASSWORD, &masked, Stop::Password, Hit::DialogSecret)]
        {
            p.text_in(label, Rect::new(r.x + 24.0, y + 6.0, w - 48.0, 18.0), 12.0, t.text_dim, false, Align::Left);
            let f = Rect::new(r.x + 24.0, y + 26.0, w - 48.0, 32.0);
            let on = focused && d.stop == stop;
            p.stroke_rrect(f, 6.0, if on { 2.0 } else { 1.0 }, if on { t.focus_ring } else { t.separator });
            p.b.push_clip_rect(f);
            let tw = p.text_in(text, Rect::new(f.x + 8.0, f.y, f.w - 16.0, f.h), 13.0, t.text, false, Align::Left);
            if on {
                p.rect(Rect::new(f.x + 8.0 + tw, f.y + 7.0, 1.0, f.h - 14.0), t.text);
            }
            p.b.pop_clip();
            p.hit(f, hit);
            y += 62.0;
        }
        let by = r.bottom() - 48.0;
        let ok_at = Rect::new(r.right() - 24.0 - 120.0, by, 120.0, 34.0);
        let cancel_at = Rect::new(ok_at.x - 100.0, by, 92.0, 34.0);
        self.button(p, t, ok_at, s::SIGN_IN, Hit::DialogOk, true);
        self.button(p, t, cancel_at, s::CANCEL, Hit::DialogCancel, false);
        if focused && d.stop == Stop::Cancel {
            p.stroke_rrect(cancel_at.inflate(2.0, 2.0), cancel_at.h / 2.0 + 2.0, 2.0, t.focus_ring);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_password_does_not_show_when_printed() {
        let fields = Fields { password: TextEdit::new("secreto"), unencrypted: false };
        let shown = format!("{:?}", PageDialog::sign_in(1, 2, "http://a.test".into(), fields));
        assert!(shown.contains("Fields") && !shown.contains("secreto"), "{shown}");
    }

    #[test]
    fn a_tab_stops_asking_until_the_user_navigates() {
        let mut log = AuthLog::default();
        // Tres respuestas sin aceptar de un origen, sea cual sea el ambito.
        for realm in ["a", "a", "a"] {
            assert!(log.may_ask("http://x", realm));
            log.ask("http://x", realm);
            log.answer("http://x");
        }
        assert!(!log.may_ask("http://x", "a"));
        assert!(!log.may_ask("http://x", "b"));
        assert!(log.may_ask("http://y", "a"));
        log.accepted("http://x");
        assert!(log.may_ask("http://x", "a"));
        // Cancelar vale por el ambito; y no se preguntan mas de tres.
        log.cancel("http://x", "a");
        assert!(!log.may_ask("http://x", "a"));
        for realm in ["b", "c"] {
            log.ask("http://x", realm);
        }
        assert!(!log.may_ask("http://x", "d"));
        assert!(log.may_ask("http://x", "c"));
    }
}
