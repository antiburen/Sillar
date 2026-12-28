//! Las etiquetas flotantes: la del `title` de lo que hay bajo el raton en la pagina y la de los
//! botones de la interfaz. El renderer solo dice que texto hay; aqui se decide cuando sale (tras un
//! reposo corto), donde (bajo el cursor, sin salir del area de la pagina ni del monitor) y cuando se
//! quita, y se pinta en una ventana emergente propia que no recibe el raton ni el foco.

use crate::app::{App, Shared};
use crate::chrome::window::{BrowserWindow, Hit};
use crate::strings as s;
use crate::ui::{Fonts, Painter, theme::Theme};
use sillar_gfx::{Point, Rect, Transform};
use sillar_sys::window::{EventLoop, Rect as SRect, TimerId, Window, WindowEvent, WindowId};
use std::time::{Duration, Instant};

/// Reposo del raton antes de ensenarla: el de las etiquetas de Windows (el tiempo del doble clic).
const DELAY: Duration = Duration::from_millis(500);
/// Lo que se mueve un raton quieto, en DIP.
const STILL: f32 = 2.0;
/// Cada cuanto se mira si ya toca.
const POLL: Duration = Duration::from_millis(50);
/// Medidas en DIP: la letra, el alto de linea, los margenes y lo mas ancha que llega a ser.
const FONT: f32 = 12.0;
const LINE: f32 = 16.0;
const PAD: (f32, f32) = (8.0, 5.0);
const MAX_WIDTH: f32 = 600.0;
const MAX_LINES: usize = 24;
/// Bajo el cursor, lo que ocupa su flecha; si no cabe, por encima, a esta distancia.
const BELOW: f32 = 20.0;
const ABOVE: f32 = 4.0;

/// De donde sale lo que se ensena.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Source {
    /// La pagina de la pestana `tab`; `serial` cambia con cada texto que dice.
    Page { tab: u64, serial: u64 },
    /// Un boton de la interfaz.
    Ui(Hit),
}

type Key<W> = (W, Source);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Keep,
    Show,
    /// Cambio el texto con la etiqueta a la vista y el raton quieto: se cambia donde esta.
    Retext,
    Hide,
}

/// Cuando se ensena y cuando se quita, sin nada de ventanas: el reloj lo pone quien llama.
pub(crate) struct Timing<W = WindowId> {
    key: Option<Key<W>>,
    since: Option<Instant>,
    mouse: (f32, f32),
    shown: bool,
    /// Se movio con la etiqueta a la vista: lo que venga despues es otra cosa.
    moved: bool,
    /// Lo que un clic, una tecla o la rueda quitaron, y no vuelve mientras no sea otra cosa.
    dismissed: Option<Key<W>>,
    /// El raton se ha movido desde lo ultimo que la quito.
    armed: bool,
}

impl<W> Default for Timing<W> {
    fn default() -> Self {
        Timing { key: None, since: None, mouse: (0.0, 0.0), shown: false, moved: false, dismissed: None, armed: false }
    }
}

impl<W: Copy + PartialEq> Timing<W> {
    /// `key`: lo que hay bajo el raton que tenga algo que decir; `mouse`, donde esta (en DIP).
    pub fn update(&mut self, now: Instant, key: Option<Key<W>>, mouse: (f32, f32)) -> Step {
        let moved = (mouse.0 - self.mouse.0).abs() > STILL || (mouse.1 - self.mouse.1).abs() > STILL;
        if moved {
            self.mouse = mouse;
            self.armed = true;
            self.moved |= self.shown;
            if !self.shown {
                self.since = Some(now);
            }
        }
        if key != self.key {
            let was = std::mem::replace(&mut self.key, key);
            if key.is_none() || self.dismissed != key {
                self.dismissed = None;
            }
            if self.shown {
                // La pagina cambio el texto de lo que se esta viendo (o el boton, su titulo).
                if key.is_some() && !self.moved && was.map(|k| k.0) == key.map(|k| k.0) {
                    return Step::Retext;
                }
                (self.shown, self.since) = (false, Some(now));
                return Step::Hide;
            }
            self.since = Some(now);
        }
        if self.due().is_some_and(|at| now >= at) {
            (self.shown, self.moved) = (true, false);
            return Step::Show;
        }
        Step::Keep
    }

    /// Un clic, una tecla, la rueda, perder el foco...: fuera, hasta que haya otra cosa.
    pub fn dismiss(&mut self) -> Step {
        self.armed = false;
        self.dismissed = self.key;
        if std::mem::take(&mut self.shown) { Step::Hide } else { Step::Keep }
    }

    /// Cuando toca ensenarla, si hay algo esperando.
    pub fn due(&self) -> Option<Instant> {
        let waiting = !self.shown && self.armed && self.key.is_some() && self.dismissed != self.key;
        self.since.filter(|_| waiting).map(|t| t + DELAY)
    }
}

/// Lo que dice la pagina de la pestana activa de una ventana.
pub(crate) struct PageTip {
    tab: u64,
    serial: u64,
    text: String,
}

/// Lo de una ventana: lo que dice su pagina.
#[derive(Default)]
pub(crate) struct PageTips {
    tip: Option<PageTip>,
    serial: u64,
}

impl PageTips {
    pub fn set(&mut self, tab: u64, text: Option<String>) {
        self.serial += 1;
        self.tip = text.map(|text| PageTip { tab, serial: self.serial, text });
    }

    pub fn clear(&mut self) {
        self.tip = None;
    }
}

struct Popup {
    window: Window,
    /// La ventana del navegador a la que pertenece.
    owner: WindowId,
    text: String,
    /// Donde estaba el cursor al salir, en pantalla: no le sigue.
    cursor: (i32, i32),
    /// Lo que puede ocupar, en pantalla.
    bounds: SRect,
    rect: SRect,
    /// Lo pintado (BGRA), para las capturas del modo de prueba.
    pixels: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct Tooltips {
    timing: Timing,
    popup: Option<Popup>,
    timer: Option<TimerId>,
}

/// Las lineas en que se parte `text` para caber en `max` de ancho, con como mucho `most`: cada una,
/// sus trozos entre tabuladores y donde empieza cada uno. Los tabuladores saltan a multiplos de ocho
/// espacios, como pide la norma.
fn lines(text: &str, max: f32, most: usize, measure: impl Fn(&str) -> f32) -> Vec<Vec<(f32, String)>> {
    let tab = (measure("x x") - measure("xx")).max(1.0) * 8.0;
    let mut out: Vec<Vec<(f32, String)>> = Vec::new();
    for para in text.split('\n') {
        let mut line: Vec<(f32, String)> = vec![(0.0, String::new())];
        for (i, cell) in para.split('\t').enumerate() {
            if i > 0 {
                let end = line.last().map_or(0.0, |(x, t)| x + measure(t));
                line.push((((end / tab).floor() + 1.0) * tab, String::new()));
            }
            for (j, word) in cell.split(' ').enumerate() {
                let Some((x, run)) = line.last_mut() else { continue };
                let grown = if j == 0 { word.to_string() } else { format!("{run} {word}") };
                if *x + measure(&grown) <= max {
                    *run = grown;
                    continue;
                }
                if !(run.is_empty() && *x == 0.0) {
                    out.push(std::mem::replace(&mut line, vec![(0.0, String::new())]));
                }
                // Una palabra que no cabe ni sola se corta por donde llegue.
                let mut piece = String::new();
                for c in word.chars() {
                    piece.push(c);
                    if measure(&piece) > max && piece.chars().count() > 1 {
                        piece.pop();
                        out.push(vec![(0.0, std::mem::replace(&mut piece, c.to_string()))]);
                        if out.len() > most {
                            break;
                        }
                    }
                }
                if let Some((_, run)) = line.last_mut() {
                    *run = piece;
                }
            }
            if out.len() > most {
                break;
            }
        }
        out.push(line);
        if out.len() > most {
            break;
        }
    }
    if out.len() > most {
        out.truncate(most);
        if let Some((_, run)) = out.last_mut().and_then(|l| l.last_mut()) {
            while !run.is_empty() && measure(&format!("{run}\u{2026}")) > max {
                run.pop();
            }
            run.push('\u{2026}');
        }
    }
    out
}

/// Donde va una etiqueta de `size` con el cursor en `cursor`: debajo, o encima si no cabe, y
/// siempre dentro de `bounds`. Todo en pixeles de pantalla.
fn place(cursor: (i32, i32), size: (i32, i32), bounds: SRect, scale: f32) -> SRect {
    let px = |v: f32| (v * scale).round() as i32;
    let (w, h) = (size.0.min(bounds.width), size.1.min(bounds.height));
    let below = cursor.1 + px(BELOW);
    let y = if below + h <= bounds.y + bounds.height { below } else { cursor.1 - px(ABOVE) - h };
    let x = cursor.0.min(bounds.x + bounds.width - w).max(bounds.x);
    SRect::new(x, y.min(bounds.y + bounds.height - h).max(bounds.y), w, h)
}

/// La pinta a escala `scale` sin pasar de `room` (en pixeles): su tamano y sus pixeles.
fn render(fonts: &Fonts, raster: &sillar_gfx::Renderer, theme: &Theme, text: &str, scale: f32, room: (i32, i32)) -> Option<(i32, i32, Vec<u8>)> {
    let avail = (room.0 as f32 / scale - 2.0 * PAD.0).min(MAX_WIDTH - 2.0 * PAD.0);
    let most = (((room.1 as f32 / scale - 2.0 * PAD.1) / LINE) as usize).min(MAX_LINES);
    if avail < 4.0 * FONT || most == 0 {
        return None;
    }
    let style = Fonts::style(FONT, false);
    let measure = |s: &str| if s.is_empty() { 0.0 } else { fonts.shaper.measure(s, &style) };
    let lines = lines(text, avail, most, measure);
    let widest = lines.iter().flatten().map(|(x, t)| x + measure(t)).fold(0.0f32, f32::max);
    let (w, h) = (widest.ceil() + 2.0 * PAD.0, lines.len() as f32 * LINE + 2.0 * PAD.1);
    let (wpx, hpx) = ((w * scale).ceil() as i32, (h * scale).ceil() as i32);
    let mut p: Painter<Hit> = Painter::new(fonts, theme.menu);
    p.b.push_transform(Transform::scale(scale, scale));
    p.stroke_rrect(Rect::new(0.0, 0.0, wpx as f32 / scale, hpx as f32 / scale), 4.0, 1.0, theme.separator);
    let (ascent, _) = fonts.metrics(FONT);
    for (i, line) in lines.iter().enumerate() {
        let base = (PAD.1 + i as f32 * LINE + ascent + 0.5).floor();
        for (x, run) in line.iter().filter(|r| !r.1.is_empty()) {
            // La direccion del parrafo la pone su primera letra: un texto de derecha a izquierda
            // se lee como tal.
            let mut at = PAD.0 + x;
            for r in fonts.shaper.shape_paragraph(run, &style, None).1 {
                p.b.shaped_run(&r, Point::new(at, base), theme.text);
                at += r.width;
            }
        }
    }
    p.b.pop_transform();
    let mut pixels = vec![0; wpx as usize * hpx as usize * 4];
    let all = [sillar_gfx::IRect::new(0, 0, wpx, hpx)];
    raster.render(&p.b.finish(), &mut pixels, wpx as u32, hpx as u32, wpx as usize * 4, &all);
    Some((wpx, hpx, pixels))
}

impl Popup {
    /// Pinta `self.text` y la pone en su sitio. `false`: no cabe, o taparia algo de `clear`.
    fn show(&mut self, sh: &Shared, theme: &Theme, scale: f32, clear: &[SRect]) -> bool {
        let room = (self.bounds.width, self.bounds.height);
        let Some((w, h, pixels)) = render(&sh.ui, &sh.raster, theme, &self.text, scale, room) else { return false };
        self.rect = place(self.cursor, (w, h), self.bounds, scale);
        if covers(self.rect, clear) {
            return false;
        }
        self.pixels = pixels;
        self.window.set_outer_rect(self.rect);
        let full = SRect::new(0, 0, w, h);
        let drawn = self.window.draw(w as u32, h as u32, &[full], |px| {
            px.iter_mut().zip(&self.pixels).for_each(|(d, s)| *d = *s);
        });
        self.window.show(false);
        drawn.is_ok()
    }
}

/// Si `rect` pisa algo de `clear`.
fn covers(rect: SRect, clear: &[SRect]) -> bool {
    clear.iter().any(|c| c.intersect(&rect).is_some())
}

/// Los botones con etiqueta (ver [`label`]).
fn has_label(hit: Hit) -> bool {
    use Hit as H;
    matches!(
        hit,
        H::Tab(_)
            | H::TabClose(_)
            | H::TabSound(_)
            | H::NewTab
            | H::Back
            | H::Forward
            | H::Reload
            | H::Home
            | H::SiteInfo
            | H::Star
            | H::Zoom
            | H::Popup
            | H::ThirdParty
            | H::Downloads
            | H::AppMenu
            | H::FindClose
            | H::Bookmark(_)
    )
}

/// El texto de un boton de la interfaz.
fn label(win: &BrowserWindow, sh: &Shared, hit: Hit) -> Option<String> {
    let text = |t: &s::Text| Some(t.get().to_string());
    // Los titulos vienen de paginas: limpios como los demas textos suyos.
    let shown = |t: &str| sillar_host::page_events::shown_tooltip(t);
    match hit {
        Hit::Tab(i) => shown(&win.tabs.get(i)?.title()),
        Hit::TabClose(_) => text(s::TIP_CLOSE_TAB),
        Hit::TabSound(i) => text(if win.tabs.get(i)?.muted { s::UNMUTE_TAB } else { s::MUTE_TAB }),
        Hit::NewTab => text(s::NEW_TAB),
        Hit::Back => text(s::BACK),
        Hit::Forward => text(s::FORWARD),
        Hit::Reload => text(if win.tab().loading { s::TIP_STOP } else { s::RELOAD }),
        Hit::Home => text(s::TIP_HOME),
        Hit::SiteInfo => text(s::TIP_SITE_INFO),
        Hit::Star => text(s::BOOKMARK_THIS),
        Hit::Zoom => text(s::ZOOM),
        Hit::Popup => text(s::TIP_POPUP_BLOCKED),
        Hit::ThirdParty => text(s::THIRD_PARTY_COOKIES),
        Hit::Downloads => text(s::DOWNLOADS),
        Hit::AppMenu => text(s::TIP_MENU),
        Hit::FindClose => text(s::CLOSE),
        Hit::Bookmark(i) => {
            let b = sh.profile.bookmarks.get(i)?;
            shown(&format!("{}\n{}", b.title, b.url))
        }
        _ => None,
    }
}

impl App {
    /// Si la ventana `w` ensena una pregunta, una burbuja o un aviso del navegador.
    fn browser_speaks(&self, w: usize) -> bool {
        let (win, now) = (&self.windows[w], self.s.clock.now());
        let tab = win.tab();
        tab.question().is_some()
            || tab.hung
            || self.s.autofill.bubbles.contains_key(&tab.id)
            || win.page_fullscreen.as_ref().is_some_and(|f| f.noticed(now))
            || win.page_lock.as_ref().is_some_and(|l| l.noticed(now))
    }

    /// Lo que una etiqueta de `source` no puede tapar, en la pantalla: la de una pagina, nada de lo
    /// que el navegador dibuja sobre ella; la de un boton, sus preguntas y avisos.
    fn tooltip_keeps_clear(&self, w: usize, source: Source) -> Vec<SRect> {
        if matches!(source, Source::Ui(_)) && !self.browser_speaks(w) {
            return Vec::new();
        }
        let win = &self.windows[w];
        let (x, y) = win.win.client_to_screen(0, 0);
        win.overlays.iter().map(|o| SRect::new(o.x + x, o.y + y, o.width, o.height)).collect()
    }

    /// La ventana bajo el raton y lo que en ella tiene algo que decir.
    fn tooltip_wanted(&self) -> Option<(usize, Source)> {
        let (w, win, hit) = self.windows.iter().enumerate().find_map(|(w, win)| Some((w, win, win.hover?)))?;
        // Un menu, un arrastre, un boton apretado o el raton de la pagina: nada.
        if win.overlay.is_some() || win.drag.is_some() || win.content_buttons != 0 || win.page_lock.is_some() || win.minimized {
            return None;
        }
        let source = match hit {
            Hit::Content => {
                let tab = win.tabs.get(win.active)?;
                if !win.page_input_allowed() || self.browser_speaks(w) {
                    return None;
                }
                let tip = win.page_tips.tip.as_ref().filter(|t| t.tab == tab.id)?;
                Source::Page { tab: tab.id, serial: tip.serial }
            }
            _ if has_label(hit) => Source::Ui(hit),
            _ => return None,
        };
        Some((w, source))
    }

    fn tooltip_text(&self, w: usize, source: Source) -> Option<String> {
        let win = self.windows.get(w)?;
        match source {
            Source::Page { .. } => win.page_tips.tip.as_ref().map(|t| t.text.clone()),
            Source::Ui(hit) => label(win, &self.s, hit),
        }
    }

    /// Tras cada suceso: sale, cambia o se quita segun lo que haya bajo el raton.
    pub(crate) fn tooltip_sync(&mut self, el: &EventLoop) {
        // Lo que dijo una pestana que ya no se ve no vale al volver a ella.
        for win in &mut self.windows {
            if win.page_tips.tip.as_ref().is_some_and(|t| win.tabs.get(win.active).is_none_or(|a| a.id != t.tab)) {
                win.page_tips.clear();
            }
        }
        let wanted = self.tooltip_wanted();
        let key = wanted.map(|(w, source)| (self.windows[w].win.id(), source));
        let mouse = wanted.map_or(self.tooltips.timing.mouse, |(w, _)| self.windows[w].mouse);
        let step = self.tooltips.timing.update(self.s.clock.now(), key, mouse);
        match step {
            Step::Hide => self.tooltips.popup = None,
            Step::Show => {
                if let Some((w, source)) = wanted {
                    self.tooltip_show(el, w, source);
                }
            }
            // El texto de un boton puede cambiar sin que cambie el boton (el titulo de una pestana).
            Step::Keep | Step::Retext => {
                if let Some((w, source)) = wanted
                    && self.tooltips.popup.is_some()
                {
                    // Lo que el navegador haya sacado despues no se queda debajo.
                    let clear = self.tooltip_keeps_clear(w, source);
                    let (theme, scale) = (self.windows[w].theme(), self.windows[w].scale);
                    let text = self.tooltip_text(w, source);
                    if let Some(p) = &mut self.tooltips.popup {
                        let shown = match text.filter(|t| *t != p.text) {
                            Some(text) => {
                                p.text = text;
                                p.show(&self.s, theme, scale, &clear)
                            }
                            None => !covers(p.rect, &clear),
                        };
                        if !shown {
                            self.tooltips.popup = None;
                        }
                    }
                }
            }
        }
        // La ventana que la tenia se cerro.
        if self.tooltips.popup.as_ref().is_some_and(|p| self.windows.iter().all(|w| w.win.id() != p.owner)) {
            self.tooltips.popup = None;
        }
        let waiting = self.tooltips.timing.due().is_some();
        if waiting && self.tooltips.timer.is_none() {
            self.tooltips.timer = el.set_timer(POLL).ok();
        } else if !waiting && let Some(t) = self.tooltips.timer.take() {
            el.kill_timer(t);
        }
    }

    fn tooltip_show(&mut self, el: &EventLoop, w: usize, source: Source) {
        let Some(text) = self.tooltip_text(w, source) else { return };
        let win = &self.windows[w];
        let at = |v: f32| (v * win.scale).round() as i32;
        let cursor = win.win.client_to_screen(at(win.mouse.0), at(win.mouse.1));
        let theme = win.theme();
        let rgb = (u32::from(theme.menu.r) << 16) | (u32::from(theme.menu.g) << 8) | u32::from(theme.menu.b);
        // Creada oculta donde el cursor: da los pixeles por punto y el area de ese monitor.
        let Ok(window) = Window::new_tooltip(el, &win.win, SRect::new(cursor.0, cursor.1, 1, 1), rgb) else { return };
        let scale = self.s.scale_override.unwrap_or_else(|| window.scale_factor());
        // A pantalla completa no hay barra de tareas que respetar.
        let full = win.is_fullscreen() || win.page_fullscreen.is_some();
        let mut bounds = Some(if full { window.monitor_rect() } else { window.monitor_work_area() });
        // La de una pagina no tapa nada del navegador.
        if let Source::Page { .. } = source {
            let (cx, cy, cw, ch) = win.layout.content_px;
            let (x, y) = win.win.client_to_screen(cx, cy);
            bounds = bounds.and_then(|b| b.intersect(&SRect::new(x, y, cw as i32, ch as i32)));
        }
        let Some(bounds) = bounds else { return };
        let owner = win.win.id();
        let mut popup = Popup { window, owner, text, cursor, bounds, rect: SRect::new(0, 0, 0, 0), pixels: Vec::new() };
        if popup.show(&self.s, theme, scale, &self.tooltip_keeps_clear(w, source)) {
            self.tooltips.popup = Some(popup);
        }
    }

    /// Lo que hace el usuario en la ventana `w` y quita la etiqueta.
    pub(crate) fn tooltip_input(&mut self, w: usize, ev: &WindowEvent) {
        use WindowEvent as E;
        let dismisses = matches!(
            ev,
            E::MouseDown { .. }
                | E::Wheel { .. }
                | E::Text(_)
                | E::ImePreedit { .. }
                | E::ImeCommit(_)
                | E::ImeDelete { .. }
                | E::MouseLeave
                | E::Focused(false)
                | E::Resized { .. }
                | E::Moved { .. }
                | E::MoveSizeStarted
                | E::ScaleChanged { .. }
                | E::DroppedFiles { .. }
        ) || matches!(ev, E::Key(k) if k.pressed);
        if dismisses {
            self.tooltip_dismiss(w);
        }
    }

    /// La pagina de la ventana `w` se desplazo, o el usuario hizo algo en ella.
    pub(crate) fn tooltip_dismiss(&mut self, w: usize) {
        let id = self.windows.get(w).map(|x| x.win.id());
        if self.tooltips.timing.key.map(|k| k.0) == id && self.tooltips.timing.dismiss() == Step::Hide {
            self.tooltips.popup = None;
        }
    }

    /// Modo de prueba: lo que hay a la vista, con su sitio respecto al area de la ventana `w`.
    pub(crate) fn tooltip_report(&self, w: usize) -> String {
        let Some(p) = &self.tooltips.popup else { return "sin_etiqueta".into() };
        let (ox, oy) = self.windows[w].win.client_to_screen(0, 0);
        let (bx, by, r) = (p.bounds.x - ox, p.bounds.y - oy, p.rect);
        let text = p.text.replace('\n', "\\n").replace('\t', "\\t");
        format!("etiqueta {},{} {}x{} en {bx},{by} {}x{}: {text}", r.x - ox, r.y - oy, r.width, r.height, p.bounds.width, p.bounds.height)
    }

    /// Modo de prueba: el texto a la vista.
    pub(crate) fn tooltip_shown(&self) -> Option<&str> {
        self.tooltips.popup.as_ref().map(|p| p.text.as_str())
    }

    /// Modo de prueba: pone la etiqueta sobre la captura de la ventana `w` donde se ve.
    pub(crate) fn tooltip_compose(&self, w: usize, width: u32, height: u32, into: &mut [u32]) {
        let Some(p) = self.tooltips.popup.as_ref().filter(|p| self.windows.get(w).is_some_and(|x| x.win.id() == p.owner)) else { return };
        let (ox, oy) = self.windows[w].win.client_to_screen(0, 0);
        for (y, row) in p.pixels.chunks_exact(p.rect.width.max(1) as usize * 4).enumerate() {
            for (x, px) in row.as_chunks::<4>().0.iter().enumerate() {
                let (tx, ty) = ((p.rect.x - ox) + x as i32, (p.rect.y - oy) + y as i32);
                if (0..width as i32).contains(&tx)
                    && (0..height as i32).contains(&ty)
                    && let Some(d) = into.get_mut(ty as usize * width as usize + tx as usize)
                {
                    *d = u32::from_le_bytes(*px);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
