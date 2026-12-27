//! Las fuentes de un worker (`self.fonts`, `FontFace`): solo caras que crean sus scripts, con
//! los mismos topes que las de una pagina, y su propia base de fuentes para sus lienzos.

use crate::limits::{MAX_FONT_BYTES, MAX_SCRIPT_FONT_FACES};
use crate::{FaceKeys, FontQuery, FontRequest, WebFonts, entry};
use sillar_css::{CssRule, FontFaceRule, ParseOptions, StyleSheet};
use sillar_text::FontDb;
use sillar_webapi_host::canvas_api::{CanvasBackend, FontSpec};
use sillar_webapi_host::fonts::{FontDownload, FontResponse, ScriptFonts};
use sillar_webapi_host::host::{FontFaceEntry, FontProgress, RequestId};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

/// Memoria de la base de fuentes de un worker, como la de una pagina.
const DATABASE_BUDGET: usize = 48 << 20;

pub struct ScriptFontSet {
    fonts: WebFonts,
    keys: FaceKeys,
    /// Las caras creadas; `true` si estan en `self.fonts`.
    faces: Vec<(Rc<FontFaceRule>, bool)>,
    downloads: Vec<FontDownload>,
    /// La cara de cada peticion y si su respuesta no sirve.
    requests: HashMap<RequestId, (usize, bool)>,
    /// Da la base de fuentes nueva a los lienzos del worker.
    changed: Box<dyn Fn(Arc<FontDb>)>,
    canvas: Box<dyn Fn() -> Option<Box<dyn CanvasBackend>>>,
}

impl ScriptFontSet {
    /// `system`: las fuentes del sistema.
    pub fn new(system: Arc<FontDb>, changed: Box<dyn Fn(Arc<FontDb>)>, canvas: Box<dyn Fn() -> Option<Box<dyn CanvasBackend>>>) -> Self {
        let fonts = WebFonts::inline(system);
        Self { fonts, keys: FaceKeys::default(), faces: Vec::new(), downloads: Vec::new(), requests: HashMap::new(), changed, canvas }
    }

    fn rebuild(&mut self) {
        (self.changed)(self.fonts.database(DATABASE_BUDGET));
    }

    fn sync(&mut self) {
        if self.fonts.set_rules(self.faces.clone()) {
            self.rebuild();
        }
    }

    fn ask(&mut self, request: FontRequest) {
        self.downloads.push(FontDownload { face: request.face, url: request.url.url.to_string() });
    }

    fn force(&mut self, rule: &Rc<FontFaceRule>) {
        let (request, local) = self.fonts.force(rule, Instant::now());
        if let Some(r) = request {
            self.ask(r);
        }
        if local {
            self.rebuild();
        }
    }

    fn matching(&mut self, query: &FontQuery, text: &str) -> Vec<Rc<FontFaceRule>> {
        self.fonts.matching(query, text).into_iter().filter_map(|i| self.fonts.rule_at(i)).collect()
    }
}

impl ScriptFonts for ScriptFontSet {
    fn create(&mut self, css: &str) -> Option<usize> {
        if self.faces.len() >= MAX_SCRIPT_FONT_FACES {
            return None;
        }
        let sheet = StyleSheet::parse(css, ParseOptions::default());
        let [CssRule::FontFace(rule)] = &sheet.rules[..] else { return None };
        if rule.sources.is_empty() {
            return None;
        }
        self.faces.push((rule.clone(), false));
        self.sync();
        Some(self.keys.key(rule) as usize)
    }

    fn binary(&mut self, css: &str, bytes: &[u8]) -> Option<usize> {
        if bytes.len() >= MAX_FONT_BYTES {
            return None;
        }
        let font = sillar_text::Font::from_bytes(bytes.to_vec(), 0).ok()?;
        // Un origen propio de cada una: dos reglas iguales serian la misma cara.
        let key = self.create(&format!("{css}src:url(sillar-binary:{})}}", self.faces.len()))?;
        let rule = self.keys.rule(key)?;
        let adopted = self.fonts.adopt(&rule, font);
        self.rebuild();
        adopted.then_some(key)
    }

    fn status(&mut self, key: usize) -> &'static str {
        self.keys.rule(key).map_or("error", |r| self.fonts.status(&r))
    }

    fn add(&mut self, key: usize, added: bool) -> bool {
        let Some(rule) = self.keys.rule(key) else { return false };
        let Some(f) = self.faces.iter_mut().find(|f| Rc::ptr_eq(&f.0, &rule) && f.1 != added) else { return false };
        f.1 = added;
        self.sync();
        true
    }

    fn describe(&mut self, key: usize, name: &str, value: &str) {
        let Some(rule) = self.keys.rule(key) else { return };
        let Some((new, _)) = rule.with_descriptor(name, value, &ParseOptions::default()) else { return };
        if new == *rule {
            return;
        }
        let new = Rc::new(new);
        let Some(f) = self.faces.iter_mut().find(|f| Rc::ptr_eq(&f.0, &rule)) else { return };
        f.0 = new.clone();
        self.keys.rekey(&rule, &new);
        if self.fonts.replace(&rule, &new) {
            self.rebuild();
        }
    }

    fn load(&mut self, key: usize) {
        if let Some(rule) = self.keys.rule(key) {
            self.force(&rule);
        }
    }

    fn check(&mut self, font: &str, text: &str) -> Option<bool> {
        let query = FontQuery::parse(font, &ParseOptions::default())?;
        Some(self.matching(&query, text).iter().all(|r| self.fonts.status(r) == "loaded"))
    }

    fn load_matching(&mut self, font: &str, text: &str) -> Option<Vec<usize>> {
        let query = FontQuery::parse(font, &ParseOptions::default())?;
        let rules = self.matching(&query, text);
        rules.iter().for_each(|r| self.force(r));
        Some(rules.iter().map(|r| self.keys.key(r) as usize).collect())
    }

    fn faces(&mut self) -> Vec<FontFaceEntry> {
        let shown = self.faces.iter().filter(|f| f.1);
        shown.map(|(r, _)| entry(r, self.keys.key(r), self.fonts.status(r))).collect()
    }

    fn loading(&self) -> bool {
        self.fonts.set_loading()
    }

    fn progress(&mut self) -> FontProgress {
        let mut progress = FontProgress::default();
        for (rule, ok) in self.fonts.finished() {
            let key = self.keys.key(&rule) as usize;
            if ok { &mut progress.loaded } else { &mut progress.failed }.push(key);
        }
        progress.loading = self.fonts.set_loading();
        progress
    }

    fn canvas_text(&mut self, font: &FontSpec, text: &str) {
        if !self.fonts.has_idle() {
            return;
        }
        for rule in self.matching(&FontQuery::of(font), text) {
            if self.fonts.status(&rule) == "unloaded" {
                self.force(&rule);
            }
        }
    }

    fn canvas_backend(&mut self) -> Option<Box<dyn CanvasBackend>> {
        (self.canvas)()
    }

    fn downloads(&mut self) -> Vec<FontDownload> {
        std::mem::take(&mut self.downloads)
    }

    fn started(&mut self, face: usize, id: Option<RequestId>) {
        match id {
            Some(id) => {
                self.requests.insert(id, (face, false));
            }
            None => {
                if let Some(r) = self.fonts.finish(face, false, Instant::now()) {
                    self.ask(r);
                }
            }
        }
    }

    fn response(&mut self, id: RequestId, part: FontResponse<'_>) -> bool {
        let Some(&(face, bad)) = self.requests.get(&id) else { return false };
        match part {
            FontResponse::Status(ok) => {
                self.requests.insert(id, (face, !ok));
            }
            FontResponse::Data(data) => {
                if !bad {
                    self.fonts.receive(face, data);
                }
            }
            FontResponse::Done(ok) => {
                self.requests.remove(&id);
                if let Some(r) = self.fonts.finish(face, ok && !bad, Instant::now()) {
                    self.ask(r);
                }
                // La fuente ya esta abierta: el worker no tiene a quien esperar.
                let (retry, changed, dropped) = self.fonts.poll(Instant::now());
                retry.into_iter().for_each(|r| self.ask(r));
                if changed || dropped {
                    self.rebuild();
                }
            }
        }
        true
    }

    fn take_progressed(&mut self) -> bool {
        self.fonts.take_progressed()
    }
}
