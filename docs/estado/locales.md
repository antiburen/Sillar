# Documentos del disco (`file:`)

Un archivo abierto por el usuario ejecuta scripts (según el ajuste general de JavaScript; no hay ajuste por sitio) y carga lo
que tiene al lado: estilos, imágenes, scripts clásicos, fuentes, audio, vídeo y marcos; los enlaces, el historial y la recarga
funcionan. Cada documento tiene un **origen opaco propio** y va en **su propio proceso**, que no se comparte con nadie, tampoco
pasado el tope de procesos.

**Quién decide.** El renderer no dice nada: pide una URL, y el navegador la mira contra la carpeta que apuntó al cargar ese
documento (`host/src/local_files.rs`, `Places::local_file` en `sillar-fsaccess`). Solo `GET`, sin CORS (salvo las fuentes) y
como script, estilo, imagen, fuente o medio: nunca con `fetch`, XHR ni para el script de un worker. Las páginas `http`, `https`,
`data:` y `blob:` no leen ni navegan a `file:`.

**Qué puede leer: de entrada, su carpeta y lo que cuelga de ella.** Chrome deja leer todo el disco; aquí no de entrada, a
propósito: un archivo que llega a las descargas no debe poder tirar de los de otras carpetas (ver «El ajuste»); de los que
tiene al lado o debajo, sí, si acierta el nombre. La carpeta es la del documento que abrió el usuario, y la heredan sus
marcos y aquello a lo que navega. Se busca como lo elegido con los selectores de archivos: sin `..` que salga, sin seguir
enlaces ni uniones, sin nombres de dispositivo, flujos (`::$DATA`) ni nombres que Windows lea de otra forma, y con los sitios
vetados. Una ruta de red (UNC o unidad de red) se rechaza antes de tocarla.

**Comprobar y abrir son el mismo archivo.** El navegador aprueba la ruta resuelta y, al abrirla (`sillar_sys::links::open_resolved`),
exige que lo abierto esté justo ahí: en Linux el núcleo no sigue ningún enlace (`openat2`); en Windows se mira la ruta del
archivo ya abierto. Se lee de ese mismo manejador. Así, cambiar una carpeta del camino por un enlace o una unión entre una
cosa y otra da error, no el archivo de fuera. En Windows un enlace simbólico (no una unión) puesto en una carpeta de en medio
se llega a seguir antes de rechazarlo; crearlo exige permiso. Un listado se mira antes y después de hacerlo.

**Abrir un enlace.** Si lo que el usuario abre es un enlace a un archivo de **otra carpeta**, se muestra, pero no lee nada de
al lado ni guarda nada: la carpeta saldría de donde está el enlace y el almacén de a dónde va. Un enlace a un vecino, o un
archivo bajo una carpeta enlazada, van como siempre.

**La línea de órdenes fuera de Windows** (`cmdline::file_args`): un argumento que nombra un archivo que existe
(`pagina.html`, `./x`, una ruta entera, también tras `--single-argument`) es su URL `file:`, byte a byte aunque el
nombre no sea UTF-8, y se abre como lo abierto por el usuario. Lo que se escribe con su esquema (`https://`, `file:`)
es esa dirección; una carpeta o algo que no existe se trata como lo escrito en la barra. Ahí una ruta entera (`/x`,
`~/x`) es siempre un archivo, exista o no: nunca va al buscador. De un nombre que no es texto
no se guarda nada, y desde una página no se llega a él (ni por un enlace, ni como recurso, ni con
`location.reload()`); el botón de recargar sí.

Además:

- **Se rompe** la página que use `../css/x.css`, `../img/x.png` o un enlace a `../index.html`: un sitio guardado o la
  documentación generada se abre desde su raíz, y desde una subcarpeta pierde lo de arriba.
- En la raíz de una unidad y en la carpeta del usuario (o una que la contenga), solo sus archivos, no sus subcarpetas.
- Cada uso tiene sus extensiones (un `.json` no se carga como script, estilo ni imagen).
- En los sitios vetados (`AppData`, los del sistema, `Program Files`, las carpetas de puntos) el documento se abre, pero no
  carga nada de al lado. Excepción: dentro de la carpeta temporal (un comprimido abierto desde el explorador).
- En una unidad de red, igual: se abre sin nada de al lado.

## El ajuste «Archivos de este equipo»

En Ajustes, bajo Privacidad: «Solo su carpeta (recomendado)», de entrada, o «Todo el disco», como Chrome. Se guarda en el
perfil; incógnito lo hereda; un valor desconocido o un archivo de ajustes estropeado dejan el primero.

Con «Todo el disco» vale `../`, cualquier otra carpeta (también las vetadas arriba) y las otras unidades fijas de este equipo,
además de la del propio documento (`Places::disk_file`). Siguen vetados **siempre**: las rutas de red (UNC y unidades de red:
abrirlas entrega credenciales de Windows), las de dispositivo, los flujos y los nombres que Windows lee de otra forma, la
carpeta de datos de Sillar, seguir enlaces o uniones y las unidades extraíbles que no sean la del documento. Y no cambia lo
demás: ni `fetch`/XHR/CORS a `file:`, ni leer el contenido de lo cargado, ni nada para las páginas de la red.

**Cuándo vale.** Ponerlo, para los documentos que se carguen o recarguen después: los ya abiertos no ganan acceso. Quitarlo,
al momento también para los abiertos (lo ya cargado en la página se queda; las peticiones nuevas se niegan).

## Volver a pedir un documento

Recargar, ir atrás o adelante, duplicar la pestaña o reabrirla no reponen ningún permiso: la entrada guarda solo **por qué
carpeta** se leyó el archivo, y el navegador lo decide otra vez con el ajuste de ahora (`Processes::repeat`). Si ya no puede,
sale la página de error. Se vuelve a leer con la misma carpeta de la primera vez, no con la suya. Lo que el usuario abrió a
mano se recarga siempre, como la primera vez.

**Límite:** la carpeta no se guarda en la sesión. Tras reiniciar, una entrada restaurada se pide como si la abriera el
usuario y recibe su propia carpeta.

## Lo que guarda cada archivo

`localStorage`, `sessionStorage` e IndexedDB funcionan, con la cuota de un sitio. Chrome comparte un solo almacén entre todos
los archivos (b.html lee lo que guardó a.html de otra carpeta); aquí **cada archivo tiene el suyo** y no lo lee ningún otro
archivo ni ninguna web. El origen de sus scripts sigue siendo opaco (`origin` es `"null"`).

- **Clave.** La calcula el navegador al cargar el documento (`store_key` en `host/src/local_files.rs`): `file:///` más la ruta
  resuelta del archivo (mayúsculas, nombres cortos, enlaces y `file://localhost/` dan la misma; `?` y `#` no cuentan). Ningún
  mensaje del renderer la lleva. No la puede dar un sitio, cuyo origen es `http(s)://…` o `null`.
- **Sin almacén:** rutas de red o que no se resuelven, flujos, nombres que no son texto, listados de carpeta, enlaces
  abiertos que llevan a otra carpeta, `data:`, `blob:`, los hilos, y `sandbox` sin `allow-same-origin`. `srcdoc` y `about:blank` comparten el de quien los escribe, si lo tiene.
- **Marcos.** Lo de un marco va particionado por el archivo de arriba, como por el sitio de arriba: otro archivo dentro de un
  marco y un sitio dentro de un marco guardan aparte bajo cada archivo. Sus marcos de la red y los hilos compartidos que
  creen van en procesos de ese archivo. Ahí no hay service workers: bajo un archivo (origen opaco, no seguro) no se pueden
  registrar y `navigator.serviceWorker` no existe.
- **Lo demás es lo de los sitios:** se guardan cifrados en el perfil (la ruta no queda en claro), en incógnito solo en memoria,
  el evento `storage` llega a los documentos del mismo archivo, «Borrar datos de navegación» los borra, «Borrar datos de este
  archivo» (información de la página) borra los de uno, y «borrar al cerrar» les aplica el ajuste general (no hay regla por
  archivo). Sillar no tiene una lista de datos por sitio, así que tampoco por archivo.
- **Límite conocido:** la clave es la ruta. Si otro archivo sustituye a uno en la misma ruta, hereda lo guardado. No hay forma
  barata y sólida de evitarlo: el identificador del archivo cambia cuando un editor guarda escribiendo uno nuevo y renombrando,
  y la fecha de creación se conserva al reemplazar (túnel de NTFS), así que ni detecta el cambio ni deja editar y recargar.
  Mover o renombrar un archivo le deja sin lo guardado.
- La cabecera `Clear-Site-Data` de un sitio dentro de un marco de un archivo borra lo que ese sitio guardó bajo ese
  archivo, y nada más. Solo mientras el documento del archivo sigue abierto.

**Lo que Chrome permite y aquí no**, por tener origen opaco:

- Cache Storage, los locks, OPFS y los service workers lanzan `SecurityError`, y los hilos no tienen IndexedDB.
- Los permisos (ubicación, cámara, portapapeles...) no se conceden ni se preguntan.
- `location.origin` es `null` (Chrome: `file://`).

**Como Chrome:** `document.cookie` se lee vacío; fallan `fetch`/XHR a `file:`, los módulos externos, `import()` de un archivo y
`new Worker('w.js')` (los de `blob:` y `data:` funcionan); un lienzo con una imagen o un vídeo del disco queda contaminado; en
una CSP, `'self'` admite archivos (también en `frame-src`); las reglas de una hoja
del disco no se ven (`cssRules` lanza `SecurityError`).

Lo concedido a un origen opaco (la pregunta de varias descargas) no se recuerda: `"null"` sería el de todos los documentos
del disco y `data:`.

**No cubierto:**

- Cada marco del disco cuenta como un proceso: pasado el tope de marcos con proceso de una pestaña (24), los demás se quedan
  en blanco.
- Los formularios hacia un `file:` no navegan.
- El documento en blanco de un marco (`about:blank` sin `src`) de un documento del disco no carga archivos.
- El menú contextual no ofrece abrir un enlace `file:` en otra pestaña (daría una carpeta nueva a la que elija la página).
