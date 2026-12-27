//! Topes del arbol. El renderer correcto recorta antes de mandar; pasarse de los de un documento
//! es mentir.

/// Nodos de un documento.
pub const MAX_NODES_PER_DOC: usize = 200_000;
/// Nodos de todos los documentos de una pestana.
pub const MAX_NODES_PER_TAB: usize = 500_000;
/// Bytes (segun [`crate::NodeData::cost`]) de todos los documentos de una pestana.
pub const MAX_BYTES_PER_TAB: usize = 64 << 20;
/// Niveles de un documento, con la raiz; mas hondo lo aplana el renderer.
pub const MAX_DEPTH: usize = 512;
/// Bytes de un nombre, una descripcion, un valor o cualquier otra cadena de un nodo.
pub const MAX_STRING: usize = 64 << 10;
/// Bytes de un nodo de texto; los mas largos se parten en varios.
pub const MAX_NODE_TEXT: usize = 32 << 10;
/// Bytes de texto de un documento (cuentan los puntos de los campos secretos).
pub const MAX_TEXT_PER_DOC: usize = 16 << 20;
/// Caracteres de un campo secreto.
pub const MAX_SECRET: u32 = 64 << 10;
/// Bytes de un mensaje.
pub const MAX_MESSAGE: usize = 1 << 20;
/// Destinos de todas las relaciones de un nodo.
pub const MAX_RELATIONS: usize = 1000;
/// Bytes de un anuncio.
pub const MAX_ANNOUNCEMENT: usize = 4 << 10;
/// Anuncios por segundo y pestana; los que sobran se descartan.
pub const ANNOUNCEMENTS_PER_SECOND: u32 = 10;
/// Coordenada o medida mayor de un rectangulo o un desplazamiento.
pub const MAX_COORDINATE: f32 = 1e9;

/// El principio de `s` que cabe en `max` bytes sin partir un caracter.
pub fn clip(s: &str, max: usize) -> &str {
    let mut n = s.len().min(max);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    &s[..n]
}
