//! Selectores de nivel 4: estructura, analisis, especificidad y serializacion.

use crate::limits::MAX_SELECTOR_PARTS;
use crate::parser::Parser;
use crate::token::Token;
use crate::transition::TransitionArg;
use crate::util::{lower, name_hash, write_ident, write_string};
use sillar_dom::{Atom, Namespace};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Combinator {
    Descendant,
    Child,
    NextSibling,
    LaterSibling,
    /// Del elemento al slot que lo recibe (`::slotted()`): el compuesto de la izquierda es el slot.
    Slot,
    /// Del elemento al anfitrion de su arbol de sombra (`::part()`).
    Part,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PseudoElement {
    Before,
    After,
    Marker,
    Placeholder,
    Selection,
    FirstLine,
    FirstLetter,
    Backdrop,
    FileSelectorButton,
    /// Los subtitulos de un video; con argumento ([`Selector::cue`]), sus trozos.
    Cue,
    /// El arbol de una transicion de vista: la raiz y, de cada nombre (por su indice en la
    /// transicion en curso; 0 en los selectores), su grupo, su pareja y las dos imagenes.
    ViewTransition,
    ViewTransitionGroup(u16),
    ViewTransitionImagePair(u16),
    ViewTransitionOld(u16),
    ViewTransitionNew(u16),
    /// Los rangos de un resaltado registrado (`::highlight(nombre)`, ver
    /// [`Selector::highlight_name`]).
    Highlight,
    /// Pseudoelemento `::-webkit-*` desconocido: valido, pero no coincide con nada.
    Unknown,
}

impl PseudoElement {
    pub const ALL: [PseudoElement; 10] = [
        Self::Before,
        Self::After,
        Self::Marker,
        Self::Placeholder,
        Self::Selection,
        Self::FirstLine,
        Self::FirstLetter,
        Self::Backdrop,
        Self::FileSelectorButton,
        Self::Cue,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::After => "after",
            Self::Marker => "marker",
            Self::Placeholder => "placeholder",
            Self::Selection => "selection",
            Self::FirstLine => "first-line",
            Self::FirstLetter => "first-letter",
            Self::Backdrop => "backdrop",
            Self::FileSelectorButton => "file-selector-button",
            Self::Cue => "cue",
            Self::ViewTransition => "view-transition",
            Self::ViewTransitionGroup(_) => "view-transition-group",
            Self::ViewTransitionImagePair(_) => "view-transition-image-pair",
            Self::ViewTransitionOld(_) => "view-transition-old",
            Self::ViewTransitionNew(_) => "view-transition-new",
            Self::Highlight => "highlight",
            Self::Unknown => "-webkit-unknown",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let name = lower(name);
        if let Some(p) = Self::ALL.into_iter().find(|p| p.name() == &*name) {
            return Some(p);
        }
        match &*name {
            "view-transition" => Some(Self::ViewTransition),
            "-webkit-input-placeholder" => Some(Self::Placeholder),
            "-webkit-file-upload-button" => Some(Self::FileSelectorButton),
            n if n.starts_with("-webkit-") => Some(Self::Unknown),
            _ => None,
        }
    }

    /// Si es del arbol de una transicion de vista.
    pub fn of_transition(self) -> bool {
        matches!(
            self,
            Self::ViewTransition | Self::ViewTransitionGroup(_) | Self::ViewTransitionImagePair(_) | Self::ViewTransitionOld(_) | Self::ViewTransitionNew(_)
        )
    }

    /// Los que llevan argumento.
    fn transition(name: &str) -> Option<Self> {
        Some(match name {
            "view-transition-group" => Self::ViewTransitionGroup(0),
            "view-transition-image-pair" => Self::ViewTransitionImagePair(0),
            "view-transition-old" => Self::ViewTransitionOld(0),
            "view-transition-new" => Self::ViewTransitionNew(0),
            _ => return None,
        })
    }
}

macro_rules! pseudo_classes {
    ($($v:ident = $s:literal $(| $alias:literal)*),+ $(,)?) => {
        /// Pseudoclases sin argumentos.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum PseudoClass { $($v),+ }

        impl PseudoClass {
            pub fn name(self) -> &'static str {
                match self { $(Self::$v => $s),+ }
            }
            fn from_name(s: &str) -> Option<Self> {
                Some(match s { $($s $(| $alias)* => Self::$v,)+ _ => return None })
            }
        }
    };
}

pseudo_classes! {
    Hover = "hover", Active = "active", Focus = "focus", FocusVisible = "focus-visible",
    FocusWithin = "focus-within", Link = "link", Visited = "visited",
    AnyLink = "any-link" | "-webkit-any-link", Target = "target", Checked = "checked",
    Indeterminate = "indeterminate", Disabled = "disabled", Enabled = "enabled",
    Required = "required", Optional = "optional", ReadOnly = "read-only",
    ReadWrite = "read-write", PlaceholderShown = "placeholder-shown",
    Default = "default", Valid = "valid", Invalid = "invalid", InRange = "in-range",
    OutOfRange = "out-of-range", UserValid = "user-valid", UserInvalid = "user-invalid",
    Root = "root", Empty = "empty", FirstChild = "first-child", LastChild = "last-child",
    OnlyChild = "only-child", FirstOfType = "first-of-type", LastOfType = "last-of-type",
    OnlyOfType = "only-of-type", Scope = "scope", Defined = "defined",
    Fullscreen = "fullscreen" | "-webkit-full-screen", Modal = "modal",
    PopoverOpen = "popover-open", ActiveViewTransition = "active-view-transition", Open = "open", Autofill = "autofill" | "-webkit-autofill",
    Playing = "playing", Paused = "paused", PictureInPicture = "picture-in-picture",
    // Solo dentro de `::cue()` (WebVTT).
    Past = "past", Future = "future",
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AttrOp {
    Exists,
    Equals,
    /// `~=`
    Includes,
    /// `|=`
    DashMatch,
    Prefix,
    Suffix,
    Substring,
}

#[derive(Clone, PartialEq, Debug)]
pub struct AttrSelector {
    /// Nombre tal como se escribio y en minusculas (el que vale en elementos HTML).
    pub name: Atom,
    pub name_lower: Atom,
    pub op: AttrOp,
    pub value: Box<str>,
    /// `Some(true)` con `i`, `Some(false)` con `s`.
    pub ignore_case: Option<bool>,
    pub namespace: AttrNamespace,
}

/// Espacio de nombres que pide un selector de atributo.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum AttrNamespace {
    /// Ninguno: `[a]` y `[|a]`.
    None,
    /// Cualquiera: `[*|a]`.
    Any,
    /// El de un prefijo de `@namespace`: `[p|a]`.
    Named { prefix: Box<str>, url: Atom },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NthKind {
    Child,
    LastChild,
    OfType,
    LastOfType,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Nth {
    pub kind: NthKind,
    pub a: i32,
    pub b: i32,
    /// Lista tras `of`.
    pub of: Option<SelectorList>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Simple {
    Universal,
    Type {
        name: Atom,
        name_lower: Atom,
    },
    /// Restriccion de espacio de nombres: `None` exige que el elemento no tenga ninguno,
    /// cosa que en este DOM no ocurre nunca.
    Namespace(Option<Namespace>),
    /// El prefijo que hay que volver a escribir ante el tipo o el `*`: `*`, uno de `@namespace`,
    /// o vacio en `|e`. No restringe: de eso se encarga `Namespace`.
    Prefix(Box<str>),
    /// Espacio de nombres predeterminado de la hoja, aplicado a un selector de tipo.
    DefaultNamespace(Namespace),
    Id(Box<str>),
    Class(Box<str>),
    Attr(Box<AttrSelector>),
    Pseudo(PseudoClass),
    Lang(Box<[Box<str>]>),
    /// `:dir()`: `true` para `rtl`.
    Dir(bool),
    /// `:state()`: un nombre del `CustomStateSet` del elemento, tal cual se escribe.
    State(Box<str>),
    /// `:active-view-transition-type()`: la raiz, si la transicion en curso tiene alguno.
    ActiveViewTransitionType(Box<[Box<str>]>),
    Is(SelectorList),
    Where(SelectorList),
    Not(SelectorList),
    Has(Box<[RelativeSelector]>),
    Nth(Box<Nth>),
    /// `&`: los selectores de la regla que anida a esta; sin ella equivale a `:scope`.
    Parent(Option<SelectorList>),
    /// El `:where(:scope)` implicito de los selectores de dentro de `@scope`: la raiz del
    /// alcance, sin especificidad y sin escribirse.
    Scoped,
    /// Elemento respecto al que se evalua un `:has()`. Solo lo genera el analizador.
    HasAnchor,
    /// `:host` y `:host(<compuesto>)`.
    Host(Option<SelectorList>),
    /// `:host-context(<compuesto>)`.
    HostContext(SelectorList),
    /// Nombres de `::part()`: el elemento los tiene todos en su atributo `part`.
    Part(Box<[Box<str>]>),
}

#[derive(Clone, PartialEq, Debug)]
pub struct RelativeSelector {
    /// El selector termina en un compuesto [`Simple::HasAnchor`] unido por el combinador
    /// inicial.
    pub selector: Selector,
    pub combinator: Combinator,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Compound {
    pub parts: Box<[Simple]>,
    /// Relacion con el compuesto situado a su izquierda (el siguiente del vector).
    pub combinator: Combinator,
}

/// Selector complejo. Los compuestos van de derecha a izquierda: el primero es el sujeto.
#[derive(Clone, PartialEq, Debug)]
pub struct Selector {
    pub compounds: Box<[Compound]>,
    pub pseudo_element: Option<PseudoElement>,
    /// El argumento de `::cue()`: los compuestos con los que tiene que casar el trozo. El de
    /// `::highlight()` es un solo [`Simple::Class`] con su nombre.
    pub cue: Option<Rc<[Box<[Simple]>]>>,
    pub transition: Option<Box<TransitionArg>>,
    pub specificity: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct SelectorList(pub Rc<[Selector]>);

/// Clave por la que se indexa una regla segun su compuesto sujeto.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Bucket {
    Id(u32),
    Class(u32),
    Tag(u32),
    /// Nombre de atributo en minusculas.
    Attr(u32),
    Universal,
}

const SPEC_MAX: u32 = 1023;

fn add_specificity(a: u32, b: u32) -> u32 {
    let part = |shift: u32| (((a >> shift) & SPEC_MAX) + ((b >> shift) & SPEC_MAX)).min(SPEC_MAX);
    part(20) << 20 | part(10) << 10 | part(0)
}

impl SelectorList {
    /// La raiz del alcance de `@scope` como `:where(:scope)`: el `&` de las reglas que estan
    /// directamente en el y el selector de sus declaraciones sueltas.
    pub fn scope_anchor() -> SelectorList {
        let anchor = Compound { parts: Box::new([Simple::Scoped]), combinator: Combinator::Descendant };
        SelectorList(Rc::from(vec![Selector::new(vec![anchor], None)]))
    }

    fn max_specificity(&self) -> u32 {
        self.0.iter().map(|s| s.specificity).max().unwrap_or(0)
    }

    pub fn to_css(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    pub fn write(&self, out: &mut String) {
        for (i, s) in self.0.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            s.write(out);
        }
    }
}

impl Simple {
    fn specificity(&self) -> u32 {
        match self {
            Self::Universal | Self::Namespace(_) | Self::Prefix(_) | Self::DefaultNamespace(_) | Self::Where(_) | Self::HasAnchor | Self::Scoped => 0,
            Self::Type { .. } => 1,
            Self::Id(_) => 1 << 20,
            Self::Class(_) | Self::Attr(_) | Self::Pseudo(_) | Self::Lang(_) | Self::Dir(_) | Self::State(_) | Self::ActiveViewTransitionType(_) => 1 << 10,
            Self::Is(l) | Self::Not(l) => l.max_specificity(),
            Self::Host(l) => add_specificity(1 << 10, l.as_ref().map_or(0, SelectorList::max_specificity)),
            Self::HostContext(l) => add_specificity(1 << 10, l.max_specificity()),
            Self::Part(_) => 1,
            Self::Parent(l) => l.as_ref().map_or(1 << 10, SelectorList::max_specificity),
            Self::Has(l) => l.iter().map(|r| r.selector.specificity).max().unwrap_or(0),
            Self::Nth(n) => add_specificity(1 << 10, n.of.as_ref().map_or(0, SelectorList::max_specificity)),
        }
    }

    fn write(&self, out: &mut String) {
        let list = |name: &str, l: &SelectorList, out: &mut String| {
            out.push_str(name);
            l.write(out);
            out.push(')');
        };
        match self {
            Self::Universal => out.push('*'),
            Self::Type { name, .. } => write_ident(&name.as_str(), out),
            Self::Prefix(p) => {
                match &**p {
                    "*" => out.push('*'),
                    p => write_ident(p, out),
                }
                out.push('|');
            }
            Self::Id(i) => {
                out.push('#');
                write_ident(i, out);
            }
            Self::Class(c) => {
                out.push('.');
                write_ident(c, out);
            }
            Self::Attr(a) => {
                out.push('[');
                match &a.namespace {
                    AttrNamespace::None => {}
                    AttrNamespace::Any => out.push_str("*|"),
                    AttrNamespace::Named { prefix, .. } => {
                        write_ident(prefix, out);
                        out.push('|');
                    }
                }
                write_ident(&a.name.as_str(), out);
                let op = match a.op {
                    AttrOp::Exists => "",
                    AttrOp::Equals => "=",
                    AttrOp::Includes => "~=",
                    AttrOp::DashMatch => "|=",
                    AttrOp::Prefix => "^=",
                    AttrOp::Suffix => "$=",
                    AttrOp::Substring => "*=",
                };
                if a.op != AttrOp::Exists {
                    out.push_str(op);
                    write_string(&a.value, out);
                    out.push_str(match a.ignore_case {
                        Some(true) => " i",
                        Some(false) => " s",
                        None => "",
                    });
                }
                out.push(']');
            }
            Self::Pseudo(p) => {
                out.push(':');
                out.push_str(p.name());
            }
            Self::Lang(l) => {
                out.push_str(":lang(");
                for (i, x) in l.iter().enumerate() {
                    out.push_str(if i > 0 { ", " } else { "" });
                    write_ident(x, out);
                }
                out.push(')');
            }
            Self::Dir(rtl) => out.push_str(if *rtl { ":dir(rtl)" } else { ":dir(ltr)" }),
            Self::State(name) => {
                out.push_str(":state(");
                write_ident(name, out);
                out.push(')');
            }
            Self::ActiveViewTransitionType(types) => {
                out.push_str(":active-view-transition-type(");
                for (i, x) in types.iter().enumerate() {
                    out.push_str(if i > 0 { ", " } else { "" });
                    write_ident(x, out);
                }
                out.push(')');
            }
            Self::Is(l) => list(":is(", l, out),
            Self::Where(l) => list(":where(", l, out),
            Self::Not(l) => list(":not(", l, out),
            Self::Has(rel) => {
                out.push_str(":has(");
                for (i, r) in rel.iter().enumerate() {
                    out.push_str(if i > 0 { ", " } else { "" });
                    r.selector.write_until_anchor(out);
                }
                out.push(')');
            }
            Self::Nth(n) => {
                out.push_str(match n.kind {
                    NthKind::Child => ":nth-child(",
                    NthKind::LastChild => ":nth-last-child(",
                    NthKind::OfType => ":nth-of-type(",
                    NthKind::LastOfType => ":nth-last-of-type(",
                });
                match (n.a, n.b) {
                    (0, b) => out.push_str(&b.to_string()),
                    (a, b) => {
                        match a {
                            1 => out.push('n'),
                            -1 => out.push_str("-n"),
                            a => out.push_str(&format!("{a}n")),
                        }
                        if b != 0 {
                            out.push_str(&format!("{b:+}"));
                        }
                    }
                }
                if let Some(of) = &n.of {
                    out.push_str(" of ");
                    of.write(out);
                }
                out.push(')');
            }
            Self::Parent(_) => out.push('&'),
            Self::Host(None) => out.push_str(":host"),
            Self::Host(Some(l)) => list(":host(", l, out),
            Self::HostContext(l) => list(":host-context(", l, out),
            Self::Part(names) => {
                out.push_str("::part(");
                for (i, n) in names.iter().enumerate() {
                    out.push_str(if i > 0 { " " } else { "" });
                    write_ident(n, out);
                }
                out.push(')');
            }
            Self::HasAnchor | Self::Namespace(_) | Self::DefaultNamespace(_) | Self::Scoped => {}
        }
    }
}

impl Selector {
    fn new(compounds: Vec<Compound>, pseudo_element: Option<PseudoElement>) -> Self {
        let mut specificity = u32::from(pseudo_element.is_some());
        for s in compounds.iter().flat_map(|c| c.parts.iter()) {
            specificity = add_specificity(specificity, s.specificity());
        }
        Self { compounds: compounds.into(), pseudo_element, cue: None, transition: None, specificity }
    }

    /// Con `arg` como argumento de `::cue()`: suma la especificidad del mayor.
    fn with_cue(mut self, arg: Option<Rc<[Box<[Simple]>]>>) -> Self {
        let weigh = |c: &[Simple]| c.iter().fold(0, |s, x| add_specificity(s, x.specificity()));
        // El nombre de un resaltado no pesa.
        let weighed = arg.iter().flat_map(|l| l.iter()).filter(|_| self.pseudo_element != Some(PseudoElement::Highlight));
        if let Some(most) = weighed.map(|c| weigh(c)).max() {
            self.specificity = add_specificity(self.specificity, most);
        }
        self.cue = arg;
        self
    }

    fn with_transition(mut self, arg: Option<Box<TransitionArg>>) -> Self {
        if let Some(a) = &arg {
            self.specificity -= u32::from(a.any());
            if a.only_child {
                self.specificity = add_specificity(self.specificity, 1 << 10);
            }
        }
        self.transition = arg;
        self
    }

    /// Especificidad como (ids, clases, tipos).
    pub fn specificity_parts(&self) -> (u32, u32, u32) {
        let s = self.specificity;
        (s >> 20, (s >> 10) & SPEC_MAX, s & SPEC_MAX)
    }

    pub fn to_css(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    /// El nombre de un `::highlight(nombre)`.
    pub fn highlight_name(&self) -> Option<&str> {
        match self.cue.as_deref()?.first()?.first()? {
            Simple::Class(name) if self.pseudo_element == Some(PseudoElement::Highlight) => Some(name),
            _ => None,
        }
    }

    pub fn write(&self, out: &mut String) {
        match &self.compounds[..] {
            // El `:where(:scope)` implicito de la izquierda no se escribe: queda su combinador.
            [.., _, first] if matches!(first.parts[..], [Simple::Scoped]) => self.write_until_anchor(out),
            _ => self.write_compounds(self.compounds.len(), out),
        }
        if let Some(p) = self.pseudo_element {
            out.push_str("::");
            out.push_str(p.name());
        }
        if let Some(arg) = &self.transition {
            arg.write(out);
        }
        if let Some(name) = self.highlight_name() {
            out.push('(');
            write_ident(name, out);
            out.push(')');
        } else if let Some(list) = &self.cue {
            out.push('(');
            for (i, compound) in list.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                compound.iter().for_each(|s| s.write(out));
            }
            out.push(')');
        }
    }

    fn write_until_anchor(&self, out: &mut String) {
        let n = self.compounds.len() - 1;
        let lead = match self.compounds[n - 1].combinator {
            Combinator::Descendant => "",
            Combinator::Child => "> ",
            Combinator::NextSibling => "+ ",
            Combinator::LaterSibling => "~ ",
            Combinator::Slot | Combinator::Part => "",
        };
        out.push_str(lead);
        self.write_compounds(n, out);
    }

    fn write_compounds(&self, n: usize, out: &mut String) {
        for i in (0..n).rev() {
            let c = &self.compounds[i];
            // Como en CSSOM, `::before` y no `*::before`.
            let silent = |p: &Simple| matches!(p, Simple::Universal | Simple::Namespace(_) | Simple::DefaultNamespace(_));
            if i == 0 && self.pseudo_element.is_some() && c.parts.iter().all(silent) {
                continue;
            }
            let start = out.len();
            // El `*` solo se escribe si lleva prefijo o no hay nada mas (CSSOM, "serialize a
            // selector").
            let mut prefixed = false;
            for p in c.parts.iter() {
                if !matches!(p, Simple::Universal) || prefixed {
                    p.write(out);
                }
                prefixed = matches!(p, Simple::Prefix(_)) || prefixed && silent(p) && !matches!(p, Simple::Universal);
            }
            let shadow_lead = i > 0 && matches!(self.compounds[i - 1].combinator, Combinator::Slot | Combinator::Part);
            if out.len() == start && !shadow_lead {
                out.push('*');
            }
            if i > 0 {
                out.push_str(match self.compounds[i - 1].combinator {
                    Combinator::Descendant => " ",
                    Combinator::Child => " > ",
                    Combinator::NextSibling => " + ",
                    Combinator::LaterSibling => " ~ ",
                    Combinator::Slot => "::slotted(",
                    Combinator::Part => "",
                });
            }
        }
        if n > 1 && self.compounds[0].combinator == Combinator::Slot {
            out.push(')');
        }
    }

    /// Claves bajo las que indexar la regla. Varias cuando el sujeto es `:is()` o `&`.
    /// Entre claves del mismo rango gana la que `key_rules` diga que esta en menos reglas:
    /// `.comun.rara` va con `rara`, no con todas las de `comun`.
    #[doc(hidden)] // interno de sillar-css
    pub fn buckets(&self, out: &mut Vec<Bucket>, key_rules: &dyn Fn(&Bucket) -> u32) {
        let start = out.len();
        if !compound_buckets(&self.compounds[0], out, 0, key_rules) {
            out.truncate(start);
            out.push(Bucket::Universal);
        }
    }

    /// Claves posibles del compuesto sujeto (para contar cuanto se repite cada una).
    #[doc(hidden)] // interno de sillar-css
    pub fn subject_keys(&self, out: &mut Vec<Bucket>) {
        out.extend(self.compounds[0].parts.iter().filter_map(simple_bucket));
    }

    /// Hasta cuatro hashes de nombres que algun ancestro del sujeto debe tener.
    #[doc(hidden)] // interno de sillar-css
    pub fn ancestor_hashes(&self) -> [u32; 4] {
        let mut hashes = [0; 4];
        let mut n = 0;
        for i in 1..self.compounds.len() {
            if !matches!(self.compounds[i - 1].combinator, Combinator::Descendant | Combinator::Child) {
                continue;
            }
            for p in self.compounds[i].parts.iter() {
                let h = match p {
                    Simple::Id(s) | Simple::Class(s) => name_hash(s),
                    Simple::Type { name_lower, .. } => name_lower.name_hash(),
                    _ => continue,
                };
                if n < 4 {
                    // El cero marca hueco libre.
                    hashes[n] = h.max(1);
                    n += 1;
                }
            }
        }
        hashes
    }
}

fn simple_bucket(p: &Simple) -> Option<Bucket> {
    Some(match p {
        Simple::Id(s) => Bucket::Id(name_hash(s)),
        Simple::Class(s) => Bucket::Class(name_hash(s)),
        Simple::Type { name_lower, .. } => Bucket::Tag(name_lower.name_hash()),
        Simple::Attr(a) => Bucket::Attr(a.name_lower.name_hash()),
        _ => return None,
    })
}

/// Con mas reglas que estas, una clase se ve como la de un componente entero.
const SHARED_CLASS_RULES: u32 = 32;

fn compound_buckets(c: &Compound, out: &mut Vec<Bucket>, depth: u8, key_rules: &dyn Fn(&Bucket) -> u32) -> bool {
    // Entre claves del mismo rango se indexa por la que menos reglas comparten. Las hojas con
    // estilos encapsulados por clases (Polymer/Shady CSS: `.titulo.ytd-video-renderer`) ponen la
    // clase del componente en todas sus reglas, y todos sus elementos la llevan; el CSS atomico
    // (`.dir.atm_x`) repite `.dir` en miles. Indexar por esas haria que cada elemento probara
    // todas. Lo mismo con `ytd-button-renderer.ytd-item-section-renderer`: un elemento
    // personalizado lo llevan muchos menos elementos que la clase del componente.
    let mut best: Option<Bucket> = None;
    let mut best_rules = u32::MAX;
    let mut custom: Option<(Bucket, u32)> = None;
    for p in c.parts.iter() {
        let Some(b) = simple_bucket(p) else { continue };
        let rank = |b: &Bucket| match b {
            Bucket::Id(_) => 4,
            Bucket::Class(_) => 3,
            Bucket::Tag(_) => 2,
            _ => 1,
        };
        let rules = key_rules(&b);
        if let (Bucket::Tag(_), Simple::Type { name_lower, .. }) = (&b, p)
            && name_lower.as_str().contains('-')
        {
            custom = Some((b, rules));
        }
        let better = match &best {
            None => true,
            Some(x) if rank(&b) != rank(x) => rank(&b) > rank(x),
            Some(_) => rules < best_rules,
        };
        if better {
            best = Some(b);
            best_rules = rules;
        }
    }
    if let (Some(Bucket::Class(_)), Some((tag, tag_rules))) = (&best, custom)
        && best_rules > SHARED_CLASS_RULES
        && tag_rules < best_rules
    {
        best = Some(tag);
    }
    if let Some(b) = best {
        out.push(b);
        return true;
    }
    // Sin clave propia: se usa la de cada alternativa de `:is()` o `&`, si todas tienen.
    if depth > 4 {
        return false;
    }
    for p in c.parts.iter() {
        let (Simple::Is(l) | Simple::Parent(Some(l))) = p else { continue };
        if l.0.is_empty() || l.0.len() > 16 {
            continue;
        }
        let start = out.len();
        if l.0.iter().all(|s| compound_buckets(&s.compounds[0], out, depth + 1, key_rules)) {
            return true;
        }
        out.truncate(start);
    }
    false
}

/// Descuenta de `left` las partes de `sel`, entrando en cada lista que nombra; `false` si no
/// caben. Para en cuanto se agotan.
fn fits_expanded(sel: &Selector, left: &mut usize) -> bool {
    let list = |l: &SelectorList, left: &mut usize| l.0.iter().all(|s| fits_expanded(s, left));
    sel.compounds.iter().flat_map(|c| c.parts.iter()).all(|p| {
        let Some(rest) = left.checked_sub(1) else { return false };
        *left = rest;
        match p {
            Simple::Is(l) | Simple::Where(l) | Simple::Not(l) | Simple::Parent(Some(l)) | Simple::Host(Some(l)) | Simple::HostContext(l) => list(l, left),
            Simple::Has(rel) => rel.iter().all(|r| fits_expanded(&r.selector, left)),
            Simple::Nth(n) => n.of.as_ref().is_none_or(|l| list(l, left)),
            _ => true,
        }
    })
}

/// Contexto de analisis de selectores.
pub struct SelectorParser<'a> {
    /// Selectores de la regla que contiene a esta, para resolver `&`.
    pub parent: Option<&'a SelectorList>,
    /// La regla esta anidada: admite selectores relativos y asume `&` si falta.
    pub nested: bool,
    /// Prefijos declarados con `@namespace` y sus URI; el de prefijo vacio es el predeterminado.
    pub namespaces: &'a [(Box<str>, Box<str>)],
    parts: usize,
    /// Anidamiento dentro de pseudoclases funcionales (ahi no valen `::slotted` ni `::part`).
    depth: u32,
    shadow_tail: Option<(Combinator, Vec<Simple>)>,
    /// El argumento del `::cue()` que acaba de leerse.
    cue_arg: Option<Rc<[Box<[Simple]>]>>,
    transition_arg: Option<Box<TransitionArg>>,
    /// Leyendo el argumento de `::cue()`.
    in_cue: bool,
    /// Para `@supports selector()`: sin listas tolerantes ni nombres de otros navegadores.
    strict: bool,
    /// Selector de dentro de `@scope`: relativo a la raiz del alcance si no la nombra.
    pub scoped: bool,
    /// Veces que se ha nombrado la raiz del alcance (`:scope` o `&`).
    scope_refs: u32,
}

impl<'a> SelectorParser<'a> {
    pub fn new(parent: Option<&'a SelectorList>, nested: bool) -> Self {
        Self {
            parent,
            nested,
            namespaces: &[],
            parts: 0,
            depth: 0,
            shadow_tail: None,
            cue_arg: None,
            transition_arg: None,
            in_cue: false,
            strict: false,
            scoped: false,
            scope_refs: 0,
        }
    }

    /// Lista de selectores; un solo selector invalido invalida la lista entera.
    pub fn parse_list(&mut self, p: &mut Parser) -> Option<SelectorList> {
        let list = p.comma_list(|p| {
            // El limite de partes es por selector complejo, con todo lo que anide.
            self.parts = 0;
            self.complex(p, self.nested)
        })?;
        p.finish()?;
        // `&` comparte la lista del padre en vez de copiarla: el limite al leer no la ve, y lo que
        // cuesta recorrer el selector se multiplica con cada nivel de anidamiento.
        if self.parent.is_some() && !list.iter().all(|s| fits_expanded(s, &mut { MAX_SELECTOR_PARTS })) {
            return None;
        }
        Some(SelectorList(list.into()))
    }

    /// `selector()` de `@supports`: un solo selector complejo, sin nada que se descarte en
    /// silencio y que aqui tenga el efecto que describe.
    pub fn supports(p: &mut Parser) -> bool {
        let mut parser = SelectorParser::new(None, false);
        parser.strict = true;
        let Some(selector) = parser.complex(p, false) else { return false };
        p.skip_ws();
        p.at_end() && has_effect(&selector)
    }

    /// Lista tolerante (`:is()`, `:where()`): descarta los selectores invalidos.
    fn forgiving_list(&mut self, p: &mut Parser) -> Option<SelectorList> {
        if self.strict {
            let list = p.comma_list(|p| self.complex(p, false))?;
            return Some(SelectorList(list.into()));
        }
        let mut list = Vec::new();
        while !p.at_end() {
            let mut item = p.until(|t| *t == Token::Comma);
            if let Some(s) = self.complex(&mut item, false).filter(|_| item.at_end()) {
                list.push(s);
            }
            p.comma();
        }
        Some(SelectorList(list.into()))
    }

    fn combinator(p: &mut Parser) -> Option<Combinator> {
        let space = p.peek_raw() == Some(&Token::Whitespace);
        let c = match p.peek()? {
            Token::Delim('>') => Combinator::Child,
            Token::Delim('+') => Combinator::NextSibling,
            Token::Delim('~') => Combinator::LaterSibling,
            Token::Comma => return None,
            _ => return space.then_some(Combinator::Descendant),
        };
        p.next();
        Some(c)
    }

    /// Selector complejo. Con `relative`, puede empezar por un combinador y se le antepone `&`.
    fn complex(&mut self, p: &mut Parser, relative: bool) -> Option<Selector> {
        // Se construye de izquierda a derecha y se invierte al final.
        let mut compounds: Vec<Compound> = Vec::new();
        let mut pseudo = None;
        let mut has_parent_ref = false;
        let refs_before = self.scope_refs;
        let lead = if relative {
            p.skip_ws();
            match p.peek() {
                Some(Token::Delim('>' | '+' | '~')) => Self::combinator(p),
                _ => None,
            }
        } else {
            None
        };
        let mut pending = lead;
        loop {
            let (parts, pe, refs) = self.compound(p)?;
            has_parent_ref |= refs;
            // `combinator` se rellena despues: aqui guarda de momento el que lo precede.
            compounds.push(Compound { parts: parts.into(), combinator: pending.unwrap_or(Combinator::Descendant) });
            if let Some((comb, sub)) = self.shadow_tail.take() {
                compounds.push(Compound { parts: sub.into(), combinator: comb });
                pseudo = pe;
                if !p.at_end() && p.peek() != Some(&Token::Comma) {
                    return None;
                }
                break;
            }
            if pe.is_some() {
                pseudo = pe;
                if pe == Some(PseudoElement::Unknown) {
                    Self::states_of_unknown(p)?;
                }
                break;
            }
            match Self::combinator(p) {
                Some(c) if !p.at_end() && p.peek() != Some(&Token::Comma) => pending = Some(c),
                Some(Combinator::Descendant) | None => break,
                Some(_) => return None,
            }
        }
        // En `@scope` basta con nombrar la raiz en cualquier parte, tambien dentro de `:is()`.
        let referenced = if self.scoped { self.scope_refs != refs_before } else { has_parent_ref };
        if relative && (lead.is_some() || !referenced) {
            let parent = if self.scoped { Simple::Scoped } else { Simple::Parent(self.parent.cloned()) };
            let first = compounds.first_mut()?;
            first.combinator = lead.unwrap_or(Combinator::Descendant);
            compounds.insert(0, Compound { parts: Box::new([parent]), combinator: Combinator::Descendant });
        }
        Some(Selector::new(reverse(compounds), pseudo).with_cue(self.cue_arg.take()).with_transition(self.transition_arg.take()))
    }

    /// Los estados que Chrome admite tras una parte suya (`::-webkit-scrollbar-thumb:hover`). Las
    /// que aqui no existen no coinciden con nada, pero no deben anular el resto de la lista.
    fn states_of_unknown(p: &mut Parser) -> Option<()> {
        const STATES: [&str; 18] = [
            "active",
            "corner-present",
            "decrement",
            "disabled",
            "double-button",
            "enabled",
            "end",
            "focus",
            "focus-visible",
            "focus-within",
            "horizontal",
            "hover",
            "increment",
            "no-button",
            "single-button",
            "start",
            "vertical",
            "window-inactive",
        ];
        while p.peek_raw() == Some(&Token::Colon) {
            p.next_raw();
            let Some(Token::Ident(name)) = p.next_raw() else { return None };
            STATES.contains(&&*lower(name)).then_some(())?;
        }
        Some(())
    }

    /// Selector relativo de `:has()`.
    fn relative(&mut self, p: &mut Parser) -> Option<RelativeSelector> {
        p.skip_ws();
        let lead = match p.peek() {
            Some(Token::Delim('>' | '+' | '~')) => Self::combinator(p)?,
            _ => Combinator::Descendant,
        };
        let inner = self.complex(p, false)?;
        if inner.pseudo_element.is_some() {
            return None;
        }
        let mut compounds = inner.compounds.into_vec();
        compounds.last_mut()?.combinator = lead;
        compounds.push(Compound { parts: Box::new([Simple::HasAnchor]), combinator: Combinator::Descendant });
        let mut selector = Selector::new(compounds, None);
        selector.specificity = inner.specificity;
        Some(RelativeSelector { selector, combinator: lead })
    }

    fn count(&mut self) -> Option<()> {
        self.parts += 1;
        (self.parts <= MAX_SELECTOR_PARTS).then_some(())
    }

    fn namespace(&self, prefix: &str) -> Option<&'a str> {
        self.namespaces.iter().find(|n| &*n.0 == prefix).map(|n| &*n.1)
    }

    /// El interior de unos corchetes.
    fn attribute(&self, p: &mut Parser) -> Option<AttrSelector> {
        p.skip_ws();
        let mut namespace = AttrNamespace::None;
        if p.delim('*') {
            p.delim('|').then_some(())?;
            namespace = AttrNamespace::Any;
        } else {
            let mut q = p.clone();
            if q.delim('|') && q.peek_ident().is_some() {
                *p = q;
            } else {
                // `p|a`, que no es el `a|=` de una comparacion.
                let mut q = p.clone();
                if let Some(prefix) = q.ident()
                    && q.next_raw() == Some(&Token::Delim('|'))
                    && matches!(q.peek_raw(), Some(Token::Ident(_)))
                {
                    let url = self.namespace(prefix)?;
                    if !url.is_empty() {
                        namespace = AttrNamespace::Named { prefix: prefix.into(), url: Atom::new(url) };
                    }
                    *p = q;
                }
            }
        }
        let name = p.ident()?;
        let (name, name_lower) = (Atom::new(name), Atom::new(&lower(name)));
        if p.at_end() {
            return Some(AttrSelector { name, name_lower, op: AttrOp::Exists, value: "".into(), ignore_case: None, namespace });
        }
        let op = match p.next()? {
            Token::Delim('=') => AttrOp::Equals,
            Token::Delim(c) => {
                let op = match c {
                    '~' => AttrOp::Includes,
                    '|' => AttrOp::DashMatch,
                    '^' => AttrOp::Prefix,
                    '$' => AttrOp::Suffix,
                    '*' => AttrOp::Substring,
                    _ => return None,
                };
                (p.next_raw() == Some(&Token::Delim('='))).then_some(op)?
            }
            _ => return None,
        };
        let value: Box<str> = match p.next()? {
            Token::Ident(s) | Token::Str(s) => (&**s).into(),
            _ => return None,
        };
        let ignore_case = match p.ident().map(lower).as_deref() {
            Some("i") => Some(true),
            Some("s") => Some(false),
            Some(_) => return None,
            None => None,
        };
        p.finish()?;
        Some(AttrSelector { name, name_lower, op, value, ignore_case, namespace })
    }

    /// Selector de tipo o universal, con prefijo de espacio de nombres opcional.
    fn type_selector(&mut self, p: &mut Parser, parts: &mut Vec<Simple>) -> Option<bool> {
        let bar = |p: &mut Parser| {
            let mut q = p.clone();
            (q.next_raw() == Some(&Token::Delim('|')) && matches!(q.peek_raw(), Some(Token::Ident(_) | Token::Delim('*')))).then(|| *p = q).is_some()
        };
        let name = |parts: &mut Vec<Simple>, t: &Token| match t {
            Token::Ident(n) => {
                parts.push(Simple::Type { name: Atom::new(n), name_lower: Atom::new(&lower(n)) });
            }
            _ => parts.push(Simple::Universal),
        };
        // El prefijo escrito: `Some(None)` en `|e`.
        let prefix = match p.peek_raw() {
            Some(Token::Delim('|')) if bar(p) => Some(None),
            Some(first @ (Token::Ident(_) | Token::Delim('*'))) => {
                p.next_raw();
                if bar(p) {
                    Some(Some(first))
                } else {
                    name(parts, first);
                    None
                }
            }
            _ => return Some(false),
        };
        let default = self.namespace("");
        // Un predeterminado que no es de HTML, SVG ni MathML deja fuera a esos tres.
        let by_default = default.map(|url| Simple::DefaultNamespace(namespace_of(url).unwrap_or(Namespace::Other)));
        match prefix {
            // Sin prefijo vale el predeterminado.
            None => {
                if let Some(d) = by_default {
                    parts.insert(parts.len() - 1, d);
                }
            }
            Some(prefix) => {
                match prefix {
                    None => parts.extend([Simple::Prefix("".into()), Simple::Namespace(None)]),
                    // `*|` admite cualquiera; sin predeterminado no dice nada.
                    Some(Token::Ident(p)) => {
                        let url = self.namespace(p)?;
                        match by_default {
                            Some(d) if default == Some(url) => parts.push(d),
                            _ => parts.extend([Simple::Prefix((&**p).into()), Simple::Namespace(namespace_of(url))]),
                        }
                    }
                    Some(_) if default.is_some() => parts.push(Simple::Prefix("*".into())),
                    Some(_) => {}
                }
                name(parts, p.next_raw()?);
            }
        }
        self.count()?;
        Some(true)
    }

    /// Devuelve las partes, el pseudoelemento que cierra el selector y si aparece `&`.
    /// `::slotted()` y `::part()` dejan su compuesto en `self.shadow_tail`.
    fn compound(&mut self, p: &mut Parser) -> Option<(Vec<Simple>, Option<PseudoElement>, bool)> {
        p.skip_ws();
        let mut parts = Vec::new();
        let mut refs = false;
        let mut any = self.type_selector(p, &mut parts)?;
        self.shadow_tail = None;
        loop {
            match p.peek_raw() {
                Some(Token::Hash { value, id: true }) => parts.push(Simple::Id((&**value).into())),
                Some(Token::Delim('.')) => {
                    p.next_raw();
                    let Some(Token::Ident(c)) = p.peek_raw() else { return None };
                    parts.push(Simple::Class((&**c).into()));
                }
                Some(Token::Delim('&')) => {
                    refs = true;
                    self.scope_refs += 1;
                    parts.push(Simple::Parent(self.parent.cloned()));
                }
                Some(Token::SquareOpen) => {
                    p.next_raw();
                    let mut inner = p.nested();
                    parts.push(Simple::Attr(self.attribute(&mut inner)?.into()));
                    self.count()?;
                    any = true;
                    continue;
                }
                Some(Token::Colon) => {
                    p.next_raw();
                    let double = p.peek_raw() == Some(&Token::Colon);
                    if double {
                        p.next_raw();
                    }
                    let next = p.next_raw()?;
                    match next {
                        Token::Ident(name) if !double && lower(name) == "host" => parts.push(Simple::Host(None)),
                        Token::Ident(name) => {
                            let time = |c: &PseudoClass| matches!(c, PseudoClass::Past | PseudoClass::Future);
                            let class = PseudoClass::from_name(&lower(name)).filter(|c| !double && (self.in_cue || !time(c)));
                            if let Some(c) = class {
                                self.scope_refs += u32::from(c == PseudoClass::Scope);
                                parts.push(Simple::Pseudo(c));
                            } else {
                                let legacy = matches!(&*lower(name), "before" | "after" | "first-line" | "first-letter");
                                if !double && !legacy {
                                    return None;
                                }
                                let pe = PseudoElement::from_name(name)?;
                                self.count()?;
                                return Some((parts, Some(pe), refs));
                            }
                        }
                        Token::Function(name) if !double => {
                            let mut inner = p.nested();
                            parts.push(self.functional(&lower(name), &mut inner)?);
                        }
                        Token::Function(name) if double && self.depth == 0 && PseudoElement::transition(&lower(name)).is_some() => {
                            let pe = PseudoElement::transition(&lower(name));
                            let mut inner = p.nested();
                            let mut arg = TransitionArg::parse(&mut inner)?;
                            while p.peek_raw() == Some(&Token::Colon) {
                                p.next_raw();
                                let Some(Token::Ident(n)) = p.next_raw() else { return None };
                                if lower(n) != "only-child" {
                                    return None;
                                }
                                arg.only_child = true;
                            }
                            self.transition_arg = Some(Box::new(arg));
                            self.count()?;
                            return Some((parts, pe, refs));
                        }
                        Token::Function(name) if double && self.depth == 0 && lower(name) == "cue" => {
                            let mut inner = p.nested();
                            self.depth += 1;
                            self.in_cue = true;
                            let list = inner.comma_list(|p| {
                                p.skip_ws();
                                let (sub, pe, _) = self.compound(p)?;
                                (pe.is_none() && self.shadow_tail.is_none()).then(|| sub.into_boxed_slice())
                            });
                            self.in_cue = false;
                            self.depth -= 1;
                            let list = list?;
                            inner.finish()?;
                            self.cue_arg = Some(list.into());
                            self.count()?;
                            return Some((parts, Some(PseudoElement::Cue), refs));
                        }
                        Token::Function(name) if double && self.depth == 0 && lower(name) == "highlight" => {
                            let mut inner = p.nested();
                            inner.skip_ws();
                            let highlight = Simple::Class(inner.ident()?.into());
                            inner.skip_ws();
                            inner.finish()?;
                            self.cue_arg = Some(vec![vec![highlight].into_boxed_slice()].into());
                            self.count()?;
                            return Some((parts, Some(PseudoElement::Highlight), refs));
                        }
                        Token::Function(name) if double && self.depth == 0 => {
                            let name = lower(name);
                            let mut inner = p.nested();
                            let tail = match &*name {
                                "slotted" => {
                                    self.depth += 1;
                                    let r = self.compound(&mut inner);
                                    self.depth -= 1;
                                    let (sub, pe, _) = r?;
                                    if pe.is_some() || self.shadow_tail.is_some() {
                                        return None;
                                    }
                                    inner.finish()?;
                                    (Combinator::Slot, sub)
                                }
                                "part" => {
                                    let mut names = Vec::new();
                                    while let Some(n) = inner.ident() {
                                        names.push(Box::<str>::from(n));
                                    }
                                    inner.finish()?;
                                    if names.is_empty() {
                                        return None;
                                    }
                                    (Combinator::Part, vec![Simple::Part(names.into())])
                                }
                                _ => return None,
                            };
                            self.count()?;
                            let (comb, mut sub) = tail;
                            // Tras `::part()` se admiten pseudoclases (tambien `:state()`); tras ambos, un pseudoelemento.
                            let mut pe = None;
                            while p.peek_raw() == Some(&Token::Colon) {
                                p.next_raw();
                                let dbl = p.peek_raw() == Some(&Token::Colon);
                                if dbl {
                                    p.next_raw();
                                }
                                let n = match p.next_raw() {
                                    Some(Token::Ident(n)) => n,
                                    Some(Token::Function(f)) if !dbl && comb == Combinator::Part && lower(f) == "state" => {
                                        sub.push(self.functional("state", &mut p.nested())?);
                                        continue;
                                    }
                                    _ => return None,
                                };
                                match PseudoClass::from_name(&lower(n)).filter(|_| !dbl && comb == Combinator::Part) {
                                    Some(c) => sub.push(Simple::Pseudo(c)),
                                    None => {
                                        pe = Some(PseudoElement::from_name(n)?);
                                        break;
                                    }
                                }
                            }
                            self.shadow_tail = Some((comb, sub));
                            return Some((parts, pe, refs));
                        }
                        _ => return None,
                    }
                    self.count()?;
                    any = true;
                    continue;
                }
                _ => break,
            }
            p.next_raw();
            self.count()?;
            any = true;
        }
        any.then_some((parts, None, refs))
    }

    fn functional(&mut self, name: &str, p: &mut Parser) -> Option<Simple> {
        self.depth += 1;
        let r = self.functional_inner(name, p);
        self.depth -= 1;
        r
    }

    fn functional_inner(&mut self, name: &str, p: &mut Parser) -> Option<Simple> {
        let simple = match name {
            "host" | "host-context" => {
                let (parts, pe, _) = self.compound(p)?;
                if pe.is_some() || self.shadow_tail.is_some() {
                    return None;
                }
                let sel = Selector::new(vec![Compound { parts: parts.into(), combinator: Combinator::Descendant }], None);
                let list = SelectorList(Rc::from(vec![sel]));
                if name == "host" { Simple::Host(Some(list)) } else { Simple::HostContext(list) }
            }
            "matches" if self.strict => return None,
            "is" | "matches" | "-webkit-any" => Simple::Is(self.forgiving_list(p)?),
            "where" => Simple::Where(self.forgiving_list(p)?),
            "not" => {
                let list = p.comma_list(|p| self.complex(p, false))?;
                Simple::Not(SelectorList(list.into()))
            }
            "has" => Simple::Has(p.comma_list(|p| self.relative(p))?.into()),
            "lang" => {
                let langs = p.comma_list(|p| match p.next()? {
                    Token::Ident(s) | Token::Str(s) => Some(s.to_ascii_lowercase().into()),
                    _ => None,
                })?;
                Simple::Lang(langs.into())
            }
            "dir" => match &*lower(p.ident()?) {
                "ltr" => Simple::Dir(false),
                "rtl" => Simple::Dir(true),
                _ => return None,
            },
            "state" => Simple::State(p.ident()?.into()),
            "active-view-transition-type" => Simple::ActiveViewTransitionType(p.comma_list(|p| p.ident().map(Into::into))?.into()),
            "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                let kind = match name {
                    "nth-child" => NthKind::Child,
                    "nth-last-child" => NthKind::LastChild,
                    "nth-of-type" => NthKind::OfType,
                    _ => NthKind::LastOfType,
                };
                let mut formula = p.until(|t| matches!(t, Token::Ident(i) if i.eq_ignore_ascii_case("of")));
                let (a, b) = an_plus_b(&mut formula)?;
                let of = if p.keyword("of") {
                    if matches!(kind, NthKind::OfType | NthKind::LastOfType) {
                        return None;
                    }
                    let list = p.comma_list(|p| self.complex(p, false))?;
                    Some(SelectorList(list.into()))
                } else {
                    None
                };
                Simple::Nth(Nth { kind, a, b, of }.into())
            }
            _ => return None,
        };
        p.finish()?;
        Some(simple)
    }
}

/// Que nada de `selector` se quede sin hacer lo que dice: los pseudoelementos que no se componen
/// ni se pintan y los estados que nunca se marcan no cuentan como soportados.
fn has_effect(selector: &Selector) -> bool {
    use PseudoElement as E;
    let element = matches!(selector.pseudo_element, None | Some(E::Before | E::After | E::Marker | E::Placeholder | E::Selection | E::Cue | E::Highlight))
        || selector.pseudo_element.is_some_and(E::of_transition);
    // De un trozo de subtitulo se miran su etiqueta, sus clases, su identificador, sus atributos y
    // si ya se ha dicho (`:past`, `:future`).
    let cue = selector.cue.iter().filter(|_| selector.pseudo_element == Some(E::Cue)).flat_map(|l| l.iter()).flat_map(|c| c.iter());
    let time = Simple::Pseudo(PseudoClass::Past);
    let cue = cue.into_iter().all(|s| {
        matches!(s, Simple::Universal | Simple::Type { .. } | Simple::Class(_) | Simple::Id(_) | Simple::Attr(_))
            || *s == time
            || *s == Simple::Pseudo(PseudoClass::Future)
    });
    let plain = |l: &SelectorList| l.0.iter().all(|s| s.pseudo_element.is_none() && has_effect(s));
    element
        && cue
        && selector.compounds.iter().flat_map(|c| c.parts.iter()).all(|part| match part {
            Simple::Pseudo(p) => !matches!(p, PseudoClass::Playing | PseudoClass::Paused),
            Simple::Is(l) | Simple::Where(l) | Simple::Not(l) | Simple::HostContext(l) | Simple::Host(Some(l)) => plain(l),
            Simple::Has(relative) => relative.iter().all(|r| has_effect(&r.selector)),
            Simple::Nth(n) => n.of.as_ref().is_none_or(plain),
            _ => true,
        })
}

fn reverse(mut compounds: Vec<Compound>) -> Vec<Compound> {
    // Cada compuesto guardaba el combinador que lo precede; al invertir, ese combinador pasa
    // a ser la relacion del compuesto de su derecha con el.
    compounds.reverse();
    for i in 0..compounds.len() {
        compounds[i].combinator = if i + 1 < compounds.len() {
            // El combinador que precedia al compuesto i (visto de izquierda a derecha).
            compounds[i].combinator
        } else {
            Combinator::Descendant
        };
    }
    compounds
}

/// El espacio de nombres del DOM de un URI, si es de los que distingue.
fn namespace_of(url: &str) -> Option<Namespace> {
    match url {
        "http://www.w3.org/1999/xhtml" => Some(Namespace::Html),
        "http://www.w3.org/2000/svg" => Some(Namespace::Svg),
        "http://www.w3.org/1998/Math/MathML" => Some(Namespace::MathMl),
        _ => None,
    }
}

/// Atributos cuyo valor no distingue mayusculas en documentos HTML.
pub(crate) fn is_case_insensitive_attr(name: &str) -> bool {
    const NAMES: [&str; 46] = [
        "accept",
        "accept-charset",
        "align",
        "alink",
        "axis",
        "bgcolor",
        "charset",
        "checked",
        "clear",
        "codetype",
        "color",
        "compact",
        "declare",
        "defer",
        "dir",
        "direction",
        "disabled",
        "enctype",
        "face",
        "frame",
        "hreflang",
        "http-equiv",
        "lang",
        "language",
        "link",
        "media",
        "method",
        "multiple",
        "nohref",
        "noresize",
        "noshade",
        "nowrap",
        "readonly",
        "rel",
        "rev",
        "rules",
        "scope",
        "scrolling",
        "selected",
        "shape",
        "target",
        "text",
        "type",
        "valign",
        "valuetype",
        "vlink",
    ];
    NAMES.binary_search(&name).is_ok()
}

/// Microsintaxis `An+B`.
fn an_plus_b(p: &mut Parser) -> Option<(i32, i32)> {
    let text: String = {
        let r = p.rest();
        p.exhaust();
        r.chars().filter(|c| !c.is_ascii_whitespace()).collect::<String>().to_ascii_lowercase()
    };
    // Los espacios solo se admiten alrededor del signo que separa los terminos.
    match text.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let int = |s: &str| -> Option<i32> {
        let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(s.parse::<i64>().map_or(i32::MAX, |v| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32))
    };
    let Some((a, b)) = text.split_once('n') else { return Some((0, int(&text)?)) };
    let a = match a {
        "" | "+" => 1,
        "-" => -1,
        a => int(a)?,
    };
    let b = if b.is_empty() {
        0
    } else {
        b.starts_with(['+', '-']).then_some(())?;
        int(b)?
    };
    Some((a, b))
}

/// Interpreta una lista de selectores suelta, como la de `querySelector`.
pub fn parse_selector_list(text: &str) -> Option<SelectorList> {
    let src = crate::token::preprocess(text);
    let toks = crate::token::tokenize(&src);
    let mut p = Parser::new(&src, &toks);
    SelectorParser::new(None, false).parse_list(&mut p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token::{preprocess, tokenize};

    fn parse(text: &str, parent: Option<&SelectorList>) -> Option<SelectorList> {
        let src = preprocess(text);
        let toks = tokenize(&src);
        SelectorParser::new(parent, parent.is_some()).parse_list(&mut Parser::new(&src, &toks))
    }

    #[test]
    fn nesting_cannot_multiply_a_selector_without_bound() {
        // Cada `&` arrastra la lista entera del padre: aqui cada nivel cuadruplica el recorrido.
        let mut list = parse(".a", None).unwrap();
        let mut accepted = 0;
        while let Some(next) = parse("& > &, & &", Some(&list)) {
            list = next;
            accepted += 1;
            assert!(accepted < 12, "sin tope al anidar");
        }
        assert!(accepted >= 4, "solo {accepted} niveles");
        // El anidamiento normal no se ve afectado.
        let mut list = parse(".card, .panel", None).unwrap();
        for _ in 0..8 {
            list = parse("& > li:hover, .x &", Some(&list)).map(|_| list.clone()).unwrap();
            list = parse("& .item", Some(&list)).unwrap();
        }
    }
}
