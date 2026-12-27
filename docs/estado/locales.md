# Documentos del disco (`file:`)

Un archivo abierto por el usuario ejecuta scripts (según el ajuste general de JavaScript; no hay ajuste por sitio) y carga lo
que tiene al lado: estilos, imágenes, scripts clásicos, fuentes, audio, vídeo y marcos; los enlaces, el historial y la recarga
funcionan. Cada documento tiene un **origen opaco propio** y va en **su propio proceso**, que no se comparte con nadie, tampoco
pasado el tope de procesos.

**Quién decide.** El renderer no dice nada: pide una URL, y el navegador la mira contra la carpeta que apuntó al cargar ese
documento (`host/src/local_files.rs`, `Places::local_file` en `sillar-fsaccess`). Solo `GET`, sin CORS (salvo las fuentes) y
como script, estilo, imagen, fuente o medio: nunca con `fetch`, XHR ni para el script de un worker. Las páginas `http`, `https`,
`data:` y `blob:` no leen ni navegan a `file:`.

**Qué puede leer: su carpeta y lo que cuelga de ella.** Chrome deja leer todo el disco; aquí no, a propósito: un archivo que
llega a las descargas no debe poder tirar de otros. La carpeta es la del documento que abrió el usuario, y la heredan sus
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
