//! Campos de fecha y hora en la pagina: que parte se pulsa. Lo que miden y como se pintan esta en
//! `sillar-engine-controls`.

use crate::view::View;
use sillar_dom::{Document, NodeId};

pub(crate) fn part_at(v: &View, doc: &Document, n: NodeId, x: f32) -> Option<usize> {
    sillar_engine_controls::part_at(&crate::controls::lend(v), doc, n, x)
}
