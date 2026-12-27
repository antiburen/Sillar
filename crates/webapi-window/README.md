# sillar-webapi-window

Las interfaces de `Window`: `Window`, `Location`, `Navigator`, `Screen`, `ScreenOrientation`, `MediaQueryList`,
`Console`, `NetworkInformation`, `UserActivation`, `BarProp`, los dialogos y `print()`. Salio de `sillar-webapi-core`
para dejarle sitio (docs/CRATE-SPLIT.md): el nucleo lo llama por sus enganches (`areas.rs`, `WindowApi`). La identidad,
el reloj, la navegacion y lo que comparte con los workers (`window_api.rs`) siguen en el nucleo.

## Dependencias permitidas
`sillar-css`, `sillar-js`, `sillar-webapi-host`, `sillar-webapi-core`.

## Interfaz publica
Ninguna para integradores: la fachada `sillar-webapi` es el unico usuario.

## Invariantes de seguridad
- `navigator` da valores genericos; no se enumeran fuentes ni hardware.
- Los metodos de un `Location` aplicados al de otra ventana se niegan como cualquier acceso entre origenes.

## Como se prueba
`cargo test -p sillar-webapi` y las suites `html/browsers` y `console` de web-platform-tests.

## Archivos clave
`src/window_api.rs`.
