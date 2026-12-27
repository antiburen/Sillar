# sillar-webapi-cache

Cache Storage para scripts: `caches`, `CacheStorage` y `Cache`. La API esta en JavaScript (`cache.js`) y habla
con el motor del navegador (`sillar-cache`) por mensajes en el formato de `sillar-cache-wire`. El nucleo
(`sillar-webapi-core`) lo instala por su enganche (`areas.rs`) y la fachada `sillar-webapi` le entrega las respuestas.

## Dependencias permitidas
`sillar-idb` (solo la corriente `tlv`), `sillar-cache-wire`, `sillar-js`, `sillar-webapi-host`, `sillar-webapi-core`. Nunca
`sillar-cache` (`pruebas/capas.txt`).

## Interfaz publica
Ninguna para integradores: lo marcado `#[doc(hidden)]` es interno de sillar-webapi.

## Invariantes de seguridad
- Solo en contexto seguro y con origen no opaco; la particion la pone el navegador, nunca la pagina.
- Nada sale hacia el navegador sin pasar los limites de `sillar-cache-wire` (cuerpos, lotes, cabeceras, nombres,
  `Cache` abiertos y bytes sin respuesta): el navegador expulsa al renderer que se los salta.
- Las respuestas del navegador se validan; una ilegible o a una peticion que no se hizo deja de escucharse.

## Como probarlo
Por la fachada: `cargo test -p sillar-webapi --test cache` (con un `sillar_cache::Engine` en el mismo hilo).

## Archivos clave
`src/cache.rs`, `src/cache.js`.
