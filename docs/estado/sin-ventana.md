# Sin ventana y servidor MCP

Uso y limites, para quien lo usa: `docs/HEADLESS.md`.

## Reparto
- `sillar-headless`: linea de ordenes (`--headless`, `mcp`, `--version`, `--help`), perfil temporal, lo que se hace
  con una pagina y el `Driver` de MCP. Un hilo decide y pide cada paso al de la interfaz (`Shell`).
- `sillar-mcp`: protocolo, herramientas y topes; no sabe de ventanas. El JSON, `sillar_codec::json`.
- `sillar` (`unattended.rs`): la implementacion de `Shell`. La aplicacion corre entera con las ventanas sin ensenar
  (`sillar_sys::window::set_headless`), la ventana sin barras y la interfaz como en el modo de prueba (nada del equipo:
  audio a un sumidero, portapapeles en memoria, sin llaves, ubicacion ni camara).

## Como
- Lo que se lee de la pagina se evalua con `ToRenderer::TestEval` y vuelve por su consola con una marca aleatoria, a
  trozos (la consola corta a 4096). No hay mensajes nuevos entre procesos. Cada resultado se guarda con su pagina:
  una pestana no contesta por otra.
- La entrada va por la ventana, como la del usuario; las combinaciones que la interfaz usaria para si van solo a la
  pagina.
- Carga acabada: `load`, sin peticiones de la pagina (`fetch_threads`) y sin cambios en el DOM 150 ms (120 ms tras
  pulsar o teclear), o 3 s despues de cargar. Una pagina sin scripts ni marcos acaba al cargar, y una con
  scripts, sin marcos, en 10 ms si el motor dice que no les queda nada que hacer en medio segundo (`NEXT_TASK`).

## No soportado
- WebGL (sin proceso de GPU), marcos de otro origen en `snapshot`/`read_page`/`evaluate`, documentos sin scripts
  (`data:`, que en Sillar no los ejecuta; visor de PDF) salvo captura y PDF, descargas, varias peticiones a la vez, `notifications/cancelled`.
