//! La ventana flotante de Document Picture-in-Picture: la pagina en blanco que pide
//! `documentPictureInPicture.requestWindow`, encima de las demas, con el origen de quien la pidio
//! siempre a la vista y los botones de volver a la pestana y cerrar. La pagina no elige donde va,
//! no va a pantalla completa, no sale con una pregunta nuestra a la vista y no navega: si navega,
//! se cierra. Se cierra tambien cuando la pagina que la pidio deja de verse en su pestana.

use crate::app::{App, Shared, cmd, window};
use crate::host::{PageEvent, PageNavigation, PageOptions};
use crate::ime::{Ime, PageText};
use crate::ui::{Align, Painter, icons::Icon};
use sillar_gfx::{Color, Rect};
use sillar_protocol::{EditCommand, InputEvent, PageId, PopupFeatures};
use sillar_sys::window::{EventLoop, HitArea, HitTestConfig, MouseButton, Rect as SRect, SizeState, Window, WindowEvent, WindowId};
use sillar_url::Url;
use std::sync::Arc;

/// Alto de la barra del origen, en DIP.
const BAR: u32 = 32;
/// Tamano de la pagina, en DIP: el menor y el que sale sin pedirlo. El mayor es el 80 % de la
/// zona de trabajo de la pantalla.
const MIN: (u32, u32) = (240, 120);
const DEFAULT: (u32, u32) = (360, 270);
/// Margen hasta la esquina de la pantalla en la que aparece, en DIP.
const MARGIN: u32 = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Close,
    Back,
}

/// Estado de la ventana.
pub struct DocPip {
    pub win: Window,
    /// La ventana del anfitrion, y la pestana (que no es de ninguna ventana) con que la conoce.
    window: u32,
    tab: u64,
    /// La pagina, cuando ya la tiene.
    page: Option<PageId>,
    opener_tab: u64,
    opener_page: PageId,
    incognito: bool,
    /// Lo que la barra dice de quien la pidio.
    origin: String,
    no_return: bool,
    /// Tamano en pixeles y escala.
    w: u32,
    h: u32,
    scale: f32,
    pressed: Option<Button>,
    /// Botones del raton apretados sobre la pagina.
    held: u8,
    over_page: bool,
    /// Escondida mientras hay una pregunta del navegador.
    hidden: bool,
    /// Lo que su pagina dice del campo con el foco y lo puesto al metodo de entrada (ver `ime`).
    text_input: Option<PageText>,
    ime: Ime,
}

/// Tamano inicial de la pagina, en DIP, en una pantalla de trabajo de `screen`.
fn first_size(asked: Option<(u32, u32)>, screen: (u32, u32)) -> (u32, u32) {
    let (w, h) = asked.unwrap_or(DEFAULT);
    let most = (screen.0 / 5 * 4, (screen.1 / 5 * 4).saturating_sub(BAR));
    (w.clamp(MIN.0, most.0.max(MIN.0)), h.clamp(MIN.1, most.1.max(MIN.1)))
}

/// El origen como lo ensena la barra: sin el esquema si es `https`.
fn shown_origin(origin: &str) -> String {
    origin.strip_prefix("https://").unwrap_or(origin).to_string()
}

/// `s` en el ancho `room`; si no cabe, sin el principio: lo que distingue a un sitio es el final.
fn keep_end(s: &str, room: f32, width: impl Fn(&str) -> f32) -> String {
    if width(s) <= room {
        return s.to_string();
    }
    let cuts = s.char_indices().map(|c| c.0).skip(1);
    let mut tails = cuts.map(|i| format!("\u{2026}{}", &s[i..]));
    tails.find(|t| width(t) <= room).unwrap_or_default()
}

fn mask(b: MouseButton) -> u8 {
    match b {
        MouseButton::Left => 1,
        MouseButton::Right => 2,
        MouseButton::Middle => 4,
        MouseButton::Back | MouseButton::Forward => 0,
    }
}

impl DocPip {
    pub fn id(&self) -> WindowId {
        self.win.id()
    }

    /// Si es la ventana `window` del anfitrion.
    pub(crate) fn holds(&self, window: u32) -> bool {
        self.window == window
    }

    pub(crate) fn ime_sync(&mut self) {
        let text = self.text_input.as_ref().filter(|t| self.page == Some(t.page));
        Ime::of_page(text, (0, self.bar())).tell(&self.win, self.incognito, &mut self.ime);
    }

    fn bar(&self) -> i32 {
        (BAR as f32 * self.scale).round() as i32
    }

    /// Tamano de la pagina, en pixeles.
    fn page_size(&self) -> (u32, u32) {
        (self.w.max(1), self.h.saturating_sub(self.bar() as u32).max(1))
    }

    fn buttons(&self) -> impl Iterator<Item = (SRect, Button)> + use<> {
        let side = self.bar();
        let w = self.w as i32;
        let back = (!self.no_return).then(|| (SRect::new(w - 2 * side, 0, side, side), Button::Back));
        back.into_iter().chain([(SRect::new(w - side, 0, side, side), Button::Close)])
    }

    fn button_at(&self, x: i32, y: i32) -> Option<Button> {
        self.buttons().find(|(r, _)| x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height).map(|x| x.1)
    }

    /// Barra para arrastrar con sus botones; debajo, la pagina.
    fn lay_out(&self, test: bool) {
        let regions = self.buttons().map(|b| (b.0, HitArea::Client)).collect();
        // En modo de prueba no se activa: el teclado sigue en quien usa el equipo.
        self.win.set_hit_test(HitTestConfig { caption_height: self.bar(), regions, activates: !test });
    }

    /// La barra y debajo la pagina, en `px` (BGRA, `w` x `h`).
    fn compose(&self, sh: &Shared, px: &mut [u8]) {
        let (w, h, bar) = (self.w as usize, self.h as usize, self.bar() as usize);
        let stride = w * 4;
        px.fill(255);
        if let Some(page) = self.page {
            if let Some(img) = sh.procs.content(page) {
                let len = w.min(img.width as usize) * 4;
                for y in 0..(img.height as usize).min(h.saturating_sub(bar)) {
                    let from = y * img.width as usize * 4;
                    if let (Some(s), Some(d)) = (img.data.get(from..from + len), px.get_mut((y + bar) * stride..(y + bar) * stride + len)) {
                        d.copy_from_slice(s);
                    }
                }
            }
            let (cw, ch) = self.page_size();
            sh.procs.composite_videos(page, (0, 0, cw as i32, ch as i32), px, stride, (0, bar as i32));
        }
        let mut p: Painter<Button> = Painter::new(&sh.ui, Color::rgba(0, 0, 0, 0));
        let s = self.scale;
        let white = Color::rgb(0xff, 0xff, 0xff);
        p.rrect(Rect::new(0.0, 0.0, w as f32, bar as f32), 0.0, Color::rgb(0x20, 0x21, 0x24));
        let mut end = w as f32;
        for (r, b) in self.buttons() {
            let r = Rect::new(r.x as f32, r.y as f32, r.width as f32, r.height as f32);
            end = end.min(r.x);
            if self.pressed == Some(b) {
                p.rrect(r, 4.0 * s, Color::rgba(0xff, 0xff, 0xff, 0x33));
            }
            let icon = match b {
                Button::Close => Icon::Close,
                Button::Back => Icon::BackToTab,
            };
            let m = 8.0 * s;
            p.icon(icon, Rect::new(r.x + m, r.y + m, r.w - 2.0 * m, r.h - 2.0 * m), white);
        }
        let room = Rect::new(10.0 * s, 0.0, (end - 16.0 * s).max(0.0), bar as f32);
        let size = 13.0 * s;
        let text = keep_end(&self.origin, room.w, |t| sh.ui.measure(t, size, false));
        p.text_in(&text, room, size, white, false, Align::Left);
        let list = p.b.finish();
        sh.raster.render(&list, px, w as u32, h as u32, stride, &[sillar_gfx::IRect::new(0, 0, w as i32, bar as i32)]);
    }

    fn paint(&mut self, sh: &Shared) {
        let (w, h) = (self.w, self.h);
        if w == 0 || h == 0 {
            return;
        }
        let mut frame = vec![0; w as usize * h as usize * 4];
        self.compose(sh, &mut frame);
        let _ = self.win.draw(w, h, &[SRect::new(0, 0, w as i32, h as i32)], |px| px.copy_from_slice(&frame));
    }

    /// Modo de prueba: lo que se ve, en BGRA, con su tamano.
    pub(crate) fn picture(&self, sh: &Shared) -> (u32, u32, Vec<u8>) {
        let mut frame = vec![0; self.w as usize * self.h as usize * 4];
        self.compose(sh, &mut frame);
        (self.w, self.h, frame)
    }

    /// Lo que dice el modo de prueba: tamano de la pagina, origen y botones.
    pub(crate) fn describe(&self) -> String {
        let (w, h) = self.page_size();
        let size = |v: u32| (v as f32 / self.scale).round() as u32;
        let back = if self.no_return { "sin_volver" } else { "con_volver" };
        let page = if self.page.is_some() { "con_pagina" } else { "sin_pagina" };
        let shown = if self.hidden { "escondida" } else { "a_la_vista" };
        format!("flotante_documento {}x{} origen {} {back} {page} {shown}", size(w), size(h), self.origin)
    }
}

impl App {
    /// Lo de la ventana flotante de documento en una peticion de ventana de la pestana `from`:
    /// abrirla o darle su pagina. `false`, no era suyo.
    pub(crate) fn docpip_window(
        &mut self,
        el: &EventLoop,
        from: (usize, usize),
        window: u32,
        nav: &Option<Box<PageNavigation>>,
        features: &Option<PopupFeatures>,
    ) -> bool {
        if self.doc_pip.as_ref().is_some_and(|d| d.window == window) {
            match nav {
                Some(nav) => self.docpip_load(nav),
                None => self.docpip_close(),
            }
            return true;
        }
        // Lo que quedaba en cola para una que ya se cerro.
        if self.doc_pip_gone == Some(window) {
            return true;
        }
        let Some((features, no_return)) = features.as_ref().and_then(|f| Some((f, f.picture?))) else { return false };
        if nav.is_none() && self.s.procs.window_tab(window).is_none() {
            self.docpip_open(el, from, window, features.width.zip(features.height), no_return);
        }
        true
    }

    fn docpip_open(&mut self, el: &EventLoop, (w, t): (usize, usize), window: u32, asked: Option<(u32, u32)>, no_return: bool) {
        // Una flotante a la vez: la de documento de antes, o la del video.
        self.docpip_close();
        if self.floating.is_some() {
            self.close_floating(false);
        }
        let of = &self.windows[w];
        let tab = &of.tabs[t];
        let origin = tab.entry().map(|e| e.state.origin.clone().unwrap_or_else(|| e.url.origin()));
        let (Some(origin), Some(opener_page), false) = (origin.filter(|o| !o.is_opaque()), tab.page, self.asking()) else {
            return self.s.procs.window_closed(window);
        };
        let (opener_tab, incognito, scale) = (tab.id, of.incognito, of.scale);
        let work = of.win.monitor_work_area();
        let dips = |v: i32| (v as f32 / scale) as u32;
        let (cw, ch) = first_size(asked, (dips(work.width), dips(work.height)));
        let px = |v: u32| (v as f32 * scale).round() as i32;
        let (pw, ph, margin) = (px(cw), px(ch) + px(BAR), px(MARGIN));
        // En modo de prueba no se pone encima de lo que este haciendo quien usa el equipo.
        let at = if self.s.test { (work.x + margin, work.y + margin) } else { (work.x + work.width - pw - margin, work.y + work.height - ph - margin) };
        let origin = origin.serialize();
        let least = (MIN.0, MIN.1 + BAR);
        let Ok(win) = Window::new_floating(el, &shown_origin(&origin), SRect::new(at.0, at.1, pw, ph), least, !self.s.test) else {
            return self.s.procs.window_closed(window);
        };
        let (width, height) = win.inner_size();
        let id = self.s.id();
        self.s.procs.bind_window(window, id);
        let d = DocPip {
            win,
            window,
            tab: id,
            page: None,
            opener_tab,
            opener_page,
            incognito,
            origin: shown_origin(&origin),
            no_return,
            w: width,
            h: height,
            scale,
            pressed: None,
            held: 0,
            over_page: false,
            hidden: false,
            text_input: None,
            ime: Default::default(),
        };
        d.lay_out(self.s.test);
        d.win.show(false);
        d.win.request_redraw();
        self.doc_pip = Some(Box::new(d));
    }

    /// La primera (y unica) carga: el `about:blank` cuyo documento creo quien la pidio. Cualquier
    /// otra es una navegacion, y la cierra.
    fn docpip_load(&mut self, nav: &PageNavigation) {
        let Some(d) = &self.doc_pip else { return };
        let inherited = nav.inherited.clone().filter(|_| d.page.is_none() && nav.url.as_str() == "about:blank");
        let opener = self.find_tab(d.opener_tab);
        let (Some(inherited), Some((w, t))) = (inherited, opener) else { return self.docpip_close() };
        let (tab, incognito, scale, (width, height)) = (d.tab, d.incognito, d.scale, d.page_size());
        let of = &self.windows[w].tabs[t];
        let (referrer, space) = (of.url().map_or_else(String::new, |u| u.as_str().to_string()), of.address_space);
        let host = of.url().and_then(Url::host_str).unwrap_or("").to_string();
        let storage = Arc::new(crate::storage::LocalStorage::default());
        storage.copy_from(&of.storage);
        let zoom = self.s.zoom_for(incognito, &host);
        let key = self.s.procs.inherited_document_key(tab, &inherited, incognito);
        let opts = PageOptions { key, net: self.s.ctx(incognito).clone(), width, height, scale, zoom, visible: true };
        let Ok(page) = self.s.procs.create_page(opts) else { return self.docpip_close() };
        if let Some(d) = &mut self.doc_pip {
            d.page = Some(page);
        }
        self.s.procs.tab_page(tab, page);
        self.s.procs.set_session_storage(page, storage);
        self.s.procs.set_inherited(page, Some(inherited));
        let mut headers = sillar_net::Headers::new();
        headers.set("content-type", "text/html;charset=utf-8");
        let mut head = sillar_net::ResponseHead::supplied(nav.url.clone(), None, 200, "OK".into(), headers, sillar_net::ResponseType::Basic);
        head.address_space = space;
        self.docpip_screen();
        let Some(doc) = self.s.procs.load_document(page, &head, referrer, 1) else { return self.docpip_close() };
        self.s.procs.document_end(page, doc, None);
    }

    pub(crate) fn docpip_close(&mut self) {
        let Some(d) = self.doc_pip.take() else { return };
        // Primero la pagina (su `pagehide`) y despues quien la tiene la ve cerrada.
        if let Some(page) = d.page {
            self.s.procs.close_page(page);
        }
        self.s.procs.tab_closed(d.tab);
        self.doc_pip_gone = Some(d.window);
    }

    /// La pestana `tab` va a cargar otro documento.
    pub(crate) fn docpip_opener_loads(&mut self, tab: u64) {
        if self.doc_pip.as_ref().is_some_and(|d| d.opener_tab == tab) {
            self.docpip_close();
        }
    }

    /// Tras cada suceso: se cierra si su pagina ya no es la de la pestana, y se esconde mientras
    /// haya una pregunta nuestra, que no puede tapar.
    pub(crate) fn docpip_sync(&mut self) {
        let Some(d) = &self.doc_pip else { return };
        let there = self.find_tab(d.opener_tab).is_some_and(|(w, t)| self.windows[w].tabs[t].page == Some(d.opener_page));
        if !there {
            return self.docpip_close();
        }
        let asking = self.asking();
        if let Some(d) = self.doc_pip.as_mut().filter(|d| d.hidden != asking) {
            d.hidden = asking;
            if asking {
                d.win.hide();
            } else {
                d.win.show(false);
                d.win.request_redraw();
            }
        }
    }

    /// Lo que la pagina de la ventana dice. Devuelve lo que no es para ella: como su pagina no
    /// esta en ninguna pestana, lo que pida permiso o un dialogo se le niega.
    pub(crate) fn docpip_page_event(&mut self, el: &EventLoop, page: PageId, e: PageEvent) -> Option<PageEvent> {
        let Some(d) = self.doc_pip.as_ref().filter(|d| d.page == Some(page)) else { return Some(e) };
        let (window, opener) = (d.window, self.find_tab(d.opener_tab));
        match e {
            PageEvent::Frame { .. } | PageEvent::VideoFrame { .. } | PageEvent::GlFrame { .. } => d.win.request_redraw(),
            PageEvent::Cursor { cursor, .. } => d.win.set_cursor(window::sys_cursor(cursor)),
            PageEvent::TextInput { editable, password, purpose, caret, around, .. } => {
                let area = SRect::new(caret.x, caret.y + d.bar(), caret.width, caret.height);
                crate::ime::hint(&d.win, editable, editable.then_some(area));
                let caret = SRect::new(caret.x, caret.y, caret.width, caret.height);
                if let Some(d) = &mut self.doc_pip {
                    PageText { page, editable, password, purpose, caret, around, seq: 0 }.store(&mut d.text_input);
                }
            }
            // Lo que abre en otro sitio lo abre como si fuera la pestana que la pidio.
            PageEvent::Navigate { nav, .. } if nav.disposition != sillar_protocol::Disposition::CurrentTab => {
                if let Some(from) = opener {
                    self.page_navigate(el, from, *nav, None);
                }
            }
            PageEvent::Navigate { .. }
            | PageEvent::Reload { .. }
            | PageEvent::HistoryGo { .. }
            | PageEvent::HistoryTraverse { .. }
            | PageEvent::Gone { .. } => {
                self.docpip_close();
            }
            PageEvent::CloseWindow { window: closed, .. } if closed == window => self.docpip_close(),
            PageEvent::PlaceWindow { window: placed, resize, relative, x, y, .. } if placed == window => {
                if resize {
                    self.docpip_resize(relative, (x, y));
                }
            }
            PageEvent::Window { .. } | PageEvent::CloseWindow { .. } | PageEvent::FocusWindow { .. } | PageEvent::PlaceWindow { .. } => {
                if let Some(from) = opener {
                    self.script_window_event(el, from, e);
                }
            }
            other => return Some(other),
        }
        None
    }

    /// `resizeTo`/`resizeBy`: el tamano de fuera, en px CSS, dentro de los topes.
    fn docpip_resize(&mut self, relative: bool, (x, y): (i32, i32)) {
        let Some(d) = &self.doc_pip else { return };
        let dips = |v: i32| (v as f32 / d.scale).round() as i32;
        let outer = d.win.outer_rect();
        let (ow, oh) = if relative { (dips(outer.width).saturating_add(x), dips(outer.height).saturating_add(y)) } else { (x, y) };
        let work = d.win.monitor_work_area();
        let asked = (ow.max(0) as u32, (oh.max(0) as u32).saturating_sub(BAR));
        let (cw, ch) = first_size(Some(asked), (dips(work.width).max(0) as u32, dips(work.height).max(0) as u32));
        let px = |v: u32| (v as f32 * d.scale).round() as i32;
        let (pw, ph) = (px(cw), px(ch) + d.bar());
        // Sin salirse de la zona de trabajo al crecer.
        let at = |from: i32, size: i32, start: i32, room: i32| from.min(start + room - size).max(start);
        d.win.set_outer_rect(SRect::new(at(outer.x, pw, work.x, work.width), at(outer.y, ph, work.y, work.height), pw, ph));
    }

    /// `screen`, `screenX` y los tamanos de la ventana, como los ve su pagina.
    fn docpip_screen(&mut self) {
        let Some(d) = &self.doc_pip else { return };
        let Some(page) = d.page else { return };
        let r = |r: SRect| sillar_protocol::Rect::new(r.x, r.y, r.width, r.height);
        let (screen, avail, frame) = (r(d.win.monitor_rect()), r(d.win.monitor_work_area()), r(d.win.outer_rect()));
        let (x, y) = d.win.client_to_screen(0, d.bar());
        let (cw, ch) = d.page_size();
        self.s.procs.set_tab_screen(page, screen, avail, frame, sillar_protocol::Rect::new(x, y, cw as i32, ch as i32));
    }

    fn docpip_send(&mut self, event: InputEvent) {
        if let Some(page) = self.doc_pip.as_ref().and_then(|d| d.page) {
            self.s.procs.input(page, event);
        }
    }

    pub(crate) fn docpip_event(&mut self, ev: WindowEvent) {
        let test = self.s.test;
        let Some(d) = &mut self.doc_pip else { return };
        let (bar, page) = (d.bar(), d.page);
        let send = match ev {
            WindowEvent::RedrawRequested => return d.paint(&self.s),
            WindowEvent::Resized { width, height, state } => {
                if state != SizeState::Minimized && (width, height) != (d.w, d.h) && width > 0 && height > 0 {
                    (d.w, d.h) = (width, height);
                    d.lay_out(test);
                    d.win.request_redraw();
                    let ((cw, ch), scale) = (d.page_size(), d.scale);
                    if let Some(page) = page {
                        self.s.procs.resize(page, cw, ch, scale);
                    }
                    self.docpip_screen();
                }
                return;
            }
            WindowEvent::Moved { .. } => return self.docpip_screen(),
            WindowEvent::ScaleChanged { dpi } => {
                if self.s.scale_override.is_none() {
                    d.scale = dpi as f32 / 96.0;
                    d.lay_out(test);
                    let ((cw, ch), scale) = (d.page_size(), d.scale);
                    if let Some(page) = page {
                        self.s.procs.resize(page, cw, ch, scale);
                    }
                }
                return d.win.request_redraw();
            }
            WindowEvent::Focused(focused) => {
                if let Some(page) = page {
                    self.s.procs.set_window_focused(page, focused);
                }
                return;
            }
            WindowEvent::CloseRequested => return self.docpip_close(),
            WindowEvent::MouseMove { x, y, mods, .. } => {
                if y >= bar || d.held != 0 {
                    d.over_page = true;
                    InputEvent::MouseMove { x, y: y - bar, buttons: d.held, mods: window::mods(mods) }
                } else if std::mem::take(&mut d.over_page) {
                    InputEvent::MouseLeave {}
                } else {
                    return;
                }
            }
            WindowEvent::MouseLeave => {
                d.pressed = None;
                d.win.request_redraw();
                if !std::mem::take(&mut d.over_page) {
                    return;
                }
                InputEvent::MouseLeave {}
            }
            WindowEvent::MouseDown { button, x, y, clicks, mods, .. } => {
                if y < bar {
                    d.pressed = d.button_at(x, y).filter(|_| button == MouseButton::Left);
                    return d.win.request_redraw();
                }
                d.held |= mask(button);
                InputEvent::MouseDown { button: window::button(button), x, y: y - bar, clicks: clicks.min(255) as u8, mods: window::mods(mods) }
            }
            WindowEvent::MouseUp { button, x, y, mods, .. } => {
                if d.held & mask(button) == 0 {
                    let pressed = d.pressed.take().filter(|b| d.button_at(x, y) == Some(*b));
                    d.win.request_redraw();
                    match pressed {
                        Some(Button::Close) => self.docpip_close(),
                        Some(Button::Back) => self.docpip_back(),
                        None => {}
                    }
                    return;
                }
                d.held &= !mask(button);
                InputEvent::MouseUp { button: window::button(button), x, y: y - bar, mods: window::mods(mods) }
            }
            WindowEvent::Wheel { x, y, delta_x, delta_y, precise, mods } => {
                if y < bar {
                    return;
                }
                InputEvent::Wheel { x, y: y - bar, dx: delta_x, dy: delta_y, precise, mods: window::mods(mods) }
            }
            WindowEvent::Key(k) => return self.docpip_key(&k),
            WindowEvent::Text(text) => InputEvent::Text { text },
            WindowEvent::ImeStart => InputEvent::ImeStart {},
            WindowEvent::ImePreedit { text, cursor } => InputEvent::ImePreedit { text, cursor: cursor.map(|c| c as u32) },
            WindowEvent::ImeCommit(text) => InputEvent::ImeCommit { text },
            WindowEvent::ImeEnd => InputEvent::ImeEnd {},
            WindowEvent::ImeDelete { before, after } => InputEvent::ImeDelete { before: before as u32, after: after as u32 },
            _ => return,
        };
        self.docpip_send(send);
    }

    /// Las teclas van a la pagina; Ctrl+W cierra la ventana y las ordenes de edicion (copiar,
    /// pegar) salen detras de su tecla, como en una pestana.
    fn docpip_key(&mut self, k: &sillar_sys::window::KeyEvent) {
        if k.pressed && k.mods.ctrl && !k.mods.alt && k.key == u16::from(b'W') {
            return self.docpip_close();
        }
        let (key, scancode, mods) = (k.key, window::scancode(k), window::mods(k.mods));
        self.docpip_send(InputEvent::Key { key, scancode, pressed: k.pressed, repeat: k.repeat, mods, ask: 0 });
        let Some(page) = self.doc_pip.as_ref().and_then(|d| d.page) else { return };
        match k.pressed.then(|| cmd::accelerator(k, true)).flatten() {
            Some(cmd::Cmd::Edit(e)) => self.s.procs.edit(page, e, None),
            Some(cmd::Cmd::Paste) => {
                let contents = self.s.page_clipboard.read(true);
                self.s.procs.edit(page, EditCommand::Paste, contents);
            }
            _ => {}
        }
    }

    /// La ventana se cierra y se vuelve a la pestana de quien la pidio.
    fn docpip_back(&mut self) {
        let Some(tab) = self.doc_pip.as_ref().map(|d| d.opener_tab) else { return };
        self.docpip_close();
        let Some((w, t)) = self.find_tab(tab) else { return };
        if self.windows[w].active != t {
            self.activate_tab(w, t);
        }
        if !self.s.test {
            let win = &self.windows[w].win;
            if win.is_minimized() {
                win.restore();
            }
            win.show(true);
        }
    }

    /// Modo de prueba: un clic en un boton de la barra o en un punto de la pagina (px de la
    /// pagina), como lo daria el raton.
    pub(crate) fn docpip_click(&mut self, button: Option<Button>, at: (i32, i32)) {
        let Some(d) = &self.doc_pip else { return };
        let (x, y) = match button {
            Some(b) => match d.buttons().find(|x| x.1 == b) {
                Some((r, _)) => (r.x + r.width / 2, r.y + r.height / 2),
                None => return,
            },
            None => (at.0, at.1 + d.bar()),
        };
        let (area, mods) = (HitArea::Client, Default::default());
        self.docpip_event(WindowEvent::MouseMove { x, y, area, mods });
        self.docpip_event(WindowEvent::MouseDown { button: MouseButton::Left, x, y, area, clicks: 1, mods });
        self.docpip_event(WindowEvent::MouseUp { button: MouseButton::Left, x, y, area, mods });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_asks_for_a_size_and_gets_one_within_the_screen() {
        assert_eq!(first_size(None, (1920, 1040)), (360, 270));
        assert_eq!(first_size(Some((600, 400)), (1920, 1040)), (600, 400));
        assert_eq!(first_size(Some((1, 1)), (1920, 1040)), (240, 120));
        assert_eq!(first_size(Some((u32::MAX, u32::MAX)), (1920, 1040)), (1536, 800));
        assert_eq!(first_size(Some((900, 900)), (200, 100)), (240, 120));
    }

    #[test]
    fn a_long_origin_keeps_its_end() {
        assert_eq!(shown_origin("https://example.test"), "example.test");
        assert_eq!(shown_origin("http://example.test:8080"), "http://example.test:8080");
        let chars = |t: &str| t.chars().count() as f32;
        assert_eq!(keep_end("example.test", 20.0, chars), "example.test");
        assert_eq!(keep_end("accounts.bank.example.attacker.test", 14.0, chars), "\u{2026}attacker.test");
        assert_eq!(keep_end("example.test", 0.0, chars), "");
    }
}
