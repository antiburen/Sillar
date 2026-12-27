# sillar-headerpolicy

Lo que el navegador decide con las cabeceras de una respuesta, sin E/S: quien puede mostrar a quien dentro de un marco
(`X-Frame-Options`, `frame-ancestors`, `frame-src`, `object-src`) y las listas de la CSP que aplica a cada peticion. Lo
usa `sillar-host`, que le da las cabeceras que el mismo recibio; lo que toca la red (redirecciones, medios y workers) se
queda alli.

## Dependencias permitidas
`sillar-url` (URL y origen), `sillar-protocol` (destinos y topes) y `sillar-webapi-host` (la lectura y la comparacion de la CSP,
las mismas que usa el renderer).

## Interfaz publica
`embed`: `embedding_allowed`, `frame_src_allowed`, `object_src_allowed`. `csp`: `lists`, `allowed`, `socket_allowed`,
`document_headers`, `renderer_headers`, `inherited_headers`, `inheritable`, `add_meta_policy`.

## Invariantes de seguridad
- El renderer no participa: las cabeceras y los origenes los pone quien los recibio.
- Lo que no cabe se niega: unas politicas que pasan de los topes se cambian por una que lo niega todo, nunca se pierden.
- `#![forbid(unsafe_code)]`.
