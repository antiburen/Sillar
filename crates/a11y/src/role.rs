//! Los roles: los concretos de WAI-ARIA (los de 1.2, mas `mark`, `sectionheader` y `sectionfooter`,
//! que HTML-AAM ya usa), los de Graphics ARIA para SVG y, con el nombre `html-*` de HTML-AAM, los
//! elementos de HTML que no tienen rol de ARIA.

macro_rules! roles {
    ($($variant:ident $name:literal,)*) => {
        /// El rol de un nodo.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub enum Role {
            $($variant,)*
        }

        impl Role {
            /// Todos, en el orden de su numero en los mensajes.
            pub const ALL: &[Role] = &[$(Role::$variant,)*];

            /// Su nombre en ARIA o el `html-*` de HTML-AAM.
            pub fn name(self) -> &'static str {
                match self {
                    $(Role::$variant => $name,)*
                }
            }
        }
    };
}

roles! {
    // Estructura propia del modelo.
    Document "document",
    Text "text",
    // WAI-ARIA.
    Alert "alert",
    AlertDialog "alertdialog",
    Application "application",
    Article "article",
    Banner "banner",
    Blockquote "blockquote",
    Button "button",
    Caption "caption",
    Cell "cell",
    Checkbox "checkbox",
    Code "code",
    ColumnHeader "columnheader",
    Combobox "combobox",
    Complementary "complementary",
    ContentInfo "contentinfo",
    Definition "definition",
    Deletion "deletion",
    Dialog "dialog",
    Directory "directory",
    Emphasis "emphasis",
    Feed "feed",
    Figure "figure",
    Form "form",
    Generic "generic",
    Grid "grid",
    GridCell "gridcell",
    Group "group",
    Heading "heading",
    Img "img",
    Insertion "insertion",
    Link "link",
    List "list",
    ListBox "listbox",
    ListItem "listitem",
    Log "log",
    Main "main",
    Mark "mark",
    Marquee "marquee",
    Math "math",
    Menu "menu",
    MenuBar "menubar",
    MenuItem "menuitem",
    MenuItemCheckbox "menuitemcheckbox",
    MenuItemRadio "menuitemradio",
    Meter "meter",
    Navigation "navigation",
    None "none",
    Note "note",
    Option "option",
    Paragraph "paragraph",
    ProgressBar "progressbar",
    Radio "radio",
    RadioGroup "radiogroup",
    Region "region",
    Row "row",
    RowGroup "rowgroup",
    RowHeader "rowheader",
    ScrollBar "scrollbar",
    Search "search",
    SearchBox "searchbox",
    SectionFooter "sectionfooter",
    SectionHeader "sectionheader",
    Separator "separator",
    Slider "slider",
    SpinButton "spinbutton",
    Status "status",
    Strong "strong",
    Subscript "subscript",
    Superscript "superscript",
    Switch "switch",
    Tab "tab",
    Table "table",
    TabList "tablist",
    TabPanel "tabpanel",
    Term "term",
    TextBox "textbox",
    Time "time",
    Timer "timer",
    Toolbar "toolbar",
    Tooltip "tooltip",
    Tree "tree",
    TreeGrid "treegrid",
    TreeItem "treeitem",
    // Graphics ARIA (SVG-AAM).
    GraphicsDocument "graphics-document",
    GraphicsObject "graphics-object",
    GraphicsSymbol "graphics-symbol",
    // HTML-AAM sin rol de ARIA.
    Abbr "html-abbr",
    Audio "html-audio",
    Canvas "html-canvas",
    ColorInput "html-input-color",
    DateInput "html-input-date",
    DateTimeInput "html-input-datetime-local",
    Embed "html-embed",
    FileInput "html-input-file",
    Iframe "html-iframe",
    Label "html-label",
    Legend "html-legend",
    MonthInput "html-input-month",
    Object "html-object",
    PasswordInput "html-input-password",
    Ruby "html-ruby",
    Summary "html-summary",
    TimeInput "html-input-time",
    Video "html-video",
    WeekInput "html-input-week",
}

impl Role {
    pub fn from_u8(v: u8) -> Option<Role> {
        Role::ALL.get(usize::from(v)).copied()
    }

    /// El rol de ARIA que escribe una pagina en `role` (una ficha, en minusculas o no), con sus
    /// sinonimos. No da los que solo pone el navegador.
    pub fn from_aria(token: &str) -> Option<Role> {
        if token.eq_ignore_ascii_case("presentation") {
            return Some(Role::None);
        }
        if token.eq_ignore_ascii_case("image") {
            return Some(Role::Img);
        }
        let authorable = Role::ALL.iter().copied().filter(|r| *r != Role::Text && (*r as u8) < Role::Abbr as u8);
        authorable.into_iter().find(|r| token.eq_ignore_ascii_case(r.name()))
    }

    /// Un nodo bajo el que se cose el documento de un marco.
    pub(crate) fn hosts_frame(self) -> bool {
        matches!(self, Role::Iframe | Role::Embed | Role::Object)
    }

    /// Un objeto que, sin hijos ni valor, ocupa un sitio en el texto.
    pub(crate) fn is_object(self) -> bool {
        use Role::*;
        matches!(
            self,
            Button
                | Checkbox
                | Combobox
                | Img
                | ListBox
                | Meter
                | ProgressBar
                | Radio
                | SearchBox
                | Slider
                | SpinButton
                | Switch
                | TextBox
                | GraphicsSymbol
                | Audio
                | Canvas
                | ColorInput
                | DateInput
                | DateTimeInput
                | Embed
                | FileInput
                | Iframe
                | MonthInput
                | Object
                | PasswordInput
                | TimeInput
                | Video
                | WeekInput
        )
    }
}
