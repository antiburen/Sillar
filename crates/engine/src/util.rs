//! Utilidades: conversion de colores, y las URL `data:` de `sillar-url`.

pub(crate) use sillar_url::data::data_url;

// Recortes y espacios de texto, en `sillar-editing` (los usa la edicion de formularios).
pub(crate) use sillar_editing::util::{collapse, trim, truncate};

pub(crate) use sillar_engine_paint::color;
