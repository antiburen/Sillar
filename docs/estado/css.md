# css

**Resumen:** Parser, selectores nivel 4, cascada con capas, valores computados, invalidación, CSSOM y hoja UA.

Cifras con 50 000 elementos y 5 000 reglas: primer cálculo 400 ms, cambio de clase en un elemento menos de 0,1 ms,
777 bytes de estilo por elemento. `:visited` solo afecta a colores de pintura y nunca es visible para los scripts.
Las reglas se indexan por la clave más selectiva de su sujeto: entre varias clases, la que menos reglas comparten, y
un elemento personalizado antes que una clase de más de 32 reglas. Así las hojas encapsuladas por clases (Polymer con
Shady CSS, como YouTube: `.titulo.style-scope.ytd-video-renderer`) no hacen que cada elemento pruebe todas las reglas de
su componente: con 20 componentes de 40 reglas, de 368 429 selectores probados a 9 029. Los candidatos ya no se ordenan.
Una hoja de autor que se añade al final (sin capas) amplía la tabla de reglas en vez de rehacerla.

Recálculo en paralelo (estudiado y descartado por ahora): el estilo va en el hilo principal, como en Blink. Repartir el
emparejado de selectores entre hilos exigiría una tabla de átomos compartida (hoy es `thread_local` en `sillar-dom`), un
`Document` sin `RefCell`, `Arc` en la tabla de reglas, los selectores y los bloques de declaraciones, y una foto `Sync` de
los estados; la cascada, además, `ComputedStyle` en `Arc` en css, layout y engine. En YouTube el estilo es un 28 % de la
tarea larga tras abrir un vídeo (el emparejado, un 60 % de eso): el techo sería un 12-20 % de esa tarea, con el riesgo
de ralentizar el caso de un solo hilo. Lo que ya podía ir fuera del hilo principal (forma del texto, imágenes, pintado)
no llega al 1 % de su tiempo.

`corner-shape` (css-borders-4): `round`, `scoop`, `bevel`, `notch`, `square`, `squircle` y `superellipse()`, con sus
longhands físicas y lógicas, las abreviaturas `corner-*-shape`, `corner-shape` y las que llevan además el radio
(`corner`, `corner-<lado>`, `corner-<esquina>`). Siguen la forma el fondo, los bordes, `outline`, `box-shadow`, los
recortes de `overflow`, `background-clip`, `backdrop-filter`, imágenes, vídeos, lienzos, los marcos y la puntería. Las
formas que no son `round` se pintan con trazados (crate `sillar-corners` y `compose/src/shaped.rs`), sin cambiar el
formato de la lista de pintado; con `round` todo va como antes. No la siguen: la caja de referencia de `offset-path` ni
de `shape-outside`, ni los recortes de los antepasados de un marco de otro proceso (ya pasaba con las redondeadas). Tampoco
hay `border-top-radius` y las demás abreviaturas de radio de un lado. Los marcos de otro proceso solo se recortan
si la forma no es `round`, sin suavizado en el borde. Sin medir contra WPT.

CSSOM: cada regla que se aplica tiene su interfaz (`CSSMediaRule`, `CSSImportRule`, `CSSKeyframesRule`,
`CSSNestedDeclarations`...), con `insertRule`/`deleteRule` en hojas y grupos, listas vivas, un solo objeto por regla y
`MediaList` que se escribe. `CSS.supports()` y `@supports` (con `selector()` y `at-rule()`) solo dicen que sí a lo que
tiene efecto: no a `::first-line`, `::first-letter`, `::backdrop`, `::file-selector-button`, `::-webkit-*` sin más,
`:playing` ni `:paused`, que se analizan pero no hacen nada. `element.style` y `getComputedStyle` enumeran lo que se
entiende de lo que enumera Chrome.

`sibling-index()` y `sibling-count()` cuentan los elementos hermanos del árbol (el anfitrión de una sombra no cuenta
los de otro árbol) y se rehacen al insertar o quitar hermanos, también en las animaciones. Desde una hoja de fuera del
árbol del elemento (`::part`, `:host` desde otra sombra) valen 0, como dice la norma (Chrome cuenta). No valen en
descriptores ni en `@page`.

`@function` (css-mixins-1): parámetros con tipo y valor por defecto, `result`, variables locales, `@media`,
`@supports` y `@container` dentro, capas, ámbito de sombra, ciclos y CSSOM (`CSSFunctionRule`,
`CSSFunctionDeclarations`, `CSSFunctionDescriptors`). Cada propiedad admite 1024 llamadas y 96 anidadas. Siguiendo la
letra de la norma, omitir un parámetro sin valor por defecto no invalida la llamada (Chrome sí). `revert` y
`revert-layer` devueltos por una función valen como `unset`. No hay `@mixin`, ni `if()`, `attr()` o `inherit()` dentro.

`text-box-trim`, `text-box-edge` y `text-box` recortan la primera y la última línea de un bloque, también las de sus
primeros y últimos hijos en flujo si no hay relleno ni borde en medio. `auto` vale `text`, y las líneas ideográficas
son las del cuadrado `em` (no se lee la tabla `BASE`). En una caja en línea recorta su fondo y su borde, no la línea. No
se recortan las columnas de multicol una a una, ni las líneas de un elemento flexible porque lo pida su contenedor. Con alguna caja recortada en la página,
el diseño no reutiliza medidas.

`reading-flow` (`source-order`, `flex-visual`, `flex-flow`, `grid-rows`, `grid-columns`, `grid-order`) y
`reading-order` cambian el orden del tabulador; cada hijo del contenedor lleva lo suyo junto. Sin árbol de
accesibilidad no hay orden de lectura para lectores de pantalla. No hay `grid-lanes`, y un `display: contents` no es
una parada del tabulador. El recorrido desde un botón con `popovertarget` no salta a su `popover` (tampoco sin
`reading-flow`).

`calc-size()` (css-sizing-4) en `width`, `height`, sus mínimos y máximos y `flex-basis`, con
`interpolate-size: allow-keywords` para animar entre una palabra clave y una longitud. La caja se mide como diría
la base y el resultado pasa por la cuenta. No vale `sign(size)`, en un elemento reemplazado un `height` con
palabra clave no pasa por la cuenta y lo que sale de animar no se escribe como en Chrome.

El valor calculado de una abreviatura se compone de los de sus partes. Los bordes, `outline` y `background` se dan
enteros (`0px none rgb(0, 0, 0)`), como los leen las webs; las demás, en su forma más corta (`list-style` `disc`,
`flex-flow` `row`, `offset` `normal`, `grid` `none`: Chrome escribe otras, y la de `grid` no vale como CSS). Con
listas de longitudes distintas, las capas de `background` y `mask` son tantas como imágenes (Chrome, a veces más).
`top`, `right`, `bottom`, `left` y los márgenes `auto` en flujo se leen usados (los márgenes de una absoluta, no); una
absoluta se mide contra su rejilla y no contra su área, y contra el bloque aunque la contenga una caja en línea.
`text-decoration-thickness: from-font` se lee como `auto`; y `medium` se guarda como `3px`, así que al escribir `3px`
en `column-rule` se calla (falla por eso una subprueba tentativa de `css-gaps`). En las listas de rayas, `thin` y `thick`
se escriben en píxeles.

CSS Typed OM (`sillar-webapi-typedom`): los valores y sus cuentas, las fábricas `CSS.px()`…, `attributeStyleMap`,
`CSSStyleRule.styleMap` y `computedStyleMap()`. Los mapas leen y escriben por el CSSOM, así que ven lo
declarado como él (`1in`, `250ms`, `bold`, `skewX()`), con los `calc()` de constantes simplificados. `computedStyleMap()`
da los valores de `getComputedStyle` (un borde sin estilo mide 0, no 3px). Escribir, comparar o convertir
un valor tiene un tope de trabajo (los operandos se comparten y crece en exponencial): pasado, `RangeError`. En un
worker están solo las clases que Chrome le da (valores y matemáticos, `skewX`/`skewY`), sin `CSS` ni mapas.

Custom Highlight API: `Highlight`, `CSS.highlights` (con `highlightsFromPoint`) y `::highlight()`, que pinta
`background-color`, `color` y `text-decoration` (heredados de elemento a elemento) sin rehacer el layout: los estilos
se calculan al pintar y solo si hay algo registrado. Sin `text-shadow`, `-webkit-text-stroke` ni `fill`/`stroke` en
ellos, ni `getComputedStyle(e, '::highlight(x)')`; dentro de los marcos no está comprobado.

Nombres con prefijo: como Chrome 159, ninguno de `-moz-` (propiedades, valores, selectores ni reglas) y de `-webkit-`
solo los suyos, con sus gradientes antiguos (`-webkit-linear-gradient`, `-webkit-radial-gradient`,
`-webkit-gradient()`). `-webkit-font-smoothing`, `-webkit-text-size-adjust` y `-webkit-tap-highlight-color` se
guardan y se leen: en Windows y con ratón tampoco cambian nada en Chrome (el resalte al tocar no se pinta). Tras un
`::-webkit-*` que no existe aquí se admiten sus estados (`::-webkit-scrollbar-thumb:hover`) para no perder el resto de
la lista de selectores.

Propiedades registradas (`@property` y `CSS.registerProperty`, con `CSSPropertyRule`): el valor se computa según la
sintaxis (longitudes en px con la fuente del elemento, colores, ángulos, listas...), lo que no la sigue vale como
`unset`, las animaciones y transiciones interpolan por tipo y las de `inherits: false` no llegan a los hijos: cada
elemento las guarda en una capa de su mapa de variables que no se hereda, así que cambiarlas en un antepasado no
recorre su subárbol. Las hojas de los árboles de sombra no registran, como en Chrome.

Propiedades con efecto propio de este módulo y de quien lo usa: `scroll-snap-type`/`-align`/`-stop` (con
`scroll-padding` y `scroll-margin`, rueda, teclas, barra y scripts), `overscroll-behavior` (rueda y teclas: un
contenedor, aunque no pueda moverse, no deja pasar el gesto a quien lo encierra; no hay rebote que quitar), `contain`, `contain-intrinsic-size`,
`content-visibility`, `-webkit-text-stroke`, `-webkit-text-security`, `text-emphasis` y las de SVG (`fill`, `stroke*`,
`stop-*`, `clip-rule`, `text-anchor`, `dominant-baseline`, `paint-order`, `marker*`, `mask-type`, `d`, `cx`, `cy`, `r`, `rx`, `ry`, `x`, `y`),
que van en la cascada como las demás; los atributos de presentación de SVG entran en ella con especificidad cero (`d`
no: lo lee quien lo dibuja).

Transiciones de vista del mismo documento (`document.startViewTransition`, `ViewTransition` con
`updateCallbackDone`, `ready`, `finished`, `skipTransition`, `types`, `transitionRoot` y `waitUntil`; `:active-view-transition` y `-type()`;
`view-transition-name` (con `match-element`), `view-transition-class` y los pseudoelementos `::view-transition*` con sus animaciones por
defecto). Los nombres son de árbol: la transición del documento solo toma los que da una regla suya (también con
`::part()`), no los de las hojas o el `style` de una sombra, `match-element` incluido (Chrome sí toma este). Los de
`scroll-timeline` y `view-timeline` se ven desde su árbol y los de dentro (Chrome los ve también desde fuera).
Las fases, la hoja y la composición están en `sillar-view-transition`; el guion, en
`sillar-webapi-view-transition`. La imagen de antes no es un mapa de bits sino las órdenes de pintado del elemento,
grabadas quietas (el vídeo como imagen, los lienzos WebGL que van como capa, copiados) y sin los efectos ni recortes
de sus antepasados; los elementos vivos de después se pintan en su grupo. Mientras se cambia el documento la pantalla
se queda como está (como mucho 4 s) y el ratón va a la raíz; se descartan las transiciones con nombres repetidos o
más de 256, al cambiar el tamaño de la ventana o al ocultarse la página. Un documento que no las usa no calcula ni
guarda nada suyo. Durante la transición, `getComputedStyle`, `element.animate()` (la transición espera también a esas
animaciones), `getAnimations()` y los sucesos de animación ven los pseudoelementos con su nombre. Pendiente:
- Las transiciones de un elemento (`Element.startViewTransition`); `view-transition-name: auto` (Chrome tampoco lo
  admite). De `types`, a los selectores llegan 1024 como mucho. Lo de las transiciones entre documentos está en
  `sillar.md`.
- De un pseudoelemento de transición que no existe (sin transición, o con un nombre que no tiene),
  `getComputedStyle` da los valores de la hoja del navegador, como la norma y Chrome; no le aplica las reglas de la
  página. Como con los demás pseudoelementos, sin los `::` delante (o con uno solo) se toma igual por el
  pseudoelemento, y la norma dice que sin dos puntos es el elemento.
- En la imagen de antes, un `<iframe>` y un vídeo que se decodifica en la GPU salen en blanco, y lo que pinta a más
  de 64 px de la caja (sombras muy grandes) se corta. Durante la animación la página no se desplaza sola en el
  compositor.

No soportado o pendiente:
- **Incumplimiento pendiente:** el `@font-face` de un árbol de sombra se ignora, como en Chrome. css-scoping-1 lo hace
  de árbol (vale en esa sombra y en las de dentro): `font-family` tendrá que llevar su árbol, y la tabla de fuentes ir
  por árbol y familia, también en canvas y en `document.fonts`.
- CSSOM: las reglas desconocidas no se ven. `CSSPageRule` no tiene reglas de margen (no se pintan, así que no hay
  `CSSMarginRule`), y sin `@counter-style`, `@font-feature-values`, `@font-palette-values` ni `@position-try`
  tampoco sus interfaces; `CSSContainerRule` admite una sola condición. No hay
  `CSSStyleProperties` ni `CSSFontFaceDescriptors`. `cssText` sangra los grupos anidados y escribe `@keyframes nombre {`
  algo distinto que Chrome. No se pueden insertar más reglas anidadas que las que admite el análisis
  (`HierarchyRequestError`).
- Anidamiento: un selector que, contando las listas que nombra con `&`, pase de 4096 partes no es válido y su regla se
  descarta con las de dentro (Chrome la admite). Cada nivel con dos `&` multiplica lo que cuesta recorrerlo.
- `@counter-style`, `@scope`, `@starting-style`; `style()` y `scroll-state()` en `@container`.
- Espacios de nombres: el DOM solo distingue HTML, SVG y MathML, así que un selector de tipo `p|e` con otro URI no
  elige nada (los de atributo `p|a` sí van por URI), y el universal implícito (`.a`) no recibe el predeterminado.
- Chrome tiene y aquí faltan: `app-region`, `box-decoration-break`, las cajas flexibles de 2009 (`-webkit-box-*` salvo
  `-webkit-box-orient`), `-webkit-box-reflect`, `-webkit-mask-box-image*`, `-webkit-border-*-spacing`,
  `-webkit-column-break-before`/`-after`, `-webkit-perspective-origin-x`/`-y`, `-webkit-transform-origin-x`/`-y`/`-z`,
  `-webkit-user-drag`, `-webkit-user-modify`, `-webkit-locale`, `-webkit-rtl-ordering`, `-webkit-text-combine`,
  `-webkit-text-decorations-in-effect`, `-webkit-hyphenate-character`, `initial-letter`,
  `print-color-adjust`, `ruby-position`, `text-autospace`, `font-language-override`,
  `-webkit-cross-fade()`, `-webkit-line-break: after-white-space`, `:-webkit-drag`, `:-webkit-full-page-media`,
  `:-webkit-full-screen-ancestor`, `:window-inactive`, el estilo de las barras de desplazamiento y de las partes de los
  controles (`::-webkit-scrollbar`, `::-webkit-slider-thumb`...) y la consulta `(-webkit-transform-3d)`.
- `mask-mode` (las máscaras solo usan el canal alfa), `offset-*`; de `font-variant`
  no hay `font-variant-alternates` (ni `@font-feature-values`), `-position` ni `-emoji`.
- `scroll-snap`: no hay `pair`; los elementos ajustados son cajas de elemento (no pseudo-elementos); si al colocar de
  nuevo el ajuste mueve el desplazamiento, no hay `scroll` ni `scrollend`; un area mayor que el puerto admite
  posiciones que la norma descarta a favor de otra; las posiciones no tienen en cuenta
  las transformaciones ni el `writing-mode` de `body` para el documento. `scrollIntoView` se aplica en la siguiente pasada del motor, no de inmediato.
- `scrollsnapchange`/`scrollsnapchanging`: segun la norma, y a diferencia de Chrome, todo cambio de destino se anuncia
  antes con `scrollsnapchanging` (tambien al cargar, al quitar o poner `scroll-snap-type` y al recuperar la caja) y
  `SnapEvent` se puede construir. A proposito contra el IDL publicado: los manejadores son `onscrollsnapchange` y
  `onscrollsnapchanging`, como los sucesos, no `onsnapchanged`/`onsnapchanging`.
- `content-visibility: auto` contiene como en el estándar, pero no deja de calcular ni pintar lo que está fuera de la
  vista (es una optimización); `hidden` no pinta.
- `text-emphasis`: en escritura vertical la marca sigue `over`/`under`; `left` y `right` de `text-emphasis-position`
  no se miran.
- SVG: de `vector-effect` solo `non-scaling-stroke`; no hay `baseline-shift`, `alignment-baseline`, `flood-*`, `lighting-color` ni
  `shape-rendering` (`color-interpolation` solo cuenta en los gradientes, como atributo o en `style`); `width` y `height` de CSS no dan tamaño a las formas.
- `attr()` fuera de `content`, `dir=auto`.
- `clip-path: url()` de un `<clipPath>` de otro archivo.
- Estilos encapsulados: hojas por árbol de sombra (`<style>` y `adoptedStyleSheets`), `:host`, `:host()`,
  `:host-context()`, `::slotted()`, `::part()` (también `:host::part()` y a través de `exportparts`) y orden de los
  contextos de encapsulado; la herencia sigue el árbol aplanado. Las dependencias de las hojas de sombra no se registran: un cambio en un elemento de un
  árbol de sombra, anfitrión o asignado a un slot recalcula su subárbol; `:host-context()` no se invalida al cambiar
  los ancestros del anfitrión.
- Lo declarado se relee como en Chrome (`1in`, `250ms`, `bold`, `calc()` simplificado), aunque se compute igual que
  otra escritura. Falta en `grid`, `grid-template`, `offset` y `border-image`, que dan el valor analizado (`96px` por
  `1in`).
- Invalidación acotada: un cambio de clase, id o atributo recalcula solo los elementos que pueden ser sujeto de los
  selectores afectados (`.abierto .menu` en `<html>` recalcula los `.menu`); un estado (`:hover`...) pedido junto a un
  nombre solo afecta a quien lo tiene; dentro de `:has()`, solo a las posibles anclas entre los ancestros y sus hermanos
  anteriores (y, si van seguidos de `+`/`~`, a sus hermanos posteriores); una hoja nueva o retirada cuyas reglas exigen
  todas algún nombre, son `:root` o cualquier hijo o descendiente de un nombre (`.menu > *`), solo a esos elementos (las
  `@font-face` no recalculan nada y las `@keyframes`, la raíz); insertar o quitar un nodo cuando solo hay dependencias del
  hermano contiguo (`+`, `:first-child`, `:last-child`, `:only-child`), a ese hermano y, de su subárbol, a los que
  pueden ser sujeto. Recalculan todo: hojas con capas, importaciones, anidamiento o `:has()`, y reglas cuyo sujeto no
  exige nombre (`*`) cuando cambia algo de lo que dependen.
- Si a un elemento solo le cambian variables (`--x`) o `visibility`/`pointer-events`, sus descendientes que no usan
  esas variables (con `var()`, por nombre) ni declaran esas propiedades las copian sin pasar por la cascada; los que
  declaran variables propias rehacen solo su mapa, y los que piden con `inherit` algo que no se hereda tambien las
  copian si al padre no le cambio nada mas. Las dependencias de hermanos dentro de un `:has()` las atienden sus anclas. Un `:has()` fuera
  del sujeto (`body:has(.x) .item`) y los cambios entre hermanos que bajan (`.a ~ .b .c`) recalculan del subárbol
  solo a los posibles sujetos; con un sujeto sin nombre tras un `:has()` (`.b > *`), el subárbol del compuesto de su
  izquierda. Cambiar un atributo, clase o id de un elemento que no puede cumplir el compuesto del
  `:has()` que lo pide (`:has(.precio[style])` y el `style` de otro elemento) no busca anclas. Si el sujeto no tiene nombre tras una dependencia de
  hermanos (`.card:first-child .t + *`), se recalculan los que siguen a un `.t` (o el subárbol de los `.t` con `>` o
  descendiente); los sujetos de esos subárboles se buscan una vez por pasada.
- Como en Blink, al comparar se apunta en cada padre si sus hijos dependen de su posición (`:nth-child`,
  `:last-child`...) o de un `+`/`~`. Insertar o quitar un hijo solo hace mirar a sus hermanos bajo esos padres, y
  por `+`/`~` solo si el nodo, o el elemento que queda antes del hueco, puede cumplir el compuesto de la izquierda
  (`.t` en `.t ~ .s`). Las marcas no se quitan aunque dejen de hacer falta.
- Insertar o quitar texto solo afecta a `:has()` si hay `:empty` dentro de él. Si a un elemento solo le cambia lo que
  no se hereda, de sus hijos se recalculan los que lo piden con `inherit`.
- En árboles de profundidad extrema, los selectores con búsquedas largas dejan de coincidir al agotar su presupuesto.
