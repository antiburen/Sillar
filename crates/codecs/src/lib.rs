//! Decodificadores propios de audio y video (los codecs de WebM y Ogg, AAC-LC, MP3 y FLAC).
//!
//! Escritos desde las especificaciones (RFC 6716 para Opus, ISO/IEC 14496-3 para AAC-LC, ISO/IEC
//! 11172-3 y 13818-3 para MP3, RFC 9639 para FLAC, la de Xiph para Vorbis I). Toda entrada es hostil: ni panicos ni reservas
//! dictadas por la entrada, y la aritmetica de punto fijo se hace con operaciones envolventes
//! explicitas donde la especificacion admite desbordamiento. SIMD solo por `rsm_arch::simd`.
#![doc(test(attr(forbid(unsafe_code))))]
#![forbid(unsafe_code)]

pub mod aac;
mod dsp;
pub mod flac;
pub mod mp3;
pub mod opus;
pub mod vorbis;
pub mod vp9;

#[cfg(test)]
/// Lo que no puede hacer su trabajo lo dice para `cargo x probar`: `println!` lo retiene el arnes
/// y contaria como superado.
pub(crate) fn omitida(motivo: impl std::fmt::Display) {
    let prueba = std::thread::current().name().unwrap_or("?").to_string();
    let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("OMITIDA {prueba}: {motivo}\n").as_bytes());
}
