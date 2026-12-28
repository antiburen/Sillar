# Accesibilidad

**Resumen:** En Windows un lector de pantalla puede ver y manejar la **interfaz** del navegador y las páginas internas
(ajustes, historial, descargas...). El contenido de las páginas web todavía no: es un nodo vacío con el título. No se ha
probado con ningún lector real. El cálculo del árbol de una página (`sillar-engine-a11y`: roles, nombres, estados, valores, tablas, rectángulos y anuncios)
existe, pero no está conectado.

## La interfaz (`sillar-chrome-a11y` y `crates/browser/src/reader.rs`)
- Quien pinta dice, en orden, lo que hay: zonas pulsables, textos y grupos. De ahí sale el árbol; no hay una segunda
  descripción de la ventana que se pueda desfasar. Pestañas (elegida, fijada, con sonido, cerrar), botones de la ventana,
  barra, dirección y sugerencias, marcadores, buscar, menús, burbujas, permisos, diálogos y páginas internas.
- Se crea cuando alguien pregunta (`WM_GETOBJECT`). Antes, al pintar solo se mira una marca; después, el árbol se rehace
  únicamente si lo pintado cambia y se mandan los nodos que cambian.
- Pulsar y escribir pasan por los mismos sucesos que el ratón y el teclado, con los mismos plazos de las preguntas.
  Cada fila se identifica por lo que representa (la entrada, la descarga, la regla), no por su puesto: un nodo guardado
  de una fila que ya no está no hace nada, y lo que se comprueba es el mismo elemento que se pulsa.
- **A propósito**, el lector solo no puede aflojar una protección, conceder acceso ni sacar o entregar datos guardados
  (`crates/browser/src/reader_policy.rs`, sin ramas `_`): permisos y descargas múltiples, ventanas emergentes y
  autorrelleno; dar archivos, reenviar un formulario o entrar con el usuario o la contraseña guardados; actualizar una
  contraseña guardada, cambiarle el usuario o importar; seguir por HTTP; quitar o
  rebajar «Bloquear» o «Borrar al cerrar» y lo que olvide bloqueos; permitir más cookies de terceros, scripts, WebM,
  GPU, archivos o PDF; seguir donde se dejó, guardar formularios o direcciones en incógnito, dejar de preguntar al
  descargar, de borrar al cerrar o de buscar actualizaciones; mostrar, copiar, exportar o editar a la vista una
  contraseña. Quitar o bloquear sí puede. En un acceso HTTP rellenado con algo guardado no toca ni los campos: moverían
  la parada y el siguiente Intro lo mandaría.
- Si es el lector quien deja el foco sobre algo de eso (páginas, menús y diálogos): no se lo quita a quien ha escrito
  hace menos de 2 s, e Intro y Espacio no actúan hasta que pasa 1 s sin teclas (cualquiera reinicia la cuenta). Moverse
  con el tabulador o las flechas, o pulsar con el ratón, lo hace del usuario (`crates/browser/src/reader_keys.rs`). Con un lector escuchando, lo mismo
  vale para un acceso HTTP que se abre ya rellenado.
- Con el puntero bloqueado por una página, lo que pide el lector llega a la interfaz, no a la página.
- Al negarse, el foco va a ese control y se anuncia que hay que pulsarlo en el teclado; en las preguntas de permiso el
  foco no se mueve y se anuncia `Alt+Mayús+A`. **Con el teclado aún no se llega** (se anuncia que hace falta el ratón)
  a las burbujas (información del sitio, terceros, zoom, descargas, marcador añadido), al botón de emergentes
  bloqueadas ni a la lista de autorrelleno. El campo de una contraseña guardada no recibe el foco (se vería en claro):
  se llega con Tab.
- Escribir desde el lector admite hasta 32 KiB. Las contraseñas solo dicen cuántos caracteres tienen; las guardadas,
  ni eso (siempre diez).
- A los tres minutos sin preguntas ni clientes de sucesos se deja de construir el árbol y se sueltan las copias; la
  siguiente pregunta lo vuelve a crear.
- Se anuncian las preguntas y diálogos al aparecer, las páginas que no cargan y las descargas acabadas.
- Modo de prueba: `arbol <archivo>` y `lector pulsar|foco|valor|apuntar|apuntado`.

### Lo que no hace
- De una página interna larga solo está lo que queda a menos de tres pantallas de lo que se ve.
- La pestaña elegida y la sugerencia marcada se dicen en la descripción: falta el patrón de selección de UI Automation.
- La tira de pestañas no se alcanza con el teclado (`F6` de Chrome).
- Ventanas flotantes de vídeo y de documento, etiquetas emergentes y el aviso de pantalla completa no salen.
- Las listas desplegables (`<select>`) las dibuja el renderer dentro de la página: van con su contenido.
- Un campo de una página interna que está fuera de la vista sale solo como texto hasta que se desplaza hasta él.
- El ajuste para activar siempre o nunca la accesibilidad.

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
  activo hasta que la aplicación lo duerme (`sleep`): los proveedores que un cliente conserve contestan vacío, y la
  siguiente consulta avisa para volver a construirlo.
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
- `Page::accessibility_tree` calcula el árbol entero cuando se pide; `Page::accessibility_changes` da a quien escucha
  solo lo que cambió (guarda él un `AccessibilityMemory`). Sin nadie que pida no se calcula ni se reserva nada.
  `get_computed_role` y `get_computed_label` solo existen en el corredor de pruebas.
- Qué entra: se excluye lo oculto (`display: none`, `visibility`, `content-visibility: hidden`, `aria-hidden`, `inert`,
  fuera de un diálogo modal, sin `slot`), se siguen `aria-owns` y las imágenes con mapa, y lo de adorno deja a sus hijos.
- Roles de WAI-ARIA, HTML-AAM, SVG-AAM, DPUB-ARIA y `math`; nombre y descripción según accname.
- Estados (el control nativo manda sobre ARIA), valores y rangos, nivel, posición y tamaño de conjunto, orientación e
  idioma.
- Tablas: índices de fila y columna, `rowspan`/`colspan`, cabeceras de cada celda (`headers`, `scope` y el algoritmo de
  HTML). Las `<table>` de maqueta no entran como tabla (heurística propia: la norma no la define).
- Rectángulo de cada nodo y trozos de línea de cada texto, con desplazamientos, recorte, transformaciones y escritura
  vertical.
- Anuncios de regiones vivas: `aria-live`, `alert`, `status`, `log`, `aria-atomic`, `aria-relevant`, `aria-busy`; 4 KiB
  y 10 por llamada como mucho; lo que vuelve a ponerse igual no se repite.
- Contraseñas (y lo que lo haya sido o se pinte con `-webkit-text-security`): solo su longitud.
- Topes: los nombres de una consulta comparten un presupuesto de trabajo proporcional al documento; al agotarse salen
  cortados. 8 MiB de nombres y descripciones por documento, además de los topes del modelo.

Sin hacer en el motor:
- **Los cambios incrementales no ahorran tiempo apenas**: solo se recalculan los nombres y descripciones afectados y
  solo se manda lo que cambia, pero papeles, estados, tablas y rectángulos se calculan para todo el documento. Con
  33 700 nodos, 0,30 s tanto el árbol entero como tras cambiar un párrafo. Para bajarlo hace falta que DOM, estilo y
  cajas digan qué se ha ensuciado.
- Solo el documento principal: los marcos no se cosen.
- Rectángulos por carácter (los pide A7), y líneas de los textos de más de 32 KiB (partidos en varios nodos).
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
- Conectar el árbol de las páginas: que la aplicación lo pida y atienda sus acciones.
- Mensajes, ruta, marcos y niveles: protocolo, renderer y host.
- Patrón de texto de UI Automation (posiciones por carácter y rectángulos de un tramo), `ExpandCollapse`, selección,
  rangos, desplazamiento, tablas y las relaciones entre elementos.
- AT-SPI (Linux).
- Probar con un lector de verdad. En las pruebas no se levanta nunca el suceso de foco ni un anuncio con texto: no está
  comprobado que un cliente los reciba.
- `WAI-ARIA 1.2`, la recomendación, no se pudo descargar; la lista de roles se cotejó con el borrador 1.3.
