//! El modelo de accesibilidad que comparten el renderer, el navegador y la capa del sistema: que es
//! un nodo ([`NodeData`]), como viajan los cambios ([`encode`], [`decode`]), el arbol de cada
//! documento validado como entrada hostil ([`DocTree`]), el de una pestana con sus marcos cosidos
//! ([`TabTree`]), su texto aplanado ([`FlatText`]), un volcado estable para las pruebas y el trait
//! que implementara cada sistema ([`Platform`]). No depende de nada ni llama al sistema.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod change;
mod doc;
mod dump;
mod flat;
pub mod limits;
mod node;
mod platform;
mod role;
mod tab;
mod wire;

pub use change::{Announcement, Change, Changes, Politeness, Position, Selection};
pub use doc::{DocTree, Node, Room};
pub use dump::DumpOptions;
pub use flat::{FlatText, Segmentation, Unit};
pub use node::{
    Autocomplete, Content, Current, HasPopup, IntKey, Invalid, Live, NodeData, NodeId, Prop, Range, Rect, Relation, Sort, States, StrKey, TextLine, TextRun,
};
pub use platform::{Action, ActionRequest, ActionSink, Platform};
pub use role::Role;
pub use tab::{DocKey, NodeRef, TabTree};
pub use wire::{Message, decode, encode};

/// Por que se rechaza un mensaje.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// El mensaje pasa de [`limits::MAX_MESSAGE`].
    MessageTooBig,
    /// Acaba a medias o sobran bytes.
    Truncated,
    /// Una etiqueta, un rol, un estado o una clave que no existen.
    Malformed,
    /// Una cadena que no es UTF-8.
    Utf8,
    /// Un numero no finito o fuera de rango.
    Number,
    /// Un texto, un nombre o una lista mas largos que su tope.
    TooLong,
    /// El mismo id o la misma propiedad dos veces.
    Duplicate,
    /// Un nodo que quedaria con dos padres.
    TwoParents,
    /// Un nodo que no cuelga de la raiz (huerfano o en un ciclo).
    Orphan,
    /// Un hijo que no existe ni llega en el mensaje.
    MissingChild,
    /// La raiz no es un documento o es hija de alguien.
    Root,
    /// Mas de [`limits::MAX_DEPTH`] niveles.
    TooDeep,
    /// Mas nodos o mas texto de los que admite un documento.
    TooMany,
    /// El foco, la seleccion o un desplazamiento apuntan a lo que no hay.
    Reference,
    /// La pestana entera no admite mas (no es culpa de este documento solo).
    TabFull,
    /// Quien llama nombra un documento que no ha anadido.
    UnknownDocument,
}

impl Error {
    /// Si solo lo puede causar un renderer que miente (y hay que matarlo).
    pub fn is_hostile(self) -> bool {
        !matches!(self, Error::TabFull | Error::UnknownDocument)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "accessibility tree: {self:?}")
    }
}

impl std::error::Error for Error {}
