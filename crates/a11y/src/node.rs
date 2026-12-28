//! Lo que se sabe de un nodo, sin su sitio en el arbol.
//!
//! Un campo secreto se dice con [`Content::Secret`], que solo guarda cuantos caracteres tiene: no
//! hay donde poner su valor, ni hijos con el texto, ni un numero.

use crate::limits::{MAX_COORDINATE, MAX_NODE_TEXT, MAX_RELATIONS, MAX_SECRET, MAX_STRING};
use crate::{Error, Role};

/// El numero de un nodo dentro de su documento; lo elige quien manda el arbol. Nunca es 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

impl NodeId {
    /// El documento.
    pub const ROOT: NodeId = NodeId(1);
}

/// Posicion y tamano. Relativo al antepasado mas cercano que desplaza ([`States::SCROLLS`]), sin
/// contar su desplazamiento, o a la vista del documento si no lo hay o el nodo es
/// [`States::FIXED`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect { x, y, width, height }
    }

    pub(crate) fn check(&self) -> Result<(), Error> {
        let pos = |v: f32| v.is_finite() && v.abs() <= MAX_COORDINATE;
        let size = |v: f32| (0.0..=MAX_COORDINATE).contains(&v);
        if pos(self.x) && pos(self.y) && size(self.width) && size(self.height) { Ok(()) } else { Err(Error::Number) }
    }
}

macro_rules! choice {
    ($(#[$doc:meta])* $name:ident, $get:ident, $set:ident, $shift:expr, $bits:expr, $zero:ident, $($variant:ident $text:literal,)+) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub enum $name {
            #[default]
            $zero,
            $($variant,)+
        }

        impl $name {
            const ALL: &[$name] = &[$name::$zero, $($name::$variant,)+];

            pub fn name(self) -> &'static str {
                match self {
                    $name::$zero => "",
                    $($name::$variant => $text,)+
                }
            }
        }

        impl States {
            pub fn $get(self) -> $name {
                $name::ALL.get((self.0 >> $shift) as usize & ((1 << $bits) - 1)).copied().unwrap_or_default()
            }

            #[must_use]
            pub fn $set(self, v: $name) -> States {
                let mask = ((1u64 << $bits) - 1) << $shift;
                States(self.0 & !mask | (v as u64) << $shift)
            }
        }
    };
}

/// Estados de un nodo: marcas de un bit y unos pocos campos con varios valores.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct States(u64);

macro_rules! flags {
    ($($(#[$doc:meta])* $flag:ident $bit:literal $name:literal,)*) => {
        impl States {
            $($(#[$doc])* pub const $flag: States = States(1 << $bit);)*
            const FLAGS: &[(States, &str)] = &[$((States::$flag, $name),)*];
            const FLAG_MASK: u64 = 0 $(| 1 << $bit)*;
        }
    };
}

flags! {
    FOCUSABLE 0 "focusable",
    DISABLED 1 "disabled",
    READONLY 2 "readonly",
    REQUIRED 3 "required",
    BUSY 4 "busy",
    MODAL 5 "modal",
    MULTILINE 6 "multiline",
    MULTISELECTABLE 7 "multiselectable",
    EDITABLE 8 "editable",
    SELECTABLE 9 "selectable",
    SELECTED 10 "selected",
    EXPANDABLE 11 "expandable",
    EXPANDED 12 "expanded",
    CHECKABLE 13 "checkable",
    CHECKED 14 "checked",
    MIXED 15 "mixed",
    PRESSABLE 16 "pressable",
    PRESSED 17 "pressed",
    VISITED 18 "visited",
    ATOMIC 19 "atomic",
    CLICKABLE 20 "clickable",
    /// Desplaza su contenido.
    SCROLLS 21 "scrolls",
    /// Su rectangulo es relativo a la vista del documento.
    FIXED 22 "fixed",
    /// Empieza y acaba linea en el texto aplanado.
    BLOCK 23 "block",
    HORIZONTAL 24 "horizontal",
    VERTICAL 25 "vertical",
}

choice!(HasPopup, has_popup, with_has_popup, 32, 3, No, Menu "menu", ListBox "listbox", Tree "tree", Grid "grid", Dialog "dialog",);
choice!(
    /// `aria-current`.
    Current, current, with_current, 35, 3, No, True "true", Page "page", Step "step", Location "location", Date "date", Time "time",
);
choice!(Live, live, with_live, 38, 2, Off, Polite "polite", Assertive "assertive",);
choice!(Sort, sort, with_sort, 40, 2, No, Ascending "ascending", Descending "descending", Other "other",);
choice!(Autocomplete, autocomplete, with_autocomplete, 42, 2, No, Inline "inline", List "list", Both "both",);
choice!(Invalid, invalid, with_invalid, 44, 2, No, True "true", Grammar "grammar", Spelling "spelling",);

/// Los bits de los campos de varios valores: 32 a 45.
const CHOICE_MASK: u64 = 0x3fff << 32;

impl States {
    pub fn bits(self) -> u64 {
        self.0
    }

    /// `None` si hay un bit sin significado o un campo con un valor que no existe.
    pub fn from_bits(v: u64) -> Option<States> {
        let s = States(v);
        let ok = v & !(States::FLAG_MASK | CHOICE_MASK) == 0
            && ((v >> 32) & 7) < HasPopup::ALL.len() as u64
            && ((v >> 35) & 7) < Current::ALL.len() as u64
            && ((v >> 38) & 3) < Live::ALL.len() as u64;
        ok.then_some(s)
    }

    pub fn contains(self, other: States) -> bool {
        self.0 & other.0 == other.0
    }

    #[must_use]
    pub fn without(self, other: States) -> States {
        States(self.0 & !other.0)
    }

    /// Las marcas y los campos puestos, como los escribe el volcado.
    pub(crate) fn words(self, out: &mut String) {
        for (flag, name) in States::FLAGS {
            if self.contains(*flag) {
                out.push(' ');
                out.push_str(name);
            }
        }
        let fields = [
            ("haspopup", self.has_popup().name()),
            ("current", self.current().name()),
            ("live", self.live().name()),
            ("sort", self.sort().name()),
            ("autocomplete", self.autocomplete().name()),
            ("invalid", self.invalid().name()),
        ];
        for (key, value) in fields {
            if !value.is_empty() {
                out.extend([" ", key, "=", value]);
            }
        }
    }
}

impl std::ops::BitOr for States {
    type Output = States;
    fn bitor(self, o: States) -> States {
        States(self.0 | o.0)
    }
}

impl std::ops::BitOrAssign for States {
    fn bitor_assign(&mut self, o: States) {
        self.0 |= o.0;
    }
}

impl std::fmt::Debug for States {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = String::new();
        self.words(&mut s);
        write!(f, "States({})", s.trim_start())
    }
}

macro_rules! keys {
    ($(#[$doc:meta])* $name:ident, $($variant:ident $text:literal,)+) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant,)+
        }

        impl $name {
            pub(crate) const ALL: &[$name] = &[$($name::$variant,)+];

            pub fn name(self) -> &'static str {
                match self {
                    $($name::$variant => $text,)+
                }
            }
        }
    };
}

keys!(
    /// Cadenas de un nodo. El valor no esta aqui: va en [`Content::Element`].
    StrKey,
    Name "name",
    Description "description",
    RoleDescription "roledescription",
    Url "url",
    Language "language",
    KeyShortcuts "keyshortcuts",
    Placeholder "placeholder",
);
keys!(
    IntKey,
    Level "level",
    PosInSet "posinset",
    SetSize "setsize",
    RowIndex "rowindex",
    ColumnIndex "colindex",
    RowSpan "rowspan",
    ColumnSpan "colspan",
    RowCount "rowcount",
    ColumnCount "colcount",
);
keys!(
    /// Relaciones con otros nodos del mismo documento. Un destino que no existe se ignora al leer.
    Relation,
    LabelledBy "labelledby",
    DescribedBy "describedby",
    Controls "controls",
    FlowTo "flowto",
    ErrorMessage "errormessage",
    Details "details",
    ActiveDescendant "activedescendant",
    // Las cabeceras de una celda, de fila y de columna.
    RowHeaders "rowheaders",
    ColumnHeaders "colheaders",
);

/// Una propiedad presente.
#[derive(Clone, Debug, PartialEq)]
pub enum Prop {
    Str(StrKey, Box<str>),
    Int(IntKey, u32),
    Related(Relation, Box<[NodeId]>),
}

impl Prop {
    /// Distinto para cada clave: las repetidas se rechazan.
    fn slot(&self) -> u32 {
        match self {
            Prop::Str(k, _) => *k as u32,
            Prop::Int(k, _) => 8 + *k as u32,
            Prop::Related(k, _) => 17 + *k as u32,
        }
    }
}

/// El rango de un control numerico.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Range {
    pub now: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Lo que cambia cada paso; `None` si no lo dice o vale cualquiera.
    pub step: Option<f64>,
}

/// El trozo de un nodo de texto que cae en una linea.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextLine {
    /// Bytes de `text`, en frontera de caracter.
    pub start: u32,
    pub end: u32,
    /// Empieza una linea (si no, sigue la de lo anterior).
    pub new_line: bool,
    pub rect: Rect,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextRun {
    pub text: Box<str>,
    /// En orden y sin solaparse.
    pub lines: Box<[TextLine]>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// Cualquier nodo que no sea texto ni secreto.
    Element {
        /// Lo que vale un control (o `aria-valuetext`).
        value: Option<Box<str>>,
        range: Option<Box<Range>>,
        /// `None`: conserva los que tiene (solo para un nodo que ya esta y no cambia de sitio).
        children: Option<Vec<NodeId>>,
    },
    /// Texto; el rol es [`Role::Text`].
    Text(TextRun),
    /// Un campo que no se puede leer: solo cuantos caracteres tiene.
    Secret { chars: u32 },
}

/// Un nodo tal como llega.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeData {
    pub role: Role,
    pub states: States,
    pub rect: Rect,
    pub props: Vec<Prop>,
    pub content: Content,
}

impl NodeData {
    /// Un elemento sin hijos.
    pub fn new(role: Role) -> NodeData {
        NodeData {
            role,
            states: States::default(),
            rect: Rect::default(),
            props: Vec::new(),
            content: Content::Element { value: None, range: None, children: Some(Vec::new()) },
        }
    }

    pub fn text(text: &str) -> NodeData {
        NodeData { content: Content::Text(TextRun { text: text.into(), lines: Box::default() }), ..NodeData::new(Role::Text) }
    }

    pub fn secret(role: Role, chars: u32) -> NodeData {
        NodeData { content: Content::Secret { chars }, ..NodeData::new(role) }
    }

    #[must_use]
    pub fn name(self, name: &str) -> NodeData {
        self.str(StrKey::Name, name)
    }

    #[must_use]
    pub fn str(mut self, key: StrKey, v: &str) -> NodeData {
        self.props.push(Prop::Str(key, v.into()));
        self
    }

    #[must_use]
    pub fn int(mut self, key: IntKey, v: u32) -> NodeData {
        self.props.push(Prop::Int(key, v));
        self
    }

    #[must_use]
    pub fn related(mut self, key: Relation, to: &[NodeId]) -> NodeData {
        self.props.push(Prop::Related(key, to.into()));
        self
    }

    #[must_use]
    pub fn state(mut self, states: States) -> NodeData {
        self.states |= states;
        self
    }

    #[must_use]
    pub fn at(mut self, rect: Rect) -> NodeData {
        self.rect = rect;
        self
    }

    /// Pone los hijos de un elemento; en texto y secretos no hace nada.
    #[must_use]
    pub fn children(mut self, ids: &[u32]) -> NodeData {
        if let Content::Element { children, .. } = &mut self.content {
            *children = Some(ids.iter().map(|&i| NodeId(i)).collect());
        }
        self
    }

    /// Pone el valor de un elemento; un campo secreto no tiene donde guardarlo.
    #[must_use]
    pub fn value(mut self, v: &str) -> NodeData {
        if let Content::Element { value, .. } = &mut self.content {
            *value = Some(v.into());
        }
        self
    }

    pub fn get_str(&self, key: StrKey) -> Option<&str> {
        self.props.iter().find_map(|p| match p {
            Prop::Str(k, v) if *k == key => Some(&**v),
            _ => None,
        })
    }

    pub fn get_int(&self, key: IntKey) -> Option<u32> {
        self.props.iter().find_map(|p| match p {
            Prop::Int(k, v) if *k == key => Some(*v),
            _ => None,
        })
    }

    /// Los destinos tal como llegaron, existan o no.
    pub fn get_related(&self, key: Relation) -> &[NodeId] {
        self.props
            .iter()
            .find_map(|p| match p {
                Prop::Related(k, v) if *k == key => Some(&**v),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// Bytes de texto que aporta al documento.
    pub(crate) fn text_bytes(&self) -> usize {
        match &self.content {
            Content::Text(t) => t.text.len(),
            Content::Secret { chars } => *chars as usize * BULLET.len_utf8(),
            Content::Element { .. } => 0,
        }
    }

    /// Lo que ocupa en el navegador, sin contar los hijos (aproximado; para los topes).
    pub fn cost(&self) -> usize {
        let mut n = NODE_COST + self.props.len() * size_of::<Prop>();
        for p in &self.props {
            n += match p {
                Prop::Str(_, s) => s.len(),
                Prop::Int(..) => 0,
                Prop::Related(_, v) => v.len() * 4,
            };
        }
        n + match &self.content {
            Content::Element { value, range, .. } => value.as_ref().map_or(0, |v| v.len()) + range.as_ref().map_or(0, |r| size_of_val(&**r)),
            Content::Text(t) => t.text.len() + t.lines.len() * size_of::<TextLine>(),
            Content::Secret { .. } => 0,
        }
    }

    /// Todo lo que se puede comprobar de un nodo por si solo.
    pub(crate) fn check(&self) -> Result<(), Error> {
        self.rect.check()?;
        let mut seen = 0u32;
        let mut relations = 0;
        for p in &self.props {
            let bit = 1 << p.slot();
            if seen & bit != 0 {
                return Err(Error::Duplicate);
            }
            seen |= bit;
            match p {
                Prop::Str(_, s) if s.len() > MAX_STRING => return Err(Error::TooLong),
                Prop::Related(_, v) => relations += v.len(),
                _ => {}
            }
        }
        if relations > MAX_RELATIONS {
            return Err(Error::TooLong);
        }
        // Un campo de contrasena solo puede decirse como secreto.
        if matches!(self.content, Content::Text(_)) != (self.role == Role::Text)
            || self.role == Role::PasswordInput && !matches!(self.content, Content::Secret { .. })
        {
            return Err(Error::Malformed);
        }
        match &self.content {
            Content::Element { value, range, children } => {
                if value.as_ref().is_some_and(|v| v.len() > MAX_STRING) || children.as_ref().is_some_and(|c| c.len() > crate::limits::MAX_NODES_PER_DOC) {
                    return Err(Error::TooLong);
                }
                if range.iter().flat_map(|r| [r.now, r.min, r.max, r.step]).flatten().any(|v| !v.is_finite()) {
                    return Err(Error::Number);
                }
            }
            Content::Text(t) => {
                if t.text.len() > MAX_NODE_TEXT || t.lines.len() > t.text.len() + 1 {
                    return Err(Error::TooLong);
                }
                let mut at = 0;
                for l in &t.lines {
                    let boundary = |i: u32| t.text.is_char_boundary(i as usize);
                    if l.start < at || l.end < l.start || !boundary(l.start) || !boundary(l.end) {
                        return Err(Error::Number);
                    }
                    at = l.end;
                    l.rect.check()?;
                }
            }
            Content::Secret { chars } => {
                if *chars > MAX_SECRET {
                    return Err(Error::TooLong);
                }
            }
        }
        Ok(())
    }
}

/// Lo que se lee por cada caracter de un secreto.
pub(crate) const BULLET: char = '\u{2022}';

/// El nodo en el arbol (con sus campos de enlace), lo que comparte con las fotos y su hueco en la tabla.
const NODE_COST: usize = size_of::<crate::doc::Node>() + size_of::<NodeData>() + 48;
