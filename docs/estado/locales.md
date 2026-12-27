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
propósito: un archivo que llega a las descargas no debe poder tirar de otros (ver «El ajuste»). La carpeta es la del documento que abrió el usuario, y la heredan sus
marcos y aquello a lo que navega. Se busca como lo elegido con los selectores de archivos: sin `..` que salga, sin seguir
enlaces ni uniones, sin nombres de dispositivo, flujos (`::$DATA`) ni nombres que Windows lea de otra forma, y con los sitios
vetados. Una ruta de red (UNC o unidad de red) se rechaza antes de tocarla. Además:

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

**Lo que Chrome permite y aquí no**, por tener origen opaco:

- `localStorage` y `sessionStorage` lanzan `SecurityError`, igual que IndexedDB, Cache Storage, los locks, OPFS y los service
  workers. **Es la diferencia que más páginas rompe**: la que toca `localStorage` al empezar deja de ejecutar ese script.
  Darles un almacén por archivo es una decisión de producto pendiente.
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
