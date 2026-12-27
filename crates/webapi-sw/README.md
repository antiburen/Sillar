# sillar-webapi-sw

Service workers para scripts: `navigator.serviceWorker`, `ServiceWorkerRegistration` y `ServiceWorker` en las
ventanas, y `ServiceWorkerGlobalScope` y `ExtendableEvent` en el hilo de un service worker. La API esta en
JavaScript (`sw.js`) y habla con el registro del navegador (`sillar-sw`, en `sillar-host`) por los mensajes de
`sillar_sw::op`. El nucleo (`sillar-webapi-core`) lo instala por su enganche (`areas.rs`) y arranca el hilo
(`worker/service.rs`); la fachada `sillar-webapi` le entrega las respuestas.

## Dependencias permitidas
`sillar-idb` (solo la corriente `tlv`), `sillar-sw` (codigos y forma de los mensajes), `sillar-js`, `sillar-webapi-host`,
`sillar-webapi-core` (`pruebas/capas.txt`).

## Interfaz publica
Ninguna para integradores: lo marcado `#[doc(hidden)]` es interno de sillar-webapi.

## Invariantes de seguridad
- Solo si el integrador lo ofrece (opcion apagada): sin ella no existe nada, ni `navigator.serviceWorker`.
- En una ventana, solo en contexto seguro y con origen no opaco; la particion y el origen los pone el navegador.
- Nada sale sin pasar `sillar_sw::op::check`, lo mismo que comprueba el navegador.

## Como probarlo
`cargo test -p sillar-browser --test service_worker` (con sus procesos, servidor en loopback).

## Archivos clave
`src/sw.rs`, `src/sw.js`.
