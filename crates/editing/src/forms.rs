//! Estado de los controles de formulario, validacion y envio.
//!
//! Con scripts, el estado pasara a ser el de `sillar-webapi`; por eso nada fuera de este modulo
//! guarda valores de controles.
//!
//! `pattern` lo comprueba quien integra ([`Forms::with_pattern_test`]). Las fechas y horas se
//! editan por partes ([`crate::moment`]). Las sugerencias de un `<input list>` son de [`crate::suggest`] y lo que se
//! despliega, de [`crate::listbox`] y [`crate::picker`].

use crate::edit::TextEdit;
use crate::limits::*;
use crate::moment::{self, Limits, Moment, MomentType, Part, Style};
use crate::util::{collapse, trim};
use sillar_css::StateFlags;
use sillar_dom::{Document, NodeId};
use sillar_encoding::Encoding;
use sillar_url::{Url, form_urlencoded};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[doc(hidden)] // interno de sillar-engine
pub enum Kind {
    /// Campo de una linea.
    Text,
    Password,
    Area,
    Check,
    Radio,
    Select,
    Submit,
    Reset,
    Button,
    /// `<input type=image>`.
    ImageButton,
    File,
    Range,
    Color,
    Hidden,
    /// Fecha u hora, que se edita por partes.
    Moment(MomentType),
}

impl Kind {
    pub fn of(doc: &Document, n: NodeId) -> Option<Kind> {
        let e = doc.element(n)?;
        if e.is_html("textarea") {
            return Some(Kind::Area);
        }
        if e.is_html("select") {
            return Some(Kind::Select);
        }
        let ty = e.attr("type").map(|t| trim(t).to_ascii_lowercase()).unwrap_or_default();
        if e.is_html("button") {
            return Some(match &*ty {
                "button" => Kind::Button,
                "reset" => Kind::Reset,
                "submit" => Kind::Submit,
                // Con una orden y sin `type` no es de envio.
                _ if e.attr("command").is_some() || e.attr("commandfor").is_some() => Kind::Button,
                _ => Kind::Submit,
            });
        }
        if !e.is_html("input") {
            return None;
        }
        Some(match &*ty {
            "password" => Kind::Password,
            "checkbox" => Kind::Check,
            "radio" => Kind::Radio,
            "submit" => Kind::Submit,
            "reset" => Kind::Reset,
            "button" => Kind::Button,
            "image" => Kind::ImageButton,
            "file" => Kind::File,
            "range" => Kind::Range,
            "color" => Kind::Color,
            "hidden" => Kind::Hidden,
            _ => MomentType::of(&ty).map_or(Kind::Text, Kind::Moment),
        })
    }

    /// Admite cursor de texto.
    pub fn is_text(self) -> bool {
        matches!(self, Kind::Text | Kind::Password | Kind::Area)
    }
    pub fn is_button(self) -> bool {
        matches!(self, Kind::Submit | Kind::Reset | Kind::Button | Kind::ImageButton)
    }
}

#[doc(hidden)] // interno de sillar-engine
pub struct Control {
    pub kind: Kind,
    /// Un `<input type=number>`, que por lo demas es un campo de texto.
    number: bool,
    pub edit: TextEdit,
    /// El usuario cambio el valor: ya no manda el atributo.
    pub dirty: bool,
    checked: Option<bool>,
    /// Posiciones elegidas en la lista de opciones.
    selected: Option<Vec<usize>>,
    /// Desplazamiento del texto dentro del campo, en px CSS.
    pub scroll: (f32, f32),
    /// Las partes de un campo de fecha u hora; puede haber escrito algo sin dar aun un valor.
    pub moment: Moment,
    /// El usuario lo uso o intento enviarlo: muestra su validez.
    interacted: bool,
    invalid: bool,
    /// Con un `min` o un `max` que se entienda, si el valor los pasa.
    out_of_range: Option<bool>,
    /// Lo que solo saben los scripts: `indeterminate` y `setCustomValidity`.
    script: StateFlags,
    /// Lo ultimo que dio su `pattern`: no se vuelve a buscar mientras no cambien patron ni valor.
    tested: RefCell<Option<Tested>>,
}

#[derive(Clone, Debug)]
struct Tested {
    pattern: String,
    value: String,
    ok: bool,
}

#[derive(Clone, Debug)]
#[doc(hidden)] // interno de sillar-engine
pub struct Choice {
    pub node: NodeId,
    pub label: String,
    pub disabled: bool,
    /// Dentro de un `<optgroup>`.
    pub nested: bool,
    /// Titulo de un grupo: no se puede elegir.
    pub header: bool,
}

#[derive(Default)]
#[doc(hidden)] // interno de sillar-engine
pub struct Forms {
    controls: HashMap<NodeId, Control>,
    /// Campos que alguna vez han sido de contrasena: su valor no se guarda nunca, aunque la
    /// pagina los muestre como texto.
    passwords: HashSet<NodeId>,
    /// Elementos personalizados de formulario que no son validos: no son controles del motor, y de
    /// ellos solo se guarda eso, que dicen sus scripts.
    faces: HashSet<NodeId>,
    /// Sube cuando puede haber cambiado el valor, la marca o la eleccion de algun control.
    revision: u64,
    /// Si un valor cumple un `pattern`.
    pattern_test: Option<PatternTest>,
    /// Como se escriben las fechas y horas.
    style: Style,
    pub(crate) picking: crate::listpick::Picking,
}

/// Las opciones elegidas de los `<select>` por los que ya se pregunto: cada lista se recorre una
/// vez, y no una por opcion.
#[doc(hidden)] // interno de sillar-engine
pub type Chosen = RefCell<HashMap<NodeId, HashSet<NodeId>>>;

/// Si `value` entero cumple el `pattern`; `None` si costaba demasiado saberlo.
#[doc(hidden)] // interno de sillar-engine
pub type PatternTest = fn(&str, &str) -> Option<bool>;

/// Valor de una entrada del envio.
#[doc(hidden)] // interno de sillar-engine
pub enum Entry {
    Text(String),
    /// Control de archivo sin ninguno elegido.
    NoFile,
}

#[doc(hidden)] // interno de sillar-engine
pub struct Submission {
    pub url: String,
    pub method: &'static str,
    pub body: Option<Vec<u8>>,
    pub content_type: Option<String>,
    pub target: Option<String>,
}

pub(crate) fn default_value(doc: &Document, n: NodeId, kind: Kind) -> String {
    match kind {
        Kind::Area => normalize(&doc.text_content(n)),
        Kind::Text | Kind::Password => {
            let v = doc.attr(n, "value").unwrap_or("");
            let v = if is_number(doc, n) && !sillar_formvalue::valid_float(v) { "" } else { v };
            v.chars().filter(|c| !matches!(c, '\n' | '\r')).take(MAX_FIELD / 4).collect()
        }
        Kind::Color => sillar_css::Color::well(doc.attr(n, "value").unwrap_or(""), doc.attr(n, "alpha").is_some(), doc.attr(n, "colorspace")),
        Kind::Range => {
            let (min, max) = range_limits(doc, n);
            let v = doc.attr(n, "value").and_then(number).unwrap_or(min + (max - min) / 2.0);
            format_number(snap(doc, n, v))
        }
        Kind::File => String::new(),
        Kind::Moment(ty) => sillar_formvalue::sanitize(ty, doc.attr(n, "value").unwrap_or("")).unwrap_or_default(),
        _ => doc.attr(n, "value").unwrap_or("").to_string(),
    }
}

fn is_number(doc: &Document, n: NodeId) -> bool {
    doc.element(n).is_some_and(|e| e.is_html("input")) && doc.attr(n, "type").is_some_and(|t| t.eq_ignore_ascii_case("number"))
}

/// Saltos de linea unificados a `\n` y longitud acotada.
fn normalize(s: &str) -> String {
    crate::util::truncate(s, MAX_FIELD).replace("\r\n", "\n").replace('\r', "\n")
}

fn number(s: &str) -> Option<f64> {
    trim(s).parse::<f64>().ok().filter(|v| v.is_finite())
}

#[doc(hidden)] // interno de sillar-engine
pub fn range_limits(doc: &Document, n: NodeId) -> (f64, f64) {
    let min = doc.attr(n, "min").and_then(number).unwrap_or(0.0);
    let max = doc.attr(n, "max").and_then(number).unwrap_or(100.0);
    (min, max.max(min))
}

fn snap(doc: &Document, n: NodeId, v: f64) -> f64 {
    let (min, max) = range_limits(doc, n);
    let v = v.clamp(min, max);
    if doc.attr(n, "step").is_some_and(|s| trim(s).eq_ignore_ascii_case("any")) {
        return v;
    }
    let step = doc.attr(n, "step").and_then(number).filter(|s| *s > 0.0).unwrap_or(1.0);
    let k = min + ((v - min) / step).round() * step;
    if k > max { k - step } else { k }
}

fn format_number(v: f64) -> String {
    // Sin la cola de decimales del error de coma flotante.
    let s = format!("{v:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// El control (o un `fieldset` que lo contiene) esta desactivado.
#[doc(hidden)] // interno de sillar-engine
pub fn disabled(doc: &Document, n: NodeId) -> bool {
    if doc.attr(n, "disabled").is_some() {
        return true;
    }
    let mut child = n;
    for a in doc.ancestors(n) {
        let Some(e) = doc.element(a) else { break };
        if e.is_html("fieldset") && e.attr("disabled").is_some() {
            // La primera leyenda sigue activa.
            let legend = doc.children(a).find(|c| doc.element(*c).is_some_and(|e| e.is_html("legend")));
            if legend != Some(child) {
                return true;
            }
        }
        child = a;
    }
    false
}

/// `min`, `max` y `step` de un campo numerico o de fecha u hora.
pub fn limits(doc: &Document, n: NodeId, kind: sillar_formvalue::Kind) -> Limits {
    Limits::new(kind, doc.attr(n, "min"), doc.attr(n, "max"), doc.attr(n, "step"), doc.attr(n, "value"))
}

/// El tipo de valor de un campo numerico o de fecha u hora.
fn ranged_kind(doc: &Document, n: NodeId) -> Option<sillar_formvalue::Kind> {
    sillar_formvalue::Kind::of(&doc.attr(n, "type")?.to_ascii_lowercase())
}

/// Si un campo con `min` o `max` tiene un valor fuera de ellos; `None` si no los tiene o no se
/// entienden. Un deslizador los tiene siempre, y su valor nunca se sale.
fn outside_range(doc: &Document, n: NodeId, value: &str) -> Option<bool> {
    let kind = ranged_kind(doc, n)?;
    if kind == sillar_formvalue::Kind::Range {
        return Some(false);
    }
    let limits = limits(doc, n, kind);
    if limits.min.is_none() && limits.max.is_none() {
        return None;
    }
    Some(sillar_formvalue::number(kind, value).is_some_and(|x| limits.underflow(x) || limits.overflow(x)))
}

/// Formulario al que pertenece un control.
#[doc(hidden)] // interno de sillar-engine
pub fn owner(doc: &Document, n: NodeId) -> Option<NodeId> {
    let is_form = |f: &NodeId| doc.element(*f).is_some_and(|e| e.is_html("form"));
    if let Some(id) = doc.attr(n, "form") {
        // El atributo busca en el arbol del control: dentro de una sombra, en ella.
        let found = doc.containing_shadow_root(n).map_or_else(|| doc.element_by_id(id), |root| doc.element_by_id_in(root, id));
        return found.filter(is_form);
    }
    doc.ancestors(n).find(is_form).or_else(|| doc.parser_form_owner(n))
}

impl Forms {
    /// Con quien comprueba los `pattern`: es el motor, que tiene el de los scripts.
    pub fn with_pattern_test(test: PatternTest) -> Forms {
        Forms { pattern_test: Some(test), ..Forms::default() }
    }

    /// Da de alta un control recien insertado.
    pub fn register(&mut self, doc: &Document, n: NodeId) {
        let Some(kind) = Kind::of(doc, n) else { return };
        let c = Control {
            kind,
            number: is_number(doc, n),
            edit: TextEdit::new(default_value(doc, n, kind)),
            dirty: false,
            checked: None,
            selected: None,
            scroll: (0.0, 0.0),
            moment: Moment::default(),
            interacted: false,
            invalid: false,
            out_of_range: None,
            script: StateFlags::NONE,
            tested: RefCell::default(),
        };
        self.controls.insert(n, c);
        if kind == Kind::Password {
            self.passwords.insert(n);
        }
        if kind == Kind::Radio && doc.attr(n, "checked").is_some() {
            self.check(doc, n, true);
        }
        self.validate(doc, n);
    }

    /// Controles que se quedan con la rueda: los que desplazan su propio contenido y el `number`
    /// con el foco, que con ella da pasos.
    pub fn takes_wheel(&self, focus: Option<NodeId>) -> Vec<NodeId> {
        let taken = |n: &NodeId, c: &Control| matches!(c.kind, Kind::Area | Kind::Select) || c.number && focus == Some(*n);
        self.controls.iter().filter(|(n, c)| taken(n, c)).map(|(n, _)| *n).collect()
    }

    /// Si `n` admite que se teclee `text`: en un `number`, solo lo que puede formar un numero.
    pub fn accepts(&self, n: NodeId, text: &str) -> bool {
        !self.controls.get(&n).is_some_and(|c| c.number) || text.chars().all(|c| "0123456789.,+-eE".contains(c))
    }

    /// El valor tal como lo ven los scripts: un `number` escrito sin el `+` de delante y, si el
    /// idioma separa los decimales con coma, con punto en su sitio.
    pub fn typed_value(&self, doc: &Document, n: NodeId) -> String {
        let v = self.value(doc, n);
        if !self.controls.get(&n).is_some_and(|c| c.number) {
            return v;
        }
        let mut read = v.strip_prefix('+').unwrap_or(&v).to_string();
        if self.style.spanish && !read.contains('.') {
            read = read.replacen(',', ".", 1);
        }
        if sillar_formvalue::valid_float(&read) { read } else { v }
    }

    /// Si lo escrito en un `number` sigue a la vista aunque los scripts lean `value`, que es otra
    /// cosa: un numero a medias («1.», «-») o escrito con coma o `+`.
    pub fn keeps_typed(&self, doc: &Document, n: NodeId, value: &str) -> bool {
        if !self.controls.get(&n).is_some_and(|c| c.number) {
            return false;
        }
        if self.bad_input(doc, n) { value.is_empty() } else { self.typed_value(doc, n) == value }
    }

    /// Las flechas y la rueda en un `number`: el valor tras `stepUp()` o `stepDown()`. `None` si
    /// `n` no es un `number`; `Some(None)` si no cambia. Con `step=any` el paso es 1 (Chrome).
    pub fn number_step(&self, doc: &Document, n: NodeId, up: bool) -> Option<Option<String>> {
        self.controls.get(&n).filter(|c| c.number)?;
        let current = self.typed_value(doc, n);
        let step = doc.attr(n, "step").filter(|s| !trim(s).eq_ignore_ascii_case("any"));
        let limits = Limits::new(sillar_formvalue::Kind::Number, doc.attr(n, "min"), doc.attr(n, "max"), step, doc.attr(n, "value"));
        // `+ 0.0`: sin `-0`.
        let next = limits.stepped(number(&current), 1.0, up).map(|v| (v + 0.0).to_string());
        Some(next.filter(|v| *v != current))
    }

    /// El contenido o un atributo del control cambio. `true` si con ello cambio su validez.
    pub fn refresh(&mut self, doc: &Document, n: NodeId) -> bool {
        let Some(c) = self.controls.get_mut(&n) else {
            self.register(doc, n);
            return self.controls.get(&n).is_some_and(|c| c.invalid || c.out_of_range == Some(true));
        };
        let was = (c.invalid, c.out_of_range);
        match Kind::of(doc, n) {
            Some(k) if k == c.kind => {}
            _ => {
                self.controls.remove(&n);
                self.register(doc, n);
                return true;
            }
        }
        c.number = is_number(doc, n);
        if !c.dirty {
            c.edit.set(default_value(doc, n, c.kind));
        }
        self.validate(doc, n);
        self.controls.get(&n).is_some_and(|c| (c.invalid, c.out_of_range) != was)
    }

    /// Lo que los scripts dicen de `n` ademas de su valor. `true` si cambio.
    pub fn set_script_state(&mut self, n: NodeId, flags: StateFlags) -> bool {
        let Some(c) = self.controls.get_mut(&n) else { return false };
        std::mem::replace(&mut c.script, flags) != flags
    }

    /// Lo que la ventana sabe de si el usuario ya uso `n`: manda ella. `true` si cambio.
    pub fn set_interacted(&mut self, n: NodeId, on: bool) -> bool {
        let Some(c) = self.controls.get_mut(&n) else { return false };
        std::mem::replace(&mut c.interacted, on) != on
    }

    /// Si un elemento personalizado de formulario es valido. `true` si cambio.
    pub fn set_face_invalid(&mut self, n: NodeId, invalid: bool) -> bool {
        if invalid { self.faces.insert(n) } else { self.faces.remove(&n) }
    }

    /// Adopta el estado que un script dio a un control. Devuelve los que cambiaron: marcar un
    /// boton de opcion desmarca a los demas de su grupo.
    pub fn mirror(&mut self, doc: &Document, n: NodeId, value: &str, checked: bool, selected: &[NodeId]) -> Vec<NodeId> {
        if !self.controls.contains_key(&n) {
            self.register(doc, n);
        }
        if matches!(self.kind(n), Some(Kind::Check | Kind::Radio)) {
            return self.check(doc, n, checked);
        }
        let list = if self.kind(n).is_some_and(|k| k == Kind::Select) { choices(doc, n) } else { Vec::new() };
        let old = self.selected(doc, n, &list);
        let Some(c) = self.controls.get_mut(&n) else { return Vec::new() };
        let changed = match c.kind {
            Kind::Select => {
                let picked: Vec<usize> = (0..list.len()).filter(|&i| selected.contains(&list[i].node)).collect();
                let changed = picked != old;
                c.selected = Some(picked);
                changed
            }
            // En un campo de archivo, `value` es lo que se pinta: el nombre o cuantos son.
            k if k.is_text() || matches!(k, Kind::Range | Kind::Color | Kind::File | Kind::Moment(_)) => {
                let changed = c.edit.text() != value;
                if changed {
                    c.edit.set(value.to_string());
                    c.dirty = true;
                }
                changed
            }
            _ => false,
        };
        if !changed {
            return Vec::new();
        }
        self.revision += 1;
        self.validate(doc, n);
        vec![n]
    }

    /// Olvida los controles que ya no estan en el arbol.
    pub fn prune(&mut self, doc: &Document) {
        self.controls.retain(|n, _| doc.get(*n).is_some());
        self.passwords.retain(|n| doc.get(*n).is_some());
        self.faces.retain(|n| doc.get(*n).is_some());
    }

    pub fn was_password(&self, n: NodeId) -> bool {
        self.passwords.contains(&n)
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn get(&self, n: NodeId) -> Option<&Control> {
        self.controls.get(&n)
    }
    /// Lo escrito en `n`, si tiene estado.
    pub fn text(&self, n: NodeId) -> Option<String> {
        self.get(n).map(|c| c.edit.text().to_string())
    }

    pub fn get_mut(&mut self, n: NodeId) -> Option<&mut Control> {
        self.revision += 1;
        self.controls.get_mut(&n)
    }
    pub fn kind(&self, n: NodeId) -> Option<Kind> {
        self.controls.get(&n).map(|c| c.kind)
    }

    /// Estado para las pseudoclases de formularios. `chosen` guarda entre llamadas, mientras no
    /// cambie nada, lo elegido de cada `<select>` ya preguntado.
    pub fn flags(&self, doc: &Document, n: NodeId, chosen: &Chosen) -> StateFlags {
        let Some(c) = self.controls.get(&n) else {
            if self.faces.contains(&n) {
                return StateFlags::INVALID;
            }
            return match doc.element(n) {
                Some(e) if e.is_html("form") || e.is_html("fieldset") => self.group_flags(doc, n, e.is_html("form")),
                _ => self.option_flags(doc, n, chosen),
            };
        };
        let mut f = c.script;
        match c.out_of_range {
            Some(true) => f = f | StateFlags::OUT_OF_RANGE,
            Some(false) => f = f | StateFlags::IN_RANGE,
            None => {}
        }
        match c.kind {
            Kind::Check | Kind::Radio => {
                f = f | StateFlags::CHECKED_DIRTY;
                if self.checked(doc, n) {
                    f = f | StateFlags::CHECKED;
                }
            }
            Kind::Text | Kind::Password | Kind::Area | Kind::Moment(_) => {
                f = f | StateFlags::VALUE_DIRTY;
                if !c.edit.text().is_empty() {
                    f = f | StateFlags::HAS_VALUE;
                }
            }
            _ => {}
        }
        if c.invalid {
            f = f | StateFlags::INVALID;
        }
        if c.interacted {
            f = f | StateFlags::USER_INTERACTED;
        }
        f
    }

    /// Un `<form>` o `<fieldset>` es `:invalid` si lo es alguno de sus controles.
    fn group_flags(&self, doc: &Document, n: NodeId, form: bool) -> StateFlags {
        let bad = self.controls.iter().filter(|(_, c)| c.invalid || c.script.contains(StateFlags::INVALID));
        let mut bad = bad.map(|(m, _)| *m).chain(self.faces.iter().copied());
        let inside = |m: NodeId| if form { owner(doc, m) == Some(n) } else { doc.ancestors(m).any(|a| a == n) };
        if bad.any(inside) { StateFlags::INVALID } else { StateFlags::NONE }
    }

    fn option_flags(&self, doc: &Document, n: NodeId, chosen: &Chosen) -> StateFlags {
        if !doc.element(n).is_some_and(|e| e.is_html("option")) {
            return StateFlags::NONE;
        }
        let select = doc.ancestors(n).take(3).find(|a| self.kind(*a) == Some(Kind::Select));
        let Some(s) = select else { return StateFlags::NONE };
        let mut chosen = chosen.borrow_mut();
        let on = chosen.entry(s).or_insert_with(|| {
            let list = choices(doc, s);
            self.selected(doc, s, &list).iter().map(|&i| list[i].node).collect()
        });
        if on.contains(&n) { StateFlags::CHECKED_DIRTY | StateFlags::CHECKED } else { StateFlags::CHECKED_DIRTY }
    }

    // --- Fechas y horas ---

    /// Como se escriben las fechas y horas: segun el primer idioma del usuario.
    pub fn set_language(&mut self, language: &str) {
        self.style = Style::of(language);
    }

    pub fn moment_style(&self) -> Style {
        self.style
    }

    /// Lo escrito no da un valor: partes de una fecha u hora a medias, o un `number` que no lo es.
    pub fn bad_input(&self, doc: &Document, n: NodeId) -> bool {
        if self.controls.get(&n).is_some_and(|c| c.number) {
            let v = self.typed_value(doc, n);
            return !v.is_empty() && !sillar_formvalue::valid_float(&v);
        }
        self.moment(doc, n).is_some_and(|(m, ty, seconds)| m.bad(ty, &self.style, seconds))
    }

    /// Un script fijo el valor de un campo: lo que hubiera a medias se borra. `true` si cambio
    /// algo.
    pub fn empty_parts(&mut self, doc: &Document, n: NodeId) -> bool {
        let Some(c) = self.controls.get_mut(&n).filter(|c| matches!(c.kind, Kind::Moment(_))) else { return false };
        c.moment.empty();
        self.revision += 1;
        self.validate(doc, n);
        true
    }

    /// Las partes de un campo tal como deben verse, el tipo y si lleva segundos.
    pub fn moment(&self, doc: &Document, n: NodeId) -> Option<(Moment, MomentType, bool)> {
        let c = self.controls.get(&n)?;
        let Kind::Moment(ty) = c.kind else { return None };
        let value = c.edit.text();
        let mut m = c.moment.clone();
        m.sync(ty, &self.style, value);
        Some((m, ty, moment::wants_seconds(doc.attr(n, "step"), value)))
    }

    /// Cambia las partes con `change`. `true` si con ello cambio el valor del campo (puede
    /// cambiar tambien su validez sin que cambie el valor).
    pub fn edit_moment(&mut self, doc: &Document, n: NodeId, change: impl FnOnce(&mut Moment, &Style, &[Part])) -> bool {
        let Some((mut m, ty, seconds)) = self.moment(doc, n) else { return false };
        let style = self.style;
        let parts = Moment::parts(ty, &style, seconds);
        change(&mut m, &style, &parts);
        let value = m.value(ty, &style, seconds);
        m.remember(&value);
        let Some(c) = self.controls.get_mut(&n) else { return false };
        c.moment = m;
        self.revision += 1;
        let changed = c.edit.text() != value;
        if changed {
            c.edit.set(value);
        }
        self.validate(doc, n);
        changed
    }

    /// El selector de fecha u hora puso un valor: las partes se vuelven a sacar de el. `true`
    /// si cambio.
    pub fn pick(&mut self, doc: &Document, n: NodeId, value: &str) -> bool {
        let Some(c) = self.controls.get_mut(&n).filter(|c| matches!(c.kind, Kind::Moment(_) | Kind::Color)) else { return false };
        // Al borrar se va tambien lo escrito a medias, aunque no hubiera valor.
        let changed = c.edit.text() != value;
        if !changed && !value.is_empty() {
            return false;
        }
        c.edit.set(value.to_string());
        c.dirty = true;
        c.moment.empty();
        self.revision += 1;
        self.validate(doc, n);
        changed
    }

    // --- Casillas y botones de opcion ---

    pub fn checked(&self, doc: &Document, n: NodeId) -> bool {
        self.controls.get(&n).and_then(|c| c.checked).unwrap_or_else(|| doc.attr(n, "checked").is_some())
    }

    /// Marca o desmarca. Devuelve los controles que cambiaron.
    pub fn check(&mut self, doc: &Document, n: NodeId, on: bool) -> Vec<NodeId> {
        self.revision += 1;
        let mut out = Vec::new();
        if self.checked(doc, n) != on {
            out.push(n);
        }
        if on && self.kind(n) == Some(Kind::Radio) {
            for o in self.group(doc, n) {
                if o != n && self.checked(doc, o) {
                    out.push(o);
                    if let Some(c) = self.controls.get_mut(&o) {
                        c.checked = Some(false);
                    }
                }
            }
        }
        if let Some(c) = self.controls.get_mut(&n) {
            c.checked = Some(on);
        }
        for o in self.group(doc, n) {
            let was = self.controls.get(&o).map(|c| c.invalid);
            self.validate(doc, o);
            // Uno que pasa a ser valido (o deja de serlo) sin cambiar de marca tambien se avisa.
            if self.controls.get(&o).map(|c| c.invalid) != was && !out.contains(&o) {
                out.push(o);
            }
        }
        out
    }

    /// Botones de opcion del mismo grupo, en orden de documento, con `n` incluido.
    pub fn group(&self, doc: &Document, n: NodeId) -> Vec<NodeId> {
        let name = doc.attr(n, "name").unwrap_or("");
        if name.is_empty() || self.kind(n) != Some(Kind::Radio) {
            return vec![n];
        }
        let form = owner(doc, n);
        // Cada raiz de sombra es otro arbol, con sus propios grupos.
        let tree = doc.containing_shadow_root(n);
        let mut v: Vec<NodeId> = self.controls.iter().filter(|(_, c)| c.kind == Kind::Radio).map(|(n, _)| *n).collect();
        v.retain(|o| doc.attr(*o, "name") == Some(name) && doc.containing_shadow_root(*o) == tree && owner(doc, *o) == form);
        if v.len() > 1 {
            let order: HashMap<NodeId, usize> = doc.descendants(tree.unwrap_or(doc.root())).enumerate().map(|(i, n)| (n, i)).collect();
            v.sort_by_key(|n| order.get(n).copied());
        }
        v
    }

    // --- Listas ---

    /// Opciones elegidas, como posiciones en `list`.
    pub fn selected(&self, doc: &Document, n: NodeId, list: &[Choice]) -> Vec<usize> {
        if let Some(s) = self.controls.get(&n).and_then(|c| c.selected.as_ref()) {
            return s.iter().copied().filter(|i| list.get(*i).is_some_and(|c| !c.header)).collect();
        }
        let marked: Vec<usize> = (0..list.len()).filter(|&i| !list[i].header && doc.attr(list[i].node, "selected").is_some()).collect();
        if doc.attr(n, "multiple").is_some() {
            return marked;
        }
        if let Some(l) = marked.last() {
            return vec![*l];
        }
        if rows(doc, n) > 1 {
            return Vec::new();
        }
        (0..list.len()).find(|&i| !list[i].header && !list[i].disabled).into_iter().collect()
    }

    pub fn choose(&mut self, doc: &Document, n: NodeId, picked: Vec<usize>) {
        self.revision += 1;
        if let Some(c) = self.controls.get_mut(&n) {
            c.selected = Some(picked);
            c.interacted = true;
        }
        self.validate(doc, n);
    }

    // --- Valores ---

    pub fn value(&self, doc: &Document, n: NodeId) -> String {
        match self.controls.get(&n) {
            Some(c) if c.kind.is_text() || c.dirty || matches!(c.kind, Kind::Range | Kind::Color) => c.edit.text().to_string(),
            Some(c) if matches!(c.kind, Kind::Check | Kind::Radio) => doc.attr(n, "value").unwrap_or("on").to_string(),
            _ => doc.attr(n, "value").unwrap_or("").to_string(),
        }
    }

    pub fn range_value(&self, doc: &Document, n: NodeId) -> f64 {
        number(&self.value(doc, n)).unwrap_or(0.0)
    }

    pub fn set_range(&mut self, doc: &Document, n: NodeId, v: f64) -> bool {
        let v = format_number(snap(doc, n, v));
        self.revision += 1;
        let Some(c) = self.controls.get_mut(&n).filter(|c| c.edit.text() != v) else { return false };
        c.edit.set(v);
        c.dirty = true;
        true
    }

    /// Devuelve a un control lo que se dejo en el (ver [`crate::form_memory`]), sin scripts.
    pub fn restore(&mut self, doc: &Document, n: NodeId, what: &crate::form_memory::Restore) {
        use crate::form_memory::Restore;
        self.revision += 1;
        match what {
            Restore::Checked(on) => {
                self.check(doc, n, *on);
                return;
            }
            Restore::Value(v) => {
                if let Some(c) = self.controls.get_mut(&n) {
                    c.edit.set(v.clone());
                    c.dirty = true;
                }
            }
            Restore::Selected(at) => {
                if let Some(c) = self.controls.get_mut(&n) {
                    c.selected = Some(at.clone());
                }
            }
        }
        self.validate(doc, n);
    }

    /// El usuario cambio el texto.
    pub fn edited(&mut self, doc: &Document, n: NodeId) {
        self.revision += 1;
        if let Some(c) = self.controls.get_mut(&n) {
            c.dirty = true;
            c.interacted = true;
        }
        self.validate(doc, n);
    }

    pub fn reset(&mut self, doc: &Document, form: NodeId) -> Vec<NodeId> {
        let mine: Vec<NodeId> = self.controls.keys().copied().filter(|n| owner(doc, *n) == Some(form)).collect();
        self.revision += 1;
        for n in &mine {
            self.controls.remove(n);
        }
        // En orden de documento (tambien dentro de sombras): el ultimo boton de opcion marcado gana.
        let all: Vec<NodeId> = doc.shadow_including_inclusive_descendants(doc.root()).filter(|n| mine.contains(n)).collect();
        for n in &all {
            self.register(doc, *n);
        }
        all
    }

    // --- Validacion ---

    fn validate(&mut self, doc: &Document, n: NodeId) {
        let bad = self.problem(doc, n).is_some();
        let out = self.controls.get(&n).filter(|c| matches!(c.kind, Kind::Text | Kind::Moment(_) | Kind::Range));
        let out = out.and_then(|c| outside_range(doc, n, &if c.number { self.typed_value(doc, n) } else { c.edit.text().to_string() }));
        if let Some(c) = self.controls.get_mut(&n) {
            c.invalid = bad;
            c.out_of_range = out;
        }
    }

    /// Motivo por el que un control no es valido, listo para mostrarlo.
    pub fn problem(&self, doc: &Document, n: NodeId) -> Option<String> {
        let c = self.controls.get(&n)?;
        if c.kind.is_button() || matches!(c.kind, Kind::Hidden | Kind::Range | Kind::Color) || disabled(doc, n) {
            return None;
        }
        let e = doc.element(n)?;
        let required = e.attr("required").is_some();
        if e.attr("readonly").is_some() {
            return None;
        }
        match c.kind {
            Kind::Check => return (required && !self.checked(doc, n)).then(|| sillar_strings::FORM_CHECKBOX.into()),
            Kind::Radio => {
                let g = self.group(doc, n);
                let need = g.iter().any(|o| doc.attr(*o, "required").is_some());
                return (need && !g.iter().any(|o| self.checked(doc, *o))).then(|| sillar_strings::FORM_RADIO.into());
            }
            Kind::Select => {
                let list = choices(doc, n);
                let empty = self.selected(doc, n, &list).iter().all(|i| option_value(doc, list[*i].node).is_empty());
                return (required && empty).then(|| sillar_strings::FORM_SELECT.into());
            }
            Kind::File => return (required && c.edit.text().is_empty()).then(|| sillar_strings::FORM_FILE.into()),
            _ => {}
        }
        if self.bad_input(doc, n) {
            return Some(if c.number { sillar_strings::FORM_NUMBER } else { sillar_strings::FORM_BAD_DATE }.into());
        }
        let typed = c.number.then(|| self.typed_value(doc, n));
        let v = typed.as_deref().unwrap_or(c.edit.text());
        if v.is_empty() {
            return required.then(|| sillar_strings::FORM_REQUIRED.into());
        }
        if let Kind::Moment(ty) = c.kind {
            let kind = sillar_formvalue::Kind::Moment(ty);
            let x = sillar_formvalue::number(kind, v)?;
            return sillar_formvalue::range_message(&limits(doc, n, kind), x, &Style::of(sillar_strings::lang().code()));
        }
        let len = v.encode_utf16().count();
        // Los limites de longitud solo cuentan para lo que escribio el usuario.
        if c.dirty {
            if let Some(min) = e.attr("minlength").and_then(|m| trim(m).parse::<usize>().ok()).filter(|m| len < *m) {
                return Some(sillar_strings::form_too_short(min, len));
            }
            if let Some(max) = max_length(doc, n).filter(|m| len > *m) {
                return Some(sillar_strings::form_too_long(max, len));
            }
        }
        let kind = e.attr("type").map(str::to_ascii_lowercase);
        let pattern = || {
            // Los tipos de texto, y el de contrasena; en un correo multiple, cada direccion.
            let text = matches!(c.kind, Kind::Text | Kind::Password)
                && !matches!(kind.as_deref(), Some("number" | "date" | "month" | "week" | "time" | "datetime-local"));
            let (test, p) = (self.pattern_test.filter(|_| text)?, e.attr("pattern")?);
            let mut last = c.tested.borrow_mut();
            let ok = match &*last {
                Some(t) if t.pattern == p && t.value == v => t.ok,
                _ => {
                    let many = kind.as_deref() == Some("email") && e.attr("multiple").is_some();
                    // Sin respuesta dentro del tope, el valor se da por bueno.
                    let ok = if many {
                        v.split(',').map(|x| test(p, trim(x))).find(|r| *r != Some(true)).is_none_or(|r| r.unwrap_or(true))
                    } else {
                        test(p, v).unwrap_or(true)
                    };
                    *last = Some(Tested { pattern: p.to_string(), value: v.to_string(), ok });
                    ok
                }
            };
            (!ok).then(|| sillar_strings::FORM_PATTERN.into())
        };
        if c.kind != Kind::Text {
            return pattern();
        }
        let by_type = match kind.as_deref() {
            Some("email") => {
                let many = e.attr("multiple").is_some();
                let ok = if many { v.split(',').all(|p| email(trim(p))) } else { email(trim(v)) };
                (!ok).then(|| sillar_strings::FORM_EMAIL.into())
            }
            Some("url") => Url::parse(trim(v)).is_err().then(|| sillar_strings::FORM_URL.into()),
            Some("number") => {
                let Some(x) = number(v) else { return Some(sillar_strings::FORM_NUMBER.into()) };
                let limits = limits(doc, n, sillar_formvalue::Kind::Number);
                sillar_formvalue::range_message(&limits, x, &Style::of(sillar_strings::lang().code()))
            }
            _ => None,
        };
        by_type.or_else(pattern)
    }

    /// Primer control no valido de un formulario, con su motivo. Los marca todos como usados.
    pub fn check_form(&mut self, doc: &Document, form: NodeId) -> Option<(NodeId, String)> {
        let mut first = None;
        for n in self.controls_of(doc, form) {
            if let Some(c) = self.controls.get_mut(&n) {
                c.interacted = true;
            }
            if first.is_none() {
                first = self.problem(doc, n).map(|p| (n, p));
            }
        }
        first
    }

    /// Lo que se dice de `n` cuando un envio o `reportValidity` se para en el, con los controles
    /// de su formulario para repintar. Si el usuario ya los toco lo dice la ventana.
    pub fn report(&mut self, doc: &Document, n: NodeId) -> (Vec<NodeId>, Option<String>) {
        let form = owner(doc, n);
        let touched = form.map_or_else(|| vec![n], |f| self.controls_of(doc, f));
        (touched, self.problem(doc, n))
    }

    fn controls_of(&self, doc: &Document, form: NodeId) -> Vec<NodeId> {
        doc.descendants(doc.root()).filter(|n| self.controls.contains_key(n) && owner(doc, *n) == Some(form)).collect()
    }

    // --- Envio ---

    /// Lista de entradas; `charset` es el valor de un `_charset_` oculto.
    fn entries(&self, doc: &Document, form: NodeId, submitter: Option<NodeId>, charset: &str) -> Vec<(String, Entry)> {
        let mut out = Vec::new();
        for n in self.controls_of(doc, form) {
            let Some(kind) = self.kind(n) else { continue };
            if disabled(doc, n) || doc.ancestors(n).any(|a| doc.element(a).is_some_and(|e| e.is_html("datalist"))) {
                continue;
            }
            if kind.is_button() && submitter != Some(n) {
                continue;
            }
            let name = doc.attr(n, "name").unwrap_or("").to_string();
            if kind == Kind::ImageButton {
                let p = if name.is_empty() { String::new() } else { format!("{name}.") };
                out.push((format!("{p}x"), Entry::Text("0".into())));
                out.push((format!("{p}y"), Entry::Text("0".into())));
                continue;
            }
            if name.is_empty() {
                continue;
            }
            match kind {
                Kind::Check | Kind::Radio if !self.checked(doc, n) => {}
                Kind::Select => {
                    let list = choices(doc, n);
                    for i in self.selected(doc, n, &list) {
                        if !list[i].disabled {
                            out.push((name.clone(), Entry::Text(option_value(doc, list[i].node))));
                        }
                    }
                }
                Kind::File => out.push((name, Entry::NoFile)),
                Kind::Hidden if name.eq_ignore_ascii_case("_charset_") => out.push((name, Entry::Text(charset.into()))),
                _ => out.push((name, Entry::Text(self.typed_value(doc, n)))),
            }
        }
        out
    }

    /// Prepara el envio de un formulario de un documento en UTF-8. `boundary` separa las partes en
    /// `multipart`.
    pub fn submission(&self, doc: &Document, base: &Url, form: NodeId, submitter: Option<NodeId>, boundary: &str) -> Option<Submission> {
        self.submission_encoded(doc, base, form, submitter, boundary, Encoding::Utf8)
    }

    /// Como [`Forms::submission`], en un documento en `doc_encoding`: la URL de `action` y los datos
    /// van en esa codificacion o en la primera valida de `accept-charset`.
    pub fn submission_encoded(
        &self,
        doc: &Document,
        base: &Url,
        form: NodeId,
        submitter: Option<NodeId>,
        boundary: &str,
        doc_encoding: Encoding,
    ) -> Option<Submission> {
        // Los atributos `form*` del boton mandan sobre los del formulario.
        let attr = |own: &str, name: &str| submitter.and_then(|s| doc.attr(s, own)).or_else(|| doc.attr(form, name));
        let action = attr("formaction", "action").map(trim).filter(|a| !a.is_empty());
        let doc_out = doc_encoding.output_encoding();
        let mut url = match action {
            Some(a) if doc_out == Encoding::Utf8 => base.join(a).ok()?,
            Some(a) => Url::parse_with_base_encoded(a, Some(base), &|q, sink| sillar_encoding::encode_or_fail_for_url(doc_out, q, sink)).ok()?,
            None => base.clone(),
        };
        // "Pick an encoding for the form".
        let enc = match doc.attr(form, "accept-charset") {
            Some(list) => list.split(|c: char| c.is_ascii_whitespace()).find_map(|l| Encoding::for_label(l.as_bytes())).unwrap_or(Encoding::Utf8),
            None => doc_encoding,
        }
        .output_encoding();
        let method = attr("formmethod", "method").map(|m| trim(m).to_ascii_lowercase()).unwrap_or_default();
        if method == "dialog" {
            return None;
        }
        let target = attr("formtarget", "target").map(str::to_string);
        let entries = self.entries(doc, form, submitter, enc.name());
        let pairs: Vec<(String, String)> = entries
            .iter()
            .map(|(n, v)| {
                let v = match v {
                    Entry::Text(t) => t.as_str(),
                    Entry::NoFile => "",
                };
                (crlf(n).into_owned(), crlf(v).into_owned())
            })
            .collect();
        let encoded = || {
            form_urlencoded::serialize_encoded(pairs.iter().map(|(a, b)| (a.as_str(), b.as_str())), &|s, sink| sillar_encoding::encode_or_fail(enc, s, sink))
        };
        if method != "post" {
            if matches!(url.scheme(), "http" | "https") {
                // Con el `?` aunque no haya campos: la consulta queda vacia, no ausente.
                url.set_search(&format!("?{}", encoded()));
            }
            return Some(Submission { url: url.into_string(), method: "GET", body: None, content_type: None, target });
        }
        let enctype = attr("formenctype", "enctype").map(|m| trim(m).to_ascii_lowercase()).unwrap_or_default();
        let (body, ct) = match &*enctype {
            "multipart/form-data" => {
                let mut b = Vec::new();
                let quote = |s: &str| s.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A");
                for ((n, e), (_, v)) in entries.iter().zip(&pairs) {
                    b.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"").as_bytes());
                    b.extend_from_slice(&sillar_encoding::encode(enc, &quote(n)));
                    b.push(b'"');
                    if matches!(e, Entry::NoFile) {
                        b.extend_from_slice(b"; filename=\"\"\r\nContent-Type: application/octet-stream");
                    }
                    b.extend_from_slice(b"\r\n\r\n");
                    b.extend_from_slice(&sillar_encoding::encode(enc, v));
                    b.extend_from_slice(b"\r\n");
                }
                b.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
                (b, format!("multipart/form-data; boundary={boundary}"))
            }
            "text/plain" => {
                let t: String = pairs.iter().map(|(n, v)| format!("{n}={v}\r\n")).collect();
                (sillar_encoding::encode(enc, &t).into_owned(), "text/plain".to_string())
            }
            _ => (encoded().into_bytes(), "application/x-www-form-urlencoded".to_string()),
        };
        (body.len() <= MAX_FORM_BODY).then(|| Submission { url: url.into_string(), method: "POST", body: Some(body), content_type: Some(ct), target })
    }

    /// Boton que se activa al pulsar Intro en un campo, y si el envio implicito procede.
    pub fn default_button(&self, doc: &Document, form: NodeId) -> (Option<NodeId>, bool) {
        let all = self.controls_of(doc, form);
        let button = all.iter().copied().find(|n| matches!(self.kind(*n), Some(Kind::Submit | Kind::ImageButton)));
        if let Some(b) = button {
            return (Some(b), !disabled(doc, b));
        }
        let fields = all.iter().filter(|n| matches!(self.kind(**n), Some(Kind::Text | Kind::Password | Kind::Moment(_)))).count();
        (None, fields <= 1)
    }

    pub fn memory(&self) -> usize {
        self.controls.values().map(|c| size_of::<Control>() + c.edit.text().len()).sum()
    }
}

fn crlf(s: &str) -> Cow<'_, str> {
    if s.contains('\n') { s.replace("\r\n", "\n").replace('\n', "\r\n").into() } else { s.into() }
}

fn email(s: &str) -> bool {
    let Some((user, host)) = s.split_once('@') else { return false };
    let label = |l: &str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_alphanumeric() || c == '-');
    !user.is_empty() && user.chars().all(|c| c.is_alphanumeric() || ".!#$%&'*+/=?^_`{|}~-".contains(c)) && host.split('.').all(label)
}

#[doc(hidden)] // interno de sillar-engine
pub fn max_length(doc: &Document, n: NodeId) -> Option<usize> {
    trim(doc.attr(n, "maxlength")?).parse().ok()
}

/// Filas visibles de una lista.
#[doc(hidden)] // interno de sillar-engine
pub fn rows(doc: &Document, n: NodeId) -> usize {
    let multiple = doc.attr(n, "multiple").is_some();
    let size = doc.attr(n, "size").and_then(|s| trim(s).parse::<usize>().ok()).filter(|s| *s > 0);
    size.unwrap_or(if multiple { 4 } else { 1 }).min(1000)
}

/// Opciones de un `<select>`, con los titulos de sus grupos.
#[doc(hidden)] // interno de sillar-engine
pub fn choices(doc: &Document, n: NodeId) -> Vec<Choice> {
    let mut out = Vec::new();
    let option = |c: NodeId, nested: bool, off: bool| {
        let e = doc.element(c)?;
        if !e.is_html("option") || e.attr("hidden").is_some() {
            return None;
        }
        let label = e.attr("label").filter(|l| !l.is_empty()).map_or_else(|| collapse(&doc.text_content(c)), str::to_string);
        Some(Choice { node: c, label, disabled: off || e.attr("disabled").is_some(), nested, header: false })
    };
    for c in doc.children(n) {
        if out.len() > 20_000 {
            break;
        }
        if let Some(g) = doc.element(c).filter(|e| e.is_html("optgroup")) {
            let off = g.attr("disabled").is_some();
            let label = g.attr("label").unwrap_or("").to_string();
            out.push(Choice { node: c, label, disabled: true, nested: false, header: true });
            out.extend(doc.children(c).filter_map(|o| option(o, true, off)));
        } else {
            out.extend(option(c, false, false));
        }
    }
    out
}

pub(crate) fn option_value(doc: &Document, n: NodeId) -> String {
    doc.attr(n, "value").map_or_else(|| collapse(&doc.text_content(n)), str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(html: &str) -> (Document, Forms) {
        let doc = sillar_html::parse_document(html, sillar_html::ParserOptions::default());
        let mut f = Forms::default();
        for n in doc.descendants(doc.root()) {
            f.register(&doc, n);
        }
        (doc, f)
    }

    fn form(doc: &Document) -> NodeId {
        doc.descendants(doc.root()).find(|n| doc.element(*n).is_some_and(|e| e.is_html("form"))).unwrap()
    }

    #[test]
    fn resetting_a_form_inside_a_shadow_tree_keeps_its_controls() {
        let doc = sillar_html::parse_document("<x-a><template shadowrootmode=open><form><input name=q value=a></form></template></x-a>", Default::default());
        let mut f = Forms::default();
        let all: Vec<NodeId> = doc.shadow_including_inclusive_descendants(doc.root()).collect();
        for &n in &all {
            f.register(&doc, n);
        }
        let find = |tag: &str| all.iter().copied().find(|&n| doc.element(n).is_some_and(|e| e.is_html(tag))).unwrap();
        let (form, input) = (find("form"), find("input"));
        f.get_mut(input).unwrap().edit.set("b".into());
        assert_eq!(f.reset(&doc, form), [input]);
        assert_eq!(f.value(&doc, input), "a");
        assert_eq!(f.kind(input), Some(Kind::Text));
    }

    #[test]
    fn get_submission() {
        let (doc, f) = setup(
            "<form action='/b?x=1#f'><input name=q value='a b&c'><input type=checkbox name=c checked><input type=checkbox name=d>
             <select name=s><option>uno<option value=2 selected>dos</select><textarea name=t>\nl1\nl2</textarea>
             <input name=off value=1 disabled><fieldset disabled><input name=off2></fieldset><input type=submit name=go value=Ir></form>",
        );
        let base = Url::parse("https://e.org/a/").unwrap();
        let s = f.submission(&doc, &base, form(&doc), None, "B").unwrap();
        assert_eq!(s.url, "https://e.org/b?q=a+b%26c&c=on&s=2&t=l1%0D%0Al2#f");
        assert_eq!((s.method, s.body), ("GET", None));
        let go = doc.descendants(doc.root()).find(|n| doc.attr(*n, "name") == Some("go")).unwrap();
        assert!(f.submission(&doc, &base, form(&doc), Some(go), "B").unwrap().url.contains("&go=Ir"));
    }

    #[test]
    fn submission_in_document_encoding() {
        let (doc, f) = setup("<form action='/b?x=日'><input name=q value='日本 \u{1F600}'><input type=hidden name=_CHARSET_></form>");
        let base = Url::parse("https://e.org/a/").unwrap();
        let s = f.submission_encoded(&doc, &base, form(&doc), None, "B", Encoding::ShiftJis).unwrap();
        assert_eq!(s.url, "https://e.org/b?q=%93%FA%96%7B+%26%23128512%3B&_CHARSET_=Shift_JIS");
        // `accept-charset` manda; UTF-16 sale como UTF-8.
        let (doc, f) = setup("<form accept-charset='nada utf-16 euc-kr'><input name=q value='한'><input type=hidden name=_charset_></form>");
        let s = f.submission_encoded(&doc, &base, form(&doc), None, "B", Encoding::ShiftJis).unwrap();
        assert_eq!(s.url, "https://e.org/a/?q=%ED%95%9C&_charset_=UTF-8");
        let (doc, f) = setup("<form method=post enctype='multipart/form-data'><input name='日' value='日'></form>");
        let s = f.submission_encoded(&doc, &base, form(&doc), None, "XX", Encoding::EucJp).unwrap();
        assert_eq!(s.body.unwrap(), b"--XX\r\nContent-Disposition: form-data; name=\"\xC6\xFC\"\r\n\r\n\xC6\xFC\r\n--XX--\r\n");
    }

    #[test]
    fn post_submission() {
        let (doc, f) = setup("<form method=post enctype='multipart/form-data'><input name='a\"b' value=ñ><input type=file name=f></form>");
        let base = Url::parse("https://e.org/a").unwrap();
        let s = f.submission(&doc, &base, form(&doc), None, "XX").unwrap();
        let body = String::from_utf8(s.body.unwrap()).unwrap();
        assert!(body.starts_with("--XX\r\nContent-Disposition: form-data; name=\"a%22b\"\r\n\r\nñ\r\n--XX\r\n"), "{body}");
        assert!(body.contains("filename=\"\"") && body.ends_with("--XX--\r\n"));
        assert_eq!(s.content_type.as_deref(), Some("multipart/form-data; boundary=XX"));
    }

    #[test]
    fn radio_groups() {
        let (doc, mut f) =
            setup("<form><input type=radio name=r id=a checked><input type=radio name=r id=b checked></form><input type=radio name=r id=c checked>");
        let id = |i: &str| doc.element_by_id(i).unwrap();
        assert!(!f.checked(&doc, id("a")) && f.checked(&doc, id("b")) && f.checked(&doc, id("c")));
        f.check(&doc, id("a"), true);
        assert!(f.checked(&doc, id("a")) && !f.checked(&doc, id("b")) && f.checked(&doc, id("c")));
    }

    #[test]
    fn validation() {
        let (doc, mut f) = setup(
            "<form><input id=a required><input id=b type=email value=x><input id=c type=number min=2 value=1><input id=d type=email value=a@b.es><input id=e type=number step=0.1 value=0.3></form>",
        );
        let bad = |f: &Forms, i: &str| f.problem(&doc, doc.element_by_id(i).unwrap()).is_some();
        assert!(bad(&f, "a") && bad(&f, "b") && bad(&f, "c") && !bad(&f, "d") && !bad(&f, "e"));
        assert_eq!(f.check_form(&doc, form(&doc)).unwrap().0, doc.element_by_id("a").unwrap());
    }

    #[test]
    fn a_pattern_is_searched_once_for_each_pattern_and_value() {
        thread_local!(static SEARCHES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
        // `z+` es el que cuesta demasiado.
        fn test(p: &str, v: &str) -> Option<bool> {
            SEARCHES.set(SEARCHES.get() + 1);
            (p != "z+").then(|| v == p)
        }
        let doc = sillar_html::parse_document("<input id=a pattern=ab value=ab><input id=b pattern=z+ value=q>", sillar_html::ParserOptions::default());
        let mut f = Forms::with_pattern_test(test);
        let (a, b) = (doc.element_by_id("a").unwrap(), doc.element_by_id("b").unwrap());
        f.register(&doc, a);
        for _ in 0..3 {
            f.refresh(&doc, a);
            assert!(f.problem(&doc, a).is_none());
        }
        assert_eq!(SEARCHES.get(), 1);
        f.mirror(&doc, a, "x", false, &[]);
        assert!(f.problem(&doc, a).is_some() && f.flags(&doc, a, &Default::default()).contains(StateFlags::INVALID));
        assert_eq!(SEARCHES.get(), 2);
        // Sin respuesta dentro del tope, vale; y tampoco se repite.
        f.register(&doc, b);
        f.refresh(&doc, b);
        assert!(f.problem(&doc, b).is_none());
        assert_eq!(SEARCHES.get(), 3);
    }

    #[test]
    fn ranges() {
        let (doc, mut f) = setup("<input id=r type=range min=0 max=1 step=0.1>");
        let r = doc.element_by_id("r").unwrap();
        assert_eq!(f.value(&doc, r), "0.5");
        assert!(f.set_range(&doc, r, 0.77));
        assert_eq!(f.value(&doc, r), "0.8");
        f.set_range(&doc, r, 9.0);
        assert_eq!(f.value(&doc, r), "1");
    }

    #[test]
    fn a_number_field_reads_the_decimal_comma_of_spanish_and_steps_from_it() {
        let (doc, mut f) = setup("<input id=n type=number step=0.5><input id=t type=text>");
        let n = doc.element_by_id("n").unwrap();
        f.get_mut(n).unwrap().edit.set("1,5".into());
        assert!(f.bad_input(&doc, n));
        f.set_language("es-ES");
        assert!(!f.bad_input(&doc, n));
        assert_eq!(f.typed_value(&doc, n), "1.5");
        assert!(f.keeps_typed(&doc, n, "1.5"));
        assert!(!f.keeps_typed(&doc, n, "2"));
        assert_eq!(f.number_step(&doc, n, true), Some(Some("2".into())));
        assert_eq!(f.number_step(&doc, doc.element_by_id("t").unwrap(), true), None);
        assert!(!f.accepts(n, "a"));
        assert!(f.accepts(n, "-1,5e3"));
    }
}
