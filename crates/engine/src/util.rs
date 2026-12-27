//! Utilidades: conversion de colores, y las URL `data:` de `rsm-url`.

pub(crate) use rsm_url::data::data_url;

// Recortes y espacios de texto, en `rsm-editing` (los usa la edicion de formularios).
pub(crate) use rsm_editing::util::{collapse, trim, truncate};

pub(crate) use rsm_engine_paint::color;
