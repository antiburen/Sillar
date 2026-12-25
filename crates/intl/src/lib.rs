//! Datos y algoritmos de `Intl` (ECMA-402) que no saben nada del motor de JavaScript: los datos de CLDR y la UCD,
//! las etiquetas de idioma, la colacion, las reglas de plural y la segmentacion. Los objetos `Intl.*` estan en
//! `rsm-js`.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

pub mod collator;
pub mod data;
pub mod locale;
pub mod locale_info;
pub mod plural;
pub mod segmenter;
