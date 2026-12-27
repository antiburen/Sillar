//! Limites frente a contenido hostil. `sillar_engine::limits` los reexporta.

/// Bytes de un documento SVG.
pub const MAX_SVG_BYTES: usize = 4 << 20;
/// Ordenes de dibujo por SVG.
pub const MAX_SVG_ITEMS: usize = 50_000;
/// Puntos que pueden sumar en la lista de dibujo los trazos que van como contorno (con patron, o
/// con `non-scaling-stroke` sin escala uniforme), contando las teselas que los repiten, y los
/// recortes que van pieza a pieza.
pub const MAX_SVG_OUTLINE_POINTS: usize = 1 << 18;
