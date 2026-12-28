# sys

**Resumen:** Ventanas con marco propio, IPC, memoria compartida, sandbox del renderer y de medios, TLS (Schannel), CNG, DPAPI, Media Foundation y WASAPI; esperas de alta resolución; prototipo de Direct3D 11, DirectComposition y DXVA.

El sandbox se comprueba con un proceso hijo real: sin red (tampoco loopback), sin acceso a la carpeta
del usuario, sin crear ni abrir procesos y sin portapapeles; solo IPC y memoria compartida.
La validación de certificados TLS no se puede desactivar; la revocación se comprueba con fallo suave: vale la
respuesta OCSP que adjunta el servidor (la valida Windows) y, si falta o no vale, se pregunta en línea.
En Linux no hay TLS del sistema (`tls::HAS_SYSTEM_TLS` es falso): `sys` solo lee las raíces de la distribución
(`tls::root_bundle`, primera ruta conocida que exista, 4 MiB como mucho) y la cadena la validan `crypto` y `net`.

Prototipo de GPU (`gpu`, sin usar aún por el navegador): dispositivo Direct3D 11, sombreadores compilados con
`d3dcompiler_47.dll`, texturas y superficies de composición compartidas entre procesos y presentación por
DirectComposition; diseño, tabla de compatibilidad con el sandbox y medidas en `docs/GPU.md`.

En Linux hay canal entre procesos y memoria compartida (`socketpair` y `memfd` sellados; los descriptores viajan solo
del navegador al hijo), probados contra un otro extremo hostil. El renderer se lanza aislado (`sandbox_linux.rs` sobre
`sillar-sys-jail`); donde el sistema no lo permite, el navegador explica cómo instalarlo y no carga webs. Todo el
espacio de trabajo compila en Linux; no hay todavía medios del sistema, GPU, cámara ni micrófono: quien los pide recibe
«no disponible» y en las páginas `canPlayType` da cadena vacía y `getContext` de WebGL da `null`.

En Linux hay ventanas sobre Wayland, directamente por su socket (`sillar-wayland` y `sillar-xkb`, sin `libwayland`,
`libxkbcommon` ni X11): bucle con despertares y temporizadores, ventanas `xdg_toplevel` sin marco del sistema, pintado
con sombra y dos búferes `wl_shm` con daño, escala fraccionaria y varios monitores, pantalla completa, emergentes y
etiquetas (`xdg_popup`), formas de cursor (`cursor-shape-v1` o el tema Xcursor), ratón (botones, rueda, doble clic),
teclado (grupos, niveles, texto, repetición, teclas muertas, Compose y AltGr) y mover, redimensionar, minimizar,
maximizar y cerrar con la barra propia; portapapeles (texto, HTML e imagen), selección primaria y soltar archivos; por el portal del escritorio (cliente
D-Bus propio, `sillar-dbus`), el tema claro u oscuro, el movimiento reducido y la inhibición del reposo. Probadas contra un compositor de mentira y, a mano, contra GNOME 46 sin
pantalla (`cargo run -p sillar-sys --example ventana`). Ahí el navegador carga y usa
páginas `http` y `file:` (texto, CSS, imágenes, formularios, JavaScript, enlaces, historial, pestañas). Lo prueba de
extremo a extremo `cargo test -p sillar --test linux_page`, desde una ruta con el perfil de AppArmor: usa el compositor
de mentira servido por un socket (`fake_compositor`, solo con `pruebas`) y falla, sin saltarse, si no puede aislar.
La carpeta de descargas es la de `user-dirs.dirs` (`XDG_DOWNLOAD_DIR`) o `~/Downloads`.

No soportado o pendiente:
- Linux: sin claves del sistema solo se guardan los ajustes: ni historial, marcadores, sesión, cookies, datos de sitios,
  contraseñas ni registros de service workers.
- Linux, navegador: no hay selector de archivos (`input type=file` no hace nada, «Guardar como PDF» avisa del fallo y,
  con «preguntar dónde guardar», la descarga se cancela sin aviso). Un segundo arranque sobre el mismo perfil no puede
  pasar la dirección al primero: espera 5 s, lo dice por la salida de errores y acaba.
- Linux, captura: Wayland solo dice que la ventana no se ve si el compositor lo cuenta (`suspended`), y tarde: la regla
  de no abrir sin indicador a la vista no se cumple siempre. Hoy no hay cámara ni micrófono reales; hay que resolverlo
  antes de ponerlos.
- Linux, portapapeles: se usa desde el hilo del bucle y con el foco del teclado (sin él, `WouldBlock`, también para
  vaciarlo). La imagen de otra aplicación llega codificada y no se decodifica: `get_image` contesta `Unsupported` y
  `get_contents` la deja en `None`. La selección primaria está solo en `sys` (`get_primary_text`, `set_primary_text`):
  nadie pega con la rueda ni copia al seleccionar. De lo ajeno se admiten 32 MiB y se espera 3 s. Soltar: solo archivos
  `file:` de este equipo, 4096 como mucho; no se puede empezar un arrastre. La contraseña copiada va marcada con
  `x-kde-passwordManagerHint`, que solo respetan algunos gestores.
- Linux, escritorio: sin bus de sesión o sin `xdg-desktop-portal` queda el tema claro, sin movimiento reducido, y
  `PowerRequest::new` da error. `FrameOptions` solo cuenta por `dark` (fondos y colores del marco son de DWM).
  `ThemeChanged` dice la preferencia del escritorio aunque la ventana haya pedido otro tema. El movimiento reducido no
  avisa de sus cambios. El bucle espera 1 s como mucho a los primeros ajustes; pedir energía puede bloquear hasta 2 s
  por respuesta si el escritorio no contesta. En GNOME sin `gnome-session` el portal solo admite `Keep::Display`; lo
  demás se niega. El portal no deja comprobar que quien está detrás haya inhibido de verdad. Sin `SystemTimeChanged`.
- Linux, ventanas: sin IME, diálogos, ventanas flotantes, panel multimedia, puntero
  bloqueado ni mensajes entre procesos del bucle (`send_to_loop`). `activate` no hace nada y no hay posiciones en
  pantalla. `is_minimized` es lo que el compositor dice que no se ve (`suspended`, `xdg_wm_base` 6; GNOME lo dice a los
  pocos segundos) y `restore` no puede sacar de ahí. Las emergentes no piden agarre: no reciben el teclado ni se cierran
  al pulsar fuera, y moverlas las crea de nuevo. Los cursores animados se quedan en su primer fotograma, y sin
  `cursor-shape-v1` se piden al tema a escala entera. Se conecta por `WAYLAND_DISPLAY` y `XDG_RUNTIME_DIR` (no por `WAYLAND_SOCKET`); un
  compositor sin lo mínimo (`wl_compositor` 4, `wl_shm`, `wl_seat` 5, `xdg_wm_base` 2) da error.
- Linux, teclado: los nombres de símbolo que no están en la tabla no escriben nada. El `keyCode` de la puntuación sigue
  a Windows en las disposiciones española, latinoamericana, alemana y francesa; en las demás sale de la posición. Las
  líneas de Compose que piden modificadores se saltan, y dos nombres de un mismo carácter (el antiguo y el Unicode) no
  se distinguen en una secuencia. Sin tabla de Compose las teclas muertas no escriben.
- Linux: una región de solo lectura lo es frente a `mmap`, `mprotect` y reabrirla; su dueño (el mismo usuario) aún
  puede cambiarle el modo con `fchmod`, que tendrá que negar el filtro de llamadas del aislamiento.
- Linux: el núcleo cuenta por usuario los descriptores enviados y sin recoger, y los compara con el límite de abiertos
  de quien envía: un hijo que no lee puede impedir compartir con los demás hasta que se le da por perdido. El navegador
  tendrá que subir ese límite al arrancar.
- Linux: una región recibida no se puede volver a compartir (en Windows sí); hoy nadie lo hace.
- Gestos de touchpad de precisión (sin fases ni inercia) y arrastrar y soltar que no sea de archivos.
- Certificados de cliente, pinning y Certificate Transparency.
- La renegociación de TLS 1.2 no está probada contra un servidor real.
- El renderer no recibe las rutas del perfil en su entorno, pero sí la del ejecutable, que puede contener el nombre de usuario si se instala en su carpeta.
- Mica, color de título y bordes solo en Windows 11.
- Escritura de archivos (`showSaveFilePicker`, `createWritable`): si el proceso muere con una escritura abierta queda
  su temporal `~sillar-*.tmp` junto al archivo, tambien en una ventana de incógnito. Arreglo pendiente para cuando se
  divida `sillar-sys`: abrirlo para que Windows lo borre al cerrarse (`FILE_FLAG_DELETE_ON_CLOSE` o la disposición
  equivalente) y quitar esa marca justo antes de ponerlo en su sitio.
