//! El metodo de entrada del escritorio (`zwp_text_input_v3`): composicion, texto confirmado, borrado alrededor
//! del cursor y el sitio de este. Se activa en la ventana con el foco del texto que lo admite y no es de una
//! contrasena; sin la extension no se pide nada y las teclas siguen como estaban.

use crate::Error;
use crate::client::{Client, Event, Platform};
use crate::conn::Role;
use crate::proto::{self, Kind, text_input};
use crate::scale::{points, signed};
use crate::window::Rect;
use crate::wire::{Arg, Reader};

/// Bytes del texto de alrededor que se mandan: el tope del protocolo.
pub const MAX_SURROUNDING: usize = 4000;

/// `content_hint`: que no se ensene lo escrito y que no se guarde ni se aprenda.
const HIDDEN_TEXT: u32 = 0x40;
const SENSITIVE_DATA: u32 = 0x80;
/// `content_purpose` de una contrasena.
const PASSWORD: u32 = 8;

/// Lo que hace el metodo de entrada. Los desplazamientos, en bytes de UTF-8.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ime {
    Start,
    /// La composicion en curso; sin `cursor`, escondido. Vacia, se ha quitado.
    Preedit {
        text: String,
        cursor: Option<usize>,
    },
    /// Lo que queda de la composicion.
    Commit(String),
    /// Texto escrito sin haber compuesto nada.
    Text(String),
    /// Borrar antes y despues de lo seleccionado en el texto que se dio con
    /// [`Client::set_ime_surrounding`].
    Delete {
        before: usize,
        after: usize,
    },
    End,
}

/// El texto de alrededor del cursor: los dos desplazamientos caen dentro y entre caracteres.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Around {
    text: String,
    cursor: usize,
    anchor: usize,
}

impl Around {
    /// `None` si no cuadra o la seleccion sola ya no cabe. De un texto largo, lo que rodea a la seleccion.
    fn new(text: &str, cursor: usize, anchor: usize) -> Option<Around> {
        if !text.is_char_boundary(cursor) || !text.is_char_boundary(anchor) || text.contains('\0') {
            return None;
        }
        let (low, high) = (cursor.min(anchor), cursor.max(anchor));
        let spare = MAX_SURROUNDING.checked_sub(high - low)?;
        let mut start = low.saturating_sub((spare / 2).max(spare.saturating_sub(text.len() - high)));
        let mut end = text.len().min(start + MAX_SURROUNDING);
        while !text.is_char_boundary(start) {
            start += 1;
        }
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        Some(Around { text: text[start..end].to_string(), cursor: cursor - start, anchor: anchor - start })
    }

    /// Quita lo que pide borrar el compositor, si cae entre caracteres y dentro de lo dado.
    fn delete(&mut self, before: u32, after: u32) -> Option<(usize, usize)> {
        let (low, high) = (self.cursor.min(self.anchor), self.cursor.max(self.anchor));
        let (before, after) = (before as usize, after as usize);
        let from = low.checked_sub(before)?;
        let to = high.checked_add(after)?;
        if !self.text.is_char_boundary(from) || !self.text.is_char_boundary(to) {
            return None;
        }
        self.text.replace_range(high..to, "");
        self.text.replace_range(from..low, "");
        (self.cursor, self.anchor) = (self.cursor - before, self.anchor - before);
        Some((before, after))
    }
}

/// Lo que una ventana dice de su texto.
#[derive(Default)]
pub(crate) struct Field {
    allowed: bool,
    secret: bool,
    /// Que se escribe (`content_purpose`) y si es sensible.
    purpose: u8,
    sensitive: bool,
    /// Donde esta el cursor, en pixeles.
    area: Rect,
    around: Option<Around>,
}

/// Lo ultimo dicho al compositor con el texto activado.
#[derive(PartialEq)]
struct Sent {
    window: u32,
    /// En unidades de la superficie.
    area: (i32, i32, i32, i32),
    around: Option<Around>,
    /// `content_hint` y `content_purpose`.
    content: (u32, u32),
}

#[derive(Default)]
pub(crate) struct TextInput {
    pub manager: Option<u32>,
    object: Option<u32>,
    /// La ventana con el foco del texto.
    focus: Option<u32>,
    sent: Option<Sent>,
    /// Ya se ha dicho que lo que tiene el teclado es una contrasena.
    told_secret: bool,
    /// La composicion en curso de la ventana activada.
    preedit: Option<(String, Option<usize>)>,
    /// Lo que llega hasta el siguiente `done`.
    next_preedit: (String, Option<usize>),
    next_commit: String,
    next_delete: (u32, u32),
    /// Hasta pasar esta valla, lo que llega es de una composicion cancelada.
    muted: u32,
}

/// Texto ajeno sin caracteres de control.
fn clean(text: Option<&str>) -> String {
    text.unwrap_or_default().chars().filter(|c| !c.is_control()).collect()
}

impl<P: Platform> Client<P> {
    /// El objeto de texto del asiento, si el compositor tiene la extension.
    pub(crate) fn text_device(&mut self) -> Result<(), Error> {
        let (Some(manager), Some(seat), None) = (self.text.manager, self.seat.as_ref().map(|s| s.id), self.text.object) else { return Ok(()) };
        let object = self.conn.create(Kind::TextInput, 1, Role::None)?;
        self.conn.request(manager, proto::text_manager::GET_TEXT_INPUT, &[Arg::Uint(object), Arg::Uint(seat)])?;
        self.text.object = Some(object);
        Ok(())
    }

    /// El asiento se va, y su texto con el.
    pub(crate) fn text_gone(&mut self) -> Result<(), Error> {
        self.end_composition();
        (self.text.focus, self.text.sent, self.text.told_secret) = (None, None, false);
        if let Some(object) = self.text.object.take() {
            self.conn.request(object, text_input::DESTROY, &[])?;
            self.conn.retire(object);
        }
        Ok(())
    }

    pub(crate) fn text_window_gone(&mut self, id: u32) -> Result<(), Error> {
        if self.text.focus == Some(id) {
            self.text.focus = None;
            self.text.preedit = None;
            self.text_sync()?;
        }
        Ok(())
    }

    fn field(&mut self, window: u32, change: impl FnOnce(&mut Field)) -> Result<(), Error> {
        self.alive()?;
        let Some(w) = self.windows.get_mut(&window) else { return Ok(()) };
        change(&mut w.field);
        self.text_sync()
    }

    /// Si en lo que tiene el teclado en la ventana se puede escribir con metodo de entrada.
    pub fn set_ime_allowed(&mut self, window: u32, allowed: bool) -> Result<(), Error> {
        self.field(window, |f| f.allowed = allowed)
    }

    /// Es una contrasena: con ella no hay metodo de entrada, diga lo que diga [`Self::set_ime_allowed`].
    pub fn set_ime_secret(&mut self, window: u32, secret: bool) -> Result<(), Error> {
        self.field(window, |f| {
            f.secret = secret;
            f.around = f.around.take().filter(|_| !secret);
        })
    }

    /// Que se escribe (un `content_purpose`) y si es sensible: ni se debe guardar ni aprender.
    pub fn set_ime_content(&mut self, window: u32, purpose: u8, sensitive: bool) -> Result<(), Error> {
        self.field(window, |f| (f.purpose, f.sensitive) = (purpose, sensitive))
    }

    /// El cursor de texto, en pixeles de la ventana: junto a el salen los candidatos.
    pub fn set_ime_cursor_area(&mut self, window: u32, area: Rect) -> Result<(), Error> {
        self.field(window, |f| f.area = area)
    }

    /// El texto de alrededor del cursor, con este y el otro extremo de la seleccion en bytes. Sin darlo, no se
    /// pide borrar nada. De una contrasena no se guarda.
    pub fn set_ime_surrounding(&mut self, window: u32, around: Option<(&str, usize, usize)>) -> Result<(), Error> {
        self.field(window, |f| f.around = around.filter(|_| !f.secret).and_then(|(t, c, a)| Around::new(t, c, a)))
    }

    /// Descarta la composicion en curso.
    pub fn cancel_ime(&mut self, window: u32) -> Result<(), Error> {
        self.alive()?;
        if self.text.sent.as_ref().is_none_or(|s| s.window != window) || self.text.preedit.is_none() {
            return Ok(());
        }
        self.text_disable()?;
        // Lo que el compositor mandara antes de ver esto ya no cuenta.
        self.text.muted = self.fence()?;
        self.text_sync()
    }

    fn text_request(&mut self, opcode: u16, args: &[Arg<'_>]) -> Result<(), Error> {
        match self.text.object {
            Some(object) => self.conn.request(object, opcode, args),
            None => Ok(()),
        }
    }

    fn text_disable(&mut self) -> Result<(), Error> {
        self.end_composition();
        if self.text.sent.take().is_some() {
            self.text_request(text_input::DISABLE, &[])?;
            self.text_request(text_input::COMMIT, &[])?;
        }
        Ok(())
    }

    fn content_type(&mut self, (hint, purpose): (u32, u32)) -> Result<(), Error> {
        self.text_request(text_input::SET_CONTENT_TYPE, &[Arg::Uint(hint), Arg::Uint(purpose)])
    }

    /// Con una contrasena no se activa: solo se dice que lo es, en el mismo `commit` que desactiva.
    fn text_secret(&mut self) -> Result<(), Error> {
        if self.text.told_secret {
            return Ok(());
        }
        self.end_composition();
        self.text.sent = None;
        self.text_request(text_input::DISABLE, &[])?;
        self.content_type((HIDDEN_TEXT | SENSITIVE_DATA, PASSWORD))?;
        self.text_request(text_input::COMMIT, &[])?;
        self.text.told_secret = true;
        Ok(())
    }

    fn end_composition(&mut self) {
        (self.text.next_preedit, self.text.next_commit, self.text.next_delete) = Default::default();
        if self.text.preedit.take().is_some()
            && let Some(window) = self.text.sent.as_ref().map(|s| s.window)
        {
            self.ime(window, Ime::Preedit { text: String::new(), cursor: None });
            self.ime(window, Ime::End);
        }
    }

    fn ime(&mut self, window: u32, ime: Ime) {
        self.events.push_back(Event::Ime { window, ime });
    }

    /// Pone al compositor al dia de si hay texto que escribir, y donde.
    pub(crate) fn text_sync(&mut self) -> Result<(), Error> {
        if self.text.object.is_none() {
            return Ok(());
        }
        if self.text.focus.and_then(|id| self.windows.get(&id)).is_some_and(|w| w.field.secret) {
            return self.text_secret();
        }
        self.text.told_secret = false;
        let wanted = self.text.focus.and_then(|id| {
            let w = self.windows.get(&id).filter(|w| w.field.allowed)?;
            let (a, scale) = (w.field.area, w.scale);
            let side = |v: i32| signed(v, scale, points);
            let content = (if w.field.sensitive { SENSITIVE_DATA } else { 0 }, u32::from(w.field.purpose));
            Some(Sent { window: id, area: (side(a.x), side(a.y), side(a.width), side(a.height)), around: w.field.around.clone(), content })
        });
        let Some(wanted) = wanted else { return self.text_disable() };
        if self.text.sent.as_ref() == Some(&wanted) {
            return Ok(());
        }
        // Lo que ya se ha dicho no se puede desdecir: sin texto alrededor, o siendo otra cosa lo que se
        // escribe (cambiarlo despues puede no tener efecto), hay que activar de nuevo.
        let stale = |s: &Sent| s.window != wanted.window || s.content != wanted.content || (s.around.is_some() && wanted.around.is_none());
        let fresh = self.text.sent.as_ref().is_none_or(stale);
        if fresh {
            self.end_composition();
            self.text_request(text_input::ENABLE, &[])?;
            // Activar lo deja en «nada de particular».
            if wanted.content != (0, 0) {
                self.content_type(wanted.content)?;
            }
        }
        if let Some(around) = &wanted.around {
            let args = [Arg::Str(&around.text), Arg::Int(around.cursor as i32), Arg::Int(around.anchor as i32)];
            self.text_request(text_input::SET_SURROUNDING_TEXT, &args)?;
        }
        let (x, y, width, height) = wanted.area;
        self.text_request(text_input::SET_CURSOR_RECTANGLE, &[Arg::Int(x), Arg::Int(y), Arg::Int(width), Arg::Int(height)])?;
        self.text_request(text_input::COMMIT, &[])?;
        self.text.sent = Some(wanted);
        Ok(())
    }

    pub(crate) fn on_text(&mut self, opcode: u16, r: &mut Reader<'_>) -> Result<(), Error> {
        match opcode {
            text_input::ENTER => {
                let surface = r.uint()?;
                self.end_composition();
                (self.text.sent, self.text.told_secret) = (None, false);
                self.text.focus = self.window_of_surface(surface);
                self.text_sync()?;
            }
            // Lo mandado despues lo ignora el compositor: nada que pedir.
            text_input::LEAVE => {
                r.uint()?;
                self.end_composition();
                (self.text.focus, self.text.sent, self.text.told_secret) = (None, None, false);
            }
            text_input::PREEDIT_STRING => {
                let text = r.nullable_string()?.unwrap_or_default();
                let (begin, _end) = (r.int()?, r.int()?);
                // El cursor, sobre el texto ya limpio.
                let cursor = usize::try_from(begin).ok().and_then(|at| text.get(..at)).map(|head| clean(Some(head)).len());
                self.text.next_preedit = (clean(Some(text)), cursor);
            }
            text_input::COMMIT_STRING => self.text.next_commit = clean(r.nullable_string()?),
            text_input::DELETE_SURROUNDING_TEXT => self.text.next_delete = (r.uint()?, r.uint()?),
            // La serie solo dice si el compositor ha visto lo ultimo nuestro; lo suyo se aplica igual.
            text_input::DONE => {
                r.uint()?;
                self.text_done();
            }
            _ => return Err(Error::Protocol("suceso de texto desconocido")),
        }
        Ok(())
    }

    /// En el orden del protocolo: quitar la composicion, borrar, insertar y la composicion nueva.
    fn text_done(&mut self) {
        let preedit = std::mem::take(&mut self.text.next_preedit);
        let commit = std::mem::take(&mut self.text.next_commit);
        let (before, after) = std::mem::take(&mut self.text.next_delete);
        if !self.passed(self.text.muted) {
            return;
        }
        let Some(sent) = &mut self.text.sent else { return };
        let window = sent.window;
        let delete = sent.around.as_mut().filter(|_| (before, after) != (0, 0)).and_then(|a| a.delete(before, after));
        if delete.is_some()
            && let Some(w) = self.windows.get_mut(&window)
        {
            w.field.around.clone_from(&sent.around);
        }
        let mut composing = self.text.preedit.take();
        if let Some((before, after)) = delete {
            if composing.is_some() {
                self.ime(window, Ime::Preedit { text: String::new(), cursor: None });
                composing = Some((String::new(), None));
            }
            self.ime(window, Ime::Delete { before, after });
        }
        if !commit.is_empty() {
            if composing.take().is_some() {
                self.ime(window, Ime::Commit(commit));
                self.ime(window, Ime::End);
            } else {
                self.ime(window, Ime::Text(commit));
            }
        }
        if preedit.0.is_empty() {
            if composing.is_some() {
                self.ime(window, Ime::Preedit { text: String::new(), cursor: None });
                self.ime(window, Ime::End);
            }
            return;
        }
        if composing.is_none() {
            self.ime(window, Ime::Start);
        }
        if composing.as_ref() != Some(&preedit) {
            self.ime(window, Ime::Preedit { text: preedit.0.clone(), cursor: preedit.1 });
        }
        self.text.preedit = Some(preedit);
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn long_surrounding_text_keeps_what_is_around_the_selection() {
        let text = "ñ".repeat(5000);
        for (cursor, anchor) in [(0, 0), (10_000, 10_000), (5000, 5000), (5000, 5100), (5100, 5000), (2, 9998)] {
            let around = Around::new(&text, cursor, anchor);
            if cursor.abs_diff(anchor) > MAX_SURROUNDING {
                assert_eq!(around, None);
                continue;
            }
            let around = around.unwrap();
            assert!(around.text.len() <= MAX_SURROUNDING && around.text.len() >= MAX_SURROUNDING - 2, "{}", around.text.len());
            assert!(around.text.is_char_boundary(around.cursor) && around.text.is_char_boundary(around.anchor));
            assert_eq!(around.anchor as isize - around.cursor as isize, anchor as isize - cursor as isize);
        }
        assert_eq!(Around::new("corto", 2, 4), Some(Around { text: "corto".into(), cursor: 2, anchor: 4 }));
        for (text, cursor, anchor) in [("ñ", 1, 0), ("ab", 3, 0), ("ab", 0, 3), ("a\0b", 0, 0)] {
            assert_eq!(Around::new(text, cursor, anchor), None);
        }
    }

    #[test]
    fn a_deletion_stays_inside_the_text_and_between_characters() {
        let around = || Around::new("añoXYbñz", 4, 6).unwrap();
        let mut a = around();
        assert_eq!(a.delete(3, 1), Some((3, 1)));
        assert_eq!((a.text.as_str(), a.cursor, a.anchor), ("aXYñz", 1, 3));
        // Partiendo un caracter, o mas de lo que hay.
        for (before, after) in [(2, 0), (0, 2), (5, 0), (0, 5), (u32::MAX, 0), (0, u32::MAX)] {
            let mut a = around();
            assert_eq!(a.delete(before, after), None, "{before} {after}");
            assert_eq!(a, around());
        }
    }
}
