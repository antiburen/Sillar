//! Como se presenta el programa a los lectores de pantalla. Las paginas no ven nada de esto.

/// Aplicacion, ventana e interfaz: el nombre del programa, el de `sillar-strings`.
pub const PROGRAM_NAME: &str = sillar_strings::APP_NAME;

/// El `FrameworkId` del documento web y de lo que hay dentro. PROVISIONAL: NVDA solo activa el modo de
/// navegacion (flechas, `H`) con este valor o con la clase de ventana de Chromium. Se quita cuando
/// NVDA reconozca a Sillar (`docs/estado/accesibilidad.md`): basta con cambiarlo por [`PROGRAM_NAME`].
pub const WEB_FRAMEWORK_ID: &str = "Chrome";
