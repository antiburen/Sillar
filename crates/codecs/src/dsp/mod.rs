//! Nucleos SIMD de los decodificadores de video (prediccion inter, filtro de bucle,
//! transformadas y sumas al destino) y de audio (`audio`) sobre `sillar_arch::simd`, sin `unsafe`. Cada uno da exactamente
//! el mismo resultado que su version escalar, que esta junto al decodificador que lo usa.

// Los bucles siguen los indices de las especificaciones, que son la referencia para revisarlos.
#![allow(clippy::needless_range_loop)]

#[cfg_attr(not(target_arch = "x86_64"), allow(unused_macros, dead_code))]
pub(crate) mod audio;
#[cfg_attr(not(target_arch = "x86_64"), allow(unused_macros, dead_code))]
pub(crate) mod kernels;
#[cfg_attr(not(target_arch = "x86_64"), allow(unused_macros, dead_code))]
pub(crate) mod lf16;
#[cfg_attr(not(target_arch = "x86_64"), allow(unused_macros, dead_code))]
pub(crate) mod mc;
#[cfg_attr(not(target_arch = "x86_64"), allow(unused_macros, dead_code))]
pub(crate) mod txfm_x8;
