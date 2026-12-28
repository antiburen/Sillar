//! Instrucciones de la CPU tras APIs seguras: pistas de cache (`prefetch`), SIMD (`simd`) y los nucleos de cifrado
//! (`aes`, `ghash` y `sha`).
//!
//! Es uno de los pocos crates con `unsafe` (ver `docs/RULES.md`, regla 3), y solo por instrucciones de la CPU:
//! nada del sistema operativo (eso es `sillar-sys`), para que funcione igual en Windows y en Linux. Cada bloque
//! `unsafe` lleva `// SAFETY:` (clippy lo exige) y queda detras de una funcion segura: ningun llamador puede
//! causar comportamiento indefinido con argumentos validos de Rust.
//! Sin `std` (`#![no_std]`, sin ningun `extern crate`): ni sistema de archivos, ni red, ni procesos. La CPU se
//! detecta con `CPUID` y `XGETBV` (modulo `cpu`).
#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks, clippy::missing_safety_doc)]

#[cfg(target_arch = "x86_64")]
pub mod aes;
#[cfg(target_arch = "x86_64")]
mod cpu;
#[cfg(target_arch = "x86_64")]
pub mod ghash;
pub mod prefetch;
#[cfg(target_arch = "x86_64")]
pub mod sha;
#[cfg(target_arch = "x86_64")]
pub mod simd;

/// Fuera de x86_64 los justificantes no tienen ningun valor: `detect()` da `None`, quien llama va por su camino
/// portable y lo que declara `simd_fn!` se compila sin cuerpo, porque nadie puede llamarlo. NEON entraria aqui.
#[cfg(not(target_arch = "x86_64"))]
pub mod simd {
    macro_rules! ausente {
        ($($name:ident),+) => {$(
            /// El justificante de x86_64: aqui no existe ninguno.
            #[derive(Clone, Copy, Debug, PartialEq, Eq)]
            pub enum $name {}

            impl $name {
                pub fn detect() -> Option<$name> {
                    None
                }
            }
        )+};
    }
    ausente!(Ssse3, Sse41, Avx2);

    impl Avx2 {
        pub fn sse41(self) -> Sse41 {
            match self {}
        }
        pub fn ssse3(self) -> Ssse3 {
            match self {}
        }
    }

    impl Sse41 {
        pub fn ssse3(self) -> Ssse3 {
            match self {}
        }
    }

    /// La misma firma que en x86_64; el cuerpo no se compila.
    #[macro_export]
    macro_rules! simd_fn {
        (
            $(#[$meta:meta])*
            $vis:vis fn $name:ident $(<$(const $g:ident : $gt:ty),+ $(,)?>)? ($token:ident; $($arg:ident : $ty:ty),* $(,)?) $(-> $ret:ty)? $body:block
        ) => {
            $(#[$meta])*
            #[inline]
            $vis fn $name $(<$(const $g: $gt),+>)? (token: $crate::simd::$token, $($arg: $ty),*) $(-> $ret)? {
                $(let _ = $arg;)*
                match token {}
            }
        };
    }
}

pub use prefetch::prefetch_read;
