//! El teclado: el mapa, los modificadores que dice el compositor y la repeticion, que la hace el cliente. El
//! reloj se pasa en cada llamada.

use crate::compose::{Compose, Step};
use crate::keymap::Keymap;
use crate::keysym::Sym;
use crate::{Error, mask, vk};
use std::time::{Duration, Instant};

/// Repeticiones por segundo como mucho.
pub const MAX_RATE: u32 = 100;
/// La espera mas larga antes de repetir.
const MAX_DELAY: Duration = Duration::from_secs(10);
/// Lo que hay entre el codigo de evdev y el de XKB.
const OFFSET: u32 = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub logo: bool,
}

/// Una pulsacion, una suelta o una repeticion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stroke {
    /// El `keyCode` web; 0 si la tecla no tiene ninguno.
    pub vk: u16,
    pub scancode: u16,
    pub extended: bool,
    pub pressed: bool,
    pub repeat: bool,
    pub mods: Mods,
    /// Lo que escribe: nunca con Ctrl, Alt ni Super sin gastar, ni caracteres de control. Una tecla muerta o
    /// en medio de una secuencia de Compose no escribe nada.
    pub text: Option<char>,
    /// Lo que escribe una secuencia de Compose de mas de un caracter; entonces `text` es `None`.
    pub composed: Option<String>,
    /// Es AltGr.
    pub altgr: bool,
}

impl Stroke {
    /// Como en Windows, AltGr llega como Ctrl y Alt: antes de la suya va esta pulsacion de Ctrl.
    pub fn altgr_control(&self) -> Option<Stroke> {
        (self.altgr && !self.repeat).then(|| Stroke {
            vk: 0x11,
            scancode: 0x1D,
            extended: false,
            mods: Mods { ctrl: self.pressed, alt: !self.pressed, ..self.mods },
            altgr: false,
            ..self.clone()
        })
    }
}

#[derive(Default)]
pub struct Keyboard {
    keymap: Option<Keymap>,
    depressed: u32,
    latched: u32,
    locked: u32,
    group: u32,
    rate: u32,
    delay: Duration,
    /// Codigo de evdev de la tecla que se repite y cuando toca.
    repeating: Option<(u32, Instant)>,
    compose: Option<Compose>,
    /// Por donde va la secuencia de Compose; 0, por ninguna.
    composing: u32,
    /// Las teclas de la secuencia mientras todas sean muertas; `None` en cuanto entra otra.
    dead: Option<Vec<Sym>>,
}

impl Keyboard {
    pub fn new() -> Keyboard {
        Keyboard::default()
    }

    /// Cambia el mapa. Si no se puede leer, el teclado se queda sin ninguno.
    pub fn set_keymap(&mut self, text: &[u8]) -> Result<(), Error> {
        self.repeating = None;
        self.composing = 0;
        self.keymap = None;
        self.keymap = Some(Keymap::parse(text)?);
        Ok(())
    }

    /// Las secuencias con las que componer; sin tabla, las teclas muertas no escriben.
    pub fn set_compose(&mut self, table: Option<Compose>) {
        self.compose = table;
        self.composing = 0;
    }

    pub fn set_modifiers(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
        (self.depressed, self.latched, self.locked, self.group) = (depressed, latched, locked, group);
    }

    /// `wl_keyboard.repeat_info`: repeticiones por segundo (0, ninguna) y milisegundos hasta la primera.
    pub fn set_repeat(&mut self, rate: i32, delay: i32) {
        self.rate = u32::try_from(rate).unwrap_or(0).min(MAX_RATE);
        self.delay = Duration::from_millis(u64::try_from(delay).unwrap_or(0)).min(MAX_DELAY);
        if self.rate == 0 {
            self.repeating = None;
        }
    }

    fn effective(&self) -> u32 {
        self.depressed | self.latched | self.locked
    }

    fn level3(&self) -> u32 {
        self.keymap.as_ref().map_or(0, Keymap::level3)
    }

    fn flags(&self, mods: u32) -> Mods {
        let (alt, logo) = self.keymap.as_ref().map_or((mask::MOD1, mask::MOD4), |k| (k.alt(), k.logo()));
        // AltGr es Ctrl+Alt, como lo espera quien mira los atajos.
        let altgr = mods & self.level3() != 0;
        Mods { shift: mods & mask::SHIFT != 0, ctrl: altgr || mods & mask::CONTROL != 0, alt: altgr || mods & alt != 0, logo: mods & logo != 0 }
    }

    /// Los modificadores activos ahora.
    pub fn mods(&self) -> Mods {
        self.flags(self.effective())
    }

    fn stroke(&mut self, code: u32, pressed: bool, repeat: bool) -> Option<Stroke> {
        let map = self.keymap.as_ref()?;
        let xkb = code.checked_add(OFFSET)?;
        let held = self.effective();
        let looked = map.lookup(xkb, held, self.group);
        let sym = looked.map_or_else(Default::default, |l| l.sym);
        let base = map.base(xkb, self.group);
        let latin = (0..4).find_map(|g| map.base(xkb, g).to_char().filter(char::is_ascii_alphabetic));
        let (scancode, extended) = vk::scancode(code);
        // El compositor cuenta el cambio despues de la tecla: la de un modificador ya lo lleva puesto, y al
        // soltarla ya no.
        let own = map.modmap(xkb);
        let reported = if pressed { held | own } else { held & !(own & !(self.latched | self.locked)) };
        let consumed = looked.map_or(0, |l| l.consumed);
        let blocking = (mask::CONTROL | map.alt() | map.logo()) & held & !consumed;
        let text = sym.to_char().filter(|c| pressed && blocking == 0 && !c.is_control());
        let layout = vk::layout(|code| map.base(code.saturating_add(OFFSET), self.group));
        let vk = vk::virtual_key(code, sym, base, latin, layout);
        let mut mods = self.flags(reported);
        let altgr = sym == Sym::LEVEL3 && map.level3() != 0;
        if altgr {
            let held_on = pressed || (self.latched | self.locked) & map.level3() != 0;
            (mods.ctrl, mods.alt) = (held_on, held_on);
        }
        let mut stroke = Stroke { vk, scancode, extended, pressed, repeat, mods, text, composed: None, altgr };
        if pressed {
            self.compose(&mut stroke, sym, blocking != 0);
        }
        Some(stroke)
    }

    fn compose(&mut self, stroke: &mut Stroke, sym: Sym, blocked: bool) {
        let Some(table) = &self.compose else { return };
        if sym.is_modifier() || sym == Sym::NONE {
            return;
        }
        // Un atajo corta la secuencia y no forma parte de ninguna.
        if blocked {
            self.composing = 0;
            return;
        }
        if self.composing == 0 {
            self.dead = Some(Vec::new());
        }
        let result = match table.feed(&mut self.composing, sym) {
            Step::Pass => return,
            Step::Composing => {
                // La secuencia es como mucho de `MAX_COMPOSE_SEQUENCE` teclas.
                match &mut self.dead {
                    Some(keys) if sym.is_dead() => keys.push(sym),
                    keys => *keys = None,
                }
                None
            }
            Step::Composed(result) => Some(result.to_string()),
            // Como en Windows, una tecla muerta que no combina se escribe delante de lo que la sigue.
            Step::Cancelled => {
                let own = stroke.text.map(String::from).or_else(|| table.alone(sym).filter(|_| sym.is_dead()).map(String::from));
                let before = self.dead.take().zip(own);
                before.map(|(keys, own)| keys.into_iter().filter_map(|k| table.alone(k)).chain([own.as_str()]).collect())
            }
        };
        let result = result.unwrap_or_default();
        let mut chars = result.chars();
        (stroke.text, stroke.composed) = match (chars.next(), chars.next()) {
            (first, None) => (first, None),
            _ => (None, Some(result)),
        };
    }

    /// Una tecla (codigo de evdev). `None` sin mapa.
    pub fn key(&mut self, code: u32, pressed: bool, now: Instant) -> Option<Stroke> {
        let stroke = self.stroke(code, pressed, false)?;
        let repeats = self.keymap.as_ref().is_some_and(|k| k.repeats(code.saturating_add(OFFSET)));
        if pressed && repeats && self.rate > 0 {
            self.repeating = Some((code, now + self.delay));
        } else if !pressed && self.repeating.is_some_and(|r| r.0 == code) {
            self.repeating = None;
        }
        Some(stroke)
    }

    /// Cuando toca la siguiente repeticion.
    pub fn deadline(&self) -> Option<Instant> {
        self.repeating.map(|r| r.1)
    }

    /// La repeticion que toca, si ha llegado su hora. Tras un parón no se recuperan las perdidas.
    pub fn repeat(&mut self, now: Instant) -> Option<Stroke> {
        let (code, due) = self.repeating?;
        if now < due {
            return None;
        }
        let interval = Duration::from_secs(1) / self.rate.max(1);
        let next = if now > due + interval { now + interval } else { due + interval };
        self.repeating = Some((code, next));
        self.stroke(code, true, true)
    }

    /// Se ha perdido el foco: nada queda pulsado.
    pub fn release_all(&mut self) {
        self.repeating = None;
        self.composing = 0;
        (self.depressed, self.latched) = (0, 0);
    }
}
