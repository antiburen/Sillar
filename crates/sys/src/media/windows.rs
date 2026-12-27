//! Media Foundation y WASAPI. Se cargan las DLL de System32 por su nombre: no se consulta el
//! registro ni se crean objetos por COM.

#[path = "audio.rs"]
pub mod audio;
#[path = "com.rs"]
pub(crate) mod com;
#[path = "mf.rs"]
mod mf;
#[path = "stream.rs"]
mod stream;
#[path = "writer.rs"]
mod writer;

pub use com::{error_code, start_media_foundation, startup_steps};
pub use mf::{AudioDecoder, Demuxer, Packet, VideoDecoder, VideoFrame};
pub use writer::MediaWriter;
