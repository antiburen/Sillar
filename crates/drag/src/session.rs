//! La sesion que lleva el navegador mientras el boton sigue abajo: un paso en vuelo como mucho,
//! primero al documento de origen (`drag`) y despues al que esta bajo el raton. No habla con
//! nadie: dice que hay que mandar ([`Send`]).

use crate::Offer;
use crate::effect::{Effect, Mods};
use std::time::{Duration, Instant};

/// Cada cuanto se repite el paso con el raton quieto.
pub const EVERY: Duration = Duration::from_millis(50);
/// Lo que se espera a un documento: pasado, no acepta.
pub const PATIENCE: Duration = Duration::from_secs(1);

/// Lo que hay que mandar a un documento.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Send<I> {
    /// `source`: lanzar `drag`. `over`: esta bajo el raton. Se contesta con `seq`.
    Step { to: I, seq: u32, source: bool, over: bool },
    /// El arrastre sale de el.
    Leave { to: I },
    /// Se suelta en el. Se contesta con `seq`.
    Drop { to: I, seq: u32, effect: Effect },
    /// Fin, para el origen (`dragend`).
    End { to: I, effect: Effect },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Waiting {
    Source,
    Over,
    Drop,
}

#[derive(Clone, Copy, Debug)]
struct Flight<I> {
    seq: u32,
    to: I,
    what: Waiting,
    at: Instant,
    /// Paso el plazo sin contestar y ya se ha tenido en cuenta.
    late: bool,
}

#[derive(Debug)]
pub struct Session<I> {
    pub offer: Offer,
    pub source: I,
    /// Donde esta el raton, en lo que use quien la lleva.
    pub pos: (i32, i32),
    pub mods: Mods,
    /// El documento bajo el raton.
    over: Option<I>,
    /// El que tiene estado de arrastre.
    entered: Option<I>,
    effect: Effect,
    flight: Option<Flight<I>>,
    /// Algo cambio desde el ultimo paso.
    dirty: bool,
    released: bool,
    seq: u32,
    next: Instant,
    done: bool,
}

impl<I: Copy + PartialEq> Session<I> {
    pub fn new(source: I, offer: Offer, pos: (i32, i32), mods: Mods, now: Instant) -> Session<I> {
        Session {
            offer,
            source,
            pos,
            mods,
            over: Some(source),
            entered: None,
            effect: Effect::None,
            flight: None,
            dirty: true,
            released: false,
            seq: 0,
            next: now,
            done: false,
        }
    }

    /// Ha terminado: ya no manda nada.
    pub fn done(&self) -> bool {
        self.done
    }

    /// Los documentos de los que depende: el origen, el que tiene estado y el de debajo del raton.
    pub fn involved(&self) -> [Option<I>; 3] {
        [Some(self.source), self.entered, self.over]
    }

    /// El raton se movio o cambiaron las teclas; `over`, el documento que tiene debajo.
    pub fn moved(&mut self, pos: (i32, i32), mods: Mods, over: Option<I>, now: Instant, out: &mut Vec<Send<I>>) {
        if self.done || self.released {
            return;
        }
        self.dirty |= pos != self.pos || mods != self.mods || over != self.over;
        (self.pos, self.mods, self.over) = (pos, mods, over);
        self.tick(now, out);
    }

    /// Se suelta el boton.
    pub fn release(&mut self, now: Instant, out: &mut Vec<Send<I>>) {
        if self.done || self.released {
            return;
        }
        self.released = true;
        match self.flight {
            Some(f) if now.duration_since(f.at) >= PATIENCE => self.cancel(out),
            Some(_) => {}
            None => self.after(now, out),
        }
    }

    /// Escape o algo que acaba el arrastre ya: no se espera a nadie.
    pub fn cancel(&mut self, out: &mut Vec<Send<I>>) {
        if self.done {
            return;
        }
        if let Some(to) = self.entered.take() {
            out.push(Send::Leave { to });
        }
        out.push(Send::End { to: self.source, effect: Effect::None });
        (self.done, self.flight) = (true, None);
    }

    /// Un documento contesta al paso `seq`. Lo que no se le pregunto no cuenta.
    pub fn answered(&mut self, from: I, seq: u32, effect: Effect, now: Instant, out: &mut Vec<Send<I>>) {
        let Some(f) = self.flight.filter(|f| f.to == from && f.seq == seq) else { return };
        self.flight = None;
        match f.what {
            Waiting::Source => match self.over.filter(|o| *o != self.source) {
                Some(to) => self.step(to, Waiting::Over, now, out),
                None => {
                    self.effect = Effect::None;
                    self.after(now, out);
                }
            },
            Waiting::Over => {
                self.effect = self.offer.allowed.chosen(effect);
                self.after(now, out);
            }
            Waiting::Drop => {
                out.push(Send::End { to: self.source, effect: self.offer.allowed.chosen(effect) });
                self.done = true;
            }
        }
    }

    /// Cuando hay que volver a llamar a [`Session::tick`].
    pub fn deadline(&self) -> Option<Instant> {
        match self.flight {
            _ if self.done => None,
            Some(f) => (!f.late).then(|| f.at + PATIENCE),
            None => Some(self.next),
        }
    }

    /// Ha pasado el tiempo: el paso siguiente o el plazo del que esta en vuelo.
    pub fn tick(&mut self, now: Instant, out: &mut Vec<Send<I>>) {
        if self.done {
            return;
        }
        if let Some(f) = self.flight {
            if now.duration_since(f.at) < PATIENCE {
                return;
            }
            self.effect = Effect::None;
            if self.released {
                return self.cancel(out);
            }
            // El raton ya esta en otro: no se sigue esperando a este.
            if self.over == Some(f.to) {
                self.flight = Some(Flight { late: true, ..f });
                return;
            }
            self.flight = None;
        }
        if self.dirty || now >= self.next {
            self.begin(now, out);
        }
    }

    /// El documento `page` ya no esta.
    pub fn gone(&mut self, page: I, out: &mut Vec<Send<I>>) {
        if self.done {
            return;
        }
        if self.entered == Some(page) {
            (self.entered, self.effect) = (None, Effect::None);
        }
        if self.over == Some(page) {
            (self.over, self.dirty) = (None, true);
        }
        if page == self.source {
            if let Some(to) = self.entered.take() {
                out.push(Send::Leave { to });
            }
            self.done = true;
        } else if self.flight.is_some_and(|f| f.to == page) {
            let drop = self.flight.take().is_some_and(|f| f.what == Waiting::Drop);
            if drop || self.released {
                self.cancel(out);
            }
        }
    }

    /// Un paso desde el principio: el que se deja, y despues el origen.
    fn begin(&mut self, now: Instant, out: &mut Vec<Send<I>>) {
        self.dirty = false;
        if let Some(to) = self.entered.filter(|e| Some(*e) != self.over) {
            out.push(Send::Leave { to });
            (self.entered, self.effect) = (None, Effect::None);
        }
        self.step(self.source, Waiting::Source, now, out);
    }

    fn step(&mut self, to: I, what: Waiting, now: Instant, out: &mut Vec<Send<I>>) {
        self.seq = self.seq.wrapping_add(1);
        self.next = now + EVERY;
        // Si el origen esta bajo el raton, un solo mensaje hace las dos cosas.
        let (source, over) = (what == Waiting::Source, what == Waiting::Over || self.over == Some(to));
        let what = if over { Waiting::Over } else { what };
        if over {
            self.entered = Some(to);
        }
        self.flight = Some(Flight { seq: self.seq, to, what, at: now, late: false });
        out.push(Send::Step { to, seq: self.seq, source, over });
    }

    /// Contestado un paso entero.
    fn after(&mut self, now: Instant, out: &mut Vec<Send<I>>) {
        // Lo que se movio mientras se contestaba va ya; al soltar cuenta donde esta el raton ahora.
        if self.dirty {
            return self.begin(now, out);
        }
        if !self.released {
            return;
        }
        match self.entered.filter(|e| Some(*e) == self.over && self.effect != Effect::None) {
            Some(to) => {
                self.seq = self.seq.wrapping_add(1);
                self.flight = Some(Flight { seq: self.seq, to, what: Waiting::Drop, at: now, late: false });
                self.entered = None;
                out.push(Send::Drop { to, seq: self.seq, effect: self.effect });
            }
            None => self.cancel(out),
        }
    }
}
