# sillar-webapi-fonts

Fuentes para scripts: `document.fonts` (`FontFaceSet` como conjunto) y `FontFace`. Salio de `sillar-webapi-core`
para dejarle sitio: el nucleo lo llama por su enganche (`areas.rs`, `fonts_install`) y la fachada `sillar-webapi`
lo registra. `document.fonts.ready` se cumple cuando no queda ninguna cara cargando con el documento ya
cargado; la vista avisa de cada cambio (`changed`) y de ahi salen `loading`, `loadingdone` y `loadingerror` y
las promesas de `load()`.

## Dependencias permitidas
`sillar-js`, `sillar-webapi-host`, `sillar-webapi-core`.

## Interfaz publica
Ninguna para integradores: lo marcado `#[doc(hidden)]` es interno de sillar-webapi.

## Invariantes de seguridad
- Solo enumera las caras `@font-face` del documento y las que crean sus scripts, nunca fuentes del sistema;
  las que solo tienen origenes `local()` se quedan en `unloaded` mientras la pagina no pida cargarlas (huella
  digital). Despues de `load()`, o con `local()` y `url()` juntos, el estado deja ver si la fuente local esta
  instalada, como en Chrome.
- Las claves de las caras son un contador opaco de la vista, nunca direcciones de memoria, y la cola JS usa
  los intrinsecos que guarda al instalarse (la pagina puede cambiar `Map.prototype.set` y similares).
- Las caras de script pasan por el analizador de CSS como una regla `@font-face` (una sola: el texto que
  cierre la regla y abra otra la invalida) y el motor limita cuantas hay.

## Como probarlo
Por el motor: `cargo test -p sillar-engine --test scripts document_fonts` y
`cargo test -p sillar-engine --test resources font`.

## Archivos clave
`src/lib.rs`.
