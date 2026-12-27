# Accesibilidad

**Resumen:** Solo existe el modelo común (`sillar-a11y`). Nada está conectado: el navegador todavía no tiene árbol de
accesibilidad y un lector de pantalla no puede leer ni las páginas ni la interfaz.

## Lo que hay (`sillar-a11y`)
- Modelo de nodo: rol, estados, rectángulo, propiedades, relaciones y contenido (elemento, texto con sus trozos de
  línea, o secreto). Un campo secreto solo guarda cuántos caracteres tiene: el modelo no tiene dónde poner su valor, y
  el rol de campo de contraseña no admite otra cosa.
- Cambios, codificación propia en mensajes de 1 MiB como mucho y validación en el navegador con topes. Aplicar cuesta
  lo recibido más lo que se quita, sin recursión.
- Árbol de una pestaña: un árbol por documento, con los marcos cosidos por quien llama; padre, hijos y hermanos, foco,
  rectángulo en la vista y volcado de texto para las pruebas.
- Texto aplanado, por párrafo, línea, palabra y carácter. Las fronteras de UAX 29 las pone quien llama (las de
  `sillar-text`).
- El trait `Platform` para cada sistema, sin implementaciones.

## Decisiones del modelo
- Un nodo se quita dejando de nombrarlo en los hijos de su padre; no hay un cambio «quitar».
- Un nodo que cambia de padre se manda entero, con sus descendientes (como hace Chromium al reubicar). Los que no se
  mueven nunca cambian de hondura, así que la profundidad y los ciclos se comprueban solo en lo nuevo.
- Los anuncios que pasan de 10 por segundo y pestaña se descartan, sin expulsar al renderer: un navegador ocupado los
  recibe juntos aunque el renderer los haya espaciado.
- Pasarse del tope de la pestaña (500 000 nodos, 64 MiB) vacía ese documento sin expulsar al renderer, que no puede
  saber lo que ocupan los demás.
- Una relación a un nodo que no está no es un error: se ignora al leerla.
- Los roles son los concretos de WAI-ARIA 1.2 más `mark`, `sectionheader` y `sectionfooter` (HTML-AAM ya los usa), los
  de Graphics ARIA y los `html-*` de HTML-AAM sin rol de ARIA que necesitan objeto propio. No tienen nodo propio
  `abbr`, `cite`, `kbd`, `var`, `rp`, `rt`, `map` ni `br`.

## Medido
`cargo run --release -p sillar-a11y --example medir`, en un equipo cargado, mínimo de varias repeticiones; páginas
sintéticas con textos de 55 bytes. No incluye calcular el árbol (eso es del motor, que no existe aún).

| | 5 000 nodos | 50 000 nodos |
|---|---|---|
| En el cable | 355 KB (1 mensaje) | 3,6 MB (4 mensajes) |
| Memoria privada por árbol | 1,46 MB | 13,6 MB |
| Codificar | 0,24 ms | 4 ms |
| Primer árbol (leer, validar y montar) | 2,6 ms | 43 ms |
| Cambio de dos textos | 0,7 µs | 0,7 µs |
| Texto aplanado entero | 0,9 ms | 17 ms |

## Falta
- Roles y nombres calculados desde el DOM (HTML-AAM, ACCNAME), estados y anuncios: motor.
- Mensajes, ruta, marcos y niveles: protocolo, renderer y host.
- UI Automation y AT-SPI, árbol de la interfaz del navegador y sus acciones.
- Posiciones por carácter, rectángulos de un tramo de texto y prueba de puntería.
- `WAI-ARIA 1.2`, la recomendación, no se pudo descargar; la lista de roles se cotejó con el borrador 1.3.
