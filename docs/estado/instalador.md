# instalador

**Resumen:** el programa de Windows se instala y se desinstala a si mismo para un usuario, sin permisos de
administrador (`sillar.exe --install`, `--uninstall`, o una copia llamada `sillar-setup*.exe`). El `.exe`
suelto sigue funcionando igual. Crate `sillar-setup`; lo propio de Windows, en `sillar_sys::install`.

Hace: copia a la carpeta de programas del usuario; acceso directo en Inicio y, si se marca, en el escritorio;
entrada en «Aplicaciones instaladas»; registro como navegador que se puede elegir (http, https, HTML, XHTML y
PDF), sin ponerse como predeterminado; actualiza encima conservando el perfil; con Sillar abierto avisa y no
lo cierra; desinstala solo lo suyo y el perfil solo si se pide. En silencio: `--silent`
(`--desktop-shortcut`, `--delete-profile`, `--allow-downgrade`, `--lang=es|en`); salida 0 hecho, 1 fallo, 2
argumentos, 3 Sillar abierto, 4 cancelado, 5 hay una version mas nueva.

Probado con carpetas temporales y un registro en memoria; la escritura de registro, en un archivo de registro
privado; el acceso directo, en una carpeta temporal.

No probado o pendiente:
- En un equipo: el registro del usuario, sus carpetas, los cuadros de mensaje, «Aplicaciones instaladas» y
  «Aplicaciones predeterminadas».
- El ejecutable publicado importa `VCRUNTIME140.dll`, que un Windows recien instalado no trae, y no limita a
  System32 la busqueda de sus bibliotecas; las dos cosas se arreglan al enlazar la version que se publica.
- Sin firma digital: Windows avisa al abrir lo descargado.
- Las pantallas son cuadros de mensaje de Windows, sin barra de progreso.
