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
y la página `sillar(1)`; se ofrece como `x-www-browser` y `gnome-www-browser` con la prioridad más baja. Portada:
`https://sillar.dev`. Las actualizaciones las lleva el sistema de paquetes. Quitarlo no toca los perfiles de usuario.

El ejecutable va sin tabla de símbolos (`CARGO_PROFILE_RELEASE_STRIP=symbols cargo build --release -p sillar`; lo
hace `release.yml` y `cargo x deb --exigir` lo comprueba): 41,4 MB en vez de 49,7 y un `.deb` de 17,8 MB en vez de
18,9. Un pánico sigue diciendo archivo y línea; con `RUST_BACKTRACE` la traza sale vacía y un volcado de memoria no
tiene nombres de función. Sillar no guarda trazas propias.

### El perfil de AppArmor

El paquete lo lleva en `/usr/share/sillar/apparmor/sillar`; no es `conffile`. `postinst` lo copia a
`/etc/apparmor.d/sillar` y lo carga solo si `apparmor_parser -Q -K` lee la copia de `/usr/share` (usa `abi/4.0` y
`userns`: hace falta AppArmor 4). Si no, no escribe nada en `/etc/apparmor.d` y quita el que hubiera puesto. Un
disparador (`triggers`) repite la decisión cuando cambia `apparmor_parser` o `/etc/apparmor.d/abi`, y cada
actualización también. Quitar o purgar lo borra y lo descarga.

- Lo de quien administra va en `/etc/apparmor.d/local/sillar`, que no se borra. Un error en él no quita el perfil.
- `/etc/apparmor.d/sillar` se reescribe (se reconoce por su línea `# sillar: puesto por el paquete`). Un archivo sin
  ella que no sea el `conffile` sin cambios de antes se guarda como `sillar.dpkg-bak`; donde no se entiende el
  perfil, se deja como está. Purgar borra esa copia.
- Desactivado en `/etc/apparmor.d/disable`, se copia y no se carga.

### Cómo probar en un sistema de verdad (máquina desechable)

Con Ubuntu 22.04 o Debian 12 (AppArmor 3.0) y el `.deb`:

1. `apparmor_parser --version`; `sudo apt install ./sillar_*.deb`. Debe decir que no lo instala, y
   `ls /etc/apparmor.d/sillar` no debe encontrarlo.
2. `dpkg -L sillar | grep apparmor` y `apparmor_parser -Q -K /usr/share/sillar/apparmor/sillar; echo $?` (no 0).
3. Reiniciar: `systemctl status apparmor` sin errores. Abrir `sillar` en una sesión Wayland.
4. Pasar a AppArmor 4 (`do-release-upgrade` a 24.04, o Debian 13): sin tocar Sillar, debe existir
   `/etc/apparmor.d/sillar` y salir en `sudo aa-status`. Si no, `sudo dpkg-reconfigure sillar` y anotarlo: el
   disparador no habrá funcionado.
5. Con 24.04: instalar, escribir algo en `/etc/apparmor.d/local/sillar`, reinstalar, `apt remove`, `apt purge`; el
   archivo local sigue y `aa-status` ya no nombra `sillar`.

No probado o pendiente:
- Instalar, actualizar, quitar y purgar en un sistema de verdad; el disparador; nada con un AppArmor 3.0. Los
  guiones solo se han probado con órdenes de mentira (`crates/xtask/src/deb_guiones_pruebas.rs`).
- La actualización desde la versión con `conffile`: no consta que se haya publicado ninguna.
- Sin firma y sin repositorio. `Maintainer` va sin dirección de correo.
