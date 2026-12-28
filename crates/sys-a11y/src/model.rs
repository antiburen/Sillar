//! Lo que se contesta de cada elemento, sin nada del sistema: navegacion, propiedades y patrones
//! sobre una foto del arbol.

use std::collections::HashSet;
use std::sync::Arc;

use sillar_a11y::{Content, DocKey, IntKey, Invalid, Live, Node, NodeId, NodeRef, Role, States, StrKey, TabTree};

use crate::identity::{PROGRAM_NAME, WEB_FRAMEWORK_ID};
use crate::ids::*;

/// El arbol en un momento dado; no cambia.
#[derive(Default)]
pub struct Snapshot {
    pub tree: TabTree,
    /// Los documentos que son paginas; el resto es interfaz del programa.
    pub web: Arc<HashSet<DocKey>>,
    pub focus: Option<NodeRef>,
}

/// Lo que UI Automation tiene delante: la ventana (sintetica) o un nodo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    Window,
    Node(NodeRef),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Parent,
    NextSibling,
    PreviousSibling,
    FirstChild,
    LastChild,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Empty,
    Bool(bool),
    I4(i32),
    Str(String),
}

fn text(s: &str) -> Value {
    if s.is_empty() { Value::Empty } else { Value::Str(s.into()) }
}

fn number(n: Option<u32>) -> Value {
    n.and_then(|n| i32::try_from(n).ok()).map_or(Value::Empty, Value::I4)
}

/// Un caracter de un secreto.
const BULLET: char = '\u{2022}';

impl Snapshot {
    pub fn exists(&self, element: Element) -> bool {
        match element {
            Element::Window => true,
            Element::Node(r) => self.tree.node(r).is_some(),
        }
    }

    /// El elemento con el foco.
    pub fn focused(&self) -> Option<Element> {
        self.focus.filter(|&r| self.tree.node(r).is_some()).map(Element::Node)
    }

    pub fn navigate(&self, from: Element, direction: Direction) -> Option<Element> {
        let tree = &self.tree;
        let r = match from {
            Element::Window => {
                return match direction {
                    Direction::FirstChild | Direction::LastChild => tree.main_root().map(Element::Node),
                    _ => None,
                };
            }
            Element::Node(r) => r,
        };
        match direction {
            Direction::Parent => match tree.parent(r) {
                Some(p) => Some(Element::Node(p)),
                // Un documento sin coser no cuelga de nada.
                None => (tree.main_root() == Some(r)).then_some(Element::Window),
            },
            Direction::NextSibling => tree.next_sibling(r).map(Element::Node),
            Direction::PreviousSibling => tree.prev_sibling(r).map(Element::Node),
            Direction::FirstChild => tree.child(r, 0).map(Element::Node),
            Direction::LastChild => tree.child(r, tree.child_count(r).checked_sub(1)?).map(Element::Node),
        }
    }

    pub fn is_web(&self, r: NodeRef) -> bool {
        self.web.contains(&r.doc)
    }

    fn control_type(&self, r: NodeRef, node: &Node) -> i32 {
        use Role::*;
        match node.role() {
            Document if self.is_web(r) => DOCUMENT,
            Document | Application | TabPanel | Dialog | AlertDialog | Iframe | Embed | Object => PANE,
            Text | Caption | Code | Heading | Deletion | Insertion | Emphasis | Strong | Mark | Subscript | Superscript | Term | Time | Abbr | Label
            | Legend => TEXT,
            Button | Switch | Summary | ColorInput | FileInput => BUTTON,
            Checkbox => CHECKBOX,
            Radio => RADIO_BUTTON,
            Combobox => COMBOBOX,
            TextBox | SearchBox | PasswordInput | DateInput | DateTimeInput | MonthInput | TimeInput | WeekInput => EDIT,
            Link => HYPERLINK,
            Img | Canvas | GraphicsSymbol => IMAGE,
            List | ListBox | Feed | Directory | Log => LIST,
            ListItem | Option => LIST_ITEM,
            Menu => MENU,
            MenuBar => MENU_BAR,
            MenuItem | MenuItemCheckbox | MenuItemRadio => MENU_ITEM,
            ProgressBar | Meter => PROGRESS_BAR,
            ScrollBar => SCROLL_BAR,
            Slider => SLIDER,
            SpinButton => SPINNER,
            Status => STATUS_BAR,
            TabList => TAB,
            Tab => TAB_ITEM,
            Toolbar => TOOL_BAR,
            Tooltip => TOOL_TIP,
            Tree => TREE,
            TreeItem => TREE_ITEM,
            Grid | TreeGrid => DATA_GRID,
            Row | Cell | GridCell => DATA_ITEM,
            ColumnHeader | RowHeader => HEADER_ITEM,
            Table => TABLE,
            Separator => SEPARATOR,
            Alert | Article | Banner | Blockquote | Complementary | ContentInfo | Definition | Figure | Form | Generic | Group | Main | Marquee | Math
            | Navigation | None | Note | Paragraph | RadioGroup | Region | RowGroup | Search | SectionFooter | SectionHeader | Timer | GraphicsDocument
            | GraphicsObject | Audio | Video | Ruby => GROUP,
        }
    }

    pub fn has_toggle(&self, r: NodeRef) -> bool {
        self.tree.node(r).is_some_and(|n| {
            matches!(n.role(), Role::Checkbox | Role::Switch) || n.states().contains(States::CHECKABLE) || n.states().contains(States::PRESSABLE)
        })
    }

    pub fn has_invoke(&self, r: NodeRef) -> bool {
        use Role::*;
        !self.has_toggle(r)
            && self.tree.node(r).is_some_and(|n| {
                matches!(n.role(), Button | Link | MenuItem | Tab | Summary | Option | TreeItem | ColorInput | FileInput)
                    || n.states().contains(States::CLICKABLE)
            })
    }

    pub fn has_value(&self, r: NodeRef) -> bool {
        use Role::*;
        self.tree.node(r).is_some_and(|n| {
            let held = match &n.data().content {
                Content::Element { value, range, .. } => value.is_some() || range.as_ref().is_some_and(|r| r.now.is_some()),
                Content::Secret { .. } => true,
                Content::Text(_) => return false,
            };
            held || matches!(
                n.role(),
                TextBox | SearchBox | Combobox | SpinButton | Slider | ColorInput | DateInput | DateTimeInput | MonthInput | TimeInput | WeekInput
            ) || matches!(n.role(), Link | Document) && n.data().get_str(StrKey::Url).is_some()
        })
    }

    /// Lo que vale un control. De un secreto, solo un punto por caracter.
    pub fn value(&self, r: NodeRef) -> String {
        let Some(n) = self.tree.node(r) else { return String::new() };
        match &n.data().content {
            Content::Secret { chars } => std::iter::repeat_n(BULLET, *chars as usize).collect(),
            Content::Element { value: Some(v), .. } => v.to_string(),
            Content::Element { range, .. } => match range.as_ref().and_then(|r| r.now) {
                Some(now) => now.to_string(),
                _ => n.data().get_str(StrKey::Url).filter(|_| matches!(n.role(), Role::Link | Role::Document)).unwrap_or_default().to_string(),
            },
            Content::Text(_) => String::new(),
        }
    }

    pub fn takes_focus(&self, r: NodeRef) -> bool {
        self.tree.node(r).is_some_and(|n| n.states().contains(States::FOCUSABLE) && !n.states().contains(States::DISABLED))
    }

    pub fn is_enabled(&self, r: NodeRef) -> bool {
        self.tree.node(r).is_some_and(|n| !n.states().contains(States::DISABLED))
    }

    /// Si no se le puede escribir un valor.
    pub fn is_read_only(&self, r: NodeRef) -> bool {
        use Role::*;
        self.tree.node(r).is_none_or(|n| {
            let states = n.states();
            let field = matches!(
                n.role(),
                TextBox | SearchBox | PasswordInput | SpinButton | Slider | ColorInput | DateInput | DateTimeInput | MonthInput | TimeInput | WeekInput
            ) || states.contains(States::EDITABLE) && !matches!(n.role(), Link | Document);
            !field || states.contains(States::READONLY) || states.contains(States::DISABLED)
        })
    }

    /// `ToggleState`: apagado, encendido o a medias.
    pub fn toggle_state(&self, r: NodeRef) -> i32 {
        let states = self.tree.node(r).map(Node::states).unwrap_or_default();
        if states.contains(States::MIXED) { 2 } else { i32::from(states.contains(States::CHECKED) || states.contains(States::PRESSED)) }
    }

    /// Lo que se sabe sin mirar la ventana: el foco del teclado y lo que queda fuera de la vista
    /// los pone quien contesta.
    pub fn property(&self, element: Element, id: i32) -> Value {
        let r = match element {
            // Lo demas de la ventana lo pone el proveedor del sistema.
            Element::Window => {
                return match id {
                    FRAMEWORK_ID => text(PROGRAM_NAME),
                    _ => Value::Empty,
                };
            }
            Element::Node(r) => r,
        };
        let Some(n) = self.tree.node(r) else { return Value::Empty };
        let (data, role, states) = (n.data(), n.role(), n.states());
        let str_of = |key| data.get_str(key).unwrap_or_default();
        match id {
            CONTROL_TYPE => Value::I4(self.control_type(r, n)),
            LOCALIZED_CONTROL_TYPE => text(str_of(StrKey::RoleDescription)),
            NAME => match &data.content {
                Content::Text(t) => text(&t.text),
                _ => text(str_of(StrKey::Name)),
            },
            ACCELERATOR_KEY => text(str_of(StrKey::KeyShortcuts)),
            HELP_TEXT | FULL_DESCRIPTION => text(str_of(StrKey::Description)),
            IS_KEYBOARD_FOCUSABLE => Value::Bool(states.contains(States::FOCUSABLE)),
            IS_ENABLED => Value::Bool(!states.contains(States::DISABLED)),
            IS_CONTROL_ELEMENT | IS_CONTENT_ELEMENT => {
                let empty = role == Role::None || role == Role::Generic && data.get_str(StrKey::Name).is_none() && !states.contains(States::FOCUSABLE);
                Value::Bool(!empty)
            }
            IS_PASSWORD => Value::Bool(role == Role::PasswordInput || matches!(data.content, Content::Secret { .. })),
            FRAMEWORK_ID => text(if self.is_web(r) { WEB_FRAMEWORK_ID } else { PROGRAM_NAME }),
            IS_REQUIRED_FOR_FORM => Value::Bool(states.contains(States::REQUIRED)),
            IS_DATA_VALID_FOR_FORM => Value::Bool(states.invalid() == Invalid::No),
            VALUE_VALUE if self.has_value(r) => Value::Str(self.value(r)),
            TOGGLE_STATE if self.has_toggle(r) => Value::I4(self.toggle_state(r)),
            ARIA_ROLE if self.is_web(r) && !role.name().starts_with("html-") && !matches!(role, Role::Document | Role::Text) => text(role.name()),
            ARIA_PROPERTIES if self.is_web(r) => text(&aria_properties(n)),
            LIVE_SETTING => match states.live() {
                Live::Off => Value::Empty,
                Live::Polite => Value::I4(1),
                Live::Assertive => Value::I4(2),
            },
            POSITION_IN_SET => number(data.get_int(IntKey::PosInSet)),
            SIZE_OF_SET => number(data.get_int(IntKey::SetSize)),
            LEVEL => number(data.get_int(IntKey::Level)),
            HEADING_LEVEL if role == Role::Heading => {
                let level = data.get_int(IntKey::Level).unwrap_or(2).clamp(1, 9);
                Value::I4(HEADING_NONE + level as i32)
            }
            LANDMARK_TYPE => landmark(n).map_or(Value::Empty, |(kind, _)| Value::I4(kind)),
            LOCALIZED_LANDMARK_TYPE => landmark(n).map_or(Value::Empty, |(_, name)| text(name)),
            IS_DIALOG => Value::Bool(matches!(role, Role::Dialog | Role::AlertDialog)),
            _ => Value::Empty,
        }
    }

    /// El documento raiz de `doc`.
    pub fn root_of(&self, doc: DocKey) -> Option<NodeRef> {
        let r = NodeRef { doc, node: NodeId::ROOT };
        self.tree.node(r).map(|_| r)
    }
}

/// El tipo de hito y, si el sistema no tiene uno para el, el nombre de su rol.
fn landmark(n: &Node) -> Option<(i32, &'static str)> {
    let named = n.data().get_str(StrKey::Name).is_some();
    Some(match n.role() {
        Role::Main => (LANDMARK_MAIN, ""),
        Role::Navigation => (LANDMARK_NAVIGATION, ""),
        Role::Search => (LANDMARK_SEARCH, ""),
        Role::Form if named => (LANDMARK_FORM, ""),
        Role::Region if named => (LANDMARK_CUSTOM, "region"),
        Role::Banner => (LANDMARK_CUSTOM, "banner"),
        Role::Complementary => (LANDMARK_CUSTOM, "complementary"),
        Role::ContentInfo => (LANDMARK_CUSTOM, "contentinfo"),
        _ => return Option::None,
    })
}

/// `clave=valor;` como lo leen los lectores en una pagina, con `\` delante de `\`, `=` y `;`.
fn aria_properties(n: &Node) -> String {
    let (data, states) = (n.data(), n.states());
    let mut out = String::new();
    let mut push = |key: &str, value: &str| {
        if !value.is_empty() {
            out.push_str(key);
            out.push('=');
            for c in value.chars() {
                if matches!(c, '\\' | '=' | ';') {
                    out.push('\\');
                }
                out.push(c);
            }
            out.push(';');
        }
    };
    push("roledescription", data.get_str(StrKey::RoleDescription).unwrap_or_default());
    push("placeholder", data.get_str(StrKey::Placeholder).unwrap_or_default());
    push("current", states.current().name());
    push("haspopup", states.has_popup().name());
    push("sort", states.sort().name());
    push("autocomplete", states.autocomplete().name());
    push("invalid", states.invalid().name());
    push("live", states.live().name());
    for (key, name) in [(IntKey::Level, "level"), (IntKey::PosInSet, "posinset"), (IntKey::SetSize, "setsize")] {
        if let Some(v) = data.get_int(key) {
            push(name, &v.to_string());
        }
    }
    if states.contains(States::MULTILINE) {
        push("multiline", "true");
    }
    out
}
