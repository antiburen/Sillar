//! Datos de ventanas, dialogos y portapapeles que son iguales en todos los sistemas.

use super::Image;

/// Un boton del panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PanelButton {
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    /// Saltar a esos milisegundos.
    SeekTo(u64),
}

/// Lo que ensena el panel.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PanelState {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    /// Se ofrecen «siguiente», «anterior» y saltar.
    pub next: bool,
    pub previous: bool,
    pub seek: bool,
    /// Cero, sin duracion conocida.
    pub duration_ms: u64,
    pub position_ms: u64,
    pub rate_milli: u32,
}

/// Lo que se escribe o se lee de una vez.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contents {
    pub text: Option<String>,
    pub html: Option<String>,
    pub image: Option<Image>,
}

/// Filtro: nombre visible y patrones separados por `;` (p. ej. `"*.png;*.jpg"`).
#[derive(Clone, Debug)]
pub struct FileFilter {
    pub name: String,
    pub patterns: String,
}

/// Botones de un aviso.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buttons {
    /// Si y No; No por omision.
    YesNo,
    /// Reintentar y Cancelar.
    RetryCancel,
    Ok,
    /// Si y No con Si por omision, para preguntas sin riesgo.
    Question,
    /// Un Ok que solo informa.
    Info,
}

/// Resultado de pedir la credencial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reauth {
    /// El usuario escribio la credencial correcta de su cuenta.
    Verified,
    Cancelled,
    /// Credencial incorrecta o que no se puede comprobar (p. ej. solo PIN).
    Failed,
}

/// Dialogo de comprobacion de identidad.
#[derive(Debug, Clone)]
pub struct ReauthPrompt {
    pub caption: String,
    pub message: String,
}
