# sillar-webapi-streams

Flujos para scripts (Streams Standard): `ReadableStream` (tambien de bytes, con lectores BYOB),
`WritableStream`, `TransformStream`, las estrategias de colas, `TextEncoderStream`, `TextDecoderStream`,
`CompressionStream` y `DecompressionStream`. Sustituye al `ReadableStream` basico de `sillar-webapi-core`: el
nucleo crea y lee los flujos de los cuerpos (`fetch`, `Response`, `Blob`) por los enganches que este crate
deja al instalarse (`areas.rs`, `streams_install`), y la fachada `sillar-webapi` lo registra.

`streams.js` no se evalua al crear la ventana o el worker: los 17 nombres globales son desde el principio
propiedades de datos, y la primera lectura de una (o de su descriptor) lo carga (o lo carga el nucleo cuando
necesita un flujo). Leer un cuerpo sin mirar `body` (`fetch().text()`, `json()`, `Blob.text()`) no lo carga.

## Dependencias permitidas
`sillar-codec`, `sillar-js`, `sillar-webapi-core`.

## Interfaz publica
`install` e `install_late`, para sillar-webapi; los topes `MAX_CODEC_BYTES` y `MAX_CODECS`.

## Invariantes de seguridad
- Los algoritmos estan en JavaScript (`streams.js`), que se evalua con la pagina ya en marcha. Las primitivas
  (`Promise`, `WeakMap`, las vistas, `MessagePort`, `Response`...) se toman antes de que corra (`intrinsics.rs`;
  lo que se instala despues de los flujos, con `install_late`). Los objetos internos no tienen prototipo, las
  listas internas tampoco, y las promesas internas se escuchan y se cumplen sin consultar `Promise.prototype` ni
  `Object.prototype`: ni un accesor ni un iterador que ponga la pagina ven transformadores, trozos o puertos. Lo
  prueba `crates/engine/tests/streams_internal.rs`; lo nuevo que se anada entra ahi.
- Un flujo transferido por `postMessage` se queda en su realm, bloqueado y canalizado a un `MessagePort`; al
  otro lado solo llegan copias de los trozos (clonado estructurado).
- Lo nativo es lo minimo: separar un `ArrayBuffer` y comprimir o descomprimir. Un flujo de compresion acumula,
  o uno de descompresion saca, como mucho `MAX_CODEC_BYTES` (contra bombas), y hay como mucho `MAX_CODECS`
  vivos por ventana.
- Los datos comprimidos vienen de la red o de la pagina: los descomprime `sillar-codec`, sin `unsafe`.

## Como probarlo
`cargo test -p sillar-webapi --test streams` y la suite `wpt-engine` (`streams`, `compression`,
`encoding/streams`).

## Archivos clave
`src/streams.js`, `src/lib.rs`, `src/intrinsics.rs`.
