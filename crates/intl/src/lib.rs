//! Datos y algoritmos de `Intl` (ECMA-402) que no saben nada del motor de JavaScript: los datos de CLDR y la UCD,
//! las etiquetas de idioma, la colacion, las reglas de plural, la segmentacion y el formato de numeros, listas y
//! fechas. Los objetos `Intl.*` estan en `sillar-js`.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

pub mod collator;
pub mod data;
pub mod datetime;
pub mod list;
pub mod locale;
pub mod locale_info;
pub mod names;
pub mod number;
pub mod pattern;
pub mod plural;
pub mod relative;
pub mod segmenter;
