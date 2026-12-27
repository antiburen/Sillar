//! Lo que ganaria la GPU, medido: coste por fotograma de presentar una superficie a pantalla
//! completa por GDI (lo actual) frente a DirectComposition, y CPU de decodificar H.264 por
//! software frente a DXVA.
//!
//! Uso: `cargo run --release -p sillar-sys --example medir_gpu -- [video.mp4]`. Sin archivo genera
//! un H.264 de 1080p30 a 8 Mb/s con contenido en movimiento y ruido. Abre una ventana propia sin
//! activarla durante unos segundos y la cierra al acabar.

#[cfg(windows)]
mod windows;

#[cfg(windows)]
fn main() -> impl std::process::Termination {
    windows::main()
}

#[cfg(not(windows))]
fn main() {}
