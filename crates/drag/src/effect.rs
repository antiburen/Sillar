//! `effectAllowed` y `dropEffect`.

/// Lo que se hace al soltar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Effect {
    #[default]
    None,
    Copy,
    Link,
    Move,
}

impl Effect {
    pub const ALL: [Effect; 4] = [Effect::None, Effect::Copy, Effect::Link, Effect::Move];

    pub fn name(self) -> &'static str {
        ["none", "copy", "link", "move"][self as usize]
    }

    pub fn from_name(name: &str) -> Effect {
        Self::ALL.into_iter().find(|e| e.name() == name).unwrap_or_default()
    }

    pub fn from_code(code: u8) -> Effect {
        Self::ALL.get(usize::from(code)).copied().unwrap_or_default()
    }
}

/// `effectAllowed`: lo que el origen deja hacer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Allowed(u8);

const NAMES: [&str; 9] = ["none", "copy", "copyLink", "copyMove", "link", "linkMove", "move", "all", "uninitialized"];

impl Default for Allowed {
    fn default() -> Allowed {
        Allowed(8)
    }
}

impl Allowed {
    pub fn from_name(name: &str) -> Allowed {
        NAMES.iter().position(|n| *n == name).map_or_else(Allowed::default, |i| Allowed(i as u8))
    }

    pub fn from_code(code: u8) -> Allowed {
        if usize::from(code) < NAMES.len() { Allowed(code) } else { Allowed::default() }
    }

    pub fn code(self) -> u8 {
        self.0
    }

    pub fn name(self) -> &'static str {
        NAMES[usize::from(self.0)]
    }

    pub fn permits(self, effect: Effect) -> bool {
        let name = self.name();
        match effect {
            Effect::None => true,
            Effect::Copy => matches!(name, "copy" | "copyLink" | "copyMove" | "all" | "uninitialized"),
            Effect::Link => matches!(name, "link" | "copyLink" | "linkMove" | "all" | "uninitialized"),
            Effect::Move => matches!(name, "move" | "copyMove" | "linkMove" | "all" | "uninitialized"),
        }
    }

    /// El efecto que cuenta si alguien pide `effect`.
    pub fn chosen(self, effect: Effect) -> Effect {
        if self.permits(effect) { effect } else { Effect::None }
    }
}

/// Teclas pulsadas mientras se arrastra.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// El `dropEffect` con el que llegan `dragenter` y `dragover`: Ctrl copia, Mayusculas mueve, las
/// dos (o Alt) enlazan; sin teclas, mover lo que se puede editar y si no lo primero que se deje.
pub fn suggested(allowed: Allowed, mods: Mods, movable: bool) -> Effect {
    let asked = match (mods.ctrl, mods.shift, mods.alt) {
        (true, true, _) | (false, false, true) => Some(Effect::Link),
        (true, false, _) => Some(Effect::Copy),
        (false, true, _) => Some(Effect::Move),
        (false, false, false) => None,
    };
    if let Some(effect) = asked {
        return allowed.chosen(effect);
    }
    let order = if movable { [Effect::Move, Effect::Copy, Effect::Link] } else { [Effect::Copy, Effect::Link, Effect::Move] };
    order.into_iter().find(|e| allowed.permits(*e)).unwrap_or_default()
}
