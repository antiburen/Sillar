//! La ventana del navegador: su estado y sus eventos ([`window`]), y como se dibuja.

mod paint;
pub(crate) use paint::IDLE_COPY;
pub mod window;
