# Accesibilidad

**Resumen:** Existen el modelo común (`sillar-a11y`), los proveedores de UI Automation de Windows (`sillar-sys-a11y`)
y el cálculo del árbol desde el documento (`sillar-engine-a11y`): qué nodos entran, roles, nombres y descripciones.
Nada está conectado: el navegador no pide el árbol ni crea ningún proveedor, y un lector de pantalla no puede leer ni
las páginas ni la interfaz. No se ha probado con ningún lector.

## Lo que hay (`sillar-a11y`)
- Modelo de nodo: rol, estados, rectángulo, propiedades, relaciones y contenido (elemento, texto con sus trozos de
  línea, o secreto). Un campo secreto solo guarda cuántos caracteres tiene: el modelo no tiene dónde poner su valor, y
  el rol de campo de contraseña no admite otra cosa.
- Cambios, codificación propia en mensajes de 1 MiB como mucho y validación en el navegador con topes. Aplicar cuesta
  lo recibido más lo que se quita, sin recursión.
- Árbol de una pestaña: un árbol por documento, con los marcos cosidos por quien llama; padre, hijos y hermanos, foco,
  rectángulo en la vista, puntería y volcado de texto para las pruebas. Foto inmutable para contestar desde otros hilos.
- Texto aplanado, por párrafo, línea, palabra y carácter. Las fronteras de UAX 29 las pone quien llama (las de
  `sillar-text`).
- El trait `Platform` para cada sistema.

## Lo que hay en Windows (`sillar-sys-a11y`, con `unsafe`)
- Proveedores de UI Automation de una ventana: árbol, identidad estable, nombres, tipo de control y, en páginas, rol y
  propiedades ARIA, estados, rectángulos, puntería, foco, `Invoke`, `Toggle` y `Value`, sucesos de estructura,
  propiedades y foco, y anuncios. Contraseñas: solo puntos.
- Hasta que alguien pregunta (`WM_GETOBJECT`) no se crea nada ni `update` hace foto alguna. Una vez preguntado, sigue
  activo hasta cerrar la ventana.
- Las preguntas llegan por hilos de UI Automation y leen una foto. Las acciones solo se encolan: quien las haga aplica
  las mismas comprobaciones que a un clic, y nada concede permisos.
- El suceso de pulsado lo levanta quien ha hecho la pulsación (`Platform::invoked`): levantado dentro de la propia
  llamada `Invoke`, con un cliente en el mismo proceso, no volvía.
- `SetFocus` sobre algo que no admite foco no hace nada.

## Cómo se presenta
- Aplicación, ventana e interfaz: **Sillar** (`PROGRAM_NAME`, `crates/sys-a11y/src/identity.rs`).
- **Provisional:** el documento web y sus elementos dicen `FrameworkId = "Chrome"` (`WEB_FRAMEWORK_ID`, mismo archivo).
  Con otro valor NVDA no aplica su trato de página web. Las páginas no pueden verlo. Para quitarlo: que NVDA reconozca
  `"Sillar"` junto a `"Chrome"` al elegir sus clases (`NVDAObjects/UIA/__init__.py`, dos condiciones), que esa versión
  esté extendida, probarlo, y poner `PROGRAM_NAME` en la constante.
- Ni con uno ni con otro hay todavía modo de navegación en NVDA: el documento necesita el patrón de texto.

## Lo que hay en el motor (`sillar-engine-a11y`)
- `Page::accessibility_tree` calcula el árbol entero cuando se pide; sin nadie que pida no se calcula ni se guarda nada.
  `get_computed_role` y `get_computed_label` solo existen en el corredor de pruebas.
- Qué entra: se excluye lo oculto (`display: none`, `visibility`, `content-visibility: hidden`, `aria-hidden`, `inert`,
  fuera de un diálogo modal, sin `slot`), se siguen `aria-owns` y las imágenes con mapa, y lo de adorno deja a sus hijos.
- Roles de WAI-ARIA, HTML-AAM, SVG-AAM, DPUB-ARIA y `math`; nombre y descripción según accname.
- Contraseñas (y lo que lo haya sido o se pinte con `-webkit-text-security`): solo su longitud.
- Topes: los nombres de una consulta comparten un presupuesto de trabajo proporcional al documento; al agotarse salen
  cortados. 8 MiB de nombres y descripciones por documento, además de los topes del modelo.

Sin hacer en el motor:
- Estados, valores, rectángulos, relaciones de tabla, texto por líneas, regiones vivas y cambios incrementales (cada
  petición calcula el árbol entero).
- Solo el documento principal: los marcos no se cosen.
- `aria-actions`, «nombre desde el encabezado», el rol `group` de `div` con `autofocus`/`draggable` y el `<legend>` de
  `<optgroup>` (todo ello aún en borrador).
- `get_accessibility_properties_for_element`.
- MathML más allá de `math` y su `alttext`.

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
sintéticas con textos de 55 bytes. No incluye calcular el árbol en el motor, que no está medido.

| | 5 000 nodos | 50 000 nodos |
|---|---|---|
| En el cable | 355 KB (1 mensaje) | 3,6 MB (4 mensajes) |
| Memoria privada por árbol | 1,6 MB | 14,6 MB |
| Codificar | 0,34 ms | 3,3 ms |
| Primer árbol (leer, validar y montar) | 1,7 ms | 38 ms |
| Cambio de dos textos | 0,7 µs | 0,7 µs |
| Texto aplanado entero | 0,7 ms | 17 ms |
| Foto para otros hilos (en cada cambio, si alguien escucha) | 0,08 ms | 4,4 ms |
| Puntería fallando en todo | 0,2 ms | 8,8 ms |

La foto copia el índice de nodos entero: en páginas enormes que cambian mucho habrá que compartirlo también.

## Falta
- Conectarlo: que el navegador cree la plataforma, mande el árbol y atienda las acciones.
- Estados, valores, tablas y anuncios: motor.
- Mensajes, ruta, marcos y niveles: protocolo, renderer y host. Volver a no hacer nada cuando el lector se va.
- Árbol de la interfaz del navegador y sus acciones.
- Patrón de texto de UI Automation (posiciones por carácter y rectángulos de un tramo), `ExpandCollapse`, selección,
  rangos, desplazamiento, tablas y las relaciones entre elementos.
- AT-SPI (Linux).
- Probar con un lector de verdad. En las pruebas no se levanta nunca el suceso de foco ni un anuncio con texto: no está
  comprobado que un cliente los reciba.
- `WAI-ARIA 1.2`, la recomendación, no se pudo descargar; la lista de roles se cotejó con el borrador 1.3.
