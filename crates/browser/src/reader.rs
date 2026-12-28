//! Lo que un lector de pantalla ve de la ventana y lo que pide: como se llama cada zona y como se
//! atienden sus peticiones. El arbol lo monta `sillar-chrome-a11y`.

use std::hash::{DefaultHasher, Hash, Hasher};

use crate::app::App;
use crate::app::Shared;
use crate::app::cmd::{PageAction, SettingChange};
use crate::app::tab::{Internal, Security, View};
use crate::app::window::*;
use crate::autofill_ui::PwAction;
use crate::dialogs::Stop;
use crate::strings as s;
use crate::ui::Painter;
use sillar_chrome_a11y::{Action, Control, Look, NodeRef, Role, Seen, States};
use sillar_gfx::Rect;
use sillar_protocol::DialogKind;
use sillar_sys::window::{EventLoop, WindowEvent};

pub(crate) type Reader = sillar_chrome_a11y::Reader<Hit>;

/// Lo que se dice que mide una contrasena guardada, sea cual sea.
pub(crate) const SECRET_LENGTH: usize = 10;

/// Los trozos de la ventana que se presentan como un grupo.
#[derive(Clone, Copy)]
pub(crate) enum Part {
    Tabs,
    Toolbar,
    Bookmarks,
    Page,
    Find,
    Modal,
    Autofill,
    Suggestions,
    Overlay,
}

const TOOLBAR_HITS: [Hit; 13] = [
    Hit::Back,
    Hit::Forward,
    Hit::Reload,
    Hit::Home,
    Hit::SiteInfo,
    Hit::Omnibox,
    Hit::Zoom,
    Hit::Popup,
    Hit::Recording,
    Hit::ThirdParty,
    Hit::Star,
    Hit::Downloads,
    Hit::AppMenu,
];

fn id(of: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    of.hash(&mut h);
    h.finish()
}

impl BrowserWindow {
    /// Abre el grupo de `part`; se cierra con [`Painter::close`].
    pub(crate) fn open_part(&self, p: &mut Painter<'_, Hit>, part: Part) {
        let Some(seen) = &mut p.seen else { return };
        let tab = self.tab();
        let mut target = None;
        let look = match part {
            Part::Tabs => Look::tabs(),
            Part::Toolbar => Look::toolbar(),
            Part::Bookmarks => Look::bookmarks(),
            Part::Page => {
                target = Some(Hit::Content);
                let mut look = Look::new(Role::Main, tab.title()).id(id((tab.id, tab.url().map(|u| u.as_str()))));
                let c = self.layout.content;
                look.bounds = Some([c.x, c.y, c.w, c.h]);
                look.announce = matches!(tab.view, View::Error(_));
                look
            }
            Part::Find => Look::find(),
            Part::Modal => match (&tab.dialog, &tab.permission, &tab.download_prompt) {
                (Some(d), ..) => Look::prompt(matches!(d.kind, DialogKind::Alert | DialogKind::BeforeUnload), id(d.serial)),
                _ if tab.hung => Look::prompt(true, id((tab.id, "hung"))),
                (_, Some(q), _) => Look::prompt(true, id((tab.id, q.request))),
                (_, _, Some(q)) => Look::prompt(true, id((tab.id, &q.origin))),
                _ => Look::new(Role::Group, ""),
            },
            Part::Autofill => Look::new(Role::Group, ""),
            Part::Suggestions => Look::suggestions(),
            Part::Overlay => match &self.overlay {
                Some(Overlay::Menu(m)) => {
                    target = Some(Hit::Overlay);
                    Look::menu(m.kind == MenuKind::App)
                }
                Some(_) => Look::new(Role::Dialog, ""),
                None => Look::new(Role::Group, ""),
            },
        };
        seen.push(Seen::Open { look, target });
    }

    /// Como se llama la zona `hit`; `None` si es un fondo.
    fn look(&self, sh: &Shared, hit: Hit) -> Option<Look> {
        use Control as C;
        let tab = self.tab();
        let control = |c| Look::control(c);
        Some(match hit {
            Hit::Tab(i) => {
                let t = self.tabs.get(i)?;
                Look::tab(t.title(), i, i == self.active, t.pinned, t.muted, t.audible)
            }
            Hit::TabClose(_) => control(C::CloseTab),
            Hit::TabSound(i) => control(C::Sound { muted: self.tabs.get(i)?.muted }),
            Hit::NewTab => control(C::NewTab),
            Hit::Back => control(C::Back(tab.can_back())),
            Hit::Forward => control(C::Forward(tab.can_forward())),
            Hit::Reload => control(C::Reload { loading: tab.loading }),
            Hit::Home => control(C::Home),
            Hit::SiteInfo => Look::button(s::TIP_SITE_INFO.get()).describe(match tab.shown_security() {
                Security::Secure(_) => s::CONN_SECURE.get(),
                Security::Insecure => s::CONN_INSECURE.get(),
                Security::Dangerous => s::CONN_DANGEROUS.get(),
                _ => "",
            }),
            Hit::Omnibox => {
                let shown = || tab.display_url().map(crate::ui::url_view::editable).unwrap_or_default();
                let value = if self.omni.focused { self.omni.edit.text.clone() } else { shown() };
                Look::address(value, &sh.profile.settings.engine().0, self.omni.popup)
            }
            Hit::Star => control(C::Star { bookmarked: tab.url().is_some_and(|u| sh.profile.is_bookmarked(u.as_str())) }),
            Hit::Zoom => Look::button(s::ZOOM.get()).value(s::percent((tab.zoom * 100.0).round())),
            Hit::Popup => control(C::Popup),
            Hit::ThirdParty => control(C::ThirdParty),
            Hit::Recording => control(C::Recording),
            Hit::Downloads => control(C::Downloads),
            Hit::AppMenu => control(C::AppMenu(matches!(&self.overlay, Some(Overlay::Menu(m)) if m.kind == MenuKind::App))),
            Hit::Bookmark(i) => {
                let b = sh.profile.bookmarks.get(i)?;
                Look::button(b.title.clone()).describe(b.url.clone())
            }
            // La pagina web: un nodo con su nombre (su contenido no esta aqui).
            Hit::Content if matches!(tab.view, View::Web) => Look::new(Role::Document, tab.title()).state(States::FOCUSABLE),
            Hit::FindField => Look::field(s::A11Y_FIND.get(), self.find.edit.text.clone()),
            Hit::FindPrev => control(C::Previous),
            Hit::FindNext => control(C::Next),
            Hit::FindClose | Hit::BubbleClose => control(C::Close),
            Hit::MenuItem(i) => {
                let Some(Overlay::Menu(m)) = &self.overlay else { return None };
                let it = m.items.get(i)?;
                let mut look = match it.checked {
                    true => Look::check(Role::MenuItemCheckbox, it.label.clone(), true),
                    false => Look::new(Role::MenuItem, it.label.clone()),
                };
                (look.shortcut, look.order) = (it.accel.clone(), i as u32);
                look.when(!it.enabled, States::DISABLED)
            }
            Hit::ZoomIn => control(C::ZoomIn),
            Hit::ZoomOut => control(C::ZoomOut),
            Hit::ZoomFull => control(C::FullScreen),
            Hit::Suggestion(i) => {
                let sg = self.omni.suggestions.get(i)?;
                let name = match sg.detail.is_empty() {
                    true => sg.text.clone(),
                    false => format!("{} \u{2013} {}", sg.text, sg.detail),
                };
                Look::option(name, i == self.omni.selected)
            }
            Hit::Page(i) => {
                let a = self.page_actions.get(i)?;
                let role = if matches!(a, PageAction::Open(_)) { Role::Link } else { Role::Button };
                let removes = matches!(
                    a,
                    PageAction::RemoveHistory(_)
                        | PageAction::RemoveBookmark(_)
                        | PageAction::RemoveCookieSetting(_)
                        | PageAction::Pw(PwAction::RemoveNever(_))
                );
                Look::new(role, if removes { s::REMOVE.get() } else { "" })
            }
            Hit::PageField => {
                let history = matches!(tab.view, View::Internal(Internal::History));
                Look::field(if history { s::SEARCH_HISTORY } else { s::PW_SEARCH }.get(), self.page_ui.search.text.clone())
            }
            Hit::SiteField => Look::field(s::SITE_FIELD_HINT.get(), self.page_ui.site.text.clone()),
            Hit::DialogField => {
                let d = tab.dialog.as_ref()?;
                Look::field(if d.auth.is_some() { s::PW_USERNAME } else { s::A11Y_PROMPT }.get(), d.edit.text.clone())
            }
            Hit::DialogSecret => Look::password(s::PW_PASSWORD.get(), tab.dialog.as_ref()?.auth.as_ref()?.told_length()),
            Hit::DialogMute => {
                let d = tab.dialog.as_ref()?;
                let text = if d.kind == DialogKind::Print { s::PRINT_BACKGROUNDS } else { s::DIALOG_MUTE };
                Look::check(Role::Checkbox, text.get(), d.mute)
            }
            // El resto toma su nombre de lo que lleva escrito.
            Hit::BubbleAction(_) => Look::button(""),
            Hit::Autofill(_) => Look::new(Role::Option, ""),
            Hit::Caption(n) => control(match n {
                0 => C::Minimize,
                1 if self.maximized => C::Restore,
                1 => C::Maximize,
                _ => C::Close,
            }),
            _ => return None,
        })
    }

    /// Que representa la zona `hit`, no el puesto en que se pinta: un nodo que el lector guarda no
    /// pasa a ser otra cosa cuando cambian las filas.
    fn reader_identity(&self, sh: &Shared, hit: Hit) -> u64 {
        let tab = self.tab();
        let tab_at = |i: usize| self.tabs.get(i).map(|t| t.id);
        match hit {
            Hit::Tab(i) => id(("tab", tab_at(i))),
            Hit::TabClose(i) => id(("close", tab_at(i))),
            Hit::TabSound(i) => id(("sound", tab_at(i))),
            Hit::Bookmark(i) => id(sh.profile.bookmarks.get(i).map(|b| &b.url)),
            Hit::Suggestion(i) => id(self.omni.suggestions.get(i).map(|sg| (&sg.url, &sg.text))),
            Hit::MenuItem(i) => {
                let item = match &self.overlay {
                    Some(Overlay::Menu(m)) => m.items.get(i).map(|it| format!("{:?} {}", it.cmd, it.label)),
                    _ => None,
                };
                // Las ordenes del menu de una pestana la nombran por su puesto.
                id((item, tab.id, self.tabs.iter().map(|t| t.id).collect::<Vec<_>>()))
            }
            Hit::Page(i) => self.page_actions.get(i).map_or(0, |a| self.reader_row(a)),
            Hit::Autofill(i) => id(sh.autofill.suggest.as_ref().map(|sg| (sg.tab, format!("{:?}", sg.items.get(i))))),
            Hit::PwBubble(a) => id(("pw", a, tab.id, sh.autofill.bubbles.get(&tab.id).map(|o| o.never_key()))),
            Hit::BubbleAction(i) => id((format!("{:?}", self.bubble_cmd(i)), tab.id, tab.url().map(|u| u.as_str()))),
            other => id(format!("{other:?}")),
        }
    }

    /// La identidad de lo que hace un elemento de una pagina interna.
    pub(crate) fn reader_row(&self, a: &PageAction) -> u64 {
        use SettingChange as C;
        match a {
            // Un interruptor es el mismo encendido que apagado.
            PageAction::Setting(
                c @ (C::BookmarksBar(_)
                | C::HomeButton(_)
                | C::FormText(_)
                | C::AskDownload(_)
                | C::OpenPdf(_)
                | C::Javascript(_)
                | C::Webm(_)
                | C::Gpu(_)
                | C::ClearOnExit(_)
                | C::Updates(_)),
            ) => id(std::mem::discriminant(c)),
            // El mismo hueco del formulario de otra entrada es otro campo.
            PageAction::Pw(p @ (PwAction::EditField(_) | PwAction::SaveEdit | PwAction::CancelEdit)) => id(format!("{p:?} {:?}", self.page_ui.editing)),
            a => id(format!("{a:?}")),
        }
    }

    /// La zona con el foco del teclado.
    fn reader_focus(&self) -> Option<Hit> {
        if let Some(Overlay::Menu(m)) = &self.overlay {
            return Some(m.selected.map_or(Hit::Overlay, Hit::MenuItem));
        }
        let tab = self.tab();
        Some(match self.focus {
            Focus::Omnibox if self.omni.popup && self.omni.selected > 0 => Hit::Suggestion(self.omni.selected),
            Focus::Omnibox => Hit::Omnibox,
            Focus::Find => Hit::FindField,
            Focus::Toolbar(i) => *TOOLBAR_ORDER.get(i)?,
            Focus::Question(n) if tab.permission.is_some() => [Hit::PermBlock, Hit::PermAllow, Hit::PermOnce][usize::from(n.min(2))],
            Focus::Question(n) => [Hit::DownloadsBlock, Hit::DownloadsAllow][usize::from(n.min(1))],
            Focus::Dialog => {
                let d = tab.dialog.as_ref()?;
                match d.stop {
                    Stop::Ok if d.auth.is_some() || d.kind == DialogKind::Prompt => Hit::DialogField,
                    Stop::Ok => Hit::DialogOk,
                    Stop::Password => Hit::DialogSecret,
                    Stop::Cancel => Hit::DialogCancel,
                    Stop::Mute => Hit::DialogMute,
                }
            }
            Focus::PageField if self.page_ui.on_site => Hit::SiteField,
            Focus::PageField if !self.page_ui.form.is_empty() => {
                let edit = PageAction::Pw(PwAction::EditField(self.page_ui.form_field));
                Hit::Page(self.page_actions.iter().position(|a| *a == edit)?)
            }
            Focus::PageField => Hit::PageField,
            Focus::Content => self.page_focus.map_or(Hit::Content, Hit::Page),
        })
    }

    /// Lo pintado, al lector.
    pub(crate) fn tell_reader(&mut self, sh: &Shared, mut seen: Vec<Seen<Hit>>) {
        for item in &mut seen {
            if let Seen::Zone { rect, target: Some(hit), look } = item {
                if look.is_none() {
                    *look = self.look(sh, *hit);
                }
                let Some(l) = look else { continue };
                l.id = self.reader_identity(sh, *hit);
                // La barra se recorre de izquierda a derecha, no en el orden en que se pinta; la
                // direccion, despues del boton que lleva dentro.
                if TOOLBAR_HITS.iter().any(|t| t == hit) {
                    l.order = rect[0].max(0.0) as u32 + if *hit == Hit::Omnibox { 40 } else { 1 };
                }
            }
        }
        let focus = self.reader_focus();
        // Con el tabulador se llega a lo que la pagina aun no ensena: al cambiar el foco (no en
        // cada pintado, que desharia la rueda) se desplaza hasta ello.
        let found = seen.iter().find_map(|i| match i {
            Seen::Zone { rect, target: Some(t @ Hit::Page(_)), look: Some(l) } if focus == Some(*t) => Some((*rect, l.id)),
            _ => None,
        });
        // Uno demasiado lejos para pintarse no cuenta como cambio.
        if (found.is_some() || !matches!(focus, Some(Hit::Page(_))))
            && self.reader.focus_moved(found.map(|f| f.1))
            && let Some((r, _)) = found
        {
            self.reader_reveal(r);
        }
        let scale = self.scale / self.win.scale_factor().max(0.1);
        let now = sh.clock.now().saturating_duration_since(sh.started).as_millis() as u64;
        let mut window = Look::new(Role::Document, s::APP_NAME);
        window.bounds = Some([0.0, 0.0, self.w as f32 / self.scale, self.h as f32 / self.scale]);
        self.reader.show(window, seen, focus.as_ref(), scale, now);
    }

    /// Un campo en el que escribir.
    fn reader_field(&self, hit: Hit) -> bool {
        match hit {
            Hit::Omnibox | Hit::FindField | Hit::DialogField | Hit::DialogSecret | Hit::PageField | Hit::SiteField => true,
            Hit::Page(i) => matches!(self.page_actions.get(i), Some(PageAction::Pw(PwAction::EditField(_)))),
            _ => false,
        }
    }

    /// Un punto de la ventana (en pixeles) donde un clic cae en `hit`.
    fn reader_point(&self, hit: Hit) -> Option<(i32, i32)> {
        let r = self.hits.iter().rev().find(|h| h.1 == hit)?.0;
        let at = |fx: f32, fy: f32| (r.x + r.w * fx, r.y + r.h * fy);
        let points = [at(0.5, 0.5), at(0.15, 0.5), (r.x + 4.0, r.y + r.h / 2.0), at(0.5, 0.2)];
        let (x, y) = points.into_iter().find(|&(x, y)| self.hit_at(x, y) == Some(hit))?;
        Some(((x * self.scale).round() as i32, (y * self.scale).round() as i32))
    }

    /// Un elemento de pagina fuera de la vista: se desplaza hasta el.
    pub(crate) fn reader_reveal(&mut self, r: [f32; 4]) {
        let c: Rect = self.layout.content;
        let tab = self.tab_mut();
        if let Some(scroll) = sillar_chrome_a11y::reveal(tab.scroll, r, [c.x, c.y, c.w, c.h]) {
            tab.scroll = scroll;
            self.redraw();
        }
    }
}

impl App {
    /// Modo de prueba: el arbol como texto, como si un lector estuviera escuchando.
    pub(crate) fn reader_dump(&mut self, w: usize) -> String {
        self.windows[w].reader.force();
        self.windows[w].redraw();
        self.paint(w);
        format!("montajes {}\n{}", self.windows[w].reader.builds(), self.windows[w].reader.dump())
    }

    /// Modo de prueba: una peticion como las de un lector (ver `Reader::ask_line`).
    pub(crate) fn reader_ask(&mut self, el: &EventLoop, w: usize, what: &str) -> bool {
        self.reader_dump(w);
        let found = self.windows[w].reader.ask_line(what);
        self.reader_sync(el);
        found
    }

    /// Despues de cada suceso: lo que un lector haya pedido.
    pub(crate) fn reader_sync(&mut self, el: &EventLoop) {
        for at in 0..self.windows.len() {
            let Some(win) = self.windows.get_mut(at) else { return };
            if !win.reader.listening() {
                continue;
            }
            // La primera pregunta: hay que pintar para montar el arbol.
            if win.reader.just_asked() {
                win.redraw();
            }
            let window = win.win.id();
            for (node, action) in win.reader.take() {
                // Una peticion anterior puede haber cerrado ventanas.
                let Some(w) = self.windows.iter().position(|x| x.win.id() == window) else { break };
                self.reader_do(el, w, node, action);
            }
        }
    }

    fn reader_do(&mut self, el: &EventLoop, w: usize, node: NodeRef, action: Action) {
        // Con una tecla preguntada a la pagina, lo que se mandara ahora se atenderia despues, como
        // si fuera del usuario.
        if self.windows[w].asking.is_some() {
            return;
        }
        // Lo pintado al dia: la zona se busca tal como esta ahora, no como estaba al pedirlo.
        self.paint(w);
        let Some((hit, rect)) = self.windows[w].reader.target(node) else { return };
        let window = self.windows[w].win.id();
        let before = self.windows[w].keyboard_at();
        self.reader_act(el, w, node, action, hit, rect);
        // Sin pedirlo tambien se llega: otra pestana con un dialogo, por ejemplo.
        let now = self.s.clock.now();
        if let Some(win) = self.windows.iter_mut().find(|x| x.win.id() == window)
            && win.keyboard_at() != before
            && win.enter_refused(&self.s)
        {
            win.lent.mark(now);
        }
    }

    fn reader_act(&mut self, el: &EventLoop, w: usize, node: NodeRef, action: Action, hit: Hit, rect: [f32; 4]) {
        let window = self.windows[w].win.id();
        match action {
            // Ni la pagina ni el fondo de un menu son botones.
            Action::Press if matches!(hit, Hit::Content | Hit::Overlay) => {}
            Action::Press => {
                if let Hit::Caption(n) = hit {
                    self.windows[w].reader.invoked(node);
                    let win = &self.windows[w];
                    match n {
                        0 => win.win.minimize(),
                        1 if win.maximized => win.win.restore(),
                        1 => win.win.maximize(),
                        _ => self.window_event(el, w, WindowEvent::CloseRequested),
                    }
                } else if self.reader_click(el, w, node).is_some()
                    && let Some(w) = self.windows.iter().position(|x| x.win.id() == window)
                {
                    self.windows[w].reader.invoked(node);
                }
            }
            Action::SetValue(value) if self.windows[w].reader_field(hit) => {
                if let Some(hit) = self.reader_click(el, w, node) {
                    for event in sillar_chrome_a11y::replace(&value) {
                        let Some(w) = self.windows.iter().position(|x| x.win.id() == window) else { return };
                        // Solo se escribe en el campo pedido: si el teclado fue a otro sitio, a la
                        // pagina por ejemplo, nada.
                        if self.windows[w].reader_focus() != Some(hit) {
                            return;
                        }
                        self.reader_send(el, w, event);
                    }
                }
            }
            Action::Focus if self.windows[w].reader_field(hit) => {
                self.reader_click(el, w, node);
            }
            Action::Focus => {
                let now = self.s.clock.now();
                let win = &mut self.windows[w];
                // Sobre algo negado, el foco se presta: no a quien esta escribiendo.
                if win.reader_refuses(&self.s, hit) && !win.lend_keyboard(now) {
                    return win.reader.say(s::A11Y_BY_KEYBOARD.get());
                }
                if let Some(i) = TOOLBAR_ORDER.iter().position(|h| *h == hit) {
                    win.focus = Focus::Toolbar(i);
                } else if let Hit::Page(i) = hit {
                    (win.focus, win.page_focus) = (Focus::Content, Some(i));
                    win.reader_reveal(rect);
                } else if hit == Hit::Content {
                    win.focus = Focus::Content;
                } else {
                    return;
                }
                win.blur_omnibox();
                win.redraw();
            }
            _ => {}
        }
    }

    /// Un clic en `node`, por el mismo camino que uno del raton (con sus plazos). Devuelve donde
    /// cayo, si se hizo.
    fn reader_click(&mut self, el: &EventLoop, w: usize, node: NodeRef) -> Option<Hit> {
        let (hit, rect) = self.windows[w].reader.target(node)?;
        if matches!(hit, Hit::Page(_)) {
            self.windows[w].reader_reveal(rect);
        }
        self.paint(w);
        // Al desplazar cambia lo que hay en cada puesto: el nodo se resuelve otra vez, y lo que se
        // comprueba es lo que se pulsa.
        let (hit, rect) = self.windows[w].reader.target(node)?;
        let win = &mut self.windows[w];
        if win.reader_refuses(&self.s, hit) {
            let how = win.reader_hand_over(&self.s, hit, rect);
            win.reader.say(how.get());
            return None;
        }
        let (x, y) = win.reader_point(hit)?;
        let window = win.win.id();
        for event in sillar_chrome_a11y::click(x, y) {
            let Some(w) = self.windows.iter().position(|x| x.win.id() == window) else { break };
            self.reader_send(el, w, event);
        }
        Some(hit)
    }

    /// Un suceso del lector: no cuenta como del usuario ni se lo queda la pagina que tenga el puntero.
    fn reader_send(&mut self, el: &EventLoop, w: usize, event: WindowEvent) {
        let window = self.windows[w].win.id();
        self.windows[w].lent.injecting = true;
        self.window_event(el, w, event);
        if let Some(win) = self.windows.iter_mut().find(|x| x.win.id() == window) {
            win.lent.injecting = false;
        }
    }

    /// Una descarga acabada se dice en las ventanas de su perfil que tengan quien escuche.
    pub(crate) fn reader_downloaded(&mut self, download: u64) {
        let done = |d: &&crate::app::Download| d.id == download && d.rec.state == crate::profile::DL_COMPLETE;
        let Some(d) = self.s.downloads.iter().find(done) else { return };
        for win in self.windows.iter_mut().filter(|w| w.incognito == d.incognito && w.reader.listening()) {
            win.reader.say(&format!("{}: {}", s::A11Y_DOWNLOADED.get(), d.rec.name));
        }
    }
}
