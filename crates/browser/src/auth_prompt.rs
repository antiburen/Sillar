//! Una navegacion que contesta 401 `Basic`: como Chrome, el navegador pregunta usuario y
//! contrasena con el origen a la vista, la pagina queda en blanco y la respuesta se aparta; al
//! cancelar, se ve. Las contrasenas se quedan en la red del navegador (`sillar_net`), en memoria;
//! al gestor solo van si el servidor las acepta y el usuario quiere guardarlas, y de el solo
//! rellenan el dialogo: nada se manda sin que lo acepte.

use crate::app::App;
use crate::app::window::{BrowserWindow, Focus, Hit};
use crate::dialogs::{PageDialog, Stop};
use crate::strings as s;
use crate::ui::edit::TextEdit;
use crate::ui::{Align, Painter, origin, theme::Theme};
use sillar_gfx::{Color, Rect};
use sillar_net::{BodyTiming, Login, Method, Request, ResponseHead};
use sillar_url::{Origin, Site, Url};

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
    /// Lo contestado que el servidor aun no ha aceptado: lo unico que se puede ofrecer guardar.
    sent: Vec<Sent>,
}

struct Sent {
    origin: String,
    realm: String,
    user: String,
    password: String,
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

    /// Algo contestado a `origin` esta aun sin aceptar.
    fn failed(&self, origin: &str) -> bool {
        self.failures.iter().any(|f| f.0 == origin)
    }

    fn keep(&mut self, origin: &str, realm: &str, user: &str, password: &str) {
        self.take(origin, realm);
        self.sent.push(Sent { origin: origin.into(), realm: realm.into(), user: user.into(), password: password.into() });
    }

    /// Usuario y contrasena contestados a `realm`, una sola vez.
    fn take(&mut self, origin: &str, realm: &str) -> Option<(String, String)> {
        let i = self.sent.iter().position(|s| s.origin == origin && s.realm == realm)?;
        let s = self.sent.remove(i);
        Some((s.user, s.password))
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
    /// La URL y el `realm` por los que espera un subrecurso o un marco. `None`: la navegacion.
    pub(crate) scope: Option<(Url, String)>,
    /// Lo guardado con lo que se relleno: la contrasena y el usuario.
    saved: String,
    saved_user: String,
}

impl Fields {
    /// Se relleno con algo guardado.
    pub(crate) fn filled(&self) -> bool {
        !self.saved.is_empty() || !self.saved_user.is_empty()
    }

    /// Aceptar, con `user` de usuario, entrega al servidor algo guardado.
    pub(crate) fn holds_saved(&self, user: &str) -> bool {
        let is = |saved: &str, text: &str| !saved.is_empty() && saved == text;
        is(&self.saved, &self.password.text) || is(&self.saved_user, user)
    }

    /// Caracteres de la contrasena que se le dicen al lector: de la guardada, no los suyos.
    pub(crate) fn told_length(&self) -> usize {
        if !self.saved.is_empty() && self.saved == self.password.text { crate::reader::SECRET_LENGTH } else { self.password.text.chars().count() }
    }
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
        let Some(realm) = sillar_net::basic_realm(&head.headers) else { return false };
        let at = head.url.origin().serialize();
        let incog = self.windows[w].incognito;
        let tab = &mut self.windows[w].tabs[t];
        let Some(n) = tab.nav.as_mut() else { return false };
        // `usuario:clave@` en la direccion pedida: se prueba una vez, sin preguntar; si no vale,
        // como en Chrome, se ensena el 401.
        if std::mem::take(&mut n.tried_url_login) {
            return false;
        }
        if head.url.origin() == n.url.origin()
            && let Some(login) = n.url_login.take()
            && let Some(r) = n.request.as_deref().cloned()
        {
            n.tried_url_login = true;
            if let Some(c) = n.cancel.take() {
                c.cancel();
            }
            self.s.ctx(incog).client.remember_login(&head.url, &realm, &login.user, &login.password);
            self.follow_redirect(w, t, again(r, head));
            return true;
        }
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
        self.leave_fullscreen_to_ask(w, t);
        self.windows[w].redraw();
        true
    }

    /// Quien pregunta no va a pantalla completa; lo que pregunte otra pestana no toca la de
    /// delante.
    fn leave_fullscreen_to_ask(&mut self, w: usize, t: usize) {
        if t == self.windows[w].active {
            self.leave_page_fullscreen(w);
        }
    }

    /// El dialogo de la navegacion que espera en la pestana, si no esta ya.
    pub(crate) fn show_login(&mut self, w: usize, t: usize) {
        let tab = &mut self.windows[w].tabs[t];
        let Some((n, wait)) = tab.nav.as_ref().and_then(|n| Some((n, n.auth.as_ref()?))) else { return };
        if tab.dialog.is_some() {
            return;
        }
        let (id, at, realm) = (n.id, wait.head.url.origin(), wait.realm.clone());
        // A esa direccion la llevo otro sitio, no quien usa el navegador.
        let asker = n.request.as_deref().and_then(|r| r.initiator.as_ref()).filter(|_| !n.by_user);
        let led = asker.is_some_and(|i| Site::from_origin(i) != Site::from_url(&wait.head.url));
        let fields =
            Fields { password: TextEdit::new(""), unencrypted: !at.is_potentially_trustworthy(), scope: None, saved: String::new(), saved_user: String::new() };
        let page = tab.page.unwrap_or_default();
        let dialog = PageDialog::sign_in(page, id as u32, at.serialize(), fields);
        self.open_login(w, t, &at, &realm, dialog, led);
    }

    /// Abre el dialogo relleno con lo guardado para `realm` en `at`, seleccionado entero. Nada en
    /// incognito. Si lo contestado aun no ha entrado, el usuario y no la contrasena: una guardada
    /// que falla no se vuelve a ofrecer. Si a la pagina la llevo otro sitio (`led`) y sale la
    /// contrasena, el foco empieza en «Cancelar»: un Intro que ya venia no la manda.
    fn open_login(&mut self, w: usize, t: usize, at: &Origin, realm: &str, mut dialog: PageDialog, led: bool) {
        let store = &self.s.autofill.store;
        let incognito = self.windows[w].incognito;
        let saved = store.http_for(at, realm).filter(|_| !incognito).and_then(|i| store.get(i));
        let tab = &mut self.windows[w].tabs[t];
        if let (Some(c), Some(fields)) = (saved, dialog.auth.as_mut()) {
            dialog.edit = TextEdit::new(&c.username);
            fields.saved_user.clone_from(&c.username);
            if !tab.auth_log.failed(&at.serialize()) {
                fields.password = TextEdit::new(&c.password);
                fields.saved.clone_from(&c.password);
                if led {
                    dialog.stop = Stop::Cancel;
                }
            }
        }
        let filled = dialog.auth.as_ref().is_some_and(|f| f.filled());
        tab.dialog = Some(dialog);
        // Un lector pudo traer aqui la pestana: un Intro que ya iba a otra cosa no entrega lo guardado.
        let now = self.s.clock.now();
        let win = &mut self.windows[w];
        if filled && t == win.active && win.reader.listening() {
            win.lent.mark(now);
        }
    }

    /// El servidor de `url` acepto lo contestado a `realm`: solo entonces se ofrece guardarlo.
    pub(crate) fn login_accepted(&mut self, w: usize, t: usize, url: &Url, realm: &str) {
        let tab = &mut self.windows[w].tabs[t];
        let origin = url.origin();
        let at = origin.serialize();
        tab.auth_log.accepted(&at);
        let Some((user, password)) = tab.auth_log.take(&at, realm) else { return };
        let (tab, incognito) = (tab.id, self.windows[w].incognito);
        // Lo que el servidor rechazo ya no esta en la red, aunque despues entrara otra peticion.
        if !incognito && self.s.ctx(false).client.login_is(url, realm, &user, &password) {
            self.offer_login(w, tab, &origin, realm, &user, &password);
        }
    }

    /// Lo que esperan los subrecursos y marcos de la pestana: pregunta lo primero que se pueda,
    /// contesta que no a lo que ya no se pregunta y quita el dialogo de lo que ya no espera.
    pub(crate) fn settle_asks(&mut self, w: usize, t: usize) {
        let tab = &self.windows[w].tabs[t];
        if !tab.auth_pending {
            return;
        }
        let Some(page) = tab.page else { return };
        let waiting = self.s.procs.auth_waiting(page);
        let asked = tab.dialog.as_ref().and_then(|d| d.auth.as_ref()?.scope.as_ref());
        if asked.is_some_and(|a| !waiting.iter().any(|x| x.1 == a.1 && x.0.origin() == a.0.origin())) {
            self.drop_dialog(w, t);
        }
        self.windows[w].tabs[t].auth_pending = !waiting.is_empty();
        for (url, realm) in waiting {
            let origin = url.origin();
            let at = origin.serialize();
            let tab = &mut self.windows[w].tabs[t];
            if !tab.auth_log.may_ask(&at, &realm) {
                self.s.procs.auth_answer(page, &origin, &realm, false);
                continue;
            }
            if tab.dialog.is_some() || tab.nav.as_ref().is_some_and(|n| n.auth.is_some()) {
                continue;
            }
            tab.auth_log.ask(&at, &realm);
            let fields = Fields {
                password: TextEdit::new(""),
                unencrypted: !origin.is_potentially_trustworthy(),
                scope: Some((url, realm.clone())),
                saved: String::new(),
                saved_user: String::new(),
            };
            let dialog = PageDialog::sign_in(page, 0, at, fields);
            self.open_login(w, t, &origin, &realm, dialog, false);
            self.leave_fullscreen_to_ask(w, t);
            self.windows[w].redraw();
        }
    }

    /// El usuario contesto el dialogo de la pestana de delante.
    pub(crate) fn login_answered(&mut self, w: usize, accepted: bool, user: &str, fields: &Fields) {
        let t = self.windows[w].active;
        let incog = self.windows[w].incognito;
        let tab = &mut self.windows[w].tabs[t];
        if let Some((url, realm)) = &fields.scope {
            let origin = url.origin();
            let Some(page) = tab.page else { return };
            if accepted {
                tab.auth_log.answer(&origin.serialize());
                tab.auth_log.keep(&origin.serialize(), realm, user, &fields.password.text);
                self.s.ctx(incog).client.remember_login(url, realm, user, &fields.password.text);
            } else {
                tab.auth_log.cancel(&origin.serialize(), realm);
            }
            return self.s.procs.auth_answer(page, &origin, realm, accepted);
        }
        let Some(n) = tab.nav.as_mut() else { return };
        let Some(wait) = n.auth.take() else { return };
        let at = wait.head.url.origin().serialize();
        let id = n.id;
        if accepted && let Some(r) = n.request.as_deref().cloned() {
            tab.auth_log.answer(&at);
            tab.auth_log.keep(&at, &wait.realm, user, &fields.password.text);
            n.answered = Some((at.clone(), wait.realm.clone()));
            // Lo que quede del 401 ya no interesa.
            if let Some(c) = n.cancel.take() {
                c.cancel();
            }
            self.s.ctx(incog).client.remember_login(&wait.head.url, &wait.realm, user, &fields.password.text);
            return self.follow_redirect(w, t, again(r, &wait.head));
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
            Some(None) => self.on_nav_error(tab_id, id, sillar_net::NetError::ConnectionClosed),
            None => {}
        }
    }
}

/// La peticion que repite `r`: tras redirecciones se sigue desde la que pregunto, sin repetir las
/// anteriores.
fn again(mut r: Request, head: &ResponseHead) -> Request {
    if r.url != head.url {
        r.url = head.url.clone();
        if !head.posted {
            (r.method, r.body) = (Method::Get, sillar_net::Body::Empty);
            r.headers.remove("content-type");
        }
    }
    r
}

/// Quita `usuario:clave@` de la URL de una navegacion: no llega al historial ni a la pagina. Se
/// usan si el servidor los pide, salvo que la pida una pagina de otro origen.
pub(crate) fn url_login(url: &mut Url, initiator: Option<&Origin>) -> Option<Login> {
    if !matches!(url.scheme(), "http" | "https") || !url.has_credentials() {
        return None;
    }
    let own = initiator.is_none_or(|o| o.same_origin(&url.origin()));
    let decode = sillar_url::percent::percent_decode_str;
    let login = own.then(|| Login { user: decode(url.username()), password: decode(url.password()) });
    url.strip_credentials();
    login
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
        let fields = Fields { password: TextEdit::new("secreto"), unencrypted: false, scope: None, saved: String::new(), saved_user: String::new() };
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
