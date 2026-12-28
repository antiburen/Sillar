# layout

**Resumen:** Bloque, inline, flotados, posicionamiento, flexbox, tablas, grid y multicolumna básica; incremental, con hit testing y orden de pintado.

En flex y grid, un tramo de texto solo con espacios en blanco no forma elemento aunque `white-space` los conserve, como manda
CSS. `-webkit-box` vertical con `-webkit-line-clamp` es un bloque con las líneas recortadas y sus hijos en línea siguen en
línea (Chrome lo da como `flow-root`).

Como en Blink, el viewport conserva sus barras entre pasadas cuando el contenido dobla su alto: una página larga no se
coloca dos veces (sin barra y con ella) en cada cambio.

Geometría comparada con Chrome 159 (tolerancia de 1 px) en una batería propia: 308 de 315 casos (98 %).
En casos aleatorios: 99,5 % en los pequeños, 97,3 % en los medianos y 92 % en los muy grandes.

Alineación (css-align-3): `justify-self` y `justify-items` en bloques y en cajas absolutas, `align-content` en bloques y
celdas, `safe` y `unsafe`, y el desbordamiento por omisión de lo absoluto, que se mete en su bloque contenedor.

Capa superior: los diálogos modales (`showModal`), los popovers abiertos y los elementos a pantalla completa se colocan contra el bloque
contenedor inicial (su `position` pasa a `absolute` si no es `absolute` ni `fixed`) y se pintan encima de todo, en el orden en que
entraron, cada uno con su `::backdrop` justo debajo. La raíz a pantalla completa se queda donde está.

Posicionamiento por ancla (css-anchor-position-1): `anchor-name`, `anchor-scope`, `position-anchor` (con el ancla
implicita del popover), `anchor()`, `anchor-size()`, `position-area`, `anchor-center`, el desplazamiento con el scroll del
ancla, `position-try` con `@position-try` y `position-visibility`. Una pasada: un ancla vale solo para las cajas que se
colocan despues de ella, asi que no hay ciclos; las alternativas se prueban al colocar y se acotan (32 por caja y un
tope de trabajo por pasada, `limits.rs`); el scroll puede pedir una pasada mas. No hay: `position-anchor: match-parent`,
`@container anchored()`, el ultimo desplazamiento recordado (las regiones de `position-area` se miden sin scroll), el
ambito de `anchor-scope` a traves de arboles de sombra ni con `display: contents`, anclas con transformaciones (cuenta
la caja sin transformar), ni multicolumna. El tamano desplazable del contenedor no sigue del todo a las cajas ancladas. En
escritura vertical las tacticas de vuelta son aproximadas y `vertical-lr`/`sideways-lr` no existen en el motor.

`line-break`: `auto` y `strict` aplican UAX 14 tal cual; `normal` y `loose` relajan lo que dice css-text-3 5.3 según el
`lang` del elemento. Con `loose` en chino o japonés no se parte junto a los prefijos y sufijos de anchura ambigua (`°`,
`‰`, `±`, `€`, `№`...): haría falta la propiedad East_Asian_Width=A, que las tablas no traen.

`text-wrap: balance` y `pretty` reparten las líneas como Chrome (menos hueco al cuadrado con las mismas líneas):
`balance`, el primer párrafo del bloque hasta un salto forzado, con seis líneas como mucho; `pretty`, las cuatro
últimas de cada párrafo que acabe en una palabra sola. No se aplican con flotados en medio del párrafo, palabras que
desbordan o `line-clamp` que corte. Diferencia conocida: Chrome no corta justo después de un `span` con `nowrap`
al equilibrar; aquí sí.

`shape-outside` (CSS Shapes 1) con `shape-margin` y `shape-image-threshold`: las cajas, `inset()`, `rect()`,
`xywh()`, `circle()`, `ellipse()`, `polygon()`, `path()`, `shape()`, degradados e imágenes por su alfa. Las líneas
rodean la forma, medida en una franja del alto de línea del bloque (una línea que lleve algo más alto puede pisarla).
La imagen se pide con CORS; sin permiso no hay forma. Se interpola entre formas de la misma función sobre la misma
caja. No hay `polygon(round …)` (CSS Shapes 2). Topes (`limits.rs`): 16 384 tramos por forma, 1 048 576 entre todas
las de la página, 64 millones de píxeles de alfa y 268 millones de tramos mirados por las líneas en cada
pasada; pasados, el flotado se rodea por su caja.

`zoom` (CSS Viewport 1): la cascada calcula como siempre y multiplica las longitudes del estilo usado; lo
computado (herencia, animaciones, `getComputedStyle`) no se multiplica. También los tamaños propios de imágenes,
`canvas`, vídeo y controles, el lienzo de un `<svg>`, los marcos (el documento de dentro se amplía) y
`currentCSSZoom`; `offset*`, `client*`, `scroll*`, `offsetX`/`Y` y `ResizeObserver` lo descuentan y
`getBoundingClientRect` no. El efectivo se limita a 0,001–1000. Sin hacer: las barras de desplazamiento no se
amplían; `window.scroll*`, `innerWidth` y los `client*` de la raíz no lo descuentan; con `zoom`, un lado colocado con
`anchor()` se lee sin resolver en `getComputedStyle`; la escala mínima de letra no existe.

Rayas de los huecos (CSS Gap Decorations 1) en multicolumna, rejilla y flex: `column-rule`, `row-rule` y `rule` con
listas y `repeat()` (también `auto`), `*-rule-break`, `*-rule-inset-*` (también `-start`, `-end` y `overlap-join`),
`rule-overlap` y `*-rule-visibility-items` (en rejilla y multicolumna; en flex no se aplica). Se pintan justo encima del
borde del contenedor, por debajo de sus hijos; los estilos que no son `solid`, como un borde de un solo lado. Sin
hacer: los huecos que caen en un corte de página o columna; en multicolumna no hay `column-wrap` ni `column-height`
(ni, por tanto, rayas de fila) ni se cortan en un `column-span`; `grid-lanes`; las rayas que una subrejilla hereda.
`repeat()` tiene tope de 10 000 vueltas y una lista 1024 valores escritos; pasadas 262 144 casillas una rejilla lleva
las rayas enteras, y cada caja, 65 536 trozos como mucho.

Escritura vertical: `vertical-rl` y `sideways-rl` en bloques, texto, flex, rejilla, flotados, posicionados y tablas
sin bordes fundidos. El subárbol vertical se coloca girado un cuarto de vuelta con los algoritmos de siempre
(`vertical.rs`: las cajas guardan el estilo girado y el computado aparte) y se pasa a coordenadas físicas; una raíz
ortogonal con tamaño `auto` se ajusta a su contenido. El texto va tumbado y sus decoraciones, sombras, cursor,
selección, clic y `Range` siguen a la línea.

Se quedan en horizontal, con todo su contenido, como sin `writing-mode` (lo decide `Tree::unsupported`):
- El modo del documento (`writing-mode` de `html` o `body`).
- `vertical-lr`, `sideways-lr` y `text-orientation: upright`.
- Con `vertical-rl` y `text-orientation: mixed`, un subárbol con texto CJK, que iría de pie.
- Si dentro hay un contenedor con desplazamiento (`overflow` distinto de `visible` y `clip`), una tabla con
  `border-collapse: collapse`, multicolumna o `::first-letter`.
- Donde cambia el eje, una subrejilla (o algo dentro de ella) y una rejilla con `repeat(auto-fill)` o `auto-fit`.
- A partir del octavo cambio de eje anidado (`MAX_AXIS_CHANGES`), lo de más adentro sigue en el eje de su
  contenedor: cada cambio copia todo lo que lleva dentro.
- En una tabla con bordes colapsados, una celda con un modo de escritura distinto va como la tabla (filas y
  columnas no tienen uno propio).

No soportado o pendiente:
- Lo anterior de la escritura vertical; además, los campos de formulario no se giran, y el contorno de una caja en
  línea partida y `background-clip: text` de un bloque pueden quedar mal en ella. Una selección sobre texto vertical
  dentro de una caja con `transform` no se pinta, como en horizontal.
- En una línea vertical con `text-orientation: mixed` se centran las cajas sin línea base propia; los textos de
  distinto tamaño se apoyan en la alfabética, no en la central. Las flechas del teclado mueven el cursor como en
  horizontal.
- Un elemento flexible en el otro eje se mide con el alto al que se estira solo si el contenedor lo sabe al
  repartir; al calcular el ancho de un `inline-flex` con alto en porcentaje, no.
- `::first-line`, `::first-letter` y guionado automático.
- `column-span` y partir flex, grid o tablas entre columnas.
- Anotaciones `ruby`, perspectiva y 3D (se aplanan a 2D).
- Al partir una palabra no se vuelve a dar forma a sus letras (se nota en árabe).
- Más allá de 150 niveles de cajas, el contenido se aplana como hermanos.
- Las cajas salen del árbol aplanado (Shadow DOM), pero los contadores y la numeración de listas siguen el árbol del DOM.
- Consumo alto en páginas de mucho texto: unos 57 MiB para 10 000 párrafos.
- Una caja ajustada al contenido con `overflow: auto` no se ensancha al aparecer la barra de desplazamiento.
- `min-height` y `max-height` con `min-content`, `max-content` o `fit-content` acotan a bloques, flotados, absolutas y
  elementos de una columna flexible; no a un `inline-block`, a un elemento de una fila flexible ni a un contenedor
  flexible o de rejilla con alto definido.
- `computed` de `flex-start` y `flex-end` se queda así: el borrador nuevo de css-align los pasa a `flow-start` y
  `flow-end`, que ningún navegador publicado da todavía.
- Documento de derecha a izquierda más ancho que la ventana: lo que sobresale por la izquierda no se alcanza desplazando (el documento solo admite `scrollLeft` positivo).
- `scrollbar-gutter: stable both-edges` reserva el canal de un solo lado, como `stable`.
