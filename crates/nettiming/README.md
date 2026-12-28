# sillar-nettiming

Los tiempos y tamanos que mide `sillar-net`, pasados al protocolo para Resource Timing y Navigation Timing. Lo usa
`sillar-host`, sin E/S.

## Dependencias permitidas
`sillar-net` (lo medido y las cabeceras), `sillar-protocol` (mensajes y topes) y `sillar-url` (origenes).

## Interfaz publica
`resource_timing`, `body_timing`, `navigation_timing`, `redirect_count` y `no_timing`.

## Invariantes de seguridad
- Lo que no pasa `Timing-Allow-Origin` o se bloquea sale opaco, tambien si vino de la cache.
- Los textos y tiempos salen acotados por los topes del protocolo.
- `#![forbid(unsafe_code)]`.
