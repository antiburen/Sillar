//! Lo que el nucleo guarda de `ResizeObserver` e `IntersectionObserver` en sus objetos. La API
//! esta en `sillar-webapi-dom`, a la que el nucleo llama por sus enganches (ver `areas`).

use sillar_dom::NodeId;

#[doc(hidden)] // interno de sillar-webapi
pub struct Target {
    pub node: NodeId,
    /// Ultimo tamano informado (Resize) o (indice de umbral, intersecta) (Intersection).
    pub last: (f64, f64),
    pub box_kind: u8,
    /// Cuando se miro por ultima vez (`delay`).
    pub at: f64,
    /// El ultimo `isVisible` informado.
    pub visible: bool,
}

#[doc(hidden)] // interno de sillar-webapi
pub struct ObsData {
    pub intersection: bool,
    pub targets: Vec<Target>,
    pub root: Option<NodeId>,
    /// La raiz es de otro documento: lo de este nunca la corta.
    pub far_root: bool,
    /// Es el auxiliar en esta ventana de un observador de otra (ranura "for").
    pub helper: bool,
    pub margin: [String; 4],
    pub scroll_margin: [String; 4],
    pub thresholds: Vec<f64>,
    /// Milisegundos minimos entre dos miradas a un objetivo.
    pub delay: i32,
    pub track_visibility: bool,
}
