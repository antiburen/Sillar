# engine

**Resumen:** Motor de páginas: carga progresiva, pintado, imágenes, fuentes web, SVG básico, interacción, formularios, animaciones CSS y scripts clásicos y de módulo.

Comparado a la vista con Chrome 159 sin JavaScript: example.org, Hacker News, DuckDuckGo lite, rust-lang.org,
Wikipedia y un blog sencillo se ven prácticamente iguales; MDN pierde varios iconos.

SVG en la página: `<use>` toma símbolos del propio documento y de archivos de sprites del mismo origen (como mucho 16
por página, con las reglas de su `<style>`); a lo que muestra un `<use>` sin tener caja (`<symbol>`, `<defs>`, un
`<svg>` oculto) se le aplican las hojas, como a la copia en los demás navegadores (hasta 4 096 elementos). Un
`clip-path: url(#id)` recorta también las cajas HTML, y el clic respeta el recorte (también el de las formas
básicas). Como en el estándar y a diferencia de Chrome, vale un `<clipPath>` que está dentro de un `<svg>` con
`display: none`; los porcentajes de sus formas van sobre la caja recortada. Un
`<image>` se carga como un `<img>` y sigue `preserveAspectRatio`; dentro de un archivo SVG solo valen las URL `data:`.
Los elementos de un `<svg>` dan su caja a `getBoundingClientRect` y a `IntersectionObserver`. Los colores
con `light-dark()` siguen el `color-scheme` del elemento. El ratón, `:hover`, el cursor y `elementFromPoint` llegan a
las formas de un `<svg>` en línea con su `pointer-events` (un relleno `transparent` cuenta, `none` no); el trazo se
mide sin juntas ni extremos, el texto por la celda de cada carácter (el destino es el `<text>`, no su `tspan`) y las
máscaras no recortan la puntería.
Los trazados, líneas y polígonos llevan marcadores (`marker-start`, `-mid`, `-end` y `marker`, con `orient`,
`markerUnits`, `viewBox`, `context-fill`/`context-stroke` y `paint-order`), y `<mask>` recorta por luminancia o, con
`mask-type: alpha`, por opacidad. El texto se coloca carácter a carácter (`x`, `y`, `dx`, `dy`, `rotate`,
`textLength`, `text-anchor`) y es lo mismo que miden los scripts. Los patrones (`<pattern>`) se repiten en rellenos y
trazos, y las pinturas heredan de su plantilla (`href`).

Con scripts (clásicos y módulos, en el orden del estándar: bloqueantes, `defer`, `async`, `document.write`), medido en release en
diez sitios reales: primer pintado entre 85 y 285 ms desde la cabecera (GitHub, 0,8 s, porque antes
compila 68 módulos; The Guardian, 2,5 s), `load` entre 175 ms y 1,1 s (The Guardian, 4,3 s), 18 a 126 MB de memoria privada por página y de 2,5 a 16 ms por fotograma al desplazar. Funcionan el buscador
con sugerencias y los menús de Wikipedia, Hacker News, rust-lang.org y el aviso de cookies de El País. The Guardian monta ya sus
componentes con módulos. GitHub muestra la lista de archivos y el README, y DuckDuckGo sus resultados (los dos exigen
`Intl`). Stack Overflow no pasa de la verificación de Cloudflare, que usa los globales
de un marco en blanco (`contentWindow.eval`).

Lo que inserta el parser llega a los `MutationObserver` como en Chrome: un registro `childList` por nodo nuevo
(elementos, texto y comentarios, no el texto que se añade a un nodo ya insertado ni lo que va dentro de `<template>`),
entregado antes de cada script, cada 4096 cambios (un trozo enorme no hace crecer la lista ni la cola sin límite), al
acabar cada trozo de la red y antes de `DOMContentLoaded`. Lo que escribe `document.write` genera sus registros en el
acto, como cualquier cambio del script (`takeRecords` y el script escrito ya los ven), también si el observador se creó
en ese mismo script. Al rehacer `<selectedcontent>` se registra como Chrome: se vacía al entrar la opción seleccionada y
se rellena con las copias al cerrarse; lo quitado sigue vivo mientras lo sujete un registro. El parser solo anota si hay
observadores (sin ellos no cuesta nada). Los `MutationRecord` crean los envoltorios de sus nodos al leerlos: hasta
entonces solo sujetan los nodos (no se liberan ni se reutilizan). Los movimientos del algoritmo de adopción no generan
registros de retirada.

El documento es siempre del motor; la ventana de scripts lo recibe prestado, junto con la vista, mientras corre su
código, y las consultas de geometría y estilo que hace un script ven sus propios cambios.

Imprimir (el menú, Ctrl+P y `window.print()` guardan como PDF): `Page::print`, o `window.print()` dentro de la
llamada del script (`ScriptServices::print_ask`, `print_setup` y `printed`), da una lista de pintado por hoja. El documento se calcula aparte con `@media print` al ancho de la hoja (lo de pantalla no se
toca ni se entera: ni desplazamiento, ni observadores, ni `matchMedia`), con `beforeprint` y `afterprint`. `@page`
admite `size`, márgenes, `width`, `height` y `:first`, `:left` y `:right`. Se corta a lo alto respetando `break-before`, `break-after`,
`break-inside`, `orphans` y `widows`; lo fijo al viewport sale en todas las hojas. Topes: 1000 hojas, 200 000 nodos,
256 MiB de órdenes y un minuto, y se puede cancelar entre pasos (no a mitad de la maquetación). Diferencias con Chrome y lo que
falta:
- No se vuelve a colocar nada por hoja: la primera manda el ancho de todas, un margen o tamaño distinto en otra hoja
  solo cambia cuánto cabe a lo alto, y lo que sigue en la hoja siguiente no repite bordes, rellenos ni `thead`.
- Columnas, flex, grid y tablas solo se cortan entre sus cajas a lo alto; no hay páginas con nombre (`page`), cuadros
  de margen (`@top-center`…), `counter(page)` ni se encoge lo que se sale a lo ancho.
- Los marcos de otro proceso salen en blanco, con su hueco y su borde; los documentos en blanco del mismo, con lo que
  se ve en pantalla (sin paginar de nuevo). Los lienzos WebGL pueden salir en blanco.
- No se piden las imágenes ni las fuentes que solo usa la hoja de impresión: salen si ya estaban.
- Las cajas con desplazamiento salen desde arriba, no por donde estaban.
- Sin «gráficos de fondo» (lo marcado al abrir el diálogo, como en Chrome) no salen fondos ni sombras de caja, y el
  texto y los bordes casi blancos se oscurecen, salvo en lo que diga `print-color-adjust: exact`. Una caja que sigue en
  la hoja siguiente no alarga su fondo hasta el final de la anterior, y una imagen de fondo de `html` o `body` se repite en cada hoja.
- Las consultas de medios miran el hueco de la primera hoja con su `@page` (Chrome, el del papel elegido).
- WPT (reftests de impresión, `tests/print.rs` con `SILLAR_WPT_DIR`): `css-break` 30/70, `css-page` 86/224 (la mayoría de
  lo que falla usa cuadros de margen o páginas con nombre) y `printing` 31/36.
- El PDF de esas hojas lo escribe `sillar-print` en el renderer (qué sale como trazado y qué como imagen, en su README),
  que lo manda en trozos al navegador; este lo escribe sin mirarlo, con la marca de internet. Le faltan los enlaces (las hojas no dicen dónde están) y los JPEG originales (nadie guarda sus bytes).
  El texto se saca de los glifos a través de la fuente: si dos caracteres comparten glifo se lee el primero, y las
  ligaduras de derecha a izquierda las invierte letra a letra el lector de Chrome.

No soportado o pendiente:
- Shadow DOM: estilo, layout, pintura y punteria usan el árbol aplanado; las `<link>` de hojas dentro de una sombra
  no se cargan.
- El `sheet` de un `<style>` puesto por un script dentro de una sombra se puede leer, pero cambiarlo desde el CSSOM
  no tiene efecto.
- Scripts que esperan a una hoja de delante (como en Chrome), diferencias: uno que se quita del documento mientras
  espera no corre (Chrome lo ejecuta); si su texto cambia mientras tanto corre el nuevo (Chrome, el original); los
  `async` escritos en la página no esperan; las hojas `xml-stylesheet` no se esperan; con los `defer` retenidos,
  `readyState` sigue en `loading` (Chrome: `interactive`).
- `document.open()` con el análisis de la red en marcha no hace nada (Chrome lo aborta).
- La petición de una hoja pendiente que se quita no se cancela: `load` la espera.
- Con scripts: los módulos que llegan juntos se compilan antes de pintar; las hojas que añade un script van al final de la
  cascada; `scroll` y `scrollend` se avisan para el documento, las cajas y los campos (pendiente:
  `scrollsnapchange` y `scrollsnapchanging`, con su interfaz `SnapEvent`); `IntersectionObserver` descuenta los recortes
  de los bloques contenedores, pero no `clip-path` ni `scrollMargin`; los valores usados de `getComputedStyle`
  solo cubren `width` y `height`; el aviso de validación nativo no sale si el envío lo inicia un clic.
- `Content-Security-Policy` (cabecera y `<meta>`, también el que pone un script) restringe scripts, imágenes, estilos,
  fuentes y medios.
- Al abrir un menú desplegable hecho con scripts puede quedar una franja sin repintar junto a él.
- La lista de pintado se graba una vez por fotograma (al entregarlo), no en cada tarea; un `scrollTo` de script que cae
  dentro de lo grabado solo la mueve, y un cambio solo de colores, fondos o sombras conserva el orden de pintado.
- Cambiar `transform`, `translate`, `rotate` o `scale` no vuelve a colocar: se rehace el desbordamiento de los
  antepasados. Si coloca cuando hay scroll snap, escritura vertical, multicolumna por encima, raiz o `<body>`,
  cambia el bloque contenedor de algo posicionado o cambian las barras de desplazamiento.
- Cambiar solo margenes, rellenos o `gap` de cajas de bloque, flex o grid vuelve a colocarlas sin rehacerlas ni
  dar forma otra vez a su texto. No vale para cajas en linea o `inline-block`, escritura vertical ni si cambia que
  los margenes atraviesen la caja.
- Desplazar no rehace la lista de pintado del documento: se ponen al dia sus posiciones (`sticky`, fijos y matrices).
  Si se rehace en cada desplazamiento cuando hay contenedores anclados, escritura vertical girada o raices aparte.
- Un `<svg>` en linea solo se vuelve a convertir si cambia el, algo que cita por `id` o el estilo de uno de sus
  elementos; fuera de la vista y recortado a su caja, ni se mira. Con animaciones SMIL o imagenes dentro, o mas de
  4096 nodos o 256 referencias, como antes. El que cambia se convierte entero.
- Al grabar otra vez la misma lista de pintado se saltan por tramos los fondos y el texto que caen lejos; los bordes
  colapsados de fuera no se resuelven.
- Pendiente en el coste por pasada: tras cambiar la geometria la lista de pintado del documento se hace entera, al
  grabar no se reutilizan las ordenes ya hechas, las cajas con barra de desplazamiento propia se colocan dos veces y no hay límites de
  relayout; las hojas de los árboles de sombra se recogen recorriéndolos tras cada cambio del DOM.
- Animaciones CSS: un elemento con `display: none` las mantiene (Chrome las cancela) y un recálculo completo reinicia
  las de los árboles de sombra.
- `<embed>` y `<object>` con algo que no sea una imagen (se muestra su contenido alternativo), `<meta name=viewport>` y hojas alternativas.
- Desplazamiento: lo anima y lo pinta un hilo compositor del renderer con una lista grabada de varias pantallas (con
  presupuesto en bytes), al ritmo del refresco del monitor y sin esperar a scripts ni a layout. Solo el del documento:
  las cajas con barra propia y las páginas con fondos fijos o `sticky` dentro de transformaciones los mueve la página.
  Medido en es.wikipedia.org/wiki/España a 1400×900: 1,2-1,5 ms de mediana por fotograma y 16,7 ms entre fotogramas
  (máximo 17-33 ms).
- Memoria privada del renderer 9 s después de cargar (mediana de 3): elpais.com 114 MB, github.com/rust-lang/rust
  103 MB, duckduckgo.com 83 MB y es.wikipedia.org/wiki/España 88 MB (antes 139, 137, 112 y 103). Con la página
  quieta se recoge la basura de los scripts y se compactan sus tablas (unos 14 ms, como mucho cada 30 s), y el
  ejecutable usa el montón por segmentos de Windows (`crates/browser/sillar.manifest`).
- Mientras llega el documento, estilos y layout no se recalculan con cada trozo de red sino dejando entre pasadas el
  doble de lo que costó la última, y el renderer no atiende mensajes más de 12 ms seguidos sin pasar por la pantalla:
  en la portada de theguardian.com el primer pintado baja de 4,4-6,9 s a 0,5-0,7 s (mediana de 5 cargas: 0,56 s) y la carga
  completa de 6-11 s a 1,7-3,2 s (mediana 1,9 s).
- Primer pintado: espera a que el parser salga del `<head>`, a sus hojas y a lo marcado con `blocking="render"`
  (scripts y `<link rel=expect>`, `page/render_blocking.rs`), con un tope de 5 s; mientras, no hay
  "actualizar el renderizado" (ni `requestAnimationFrame` ni observadores) y se sigue viendo lo anterior. Antes, un
  documento nuevo sin datos aún (red lenta o renderer ocupado) pintaba un fotograma vacío que contaba como primer
  pintado, y lo que llegaba después se veía sin estilos hasta que llegaban sus hojas.
- Análisis especulativo: mientras el parser espera a un script, se miran por delante los bytes ya recibidos y se piden
  hojas, scripts clásicos e imágenes (no `srcset`, `<picture>`, `loading=lazy` ni módulos); el elemento usa luego esa
  respuesta. Como mucho 64 peticiones y 32 MiB; lo que nadie reclama se cancela al acabar el análisis.
- Fuentes web: solo el texto que se pinta las pide (no el de `display: none` ni el de `<script>`), y las consultas de layout
  de los scripts no las buscan (lo hace la siguiente vuelta de la página, salvo con caras `local()` pendientes). En una
  página de vídeo de YouTube esa búsqueda se llevaba el 63 % del tiempo de CPU del renderer: recorría los megas de JSON de
  sus `<script>` tras cada cambio del DOM seguido de una lectura de geometría.
- Medido en release (mediana de 3, ms desde la cabecera del documento, caché fría; primer pintado / carga completa):
  es.wikipedia.org/wiki/España 284 / 1559 (Chrome 159 sin ventana: 318 / 351), github.com/rust-lang/rust 647 / 1022
  (605 / 392), www.apple.com/es/ 172 / 656 (219 / 537), duckduckgo.com/?q=rust 183 / 1586 (479 / 646). En Chrome la
  segunda cifra es `load`; aquí, además, que no quede trabajo en otros hilos.
- Tras cada pasada de estilos, la búsqueda de imágenes de los estilos y la de transiciones y animaciones solo miran
  los elementos restilados (el documento entero tras una pasada completa o con más de 20 000), y las referencias de los
  `<svg>` (`<use>`, `url(#...)`) se buscan en el índice de ids en vez de recorrer el documento en cada pintado. En los
  primeros 30 s de un vídeo de YouTube el trabajo del hilo de la página fuera de JavaScript bajó en torno a un tercio
  (perfil de muestreo); Chrome, en la misma carga: 2,4 s de scripts, 0,21 s de estilos y 0,18 s de layout.
- Los valores animados entran en la misma pasada de estilos que los cambios del DOM; transiciones y animaciones se
  deciden con el estilo sin animaciones (propias ni heredadas), como en Blink. El reloj de la vista no avanza dentro
  de una tarea de script, así que las consultas repetidas no restilan los elementos animados.
- Cambiar `class`, `style`, `id`, `title`, `role`, `tabindex`, `data-*` o `aria-*` no rehace cajas salvo que cambie
  el estilo con efecto en la colocación o el atributo se vea por `content: attr()`. En una página sintética de 120
  tarjetas en grid, una pasada sin cambios de caja baja de 1,2 millones de ciclos a unos 45 000, y cambiar el texto
  de una tarjeta, de 1,2-1,3 millones a 0,7.
- Imágenes de `<img>` fuera del documento: cargan, avisan con `load` o `error` y se liberan con la recolección de
  basura cuando nadie las referencia. La caché de imágenes es por página, no HTTP: una ya cargada no se vuelve a pedir.
- `getComputedStyle` recalcula los estilos pendientes sin forzar el layout, salvo para valores que dependen de él
  (`width`, `height`, pistas de grid) o con consultas de contenedor.
- Una transicion en curso gana a `!important`; la de una propiedad personalizada todavia cede. Los avisos de
  `Element.animate()` no se ordenan con los de CSS.
- Transiciones y animaciones CSS avisan con todos sus eventos (`transitionrun/start/end/cancel`, `animationstart/iteration/end/cancel`)
  con `propertyName` o `animationName` y `elapsedTime`; una transición interrumpida sigue desde el valor que mostraba y, al
  invertirse, se acorta como en la especificación. También en pseudoelementos (`::before`, `::after` y los demás con
  estilo propio), con `pseudoElement` en sus eventos. `getAnimations()` las da como `CSSTransition` y `CSSAnimation`.
  Un elemento con `display: none` no tiene animaciones; el que está dentro de otro así, sí (Chrome no).
- `border-image`, `background-blend-mode`; máscaras de CSS por luminancia en las cajas HTML.
  `backdrop-filter` no se aplica
  dentro de un grupo con opacidad, mezcla o filtro propios, ni a más de dos niveles.
- `scroll-padding` y `scroll-margin` se aplican al saltar a un fragmento, en `scrollIntoView()` y con `scroll-snap`.
- Filtros SVG (`filter`, `url(#id)` en SVG y en HTML): sin `<filter>` de otro
  archivo y sin `backdrop-filter: url()`. Bajo un giro o un sesgo se calculan en ejes del dispositivo. En HTML la caja
  de referencia es la de borde del elemento, como dice la norma (Chrome le suma sus descendientes posicionados o
  transformados); en un elemento en línea partido, cada trozo lleva la suya, y un
  elemento con `visibility: hidden` no pinta su filtro. `feImage` pinta un elemento del documento (desde la esquina
  de su subregion, con lo que hereda pero sin las transformaciones de sus antepasados, como Chrome) o una imagen,
  pedida con las reglas de `<image>`; un elemento pintado asi no admite otro `feImage` citando dentro. Las imagenes
  ampliadas difieren de Chrome en el borde de cada color, como en `<image>`.
  `feTurbulence` da los pixeles de Chrome salvo dos o tres niveles, con nueve octavas como mucho.
  `feDisplacementMap` no mueve nada (pasa su entrada) cuando el mapa sale de algo que la pagina no puede leer:
  una imagen de otro origen en `feImage` (tambien a traves de los filtros de dentro), o la propia fuente si
  lleva imagenes o es un elemento HTML (Chrome solo se abstiene con lo de otro origen). Un filtro que pide demasiado trabajo para su superficie no se aplica, ni un nucleo de
  `feConvolveMatrix` de mas de 256 coeficientes. Los de un nucleo son pixeles de la superficie (sin
  `kernelUnitLength`).
- `filter` en un contenedor no afecta a los `<iframe>` que tiene dentro (se componen aparte), a diferencia de Chrome.
  Sí llega a imágenes de otro origen y a vídeos y WebGL dentro de la capa.
- `<textPath>`: el trazado de `path` o de un `<path>` citado, con `startOffset` y `side`, como Chrome; `method="stretch"` y
  `spacing` se reflejan pero no cambian nada (tampoco en Chrome). Las letras que caen fuera miden (0, 0) y no entran en la
  caja (Chrome las cuenta en el origen).
- `<foreignObject>`: su HTML se maqueta, se pinta entre sus hermanos, recibe el puntero y responde a los guiones. No sale
  dentro de `<pattern>`, `<mask>`, `<clipPath>` ni `<marker>`, ni repetido por `<use>` o `feImage` (tampoco en Chrome con
  `<use>`), ni en un SVG usado como imagen (`<img>`, fondo). Dentro no hay vídeo, marcos ni WebGL en capa aparte. Se anidan
  hasta 4 y hay como mucho 4096 por documento; el resto queda sin pintar. Un SVG con alguno se vuelve a convertir en cada
  fotograma que se graba.
- Animaciones SMIL (`<animate>`, `<animateTransform>`, `<set>`): en un `<svg>` en línea mueven lo pintado, la puntería
  y la geometría que leen los guiones. Cada `<svg>` exterior tiene su reloj, que empieza al terminar la carga o al
  insertarse. No piden fotogramas los que no se ven, con `display: none` o con la pestaña oculta, ni lo ya acabado. No
  corren dentro de un SVG usado como imagen, de un marco en blanco ni de un archivo `.svg` abierto. No hay
  `<animateMotion>`, `begin`/`end` por eventos, `beginElement`, eventos de animación ni `animVal` animado.
  `getComputedStyle` no ve los valores animados, que tampoco ceden ante `!important`; no se animan `width` ni `height` del
  `<svg>` exterior, el `href` de una imagen ni el de un enlace (se sigue el del documento). Diferencia a propósito: un
  `href` o `xlink:href` animado con `javascript:` se descarta (Chrome y Firefox lo ejecutan al pulsar).
- SVG: el trazo de las letras y su relleno con gradiente o patron van por contornos, con un
  tope de puntos que comparten con los trazos de las formas: lo que no cabe no se traza, o se rellena con un solo color. Un `<image>` dentro de
  un archivo de símbolos ajeno solo se ve si es una URL `data:`. Los marcadores no dan puntería. Un patrón o degradado heredado con `context-fill` o `context-stroke` usa la caja de cada forma, no la del
  elemento que da el contexto. Un archivo `.svg` abierto directamente se muestra como una imagen: sin DOM ni scripts.
- Formularios: `pattern`, selector de archivo; texto de los campos sin bidi. Las fechas y horas se
  escriben por partes con el formato del primer idioma del usuario (los meses y «semana», solo en español e inglés).
  Su selector (calendario, rejilla de meses y columnas de hora) lo dibuja el motor dentro de la página: no se abre si no
  cabe entero en la ventana o el marco, la lista de meses de la cabecera enseña un año cada vez (no hay lista de años),
  no tiene nodos de accesibilidad y `showPicker()` no lo abre en un marco en blanco (`about:blank`). El de `<select>`
  sigue el `color-scheme` del campo, pero no los colores que la página ponga al `<select>` o a sus `<option>` (Chrome sí).
- `<input type=number>`: sin botones de subir y bajar; dan pasos las flechas y la rueda sobre el campo con el foco,
  como en Chrome (`step=any` vale 1). Lo escrito a medias se conserva a la vista y cuenta como `badInput`. La coma
  decimal vale si el primer idioma del usuario es el español, pero el valor que dan las flechas se escribe con punto.
- `:user-valid`/`:user-invalid`: como en Chrome, cuentan al confirmar un cambio (también si se escribe y se borra) o al
  intentar enviar, y los quita restablecer el formulario. En una página sin scripts, un campo de texto los muestra ya al
  teclear. `clone` no los copia (Chrome sí).
- `<input type=search>`: sin botón de borrar (Escape sí borra). Ponerlo pide antes `::-webkit-search-cancel-button`:
  muchas webs pintan su propia aspa y ocultan la del navegador con él, y saldrían dos.
- `<input type=color>`: el valor se sanea como dice la norma (cualquier color CSS; `alpha` y `colorspace`) y el
  selector (saturación y brillo, tono, opacidad y las muestras del `<datalist>`) lo dibuja el motor como el de fecha y
  con sus mismos límites: hay que caber en la ventana o el marco y no tiene nodos de accesibilidad. No hay cuentagotas
  (`EyeDropper`): leer la pantalla sería cosa de una decisión aparte. No se puede escribir el valor a mano en él. En el
  campo, un color translúcido se pinta sobre el fondo, sin ajedrezado.
- `<datalist>`: la lista de un `<input list>` (texto, correo, URL, teléfono, búsqueda y número) la dibuja el motor, fuera del
  documento, y en `range` pone marcas a las que se ajusta el ratón. Se filtra como Chrome (la norma lo deja abierto) y
  donde la página ofrece sugerencias no salen las del autorrelleno. Al elegir solo hay `input` y `change`, como dice la
  norma (Chrome añade un `keydown` y un `keyup` sintéticos). No la ofrecen los campos de fecha y hora (el de color
  enseña sus muestras en su selector); no tiene nodos de accesibilidad, en un marco queda recortada a él y `showPicker()` no la abre en un marco en
  blanco.
- `beforeinput`/`input`: los tipos, `data` y `getTargetRanges()` siguen Input Events 2. Donde Chrome se aparta, la
  norma: deshacer y rehacer no dan rangos en un editable, y uno `plaintext-only` sí los da. Sin nada que borrar queda el
  `beforeinput`, como en Chrome.
- Composición con IME (en campos y editables): `composition*`, `insertCompositionText` con `isComposing` y `textInput`
  en el orden de Chrome; solo `compositionstart` se puede impedir (UI Events). Si un script mueve el foco,
  `compositionend` llega después de `blur` (Chrome, antes). Al IME de Windows no se le dice que acabe (haría falta
  `ImmNotifyIME` en `sillar-sys`): al cambiar de campo o pulsar dentro del texto, lo que se sigue componiendo vuelve a
  salir donde esté el cursor, y Chrome en cambio lo confirma. No probado con un IME real.
- En un elemento con `editContext` el teclado y el IME van a su `EditContext` (ver `webapi.md`), con `beforeinput` en
  el elemento; el documento no cambia.
- Arrastrar y soltar, `accesskey` y desplazamiento automático al seleccionar; en `contenteditable` hace falta
  JavaScript (la edición la hace la ventana de scripts; ver `webapi.md`).
- `:visited` marca los enlaces seguidos en el propio documento y los que indique el anfitrión. Dentro de un elemento
  con `filter` o `backdrop-filter` los enlaces se pintan como no visitados, para que el tiempo del filtro no lo delate
  (Chrome sí los pinta). Las mezclas (`mix-blend-mode`) no llevan esa condición.
- Sin un `<link rel=icon>` declarado (o si su SVG no dibuja nada y no hay otro), el documento principal `http(s)` pide
  `/favicon.ico` tras `load`: va con las cookies, la CSP (`img-src`) y el `Referer` de una imagen del documento, sin
  retrasarlo. El navegador apunta por origen y sesión el que falla (un estado no 2xx, HTML o un error de red) y no lo
  vuelve a pedir; Chrome solo apunta el 404. Como en Chrome, los iconos salen en `performance` (`initiatorType`
  `other`). Un icono a medio pedir no impide entrar en la caché de ida y vuelta: se abandona y se vuelve a pedir al
  volver. Un enlace declarado que falla no lleva a `/favicon.ico`. De los `<link rel=icon>` se pide uno: antes un SVG, luego el de
  `sizes=any`, el mapa de bits de 32 px o más más cercano, uno sin medidas y por último uno menor; entre iguales el
  último (HTML), sin los de `media` que no toca o `type` desconocido, y si falla el siguiente (hasta 8). Los de la
  cabecera se eligen al llegar al `body`; un script que los cambie, añada o quite vuelve a elegir. El SVG se dibuja a
  32 px (sin medidas ni `viewBox`, en un cuadrado de 32) y su `prefers-color-scheme` sigue al de la página al cargarlo
  (no se redibuja si cambia después). Un `<foreignObject>` dentro de un icono SVG no se pinta.
