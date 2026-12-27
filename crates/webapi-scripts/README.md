# sillar-webapi-scripts

Carga y ejecucion de scripts: los `<script>` de la pagina (clasicos, `async`, `defer`, modulos, mapas de importacion,
`document.write`, `import()`) y los workers (`Worker`, `SharedWorker`, el global de un worker, `importScripts` y su red,
que pasa por la ventana). Salio de `sillar-webapi-core` para dejarle sitio (docs/CRATE-SPLIT.md): el nucleo lo llama por
sus enganches (`areas.rs`, `Scripts`). El estado, el clonado estructurado y los mensajes entre hilos, los puertos, sus
limites y los `AudioWorklet` siguen en el nucleo.

## Dependencias permitidas
`sillar-url`, `sillar-dom`, `sillar-html`, `sillar-js`, `sillar-idb`, `sillar-sys` (el canal de un worker),
`sillar-webapi-host`, `sillar-webapi-core`.

## Interfaz publica
Ninguna para integradores: la fachada `sillar-webapi` es el unico usuario.

## Invariantes de seguridad
- Todo script pasa por la CSP (`script-src`, `worker-src`), antes de pedirlo y tras cada redireccion, y por Trusted
  Types en sus sumideros; las reglas son de `sillar-webapi-core` (`csp.rs`).
- Los limites (bytes de un script, workers por pagina, memoria y colas) estan en `sillar-webapi-core`.
- La red de un worker la hace la ventana que lo creo; el referente nunca es de otro origen que el del documento (lo
  comprueba el navegador).

## Como se prueba
`cargo test -p sillar-webapi` (`scripts.rs`, `modules.rs`, `workers.rs`, `worklet.rs`) y las suites `workers` y
`html/semantics/scripting-1` de web-platform-tests.

## Archivos clave
`src/scripts.rs`, `src/modules.rs`, `src/worker.rs`, `src/worker/`.
