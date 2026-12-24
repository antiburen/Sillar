//! `ScriptProcessorNode`: junta bloques de entrada para el script y hace sonar lo que este
//! escribe. El grafo no llama a nadie: deja el bloque lleno en una cola y recibe despues la
//! respuesta ([`crate::Graph::take_script_block`] y [`crate::Graph::script_output`]).
//!
//! Con doble bufer, como Chrome: el bloque `k` (tramas `k*S..(k+1)*S`) suena en
//! `(k+2)*S..(k+3)*S`. Si la respuesta no llega a tiempo, ese hueco es silencio.

use crate::mix::Bus;
use crate::{NodeId, QUANTUM};
use std::collections::VecDeque;

/// Bloques llenos sin recoger que guarda un nodo; con mas, se pierde el mas antiguo.
pub const MAX_SCRIPT_BLOCKS: usize = 4;

/// Un bloque de entrada lleno, para el evento `audioprocess`.
pub struct ScriptBlock {
    pub node: NodeId,
    /// Trama siguiente a la ultima del bloque.
    pub end: u64,
    /// Tramas por canal.
    pub size: usize,
    pub input: Vec<Vec<f32>>,
}

pub(crate) struct Script {
    size: usize,
    inputs: usize,
    outputs: usize,
    /// Sus bloques cuentan en el margen: desde que se crea, y vuelven a el cuando deja de estar
    /// tirado.
    reserved: bool,
    /// Su salida llega al destino (o a un analizador suelto): como Chrome, solo entonces corre.
    pub(crate) pulled: bool,
    filled: usize,
    input: Vec<Vec<f32>>,
    playing: Option<Vec<Vec<f32>>>,
    answer: Option<Vec<Vec<f32>>>,
    /// Bloques emitidos cuya respuesta no ha llegado.
    owed: usize,
    blocks: VecDeque<(u64, Vec<Vec<f32>>)>,
}

impl Script {
    pub(crate) fn new(size: usize, inputs: usize, outputs: usize) -> Script {
        Script {
            size,
            inputs,
            outputs,
            reserved: true,
            pulled: false,
            filled: 0,
            input: Vec::new(),
            playing: None,
            answer: None,
            owed: 0,
            blocks: VecDeque::new(),
        }
    }

    /// Todo lo que puede llegar a ocupar: el bloque en curso, los que esperan, la respuesta y lo
    /// que suena.
    pub(crate) fn bytes(size: usize, inputs: usize, outputs: usize) -> usize {
        size * 4 * (inputs * (1 + MAX_SCRIPT_BLOCKS) + outputs * 2)
    }

    pub(crate) fn own_bytes(&self) -> usize {
        std::mem::size_of::<Script>() + if self.reserved { Script::bytes(self.size, self.inputs, self.outputs) } else { 0 }
    }

    /// `reached`: su salida llega a donde Chrome recorre. Al dejar de llegar suelta los bloques
    /// (y su margen); al volver los pide otra vez, y sin margen no corre.
    pub(crate) fn reach(&mut self, reached: bool, headroom: &mut usize) {
        let bytes = Script::bytes(self.size, self.inputs, self.outputs);
        if reached {
            if !self.reserved {
                if bytes > *headroom {
                    return;
                }
                *headroom -= bytes;
                self.reserved = true;
            }
            self.pulled = true;
        } else if self.pulled {
            *headroom = headroom.saturating_add(bytes);
            let (size, inputs, outputs) = (self.size, self.inputs, self.outputs);
            *self = Script { reserved: false, ..Script::new(size, inputs, outputs) };
        }
    }

    pub(crate) fn process(&mut self, frame: u64, input: &Bus, out: &mut Bus) {
        out.silence(self.outputs.max(1));
        if !self.pulled {
            return;
        }
        let at = self.filled;
        if self.input.len() != self.inputs {
            self.input = vec![vec![0.0; self.size]; self.inputs];
        }
        if let Some(p) = &self.playing {
            for (c, data) in p.iter().enumerate() {
                out.ch_mut(c).copy_from_slice(&data[at..at + QUANTUM]);
            }
        }
        for (c, data) in self.input.iter_mut().enumerate() {
            data[at..at + QUANTUM].copy_from_slice(input.ch(c));
        }
        self.filled += QUANTUM;
        if self.filled < self.size {
            return;
        }
        self.filled = 0;
        self.playing = self.answer.take();
        if self.blocks.len() >= MAX_SCRIPT_BLOCKS {
            self.blocks.pop_front();
            self.owed = self.owed.saturating_sub(1);
        }
        self.blocks.push_back((frame + QUANTUM as u64, self.input.clone()));
        self.owed += 1;
    }

    /// El cuanto siguiente cambia de bloque de salida y falta la respuesta que tocaba.
    pub(crate) fn awaits(&self) -> bool {
        self.pulled && self.owed > 0 && self.filled + QUANTUM >= self.size
    }

    pub(crate) fn oldest(&self) -> Option<u64> {
        self.blocks.front().map(|b| b.0)
    }

    pub(crate) fn take(&mut self, node: NodeId) -> Option<ScriptBlock> {
        self.blocks.pop_front().map(|(end, input)| ScriptBlock { node, end, size: self.size, input })
    }

    /// Lo que escribio el script para el bloque mas antiguo sin respuesta. Con otra forma que la
    /// del nodo, silencio.
    pub(crate) fn answer(&mut self, data: Vec<Vec<f32>>) {
        if !self.pulled {
            return;
        }
        self.owed = self.owed.saturating_sub(1);
        self.answer = Some(data).filter(|d| d.len() == self.outputs && d.iter().all(|c| c.len() == self.size));
    }
}
