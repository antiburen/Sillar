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

La version que publica `.github/workflows/release.yml` lleva dentro la biblioteca de C++ (`crt-static`: no
necesita `VCRUNTIME140.dll`, que un Windows recien instalado no trae) y busca las bibliotecas que importa solo en
System32 (`/DEPENDENTLOADFLAG:0x800`): una DLL dejada junto al programa no se carga. Las que carga ya en marcha se
piden tambien a System32 (`load_system_library`).

Probado con carpetas temporales y un registro en memoria; la escritura de registro, en un archivo de registro
privado; el acceso directo, en una carpeta temporal.

No probado o pendiente:
- En un equipo: el registro del usuario, sus carpetas, los cuadros de mensaje, «Aplicaciones instaladas» y
  «Aplicaciones predeterminadas».
- Las dos opciones de enlazado de la version publicada (arriba) no las lleva un `cargo build --release` hecho a
  mano. Que no haga falta `VCRUNTIME140.dll` lo comprueba el empaquetado; la busqueda en System32, nadie.
- Sin firma digital: Windows avisa al abrir lo descargado.
- Las pantallas son cuadros de mensaje de Windows, sin barra de progreso.

## Linux

Paquete `.deb` para Ubuntu 22.04 y Debian 12 o posteriores, x86-64 (núcleo 5.15), que crea `cargo x deb`. Instala el
programa en `/opt/sillar` con el enlace `/usr/bin/sillar`, la entrada del escritorio, los iconos, la ficha AppStream
y el perfil de AppArmor `/etc/apparmor.d/sillar`; se ofrece como `x-www-browser` y `gnome-www-browser` con la
prioridad más baja. Las actualizaciones las lleva el sistema de paquetes. Quitarlo no toca los perfiles de usuario.

No probado o pendiente:
- Instalar, actualizar, quitar y purgar en un sistema de verdad.
- El perfil usa `abi/4.0` y `userns`, de AppArmor 4: con el de Ubuntu 22.04 y Debian 12 (3.0) no se espera que se
  pueda leer. La instalación no falla, pero el servicio `apparmor` puede dar error al arrancar por ese archivo.
- Sin firma y sin repositorio. `Maintainer` va sin dirección de correo.
- El ejecutable va con su tabla de símbolos y no hay página de manual.
- Una ruta de archivo que no sea una URL `file:` en la línea de órdenes no se reconoce en Linux.
