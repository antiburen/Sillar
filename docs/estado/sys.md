# sys

**Resumen:** Ventanas con marco propio, IPC, memoria compartida, sandbox del renderer y de medios, TLS (Schannel), CNG, DPAPI, Media Foundation y WASAPI; esperas de alta resolución; prototipo de Direct3D 11, DirectComposition y DXVA.

El sandbox se comprueba con un proceso hijo real: sin red (tampoco loopback), sin acceso a la carpeta
del usuario, sin crear ni abrir procesos y sin portapapeles; solo IPC y memoria compartida.
La validación de certificados TLS no se puede desactivar; la revocación se comprueba con fallo suave: vale la
respuesta OCSP que adjunta el servidor (la valida Windows) y, si falta o no vale, se pregunta en línea.

Prototipo de GPU (`gpu`, sin usar aún por el navegador): dispositivo Direct3D 11, sombreadores compilados con
`d3dcompiler_47.dll`, texturas y superficies de composición compartidas entre procesos y presentación por
DirectComposition; diseño, tabla de compatibilidad con el sandbox y medidas en `docs/GPU.md`.

En Linux hay canal entre procesos y memoria compartida (`socketpair` y `memfd` sellados; los descriptores viajan solo
del navegador al hijo), probados contra un otro extremo hostil sin aislar. Todavía no se puede lanzar ningún proceso:
falta el aislamiento. Todo el espacio de trabajo compila en Linux; no hay todavía ventanas, medios del sistema, GPU,
cámara ni micrófono, y quien los pide recibe «no disponible».

No soportado o pendiente:
- Linux: sin ventanas no arranca el navegador, y sin lanzar procesos no hay renderer, medios ni captura. Sin claves del
  sistema no se guardan contraseñas, perfil cifrado ni registros de service workers.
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
