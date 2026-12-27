//! Lo que el estado de los medios pide al anfitrion o le cuenta; `sillar-engine` lo reexporta en su
//! `host`.

/// Modo de la descarga de un medio (atributo `crossorigin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCors {
    None,
    Anonymous,
    UseCredentials,
}

/// Lo que suena en el documento, para los controles de multimedia del sistema.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaPanel {
    /// Lo que la pagina pone en `mediaSession.metadata`; vacios si no pone nada.
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    /// Hay «siguiente», «anterior» y se puede saltar.
    pub next: bool,
    pub previous: bool,
    pub seek: bool,
    /// Cero, sin duracion conocida (directo).
    pub duration_ms: u64,
    pub position_ms: u64,
    pub rate_milli: u32,
}

/// Lo que un documento pide de la ventana flotante: cerrarla, abrirla para un video o decir
/// que este cambio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureInPictureAsk {
    Exit,
    Request,
    Update,
}
