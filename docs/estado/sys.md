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
espacio de trabajo compila en Linux; no hay códecs del sistema (los medios van con los propios, ver
`docs/estado/medios.md`), GPU, cámara ni micrófono: quien los pide recibe «no disponible» y `getContext` de WebGL da
`null`. El sonido sale por el servidor PulseAudio o `pipewire-pulse` de la sesión: `sys::sound` solo encuentra su socket
y su testigo y lo abre (en el navegador); el protocolo es de `sillar-pulse`.

En Linux hay ventanas sobre Wayland, directamente por su socket (`sillar-wayland` y `sillar-xkb`, sin `libwayland`,
`libxkbcommon` ni X11; el código está en `sillar_desktop::window`, en Rust seguro, y `sys` le da lo que pide
`unsafe` y lo reexporta en `sys::window`): bucle con despertares y temporizadores, ventanas `xdg_toplevel` sin marco del sistema, pintado
con sombra y dos búferes `wl_shm` con daño, escala fraccionaria y varios monitores, pantalla completa, emergentes y
etiquetas (`xdg_popup`), formas de cursor (`cursor-shape-v1` o el tema Xcursor), ratón (botones, rueda, doble clic),
teclado (grupos, niveles, texto, repetición, teclas muertas, Compose y AltGr) y mover, redimensionar, minimizar,
maximizar y cerrar con la barra propia; portapapeles (texto, HTML e imagen), selección primaria y soltar archivos; por
el portal del escritorio (cliente D-Bus propio, `sillar-dbus`), el tema claro u oscuro, el movimiento reducido, la
inhibición del reposo y los diálogos de abrir, guardar y elegir carpeta (`FileChooser`); el panel de medios (MPRIS);
método de entrada
(`zwp_text_input_v3`) y puntero encerrado con movimiento relativo (`pointer-constraints`, `relative-pointer`). Probadas
contra un compositor de mentira y, a mano, contra GNOME 46 sin pantalla (`cargo run -p sillar-sys --example ventana`).
Ahí el navegador carga y usa
páginas `http` y `file:` (texto, CSS, imágenes, formularios, JavaScript, enlaces, historial, pestañas). Lo prueba de
extremo a extremo `cargo test -p sillar --test linux_page` y `--test linux_instance`, desde una ruta con el perfil de
AppArmor: usan el compositor de mentira servido por un socket (`sillar-compositor`) y fallan, sin saltarse, si no
pueden aislar. Las demás que abren ventana corren sin escritorio con `cargo x compositor -- cargo x probar completo`
(con `--jaula <carpeta>` donde haga falta el perfil); lo que allí no se puede se dice en `pruebas/linux.txt`.

Sin pantalla (`window::set_headless(true)` antes de crear nada) no hace falta Wayland ni D-Bus: las ventanas
quedan en memoria (escala 1, monitor de 1920x1080, 60 fotogramas por segundo), el portapapeles tambien, y los
portales, MPRIS y el sonido contestan que no hay. No hay entrada ni minimizado; maximizar y pantalla completa no
cambian el tamano, y al cerrar la ventana con el foco no lo recibe otra. En Windows las ventanas existen sin ensenarse. Las pruebas
arrancan asi el navegador con `SILLAR_SIN_PANTALLA` (`cargo test -p sillar --test linux_headless`).

Un segundo arranque con el mismo perfil le pasa la dirección al que está abierto por un socket de `XDG_RUNTIME_DIR`
(solo del usuario; los dos extremos comprueban el usuario del otro) con su testigo de `xdg-activation-v1`, y ese trae
la ventana al frente si el compositor lo admite. `navigator.mediaDevices`, la geolocalización, los mandos y las voces
existen y contestan que no hay ninguno.
La carpeta de descargas es la de `user-dirs.dirs` (`XDG_DOWNLOAD_DIR`) o `~/Downloads`.

Con glibc 2.42 o posterior sobre un núcleo anterior a 6.13 (Ubuntu 26.04 en WSL o en un contenedor) el primer hilo de un
proceso encerrado no se puede crear; `sandbox::child_channel` gasta uno para que los demás valgan. Un proceso encerrado
que cree hilos antes de tomar su canal no llega a tiempo: ahí `cargo test -p sillar-sys --test sandbox_linux` falla, porque
el arnés de pruebas los crea.

No soportado o pendiente:
- Linux: la clave de lo sellado del perfil va en un archivo que solo lee el usuario (ver [crypto](crypto.md)), así que
  no protege de otros programas suyos; con el llavero del escritorio todavía no se guarda nada.
- Linux, navegador: los selectores de archivos son los del portal `FileChooser`. Sin portal no hay ninguno: los de una
  página (`input type=file`, File System Access) se cancelan como si el usuario los cerrara, «Guardar como PDF» lo avisa
  y, con «preguntar dónde guardar», la descarga va a la carpeta de descargas y la lista lo dice. A una página no se le
  deja proponer carpeta (`startIn` se ignora); «Guardar como» de una descarga empieza en la de descargas si existe. Sin
  `XDG_RUNTIME_DIR` un segundo arranque no puede pasar la dirección: espera 5 s, lo dice y acaba. Eso depende de esa
  carpeta: dos arranques con carpetas distintas no se ven.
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
  avisa de sus cambios. El bucle espera 1 s como mucho a los primeros ajustes. `PowerRequest::new` no espera al portal:
  sin bus o sin portal da error, pero que el escritorio se niegue después solo sale por la salida de errores. En GNOME
  sin `gnome-session` el portal solo admite `Keep::Display`; lo demás se niega. El portal no deja comprobar que quien
  está detrás haya inhibido de verdad. Sin `SystemTimeChanged`.
- Linux, diálogos: el de aviso (`dialog::message`) no existe y contesta que no (uno propio tiene que dibujar texto, y
  `sillar-desktop` no tiene con qué; hoy no llega a usarse, porque sin traspaso entre instancias no se pregunta). Sin portal, `Unsupported`; sin ventana
  dueña, solo desde el hilo del bucle. Solo se admiten `file:` de este equipo (una elección con otra cosa es un error).
  El portal no deja pedir que lo elegido no quede en los recientes (incógnito). Desde el hilo del bucle, mientras están
  delante se descartan teclas y ratón, y que pidan cerrar la dueña los cancela; los de `choose` y `choose_save` esperan
  lo que tarde el usuario y no se cierran al destruir la ventana. Elegir carpeta pide la versión 3 del portal.
- Linux, método de entrada: no lo hay hasta `set_ime_allowed(true)`. El navegador decide una vez por suceso según quién
  tiene el teclado (`browser/src/ime.rs`) y no lo pone en contraseñas: las de la página (`type=password`, las que lo han
  sido aunque ahora se muestren y el texto con `-webkit-text-security`, en marcos y sombras) ni las propias. La página lo
  dice en `TextInputState` después de cambiar el campo con el foco: entre tanto vale lo anterior (un script que enfoque
  una contraseña y no suelte el hilo deja el método puesto hasta que termine). No sabe de campos que ocultan lo escrito
  con su propio JavaScript.
  Del campo de una página se le da el texto de alrededor y puede pedir borrar junto a la selección (`beforeinput` e
  `input` con `deleteContentBackward`/`Forward`). No lo hay, y entonces no pide borrar: en incógnito, en la barra
  de direcciones, la de buscar y los campos propios, con `EditContext`, ni en un editable con la selección en más de un
  nodo de texto; en uno, solo se ve y se borra el nodo donde está el cursor. No se le dice si el cambio fue suyo
  (`set_text_change_cause`) ni los idiomas.
  Con el campo se dice qué se escribe (`set_content_type`): el propósito sale de `inputmode` y, sin él, de `type`
  (correo, teléfono, número, URL; con `inputmode=numeric`, cifras). En incógnito todo campo va marcado
  `sensitive_data` y el texto de alrededor no sale del navegador. En una contraseña, con el método desactivado, se dice
  además `password` con `hidden_text` y `sensitive_data`; el protocolo no obliga a un compositor a atender eso con el
  método desactivado. Sin probar contra un método de entrada de verdad.
- Windows, método de entrada: también se activa en las contraseñas (`set_ime_password` no hace nada). Falta que quite el
  contexto (`ImmAssociateContextEx` con nulo, como `set_ime_allowed(false)`) o que diga `IS_PASSWORD` con
  `SetInputScope`, y que `browser/src/ime.rs` decida también allí en vez de cada sitio. Tampoco dice el propósito del
  campo ni marca los de incógnito.
- Linux, puntero: si el compositor suelta el encierro, llega `PointerUnlocked` y el navegador lo da por perdido (la
  página ve `pointerlockchange`); hay que pedirlo otra vez. Sin las dos extensiones, `lock_pointer` contesta `false`.
- Linux, panel de medios: un reproductor MPRIS en el bus de sesión, solo mientras hay algo que enseñar; cualquiera
  del bus puede leerlo y darle órdenes. Sin carátula, lista de pistas, introspección ni `DesktopEntry`; el volumen es
  fijo y no se puede cambiar. `has_media_panel` dice que no: las teclas multimedia que lleguen a la ventana siguen
  contando. Publicarlo puede tener al hilo de la interfaz 2 s con un bus que no contesta, y si el bus se cae no vuelve
  hasta que se quite y se ponga. Sin probar contra un escritorio de verdad.
- Linux, ventanas: las flotantes son ventanas corrientes: Wayland no deja ponerlas encima de las
  demás. `activate` solo trae la ventana al frente con el testigo de quien mandó el último mensaje, y no hay posiciones en
  pantalla. `is_minimized` es lo que el compositor dice que no se ve
  (`suspended`, `xdg_wm_base` 6; GNOME lo dice a los pocos segundos) y `restore` no puede sacar de ahí. Las emergentes
  no piden agarre: no reciben el teclado ni se cierran al pulsar fuera, y moverlas las crea de nuevo. Los cursores
  animados se quedan en su primer fotograma, y sin `cursor-shape-v1` se piden al tema a escala entera. Se conecta por
  `WAYLAND_DISPLAY` y `XDG_RUNTIME_DIR` (no por `WAYLAND_SOCKET`); un compositor sin lo mínimo (`wl_compositor` 4,
  `wl_shm`, `wl_seat` 5, `xdg_wm_base` 2) da error.
- Linux, procesos: ninguno pasa a segundo plano (`set_background` contesta que no está): sin privilegios el núcleo deja
  bajar la prioridad de un proceso pero no devolvérsela, y uno bajado sin vuelta se daría por colgado o iría lento ya
  a la vista.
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
