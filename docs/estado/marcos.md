# Marcos (`<iframe>` y `<frame>`)

Funcionan `src`, `srcdoc`, `data:`, `name` y `target`, marcos creados y quitados por script, `loading=lazy`, evento `load`,
navegación dentro del marco, `postMessage` con clonado estructurado y puertos y buffers transferibles (hasta 128 MiB por mensaje; uno mayor lanza `DataCloneError`), vídeo y audio
(los autoriza un gesto en el propio marco, suenan como la pestaña y se paran si la página oculta el marco), `sandbox`, `referrerpolicy`, `X-Frame-Options`,
`frame-ancestors` y `frame-src`. Un marco de otro sitio va en otro proceso, distinto también del de las pestañas de ese sitio; los
del mismo sitio de una página comparten uno. Si el proceso de un marco cae o se cuelga, el marco queda vacío y la pestaña sigue.

**Un documento sin su origen** (`sandbox` sin `allow-same-origin`, del atributo o de la CSP de su respuesta; también un
`srcdoc`, `data:` o `blob:` así) va en un proceso aparte del de los documentos de su sitio que sí lo tienen: uno
comprometido no puede pedir nada en nombre de ellos. Los aislados de un mismo sitio comparten proceso entre sí, también entre
pestañas. Lo mismo un documento de arriba al que su CSP deja sin origen y las ventanas que abre un marco aislado. Cuesta
un proceso más por cada sitio que mezcle en una página documentos de las dos clases (de 3 a 4 MB de memoria privada, medido).
Un `data:` sin `sandbox` sigue en el proceso de quien lo escribió, aunque su origen sea opaco.

**Prioridad de los marcos que no se ven** (con la pestaña a la vista; en una pestaña oculta, segundo plano como todos). Su
proceso no pasa a segundo plano mientras el marco carga lo pedido, sea de quien sea, hasta 30 s desde que se pide; cada
navegación vuelve a contar. Después sí, salvo el de un documento sin su origen del sitio de la pestaña, que con su origen iría
en el proceso de ella. Con prioridad ociosa y el equipo ocupado tardaban más de 10 s en cargar. Chromium sube a la vez todos
los marcos de la pestaña activa mientras ella carga, no marco a marco.

Límites: 256 marcos por documento y por pestaña, 12 niveles y de 32 a 128 procesos de marcos por pestaña (uno por
cada 128 MB de memoria del equipo). Pasado ese tope, un marco que necesite un proceso nuevo se queda en blanco; uno sin su origen entra en otro proceso aislado de la pestaña (el de su sitio o,
si no hay, el que menos documentos lleve) y, si no hay ninguno, se abre uno más. **Pasado el tope pueden convivir en un
proceso documentos aislados de sitios distintos**, nunca con uno que tenga su origen.

El `name` del elemento es el `window.name` del documento que carga, entero hasta 2 MiB: los contenedores de anuncios pasan
por él la creatividad, cientos de KiB (antes se cortaba a 64 KiB y el hueco quedaba vacío). Los de más de 1 KiB no sirven de
destino de enlaces ni se guardan en el historial, y entre todos los marcos de una pestaña no pasan de 32 MiB (el que no cabe
llega vacío). Chrome no pone tope conocido (16 MB comprobados).

El documento inicial de un marco en blanco (sin `src` o con `about:blank`, sin `srcdoc`) existe en cuanto el elemento entra en el
documento y es del mismo origen: `contentWindow` y `contentDocument` dan su ventana y su documento de verdad, con sus propios
globales (`contentWindow.Array`, `eval`...), y desde dentro `parent`, `top` y `frameElement` dan los de quien lo contiene. Es otro
realm del mismo runtime: se crea la primera vez que se pide (unos 0,9 MB de heap de JavaScript). Al quitar el marco o cargar en
él otra cosa deja de estar en el marco, pero lo que se tomó de él sigue funcionando (hay scripts, como el desafío de Cloudflare,
que sacan así funciones limpias), y se suelta entero cuando nada lo alcanza. Hasta 32 por documento.
Ofrece lo mismo que la ventana que lo contiene (lienzos 2D y WebGL, y lo que pide un contexto seguro solo si la página lo es).
`navigator.serviceWorker` está, pero desde él `register` falla con `InvalidStateError`, `getRegistration` y `getRegistrations`
no encuentran ninguno y `ready` no se cumple. No está comprobado que lo que se dibuje en un lienzo suyo se vea en pantalla.
Sus métodos y accesores actúan sobre la ventana dueña de su `this`, como en Chrome: YouTube enlaza el `pushState` de un marco en
blanco al `history` de la página para navegar.

Desde él se pide como desde la página: `fetch`, `XMLHttpRequest`, `sendBeacon`, `WebSocket`, `EventSource`, IndexedDB y
`caches` salen por ella, con su origen, su sitio, su partición, sus cookies y su CSP, y como en Chrome sin `Referer`; las URL
relativas se resuelven contra su base. Lo mismo los archivos del origen (`navigator.storage.getDirectory`) y los
selectores de archivos, si el documento en blanco tiene el origen de la página. Al quitar el marco se cortan (salvo lo `keepalive` y las balizas) y sus conexiones se
cierran. `requestAnimationFrame` y `requestIdleCallback` corren con los fotogramas de la página, después de los suyos. También
crea workers dedicados suyos, que terminan al quitarlo. `BroadcastChannel` y Web Locks funcionan en él y en sus workers; al quitarlo se
sueltan sus canales y locks.

Ese documento tiene estilo y geometría propios y **se ve** en el hueco de su elemento (recortado a la caja de contenido, con sus
esquinas, transformaciones, opacidad y filtros; transparente salvo fondo propio o un `color-scheme` distinto, como en Chrome;
también uno dentro de otro). Tampoco se ven sus imágenes ni el
contenido de sus `<link>` y no carga fuentes web. Al cambiar el `src` del marco desaparece en el acto
(Chrome deja lo anterior hasta que llega el documento nuevo). Los marcos vacíos u ocultos no tienen vista.

**Recibe el ratón y la rueda**: mover, pulsar, soltar, `click` y menú contextual van a su documento con sus coordenadas, con
`:hover`, `:active`, cursor y `mouseover/out/enter/leave` en cada documento al cruzar el borde; la página ve el puntero sobre
el `<iframe>` y nada más. Lo que se arrastra desde dentro sigue siendo suyo fuera del hueco hasta soltar. El gesto del usuario
es de toda la familia (la página y sus documentos en blanco) y consumirlo lo consume en todos: una pulsación, una ventana. La
rueda desplaza la caja o el documento de dentro (con sus barras, que también se arrastran, y su `scroll`) y, cuando no dan más
(o con `overflow: hidden` o `scrolling="no"`), lo que lo contiene, sin otro `wheel`. `scrollTo`, `scrollBy`, `scrollTop` y
`scrollIntoView` funcionan; este último alinea dentro y en la página solo trae a la vista el marco.

**Navega** con sus enlaces, formularios, `location` y `window.open` hacia sí o quien lo contiene. Sale por la página (su origen
y su referente), resuelto desde el marco: `_self` es el marco, `_parent` la página y `_top` la pestaña; rigen `rel`,
`referrerpolicy` y el `form-action` de su CSP, y un enlace que quita su marco al pulsarlo no navega nada. Con `sandbox` en el
elemento: `_parent` y `_top` piden `allow-top-navigation` (o `-by-user-activation`; `_parent` solo si la página es la pestaña),
las ventanas nuevas `allow-popups` y `allow-popups-to-escape-sandbox`, los formularios `allow-forms`, y un nombre no navega
marcos ni ventanas que ya existan. Ctrl o Mayús+clic (o Intro), o el botón central, en un enlace lo abre aparte aunque no haya `allow-popups`,
y como en Chrome la pestaña o la ventana nueva no hereda el `sandbox` ni tiene `opener`: en un marco de otro proceso lo
decide el navegador con la pulsación que él mismo le entregó (una pestaña por pulsación, solo direcciones de la web),
nunca porque lo diga su renderer. Como en Chrome, al documento en blanco lo rige el `sandbox` que había al insertar el marco
(o al pedir ese documento con `src` o `srcdoc`): cambiar el atributo no lo cambia hasta que llegue otro, y uno `javascript:`
corre en el que hay.

**Historial conjunto**, como en Chrome: lo que un marco cambia dentro de su documento (`pushState`, `replaceState`, un
fragmento, `intercept()`) es una entrada de la pestaña; atrás, adelante, `history.go` y la Navigation API del marco (que ve
solo sus entradas) la recorren sin salir de la página, y `history.length` cuenta todas. Contra quien atrapa: por cada gesto
del usuario, los marcos dejan como mucho una entrada en la que se paran atrás y adelante; guardan a la vez 50 como mucho
por documento de arriba, no quitan entradas del usuario para hacer sitio y sin gesto no cortan las de delante; atrás no
sale de la página solo porque el marco de una entrada ya no esté. Un recorrido a una entrada que el navegador ya no tiene
(el tope, el historial borrado) se rechaza con `InvalidStateError` y el documento recibe la lista que queda; quitar el
marco rechaza con `AbortError` lo que esperaba. Se apunta el estado de 32 marcos por entrada. No
soportado: cargar otro documento en un marco no añade entrada; al volver a una página, restaurar la sesión o duplicar la
pestaña, sus marcos empiezan de nuevo; un recorrido pedido por un marco con `sandbox` no se le deniega; y `navigate` en la
página puede avisar de un recorrido a otro documento que solo va a cambiar un marco.

El `load` de ese documento inicial llega como en Chrome, antes de que vuelva `appendChild` (o `append`, `innerHTML`...), y en
los marcos del HTML antes del script siguiente. Con varios a la vez, en orden de árbol, mezclados con los scripts; si el oyente
de uno quita otro, ese no llega. Con `srcdoc` o con otra dirección llega después, y ponerle `src` al marco ya insertado es
navegar. Diferencias: un oyente que inserta marcos cuyo `load` inserta más solo recibe el aviso en el acto en los 8 primeros
niveles (después, en una tarea; Chrome llega a más), y con `src="about:blank#..."` llega uno donde Chrome no da ninguno.

**El `sandbox` de un marco con URL**, como en la especificación y en Chrome, es el que había al pedir cada documento (al
insertarlo o al ponerle `src` o `srcdoc`; con `loading=lazy`, cuando por fin carga), aunque la página lo cambie en la misma
tarea. El navegador lo une al de quien lo incrusta y lo fija para esa carga al recibirla: ni el renderer del marco ni un cambio
posterior la tocan. Ponerlo, cambiarlo o quitarlo en un marco vivo no altera el documento que tiene ni su proceso: vale para la
siguiente carga, la pida la página, el propio marco (`location`, un enlace, un formulario, recargar) u otra ventana, y esa
carga va ya al proceso que le toque. Dos diferencias: `location = url` seguido de cambiar el atributo en la misma tarea usa ya
el nuevo (según la especificación, el anterior), y el origen `'src'` de `allow` no se recalcula al cambiar `sandbox` hasta que la
página vuelva a pedir el marco (mientras, delega menos, nunca más).

El foco y el teclado llegan a estos documentos, también anidados: se selecciona, se edita lo que sea `contentEditable` o
`designMode` (con cursor, método de entrada y menú contextual) y el tabulador entra, recorre lo de dentro y sale.

Sus **campos de formulario** son los mismos de la página (el mismo código): se enfocan, se escribe, selecciona (con el
teclado y arrastrando), deshace, corta, copia y pega en los de texto y en `<textarea>`; las casillas, los botones de radio,
los deslizadores, las listas, `<datalist>` y las fechas responden al ratón y al teclado; `beforeinput`, `input`, `change` e
`invalid` van a su documento; e Intro envía su formulario hacia `_self`, `_parent` o `_top`. Lo que un script pone en ellos
(valor, selección, opciones) es lo que luego se ve y se edita, aunque lo pusiera antes de que el marco tuviera tamaño. El
cursor lo pinta la página encima del hueco, siguiendo el desplazamiento del marco y del campo.

Con Chrome difiere que la lista de un `<select>`, las sugerencias de `<datalist>` y los selectores de fecha y hora se
dibujan **dentro del hueco del marco** y se recortan a él (Chrome los saca por encima de la página): en un marco pequeño,
con el ratón solo se alcanza lo que cabe, y con el teclado todo. Los selectores de fecha y hora no se abren si no caben.

**Todavía no: un marco con dirección dentro de un documento en blanco no carga** (`<iframe src>` puesto o escrito en él, del
origen que sea; Chrome sí). Hay publicidad que se monta así y queda el hueco vacío. Además, lo que un documento en blanco manda
con `postMessage` a una ventana de otro proceso llega con la página como `source`, y la respuesta no vuelve a él.

**Todavía no**: `_self` en un marco en blanco dentro de otro, y el ajuste de `scroll-snap` tras un gesto de panel táctil. En
estos documentos no actúa el autorrelleno (tampoco el de contraseñas) ni se guarda el texto de sus formularios.

`window.open` desde él sale por la página (su origen, su CSP, su `referrerPolicy` y su gesto). Con `sandbox` en el elemento
necesita `allow-popups` y `allow-popups-to-escape-sandbox`, como un marco cargado, y además las ventanas emergentes de quien
lo contiene. Diferencias con Chrome: el `opener` de la ventana es la página, no el marco; la ventana no llega a él con
`postMessage`, ni él a ella (`close()` y `focus()` sí).

En ese documento en blanco funcionan `document.open()`, `write()` y `close()`: se vacía (con sus oyentes), lo escrito se analiza
y sus scripts corren en el acto en la ventana del marco (los externos los pide la página), y al cerrar llegan en el acto `load`
en el marco y en su elemento (ver `document.open` en `webapi.md`). Un marco con `src="javascript:..."` ejecuta ahí el código, en una tarea, con la CSP de quien lo crea (hace
falta `'unsafe-inline'`); si devuelve una cadena, es su contenido. Con `sandbox` necesita `allow-scripts` y `allow-same-origin`;
sin `allow-scripts` en él no corre nada de lo que se le escriba o inserte (la consola lo cuenta como una CSP).
Un marco con una URL `blob:` de HTML carga como uno `srcdoc`: el navegador solo lo acepta si la URL es del origen de la página, y
`frame-src 'self'` no la cubre.

Los documentos de una pestaña con el mismo origen exacto y el mismo aislamiento comparten el entorno de JavaScript y se
alcanzan en la misma tarea, en los dos sentidos: `iframe.contentDocument` y `contentWindow`, `parent`, `top`, `frames[i]`, por
nombre y `frameElement`, con sus globales y su DOM (cada uno en su realm: `d.body instanceof HTMLElement` es falso desde
fuera). Lo decide el proceso navegador, y el renderer además no junta documentos cuyo origen no coincida. Un marco con
`srcdoc`, o con un `src` que aún no cargó (del origen que sea, también `data:` y `blob:`), muestra mientras un `about:blank` del
origen de quien lo creó; aislado sin `allow-same-origin`, no. Un documento que se va (su marco se
navega o se quita) deja lo que se tomó de él, pero inerte: ya no sale nada suyo (red, almacenamiento, mensajes,
temporizadores). Lo que se hace a través de la ventana de otro sigue siendo de quien lo hace: lo que manda sale en su nombre y
navegarla con `location` pasa por su `sandbox`, su gesto y su base. Compartir entorno ahorra memoria: en compilación de
pruebas, una página con 20 marcos sencillos del mismo origen ocupa unos 62 MB de renderer en vez de 117.

Lo que crea uno vale en las API de otro: `Request`, `Response`, `Headers`, `Blob` y `File`, `FileList`, `FormData` (también
`new FormData(formularioAjeno)`), `AbortSignal`, `ImageData`, `ImageBitmap` y los eventos (`dispatchEvent` con
uno de otro documento; el evento pasa a ser de la ventana que lo despacha, con su mismo prototipo). La marca de un objeto es
lo que guarda de él su ventana, y ahí se mira (`blank::holder` en `sillar-webapi-core`), solo si esa ventana tiene el mismo origen.

La ventana de un marco es **el mismo objeto** en todos sus documentos (`WindowProxy` en la norma): `contentWindow`, `frames[i]`,
`window` y `self` siguen siendo iguales al navegarlo, también yendo a otro origen y volviendo. No hay un objeto que reenvíe: el
identificador es el del global y al navegar cambia lo que hay en él, así que leer no cuesta más. Con el mismo origen, lo guardado
de antes (`const f = w.alert`, getters, `addEventListener`, `eval`, `setTimeout`) actúa sobre el documento nuevo si se llama con
esa ventana como `this`; los nombres sueltos y las clausuras del documento anterior siguen viendo lo suyo. Con otro origen se ve
desde fuera y lo de antes lanza `SecurityError`. Un heap solo tiene documentos del mismo origen exacto, y al documento que llega
se le da la ventana solo si lo es. Un marco quitado del documento conserva su ventana con lo último que tuvo; vuelto a poner, es
otra.

`frames[i]`, `frames[nombre]` y `window[nombre]` dan las ventanas de los marcos del documento (el nombre de un marco va antes que
el `id` de un elemento). Una ventana ajena (de otro origen) y su `location` son los objetos de origen cruzado de la norma: sin prototipo, con los marcos por posición o nombre,
`postMessage`, `location`, `parent`, `top`, `frames`, `closed`, `focus`, `blur`, `close`, `length`, `opener`, `window`, `self`
y `then`; en `location`, solo escribir `href` y llamar a `replace`; leer, escribir, definir o borrar cualquier otra cosa lanza
`SecurityError`, y clonarlos, `DataCloneError`. El navegador dice a cada documento cómo se llaman y cuántos son los marcos de
la ventana superior, de la que lo contiene y de sus propios marcos (`FrameTree`), así que `length`, los accesos por nombre
(el patrón de buscar un marco `__tcfapiLocator` subiendo por `parent`) y por posición responden como en la norma, y un hermano
es la misma referencia por posición, por nombre y como `e.source`. El nombre es el del atributo del elemento. De las ventanas
de hermanos y nietos ajenos no se sabe: su `length` es 0 y lo que se les pida por nombre se resuelve al usarlo.

`document.referrer` de un marco es el `Referer` que salió hacia él, con la política del elemento o del documento que lo
contiene y recortado en cada redirección; en un `srcdoc`, el origen de quien lo contiene (según la política), y en el
documento inicial en blanco, su URL. `document.domain` se puede asignar (a su dominio o a un sufijo registrable; si no,
`SecurityError`) y no relaja nada: cada origen va en su agente. `Origin` (`Origin.from`, `opaque`, `isSameOrigin`,
`isSameSite`) está en ventanas y workers.

`scrolling="no"` quita las barras al documento del marco y el desplazamiento con la
rueda (no el de los scripts), igual que `overflow: hidden` en la raíz, que ahora también impide el de la rueda.

`<frameset>` reparte la ventana entre sus `<frame>` con una rejilla de CSS: `rows` y `cols` en píxeles, porcentajes (de lo
que dejan los bordes) y `*` relativos (sin ningún `*`, lo que sobra va a los porcentajes o, si no hay, a los píxeles, como
en Chrome), anidados, con `border`, `frameborder` y `bordercolor` (los anidados heredan el borde), y los marcos de más
quedan sin tamaño. Sus bordes se arrastran con el ratón, salvo junto a un marco con `noresize`; el tamaño nuevo no cambia
los atributos. `marginwidth` y `marginheight` de un `<frame>` o un `<iframe>` dan los márgenes del `body` del documento
que carga, sea del sitio que sea (por debajo de los estilos del documento); es lo único del elemento que le llega. Un `<frame>` es un marco como un
`<iframe>`: la misma petición al navegador y las mismas comprobaciones (`frame-src`, `X-Frame-Options`, `frame-ancestors`,
origen y proceso por sitio), cuenta en `frames` y `length`, tiene nombre para `target`, `load`, `contentWindow` y
`HTMLFrameElement`; no tiene `sandbox`, `srcdoc` ni carga diferida (escritos en él no hacen nada). `<noframes>` no se ve.

Medido en release con 5 cargas alternas: una página sin marcos carga en 26-39 ms (25-36 ms antes; una carga de las cinco tardó
82 ms) y su renderer ocupa lo mismo (10,4-10,6 MB; antes 10,4-10,7 MB). Un marco de otro sitio sencillo añade de 2 a 7 MB de
memoria privada.

## Foco

El teclado va al documento que tiene el foco, y cuál es lo decide el proceso navegador. Al pulsar en un marco, el documento
que lo tenía recibe `blur` en su elemento y en su ventana (su `activeElement` pasa al `body`), y el nuevo `focus` en su ventana
y en el elemento pulsado. En cada documento de por medio `activeElement` es el `<iframe>` y `hasFocus()` es `true`, sin
eventos, como en Chrome; en los demás, `false`. También lo mueven `focus()` del `<iframe>`, de un elemento de dentro, de
`window`, de `contentWindow` y de `parent`; como pasa por el navegador, llega un instante después de la llamada. Un marco que
navega con el foco lo conserva, y al quitarlo pasa a quien lo contenía (en Chrome no queda en nadie).

**Diferencia con Chrome, a propósito.** En cuanto el usuario pulsa o escribe en la pestaña, y hasta que navegue el documento
donde lo hizo, un script solo puede quitarle el foco a un documento si es de ese mismo documento, de uno que lo contiene, de
uno de su origen, de uno del origen de la pestaña o del marco donde el usuario acaba de pulsar. Los demás (un anuncio de otro
sitio) no pueden llevárselo, ni a sí mismos ni a otro, y no se enteran de la negativa: no hay error ni aviso, así que no
sirve para saber dónde se está escribiendo. En Chrome cualquier marco puede.

Al cambiar de ventana del sistema, el documento que tiene el foco recibe `blur` en su elemento activo y en su ventana, y al
volver `focus` en su ventana y en el elemento, como en Chrome; `activeElement` no cambia. Lo mismo al cambiar de pestaña y al
escribir en la barra de direcciones o en la de búsqueda.

El tabulador recorre los campos en el orden del documento y entra y sale de los marcos, también los de otro proceso. Cada
documento solo dice adónde sigue (se queda, entra en un marco suyo o sale); el siguiente lo elige el navegador con su árbol,
atiende solo al documento al que se lo pregunta y solo tras una tecla del usuario (un `keydown` fabricado no mueve nada). Lo
tecleado mientras tanto se retiene (512 entradas como mucho; al pasar se descarta todo lo que siga hasta que acabe el paso) y
va a quien acabe con el foco. Al documento que ya tenía el teclado se le espera sin plazo: hasta que conteste, muera, navegue o
el usuario pulse en otro sitio. El marco en el que se entra tiene 3 s para contestar; pasados, se salta, y lo tecleado para él
se descarta. Se saltan también los marcos con `tabindex=-1`, `inert` u ocultos y los que no tienen nada que enfocar. Pasado el último campo el foco va a la barra de direcciones, y antes del primero,
al último botón de la barra; seguir tabulando por ella vuelve a la página por el otro lado (a pantalla completa, sin barra, da
la vuelta).

Dentro de cada documento sigue el árbol aplanado. Cada raíz de sombra y cada ranura se recorren aparte, con su propio orden
de `tabindex`, donde está su anfitrión. Con `tabindex=-1` en el anfitrión o en la ranura se salta todo lo suyo, salvo que el
foco ya esté dentro; y desde un elemento o un recorrido con `tabindex` negativo se sigue por el orden del árbol. Con un
`<dialog>` modal abierto no se visita nada de fuera. Sin nada enfocado se sigue desde donde se pulsó o desde el fragmento de
la dirección. Cada árbol tiene sus propios grupos de botones de opción.

Con `delegatesFocus`, enfocar el anfitrión (con `focus()` o al pulsar en él) enfoca el primero de su sombra que lo admita, o
el que lleve `autofocus`, salvo que el foco ya esté dentro; `blur()` en él lo suelta. El anfitrión de la sombra donde está el
foco es también `:focus`. Con más de 64 anfitriones anidados no se sigue bajando.

En un marco en blanco, el tabulador recorre lo de dentro y sigue por la página, y lo detiene un `keydown` cancelado en su
documento. Los contenedores con desplazamiento no se visitan con el tabulador (Chrome sí).

Al quitar del documento lo que tiene el foco, este vuelve al cuerpo sin `blur`, `focusout` ni `change` (HTML, «removing
steps», paso 2): **Chrome sí los dispara**, y hay páginas que cuentan con ello. Lo que deja de poder tenerlo sin quitarse
(oculto, desactivado, inerte, sin `tabindex`) lo pierde en el siguiente pintado, avisando («focus fixup» de «update the
rendering»), como en Chrome.

`autofocus` en un marco solo vale si su documento y los de quienes lo contienen son del origen de la pestaña, como en Chrome.
En un marco del mismo origen enfoca el campo, pero no lleva el teclado al marco (Chrome sí, si la página no tenía ya nada
enfocado).

## Ventanas (`window.open` y `opener`)

`window.open` devuelve la ventana abierta y esta ve `opener`, también entre sitios y procesos: `postMessage` en los dos sentidos
(con puertos, `e.source` y el origen exigido), `closed`, `close()`, `focus()`, `location` (navegar; y leerla, con todas sus
partes, mientras la ventana abierta muestra un documento del mismo origen exacto que quien la abrió, para el inicio de sesión
por sondeo), los nombres que
reutilizan la ventana (`window.open`, `<a target>`, `<form target>`), `noopener`, `noreferrer`, `rel`, y la cadena de opciones de
una ventana emergente (tamaño y sitio). `target=_blank` no da `opener` salvo con `rel=opener`. Lo decide todo el proceso
navegador: solo se alcanzan las ventanas del mismo grupo, `Cross-Origin-Opener-Policy` lo corta en los dos sentidos, abrir
exige una pulsación (una, una ventana) y un documento solo cierra la ventana que abrió un script. `opener = null` quita ese
camino a lo que se lea después; la referencia que un documento de la ventana ya guardaba sigue sirviendo para `postMessage`. Como mucho 20 ventanas vivas
abiertas por cada una. La emergente enseña siempre la barra de direcciones, queda entera dentro de la pantalla y, con una
pregunta del navegador a la vista, se abre en una pestaña (detrás, si la pregunta es de la suya) y ningún `focus()` trae
otra delante.
Con las 20 abiertas, `window.open` devuelve `null` (Chrome no tiene ese tope). Al cerrar una, quien la abrió deja de sujetar
su ventana (la referencia que la página guarde sigue valiendo) y la memoria no crece con las ya cerradas.

Las emergentes del mismo origen y quien las abrió comparten agente (mismo proceso, origen exacto y no opaco, mismo
`crossOriginIsolated` y mismo grupo de ventanas): desde su primer documento se ven `popup.document`, `opener.document` y sus
variables en el acto, y `opener.w === window`. Nunca lo comparten las de `noopener` o `noreferrer`, las que
`Cross-Origin-Opener-Policy` separa, una de incógnito con una normal ni las de un marco con `sandbox` (ni las que abran ellas).
El proceso navegador lo decide y lo comprueba: un renderer que nombre una página de otro grupo que nunca estuvo en su agente se
cierra; si estuvo y ya no está (se cruzó con sus navegaciones), el mensaje no llega a nadie. Cerrar una libera su documento
aunque la otra siga abierta.

Mientras otra pestaña tiene un documento vivo de su agente, una página no se guarda para volver atrás: se carga de nuevo
(Chrome tampoco la guarda con un `opener`). Si la otra ventana ya se cerró, sí; y las pestañas del mismo sitio abiertas por
separado no comparten agente y se guardan como siempre. Si una ventana que compartiría su agente se abrió después de guardarla,
tampoco vuelve de la caché. El aviso de una página que no responde dice qué otras pestañas se cerrarán con ella.

Cuando otra ventana navega o cierra una pestaña con `beforeunload` y activación (por su nombre, por `location`, `close()`,
o la emergente sobre su `opener`), se pregunta antes, como al salir de ella a mano; si el usuario se queda, lo que pidan las
otras ventanas se descarta sin volver a preguntar hasta que vuelva a usar la página.

Una ventana va a `about:blank` (por `location`, un enlace, un formulario `GET`, `window.open` por el nombre de una que ya
está, o desde otra que pueda navegarla) y carga un documento vacío con el origen, la URL base, la CSP y el aislamiento del
documento que lo pide. Los pone el proceso navegador de lo que tiene apuntado de él: el renderer solo dice adónde va. El
`referrer` es su origen, como en Chrome. Si lo pide un marco con `sandbox` sin `allow-same-origin`, es opaco, y con `noopener`
no comparte agente. Volver a él o recargarlo lo conserva; el que escribe el usuario en la barra o trae una sesión
restaurada es de un origen opaco. La URL base es la dirección del documento que lo pide, no la de su `<base href>`.

Una ventana nueva en blanco y sin nombre (`window.open()` sin dirección o a `about:blank`, sin `noopener`, que abre un documento superior
con origen y sin `sandbox`) da su documento a quien la abrió en cuanto lo mira: vacío, completo, en modo peculiar, sin
`load`, con el origen, la URL base y la CSP de cuando se abrió y su dirección como `referrer`. El renderer lo crea al primer
acceso y entonces el navegador carga en la pestaña el `about:blank` que se lo queda, con lo que tiene apuntado él. Lo que se
pida en ese documento mientras no tiene página (`fetch`, imágenes, temporizadores, mensajes) sale cuando la tiene. Hasta
entonces mide 1280x720; al recibirla pasa al tamaño de la pestaña, con `resize`. Si la
ventana se cierra o no llega a tenerla, `closed` es `true`, lo que se guardó de ella sigue sin fallar y no pide nada. Si la
pestaña carga otra cosa antes (la lleva allí el usuario, por ejemplo), el documento inicial se descarga igual, pero `closed`
sigue en `false` y `w` pasa a ser la ventana con lo que llegue. Lo que navegue desde él sustituye su entrada del historial.

Desviaciones conocidas de ese documento inicial:
- Mientras no tiene página no hay `sessionStorage` (`SecurityError`), `history.length` es 1 y un permiso que pida se da por
  denegado.
- Tras `w.location = url` sin haberla mirado antes, `w.document` da `SecurityError` (Chrome da el inicial hasta que llega la otra).

Una nueva y sin nombre que va a una dirección `http(s)` (con las mismas condiciones) tiene también su `about:blank` inicial desde
que se abre hasta que llega esa dirección. Vive en quien la abrió: la pestaña carga ya la dirección y no lo enseña. Desde él
`w.location` (leer y navegar), `w.document`, `w.opener = null`, `w.close()`, `w.focus()` y añadir propiedades u oyentes funcionan.
Cuando llega el documento (o el usuario lleva la pestaña a otra parte) se retira: `w` pasa a ser la ventana con lo que llegue, y lo
que se guardara del inicial ya no alcanza a la ventana. Con una descarga o un 204 no llega ninguno y se queda.

El primero que llega del mismo origen va en la `Window` del inicial (HTML, «create and initialize a Document object»):
encuentra los oyentes de la ventana, sus `on*` y las propiedades que se le añadieron, y esos `load` se llaman. No los de otro
origen (también tras una redirección o con `sandbox` en su CSP), ni los que lleguen después, ni si antes se hizo
`document.write` en el inicial. Se quedan atrás lo cambiado en los intrínsecos, los `let`/`const`, lo puesto sobre un nombre
que la ventana ya tenía y el `signal` de un oyente.

**A propósito, distinto de la norma: las que nacen en blanco no conservan la `Window`** (`window.open()`, `'about:blank'`, un
`<iframe>` sin `src` o con `about:blank`). Las referencias (`w`) siguen valiendo, pero la página que llega no encuentra lo que
se le puso ni se llaman sus `onload`/`load`. La norma, en «create and initialize a Document object», reutiliza la `Window`
siempre que el documento activo sea el `about:blank` inicial y del mismo origen. Medido en Chrome 159 y Firefox 162 sin
ventana, en 127.0.0.1: ninguno la conserva en esos casos (tampoco al rato, con `location.replace` ni por su nombre) y los dos
la conservan si la ventana se abrió ya con una dirección. Es la cuestión abierta whatwg/html#3267, y lo que pide WPT
`window-reuse.tentative.html`. Seguir la letra haría además que un `onload` puesto para escribir «cargando» machacara la
página de destino.

Desviaciones conocidas de ese:
- Lo que se escriba en él no se ve en la pestaña, y lo que pida (imágenes, `fetch`, `w.open`, enviar un formulario) no sale.
  Sus tareas no corren: ni temporizadores ni lo que se le mande con `postMessage` antes de que llegue la otra (en Chrome y Firefox
  corren hasta entonces).
- `document.write` o `document.open` en él no detienen la navegación; en Chrome y Firefox la detienen y se queda lo escrito.
- Como en la norma, su `referrer` es la dirección de quien la abrió (Chrome y Firefox dan la cadena vacía) y su URL base la de
  aquel (Firefox también; Chrome da `about:blank`). `history.length` es 1 (ellos, 0).
- No da `pagehide` ni `unload` al irse (Chrome da `pagehide`; Firefox, los dos).

Pendiente:
- `popup.closed` ya es `true` tras `close()` aunque el usuario decida quedarse (Chrome ejecuta `beforeunload` en el acto).
- Una ventana nueva con nombre, o abierta por un marco o con `sandbox`, se ve como de otro origen
  hasta su primer documento (no se puede escribir en ella ni leer su `location`, que en Chrome da `about:blank`). `popup.frames`
  no se conoce antes de tener documento. Desde un marco, `parent.opener` y `top.opener` son la ventana que abrió la suya (con
  `postMessage`, también desde uno aislado o de otro origen); `window.open` desde un marco por su nombre no le da uno propio.
- Un marco con `sandbox` necesita `allow-popups` y `allow-popups-to-escape-sandbox`: el aislamiento no se hereda a una pestaña, y
  sin poder heredarlo no se abre (`null` y aviso en la consola).
- De la `location` de una ventana del mismo origen que no comparte agente no se pueden asignar las partes (`hash = ...`; sí
  `href`, `assign` y `replace`) ni está `ancestorOrigins`, `popup.document` da `SecurityError` y la emergente no lee la de su
  `opener`.
- Una ventana del grupo cuya `Permissions-Policy` le quita `crossOriginIsolated` no deja leer su dirección (Chrome sí).
- La ventana emergente enseña también la tira de pestañas. Un `window.name` cambiado por el script de la ventana abierta no
  cuenta para reutilizarla.

No soportado o pendiente:
- Entre documentos del mismo origen, lo que Chrome deja y aquí no: un marco con `sandbox="allow-same-origin"` sin
  `allow-scripts` (se ve como de otro origen), un `srcdoc` dentro de un documento `data:`, y dos documentos con distinto
  aislamiento (`allow="cross-origin-isolated 'none'"`). Un marco de otro sitio que abre una ventana de su propio origen
  no comparte agente con ella (van en procesos distintos; Chrome sí).
- El `about:blank` de un marco que carga algo de otro origen se retira cuando termina de cargar o cuando su documento escribe
  a quien lo contiene; en Chrome, en cuanto llega el documento.
- La ventana ajena que un documento guarda y usa otro del mismo origen actúa en nombre de quien la usa (`source` y
  `sandbox`). Excepciones: su `opener`, las ventanas que abrió con `window.open` y las que solo se le presentaron a él como
  `source` se atienden como si las usara el dueño (el navegador solo se las admite a él): el mensaje llega con su `source`
  (en Chrome, el de quien llama), y un marco con `sandbox` no las navega.
- La identidad de la ventana solo la da quien contiene el marco. Otro documento que vea de otro origen la ventana de un marco
  (un hermano por `parent.frames[i]`) tiene su propio objeto, distinto del `contentWindow` de quien lo contiene, y el que tomó
  así no pasa a ser la ventana de verdad si el marco vuelve a su origen (en Chrome es siempre el mismo objeto). La que
  `window.open` da de una emergente que comparte agente se conserva mientras la emergente navega; las demás de
  `window.open` y la de la pestaña no la conservan al navegar.
- Tras navegar un marco a otro origen, el `eval` de antes todavía corre, en el documento que se fue: ve sus nombres (es del
  origen de quien lo guardó) y por `this`, `window`, `self` y `globalThis` recibe `SecurityError`. Chrome no lo ejecuta y da
  `undefined`. Los getters `window`, `self` y `frames` guardados, y `postMessage.call`, tampoco se dejan usar como en Chrome con
  la ventana ajena (los dos primeros lanzan `SecurityError`; `postMessage.call` manda a la ventana propia, como antes).
- El `localStorage` de un origen es común a sus documentos, y el `sessionStorage`, a los de una pestaña; lo que escribe
  uno de otro proceso llega por el navegador, con su evento `storage`. `document.cookie` sí dice lo que haya en el
  navegador, sea quien sea quien lo cambió.
- Llamando a lo de otro documento del mismo origen: los errores de una tarea se notifican en la ventana que la corre.
  `open` (también con `_self`, `_parent`, `_top` o un nombre) y `location.reload()` de su ventana usan el `sandbox` de ese
  documento, no el de quien llama, como en Chrome 159; `location`, `form.submit()` de sus formularios y sus diálogos, también
  como en Chrome. `window.close()` sí mira el `sandbox` de quien llama (`closed` no cambia hasta que se cierra), pero
  `parent.emergente.close()` desde un marco aislado no. `javascript:` no actúa en un documento del mismo
  origen que ya cargó. Navegar un marco `loading=lazy` que aún no empezó a cargar no hace nada.
- Lo que Chrome acepta de otro documento y aquí aún no: un `ReadableStream`, `WritableStream` o `TransformStream` leído por
  dentro (`new Response(flujoAjeno).text()`, `pipeTo` a uno ajeno: `TypeError`; llamar a sus métodos sí va), un `Path2D`,
  degradado o patrón de lienzo, una `CryptoKey` (ver `crypto.md`), un `MediaSource` en `createObjectURL`, y un nodo ajeno en observadores, rangos o `drawImage`.
- El documento inicial en blanco no crea workers y `requestAnimationFrame` no avanza en él. De la red
  descarga sus scripts, sus imágenes y sus hojas, con la CSP heredada (de una imagen, `src` o el primero de `srcset`, sin
  `sizes` ni `<picture>`; las hojas dan `load` pero no se aplican; sin fuentes ni medios). Salen como las de
  la página (los mismos esquemas), por turnos: como mucho 64 en vuelo, sin dejar detrás las de la página ni retrasar su
  `load`. Los marcos que haya dentro de él no cargan nada: su `load` llega igual, los vacíos tienen su documento inicial, y los que llevan `src` o `srcdoc` se quedan con `contentDocument` nulo, como los que fallan. Un nodo de una ventana pasa al documento de
  otra al insertarlo (`appendChild`, `append`, `adoptNode`...), conservando su objeto y los de su `style`, `classList`,
  `dataset`, `attributes`, `children` y `childNodes`, y sus oyentes de eventos (un `signal` de esos ya no los quita),
  salvo si él o sus descendientes tienen raíz de sombra o estado propio fuera del árbol (elementos personalizados,
  controles de formulario, scripts de cualquier espacio de nombres salvo MathML, plantillas y su contenido, lienzos,
  marcos que están en un documento, y vídeo o audio que ya hayan cargado o cambiado algo), o si en su ventana quedan
  otros objetos vivos que los citen (rangos, iteradores,
  observadores, otras colecciones, un estilo computado, un `Attr`...): entonces lanza `NotSupportedError`. Las comprobaciones de la inserción se hacen antes de sacarlo de su
  documento. Las ventanas cerradas no reciben ni entregan nodos, y los métodos de una ventana ya no atienden objetos de
  una cerrada (ni al revés). `importNode` sí copia el nodo de otra ventana del mismo origen (con el valor y
  el estado de sus campos; las raíces shadow clonables no se copian de una ventana a otra). Sacar un marco del documento, aunque se vuelva a insertar enseguida, le da una ventana nueva.
  `ResizeObserver` e `IntersectionObserver` miran también elementos (y aceptan raíces) de otro documento del mismo origen:
  los mide un auxiliar en la ventana del elemento, en sus fotogramas, así que las entradas de documentos distintos llegan en
  llamadas distintas; un elemento que después pasa a otro documento deja de vigilarse. También aceptan uno de otro
  documento `relatedTarget`, `source` de `ToggleEvent` y `CommandEvent`, `popoverTargetElement`, `drawImage`,
  `createPattern`, `texImage2D`, `createImageBitmap` y `KeyframeEffect` (`animate`): la animación es de la ventana que la
  crea y se pinta en la del elemento, pero el `getAnimations` del elemento no la da, no sigue líneas de desplazamiento y en un
  documento en blanco no se ve (allí tampoco las de sus propios scripts). **Falta** (Chrome los acepta): `TreeWalker.currentNode`,
  `ScrollTimeline.source`, `ViewTimeline.subject` y `createMediaElementSource`.
  Los métodos y atributos de la plataforma sí aceptan como `this` objetos de su interfaz de la otra ventana (los atiende la
  ventana dueña del objeto), como en el estándar; sus argumentos tienen que ser de esa misma ventana. Aceptan además un nodo de
  otra del mismo origen `createTreeWalker`, `createNodeIterator`, `serializeToString`, `evaluate` (y el de sus expresiones),
  `createNSResolver` y `StaticRange`: lo que crean es de la interfaz de quien llama, y los errores que salgan de dentro,
  de la ventana del nodo. `insertAdjacentElement`, `setAttributeNode` (con un `Attr` suelto) y los de `caption`, `tHead` y
  `tFoot` traen el nodo ajeno como las demás inserciones, y `compareDocumentPosition` e `isEqualNode` comparan entre
  documentos (`select.add` no: una opción aún no cambia de documento).
  La selección no toma nodos de otro documento (no hace nada; como en la norma, en `collapse` y `setBaseAndExtent`
  un desplazamiento que se pasa falla antes),
  `adoptedStyleSheets` no admite una hoja de otra ventana (`NotAllowedError`) y `customElements.upgrade` de un nodo de
  otra ventana mejora con el registro de la suya.
  Un `Range` se muda: al ponerle un extremo en un nodo de otra ventana del mismo origen (`setStart`, `setEnd` y sus
  variantes, `selectNode`, `selectNodeContents`) pasa a vivir allí, sigue siendo el mismo objeto con su prototipo, deja
  de ser el de la selección y solo lo mueve lo que cambie donde está; si la llamada falla, no se toca. `comparePoint`,
  `isPointInRange`, `intersectsNode` y `compareBoundaryPoints` contestan como para otro árbol, e `insertNode` y
  `surroundContents` adoptan el nodo. Pendiente frente a la norma: `TreeWalker.currentNode` no admite un nodo de otra
  ventana, y un `Range` mudado a un marco que luego se quita deja de funcionar.
- Un marco de otro origen solo navega la pestaña con un gesto del usuario en él o hacia el sitio que ella ya muestra. HTML no pide
  el gesto; es una defensa contra anuncios que secuestran la pestaña, como en Chrome.
- Un marco con documento propio que se vuelve a abrir con `document.open()` da otra vez `load` en su elemento, salvo que quien
  lo contiene sea de otro origen. Si está
  aislado sin `allow-scripts`, desde fuera no se alcanza (en Chrome sí). Una URL `javascript:` en un marco que ya muestra otra página no se ejecuta
  dentro de ella. Los marcos `blob:` que no son `text/html` quedan vacíos.
- Un marco sin nombre, o con el nombre repetido, visto como `e.source` de su mensaje es otro objeto que el mismo visto por
  posición. `parent.parent` desde tres niveles o más da la ventana superior. Los marcos `loading=lazy` sin cargar no cuentan en
  las ventanas ajenas, ni cambian cómo se encuentra un marco los `window.name` que ponga su documento. `Origin.from` de una
  ventana ajena del mismo origen lanza `TypeError`. `document.domain` no lanza en un marco con `sandbox` que conserva su origen.
  Las peticiones de un documento `about:srcdoc` salen sin `Referer`, y la navegación de la pestaña no aplica la política de
  referrer del documento.
- `OffscreenCanvas` transferido a otra ventana.
- Las cookies `SameSite` solo miran el sitio de arriba y el del marco, no los antepasados intermedios: en A→B→A, el
  marco A de dentro recibe las `Strict` y `Lax` de A (Chrome no).
- Los límites de workers y lienzos son comunes a la página y a sus marcos del mismo proceso; los marcos de otro sitio tienen los suyos.
- Historial: cargar otro documento en un marco no añade entrada (atrás no lo deshace). `<object>` y `<embed>` con
  documentos.
- `<frameset>`: los bordes se pintan lisos y no en relieve; si los píxeles fijos no caben, se salen en vez de encogerse.
- El marco se compone recto y opaco: no se aplican transformaciones, opacidad ni esquinas redondeadas de su elemento. Con un
  `corner-shape` que no sea `round`, sí se recorta a su forma (píxeles y ratón), sin suavizado. Lo que la página pinta encima
  de un marco se respeta por rectángulos, y los recortes con forma de sus antepasados no le llegan.
- La rueda no pasa a la página al llegar al final de un marco; la búsqueda no entra en
  los marcos.
- Política de permisos (`allow`, `allowfullscreen` y la cabecera `Permissions-Policy`, con la de cada documento de arriba):
  solo `fullscreen`, `picture-in-picture`, `cross-origin-isolated`, `clipboard-read` y `clipboard-write`. Se analizan 4 KiB de `allow`, en directivas enteras.
  Sin `-Report-Only`, informes ni `document.featurePolicy`.
- `credentialless`. Los permisos que pide un marco se deniegan, salvo el acceso al almacenamiento y leer el portapapeles con `allow="clipboard-read"` (se pregunta por el origen de arriba).
- Storage Access API: sin `requestStorageAccessFor`, sin `requestStorageAccess({...})` para otros almacenamientos ni la
  cabecera `Sec-Fetch-Storage-Access`; el acceso no pasa a la siguiente carga del marco (se vuelve a pedir, sin
  preguntar). El marco aislado necesita `allow-storage-access-by-user-activation`.
- Descargas iniciadas en un marco. Un marco aislado solo abre pestañas con `allow-popups-to-escape-sandbox`.
- web-platform-tests de marcos, con los procesos de verdad: `cargo x suites --solo wpt-browser` (mínimos en `pruebas/minimos.txt`).
