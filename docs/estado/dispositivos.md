# Dispositivos del equipo

Reparto: la API web (`sillar-webapi-devices`) solo dice lo que quiere el documento; el proceso navegador
(`sillar-host`, con las reglas y el estado en `sillar-devices`) comprueba contexto seguro, documento actual, politica de
permisos y que la pestana se vea, pide el permiso a la interfaz y es el unico que habla con Windows (por `sillar-sys-devices`). Antes del permiso la pagina solo sabe que la API
existe.

## Ubicacion (`navigator.geolocation`)
Con el proveedor de Windows (`Windows.Devices.Geolocation`); ningun servicio de terceros. `sillar-sys-devices`
(`location`) lo lleva en un hilo propio; `sillar_devices::location` lleva las peticiones.

### Soportado
- `getCurrentPosition`, `watchPosition`, `clearWatch`, `enableHighAccuracy`, `timeout`, `maximumAge`, y
  `GeolocationPosition`, `GeolocationCoordinates` y `GeolocationPositionError`.
- Permiso por origen de la pestana, recordado como los demas; en incognito no vale el de la ventana normal.
  Retirarlo corta lo que estaba en marcha.
- Contexto seguro (tambien todo lo que contiene al marco), `Permissions-Policy: geolocation` (por omision solo el
  propio origen; los marcos de otro origen, con `allow`); los marcos aislados (origen opaco), nunca.
- El proveedor solo esta en marcha mientras alguna pestana a la vista tenga una peticion concedida.
- Marca en la barra mientras la pestana activa tiene una peticion concedida sin acabar.

### No soportado
- En el documento en blanco de un marco las peticiones fallan (`POSITION_UNAVAILABLE`).
- Sin marca en las pestanas que no son la activa.
- El elemento HTML `<geolocation>`.

### Pruebas
Con proveedores de mentira (`sillar_devices::location::fake`): ninguna prueba toca el de Windows, que puede
ensenar avisos. De `sillar-sys-devices` solo se comprueba la disposicion de las interfaces contra las cabeceras del SDK.
Sin probar con el equipo real: el aviso de Windows y lo que pasa con la ubicacion apagada en los ajustes.

## Mandos de juego (`getGamepads`, `Gamepad`)
Con XInput (`sillar-sys-devices`, `gamepad`); `sillar_devices::gamepad` decide quien sabe de ellos y los lee en un hilo.

### Soportado
- `navigator.getGamepads()`, `gamepadconnected` / `gamepaddisconnected`, `Gamepad`, `GamepadButton`,
  `GamepadEvent` y `vibrationActuator` (`dual-rumble`, como mucho 5 s).
- Una pagina no sabe nada de ningun mando hasta que el usuario pulsa un boton (o hunde un gatillo) estando ella a
  la vista; oculta, no se le dice nada ni puede vibrar. Los mandos solo se leen mientras alguna pestana a la vista
  los quiere, y dejan de vibrar al ocultarse.
- `Permissions-Policy: gamepad` (por omision, tambien los marcos de otro origen). Sin permiso, como Chrome.
- El identificador es el de Chrome para XInput, sin numero de serie, y la disposicion es la estandar.

### No soportado
- Mandos que no son XInput (sin DirectInput ni HID), el boton central, `trigger-rumble` y `ongamepad*` en
  objetos que no son la ventana.
- No hay exigencia de contexto seguro, como en Chrome de hoy.

### Pruebas
Con mandos de mentira (`sillar_devices::gamepad::fake`, orden `mando` del modo de prueba). Sin probar con un mando
de verdad.

## Lectura en voz alta (`speechSynthesis`)
Con SAPI y las voces "OneCore" instaladas en Windows (`sillar-sys-devices`, `speech`); ningun servicio de terceros. La cola
de todos los documentos la lleva el navegador (`sillar_devices::speech`) y suena una frase cada vez. SAPI solo
sintetiza, a un flujo nuestro; lo que suena sale por la misma salida (WASAPI) que el resto del sonido, con una
decima de segundo en cola: la pausa corta a media palabra y silenciar la pestana calla al momento. Los avisos de
palabra y frase se dan cuando su sonido ha salido.

### Soportado
- `speechSynthesis` (`speak`, `cancel`, `pause`, `resume`, `getVoices`, `voiceschanged`, `speaking`, `pending`,
  `paused`), `SpeechSynthesisUtterance` (voz, idioma, velocidad, tono, volumen), `SpeechSynthesisVoice`,
  `SpeechSynthesisEvent` (`start`, `boundary` de palabra y frase, `end`, `pause`, `resume`) y
  `SpeechSynthesisErrorEvent`.
- Como Chrome: solo habla un documento que el usuario ha tocado (`not-allowed` si no), tambien en contextos
  inseguros, y sigue con la pestana oculta. Al irse el documento, calla.
- Frases de 32.767 unidades como mucho y 256 sin acabar por documento; el renderer lo mira antes de mandar nada
  (y el navegador otra vez), y de las pausas y cancelaciones seguidas de una tarea manda una.
- La pestana ensena el altavoz mientras habla (en pausa no) y silenciarla calla su voz: sigue en silencio,
  con sus sucesos. No cuenta para las teclas multimedia.
- La lista de voces son las locales del equipo, con la de siempre la primera. Si no se pudo leer (o esta vacia),
  `getVoices` la vuelve a pedir.
- Una frase acaba siempre: si el hilo de la voz no arranca o muere, `synthesis-failed`.

### Entre documentos
Como en Chrome, una frase en pausa retiene la cola: las de los demas esperan. A diferencia de Chrome, donde
`pause`, `resume` y `cancel` de cualquier pagina mandan sobre lo que suene, aqui cada documento solo manda en lo
suyo, con una excepcion: `cancel` de otro documento quita la frase en pausa (y lo demas de quien la pauso).

### Diferencias con Chrome
- En una pestana silenciada Chrome descarta `speak` sin avisar y no calla lo que ya sonaba.

### No soportado
- El reconocimiento de voz (`SpeechRecognition`).
- Las voces de red que Chrome anade (las de Google): no se envia texto a nadie.
- El suceso `mark` (SSML): el texto se lee tal cual.
- En el documento en blanco de un marco no se habla.

### Pruebas
Con voces de mentira: ninguna prueba suena. En el navegador, `sillar_devices::speech::fake`. En `sillar-sys-devices`, la
disposicion de las interfaces contra las cabeceras del SDK, lo que suena y cuando (`speech::player`) y el camino
entero por SAPI con un motor de mentira puesto dentro del proceso de la prueba, sin registro ni altavoz. Sin
probar con las voces de verdad.

## Movimiento y orientacion (`DeviceMotionEvent`, `DeviceOrientationEvent`, `Sensor`)
Con `Windows.Devices.Sensors` (`sillar-sys-devices`, `sensors`); `sillar_devices::sensors` decide quien lee que y lo redondea
antes de que salga del navegador.

### Soportado
- `devicemotion`, `deviceorientation`, `deviceorientationabsolute` y sus manejadores en la ventana.
- `Sensor`, `Accelerometer`, `LinearAccelerationSensor`, `GravitySensor`, `Gyroscope`, `OrientationSensor`,
  `AbsoluteOrientationSensor`, `RelativeOrientationSensor` y `SensorErrorEvent`.
- Solo en contextos seguros, con la politica `accelerometer`, `gyroscope` y `magnetometer` (por omision, el propio
  origen), sin aviso, como Chrome.
- Como mucho 60 lecturas por segundo, redondeadas (0,1 m/s^2; 0,1 grados), y solo con la pagina a la vista.
- Solo lee el documento que tiene el teclado y los de su mismo origen en la pestana (la comprobacion de foco y
  origen de Generic Sensor, aplicada tambien a los sucesos), para que un marco ajeno no deduzca lo que se teclea.
  La especificacion de los sucesos no la pide: un marco de otro origen no recibe nada hasta que tiene el teclado.
  Diferencia sin comprobar: no se ha visto si Chrome la aplica a `devicemotion` y `deviceorientation`.
- Quitar el ultimo oyente de la ventana suelta el sensor.
- En un equipo sin el sensor: un suceso con todo nulo, o el error `NotReadableError` en `Sensor`, como Chrome.

### No soportado
- `AmbientLightSensor`, `Magnetometer` y el aviso `compassneedscalibration`.
- En el documento en blanco de un marco no hay sensores.
- `referenceFrame: 'screen'` se admite pero las lecturas son las del aparato.

### Pruebas
Con sensores de mentira (`sillar_devices::sensors::fake`, orden `sensor` del modo de prueba). Sin probar con un equipo
que tenga sensores.

## Arrastrar y soltar
La pagina pone los elementos y los sucesos (`sillar-engine`, con el modelo de `sillar-drag`); la sesion la lleva el
proceso navegador (`sillar-host`, `drag.rs`), que solo cree a un renderer que dice que arrastra si el vio la
pulsacion, y cada una vale una vez. Sin proveedor no se arrastra nada y la pagina no ve ningun cambio: **el
navegador de verdad aun no tiene ninguno** (falta OLE); el modo de prueba y el corredor de WPT usan uno de mentira.

### Soportado (con proveedor)
- `draggable`, enlaces, imagenes y texto seleccionado (de la pagina, de un campo o de un editable).
  Donde se escribe (campos, listas y editables) no se arrastra ni con `draggable`.
- `dragstart`, `drag`, `dragenter`, `dragover`, `dragleave`, `drop`, `dragend` y `DataTransfer` con sus modos:
  los datos solo al empezar y al soltar.
- Soltar texto en campos y editables (`insertFromDrop`), moverlo (`deleteByDrag`), Escape, y desplazar al acercarse
  al borde. Los dos con `beforeinput` cancelable: la pagina puede quedarse el texto que se iba a mover.
- Entre documentos del mismo origen de la pestana; un marco de otro origen no se entera, como en Chrome.
- Un documento que no contesta en un segundo no acepta, y soltar sobre el cancela.

### No soportado
- Arrastrar desde o hacia fuera de la pagina (otra pestana, otra ventana, Windows): necesita OLE.
- Archivos, `setDragImage` (no se pinta imagen), la marca de donde caeria el texto y los cursores de arrastre.
- En un campo, el `beforeinput` de lo que se borra con el teclado (tampoco lo habia antes).
