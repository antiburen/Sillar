//! Como se presenta cada cosa de la interfaz: su rol, su nombre en el idioma del programa, su atajo
//! y sus estados, a partir de datos sencillos.

use sillar_a11y::{HasPopup, Role, States};
use sillar_strings as s;

use crate::Look;

/// Un boton sin texto.
#[derive(Clone, Copy, Debug)]
pub enum Control {
    NewTab,
    /// Si se puede.
    Back(bool),
    Forward(bool),
    Reload {
        loading: bool,
    },
    Home,
    Star {
        bookmarked: bool,
    },
    Popup,
    ThirdParty,
    Recording,
    Downloads,
    /// Si su menu esta abierto.
    AppMenu(bool),
    CloseTab,
    Sound {
        muted: bool,
    },
    Previous,
    Next,
    Close,
    ZoomIn,
    ZoomOut,
    FullScreen,
    Minimize,
    Maximize,
    Restore,
}

fn named(role: Role, name: &s::Text) -> Look {
    Look::new(role, name.get())
}

impl Look {
    pub fn control(c: Control) -> Look {
        use Control as C;
        let (name, keys) = match c {
            C::NewTab => (s::NEW_TAB, "Ctrl+T"),
            C::Back(_) => (s::BACK, "Alt+←"),
            C::Forward(_) => (s::FORWARD, "Alt+→"),
            C::Reload { loading } => (if loading { s::TIP_STOP } else { s::RELOAD }, "F5"),
            C::Home => (s::TIP_HOME, ""),
            C::Star { .. } => (s::BOOKMARK_THIS, "Ctrl+D"),
            C::Popup => (s::TIP_POPUP_BLOCKED, ""),
            C::ThirdParty => (s::THIRD_PARTY_COOKIES, ""),
            C::Recording => (s::A11Y_RECORDING, ""),
            C::Downloads => (s::DOWNLOADS, "Ctrl+J"),
            C::AppMenu(_) => (s::TIP_MENU, "Alt+F"),
            C::CloseTab => (s::TIP_CLOSE_TAB, ""),
            C::Sound { muted } => (if muted { s::UNMUTE_TAB } else { s::MUTE_TAB }, ""),
            C::Previous => (s::A11Y_PREVIOUS, ""),
            C::Next => (s::A11Y_NEXT, ""),
            C::Close => (s::CLOSE, ""),
            C::ZoomIn => (s::A11Y_ZOOM_IN, "Ctrl++"),
            C::ZoomOut => (s::A11Y_ZOOM_OUT, "Ctrl+-"),
            C::FullScreen => (s::A11Y_FULLSCREEN, "F11"),
            C::Minimize => (s::A11Y_MINIMIZE, ""),
            C::Maximize => (s::A11Y_MAXIMIZE, ""),
            C::Restore => (s::A11Y_RESTORE, ""),
        };
        let mut look = named(Role::Button, name);
        look.shortcut = s::shortcut(keys);
        match c {
            C::Back(can) | C::Forward(can) => look.when(!can, States::DISABLED),
            C::Reload { .. } => look.id(1),
            C::Star { bookmarked: true } => look.describe(s::BOOKMARK_ADDED.get()),
            C::AppMenu(open) => look.state(States::EXPANDABLE.with_has_popup(HasPopup::Menu)).when(open, States::EXPANDED),
            _ => look,
        }
    }

    #[must_use]
    pub fn describe(mut self, text: impl Into<String>) -> Look {
        self.description = text.into();
        self
    }

    pub fn button(name: impl Into<String>) -> Look {
        Look::new(Role::Button, name)
    }

    pub fn field(name: impl Into<String>, value: impl Into<String>) -> Look {
        Look::new(Role::TextBox, name).value(value).state(States::EDITABLE)
    }

    /// Campo de contrasena: solo cuantos caracteres tiene.
    pub fn password(name: impl Into<String>, chars: usize) -> Look {
        let mut look = Look::new(Role::PasswordInput, name).state(States::EDITABLE);
        look.secret = Some(chars.min(1 << 16) as u32);
        look
    }

    /// Casilla, interruptor, opcion unica o entrada de menu marcada.
    pub fn check(role: Role, name: impl Into<String>, on: bool) -> Look {
        Look::new(role, name).state(States::CHECKABLE).when(on, States::CHECKED)
    }

    fn selected(self, on: bool) -> Look {
        let look = self.state(States::SELECTABLE).when(on, States::SELECTED);
        // Sin patron de seleccion en el sistema, ademas se dice.
        if on { look.describe(s::A11Y_SELECTED.get()) } else { look }
    }

    pub fn option(name: impl Into<String>, on: bool) -> Look {
        Look::new(Role::Option, name).selected(on)
    }

    /// Una pestana; las zonas de su caja son sus botones.
    pub fn tab(title: String, index: usize, on: bool, pinned: bool, muted: bool, audible: bool) -> Look {
        let mut name = title;
        for (is, text) in [(pinned, s::A11Y_PINNED), (muted, s::A11Y_MUTED), (audible && !muted, s::A11Y_PLAYING)] {
            if is {
                name = format!("{name} - {}", text.get());
            }
        }
        let mut look = Look::new(Role::Tab, name).selected(on);
        (look.holds, look.order) = (true, index as u32);
        look
    }

    /// La barra de direcciones.
    pub fn address(value: String, engine: &str, expanded: bool) -> Look {
        let mut look = Look::field(s::A11Y_ADDRESS.get(), value).describe(s::omnibox_placeholder(engine)).id(1);
        look.shortcut = s::shortcut("Ctrl+L");
        look.state(States::EXPANDABLE).when(expanded, States::EXPANDED)
    }

    pub fn tabs() -> Look {
        named(Role::TabList, s::A11Y_TABS)
    }

    pub fn toolbar() -> Look {
        named(Role::Toolbar, s::A11Y_TOOLBAR)
    }

    pub fn bookmarks() -> Look {
        named(Role::Toolbar, s::BOOKMARKS)
    }

    pub fn find() -> Look {
        named(Role::Search, s::A11Y_FIND)
    }

    pub fn suggestions() -> Look {
        named(Role::ListBox, s::A11Y_SUGGESTIONS)
    }

    pub fn menu(app: bool) -> Look {
        named(Role::Menu, if app { s::TIP_MENU } else { s::A11Y_MENU })
    }

    /// Algo que interrumpe y se dice al aparecer; sin nombre, el de su primera linea.
    pub fn prompt(alert: bool, id: u64) -> Look {
        let mut look = Look::new(if alert { Role::AlertDialog } else { Role::Dialog }, "").id(id);
        look.announce = true;
        look
    }
}
