//! Arrastrar y soltar. La sesion la lleva el navegador; el renderer dice lo que se arrastra y
//! contesta cada paso.

use crate::{Modifiers, wire_enum, wire_struct};

wire_struct! {
    /// Un tipo y sus datos; antes de soltar, sin datos.
    pub struct DragItem {
        pub kind: String,
        pub data: String,
    }
}

wire_enum! {
    pub enum DragAsk {
        /// El usuario empezo a arrastrar en el documento. `allowed`, `effectAllowed` (el
        /// navegador no se fia de que haya pulsacion).
        Start = 1 { items: Vec<DragItem>, allowed: u8, movable: bool },
        /// Contesta al paso o al soltar `seq` con el efecto (0 nada, 1 copiar, 2 enlazar, 3 mover).
        Answer = 2 { seq: u32, effect: u8 },
    }
}

wire_enum! {
    pub enum DragTell {
        /// `source`: el arrastre salio de este documento, toca `drag`. `over`: esta bajo el raton.
        /// En los tipos no van datos.
        Step = 1 { seq: u32, x: i32, y: i32, mods: Modifiers, source: bool, over: bool, allowed: u8, movable: bool, items: Vec<DragItem> },
        /// El arrastre sale del documento.
        Leave = 2 {},
        Drop = 3 { seq: u32, x: i32, y: i32, mods: Modifiers, allowed: u8, movable: bool, items: Vec<DragItem> },
        /// Se acabo el arrastre que salio de este documento.
        End = 4 { x: i32, y: i32, mods: Modifiers, effect: u8 },
    }
}
