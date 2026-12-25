//! Lo que el navegador decide con las cabeceras de una respuesta, sin E/S: quien puede mostrar a
//! quien dentro de un marco ([`embed`]) y las listas de la CSP que aplica a cada peticion
//! ([`csp`]).
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

pub mod csp;
pub mod embed;
