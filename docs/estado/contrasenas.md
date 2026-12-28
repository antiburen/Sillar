# Gestor de contraseñas y autorrelleno

Las contraseñas viven solo en el proceso navegador; en disco van en `contrasenas.bin` del perfil (las del cuadro de usuario
y contraseña HTTP, en `contrasenas-http.bin`), cifradas con DPAPI (la clave del usuario de Windows), igual que las
direcciones (`direcciones.bin`). En Linux las sella una clave guardada en el propio perfil (ver [crypto](crypto.md)):
otros programas del mismo usuario podrían leerlas, y la burbuja de guardar y Ajustes lo dicen. El renderer no puede pedirlas: solo anuncia el
campo con el foco (y su papel) y lo que se envía en un formulario con contraseña. El navegador le pone el origen que él fijó
al confirmar el documento, exige una entrada del usuario en los últimos 5 s para ofrecer nada, y solo admite documentos
`https://` de nivel superior o marcos del mismo origen que la pestaña. Una contraseña sale hacia un renderer únicamente en la
orden de relleno que sigue a un clic en la lista que dibuja el navegador, y se comprueba otra vez que el documento y el
origen (esquema, host y puerto) son los mismos. Un mensaje con otro documento o página, o con valores fuera de límites
(1 KiB por valor), expulsa al renderer; hay pruebas con un renderer hostil en `crates/browser/tests/autofill.rs`.

Si `contrasenas.bin`, `contrasenas-http.bin` o `direcciones.bin` están y no se pueden leer (tomados por otro programa, o sin descifrar) no se escribe
encima y se vuelve a intentar (de un segundo a un minuto); lo que se guarde mientras tanto va a `<archivo>.entretanto`,
cifrado con la clave de ahora, sirve en los arranques siguientes y se junta con lo de antes al leerlo (manda lo nuevo).
La página dice que lo de antes no se puede leer y enseña lo nuevo. «Borrar todo» sí se cumple sin leerlos. Si tampoco se
puede leer lo de al lado, no se ofrece guardar ni rellenar. Lo que se lee y no se entiende, o no se descifra en tres
arranques de dos días distintos, se aparta (se guardan el primero, en `<archivo>.apartado`, y el último, en
`.apartado-ultimo`) y se avisa por la salida de errores;
borrar una contraseña o una dirección borra también lo apartado de ese archivo. Lo que no se puede escribir se reintenta
en el guardado siguiente y, si al salir sigue sin escribirse, se avisa por la salida de errores («perfil sin guardar»).

- Detección en el motor (`sillar-engine::autofill`), como Chrome: `autocomplete` (`username`, `current-password`,
  `new-password`, de direcciones) y, si falta, la posición y el número de campos de contraseña y el nombre, `id`,
  `placeholder` y `aria-label`. Formularios de entrada, registro (contraseña nueva con confirmación) y cambio de contraseña;
  envíos del usuario y de scripts (`submit()`, `requestSubmit()`).
- Burbuja «¿Guardar contraseña?» (Guardar, Nunca, Ahora no) y «¿Actualizar contraseña?» cuando cambia la de un usuario
  guardado o en un formulario de cambio. Sugerencias al enfocar un campo, por origen exacto; nada se rellena al cargar.
- Generador (15 caracteres con CNG, sin caracteres ambiguos) en los campos `new-password`; rellena también la confirmación.
- `sillar://contrasenas/`: lista, búsqueda, mostrar, copiar, editar, borrar, «nunca para este sitio», exportar e importar CSV
  (formato de Chrome; https solamente; celdas con aspecto de fórmula escapadas). Mostrar, copiar, editar y exportar piden
  antes la contraseña de Windows con `CredUIPromptForWindowsCredentialsW` limitado al usuario actual y la comprueban con
  `LogonUserW`; vale 60 s. La exportación advierte de que el archivo no va cifrado. Lo copiado no entra en el historial
  del portapapeles de Windows ni se sincroniza, y se borra a los 30 s si nadie cambió el portapapeles.
- Cada contraseña o dirección lleva un número propio mientras vive el proceso, que no se guarda ni se reutiliza. Los
  botones pintados y la lista de sugerencias señalan por él, nunca por el puesto en la lista: con la entrada ya quitada
  no muestran, copian, editan, borran ni rellenan nada, y nunca otra. A una página solo va una credencial de formulario
  del origen de la lista. Al cambiar lo guardado se repintan todas las ventanas, el foco del teclado sigue a su botón y
  cada ventana tiene su formulario en edición (antes, «Guardar cambios» podía escribirlo en lo que editaba otra).
- `sillar://ajustes/direcciones`: nombre, empresa, dirección, ciudad, provincia, código postal, país, correo y teléfono;
  apagado por defecto. Nunca tarjetas de pago (`cc-*` y campos que lo parecen se ignoran). Se respeta `autocomplete=off`
  en direcciones.
- Acceso HTTP `Basic` (ver net.md), en lista aparte de las de formularios, por origen exacto y `realm`:
  - Se ofrece guardar solo cuando el servidor acepta lo tecleado (respuesta distinta de 401 y 407, aunque sea una
    descarga o un 204) y no lo ha rechazado otra petición mientras tanto; vale para la navegación, los subrecursos y
    los marcos que preguntan. «Nunca» es por origen y `realm`.
  - Lo guardado solo rellena el diálogo, seleccionado entero: no sale nada hasta que el usuario lo acepta. Con varios
    usuarios en el mismo `realm` rellena el usado más recientemente. Tras una respuesta rechazada en la pestaña queda el
    usuario y no la contraseña. Lo guardado por `https://` no se ofrece por `http://`: son orígenes distintos.
  - Si a la página la llevó otro sitio (no la barra, un marcador, la recarga, el historial ni una página del mismo sitio) y
    el diálogo sale con la contraseña, el foco empieza en «Cancelar»: un Intro suelto no manda nada. Se aparta a propósito
    de rellenar y aceptar sin más (Chrome, sin comprobar). No cubre una cadena de redirecciones que pase por otro sitio a
    partir de un enlace del propio.
  - Un marco o un subrecurso solo pregunta si es del mismo origen que la página de arriba y lo pide un documento de ese
    origen: lo que una página de otro sitio meta de uno con contraseña guardada (imagen, marco, `fetch`) recibe el 401,
    sin diálogo. Por eso el suyo se rellena como el de una navegación propia. No se miran los marcos intermedios: un
    documento del propio sitio dentro de un marco ajeno pregunta por sus subrecursos.
  - En incógnito no se ofrece guardar ni se rellena, aunque esté activado ofrecer lo guardado en incógnito.
  - En la página salen como «Acceso HTTP», sin el texto del `realm` (lo escribe el servidor), y se borran y editan como
    las demás. No van en la exportación CSV ni se importan.
  - Mientras hay un diálogo la burbuja de guardar espera: taparía sus botones.
  - Van en su propio archivo, con el mismo cifrado y el mismo trato a lo que no se puede leer o entender.
    `contrasenas.bin` sigue como lo publicó la primera versión: un Sillar anterior lo lee entero y no toca el otro.
  - Cada diálogo cuenta su propio plazo antes de admitir respuesta, también el que sustituye a otro.
- Incógnito: no guarda ni pregunta nada, ni anota usos; solo ofrece lo ya guardado si se activa
  «Ofrecer lo guardado en ventanas de incógnito» (apagado por defecto).
- Modo de prueba: admite `http://` de loopback para el formulario local de `examples/formulario_prueba.rs`, nunca
  muestra el diálogo de Windows (`contrasenas reautenticar si|no` hace sus veces) y no toca el portapapeles.

No soportado o pendiente:
- Linux: no hay con qué comprobar la identidad, así que las contraseñas guardadas se rellenan pero no se muestran, copian,
  editan ni exportan.
- Inicios de sesión sin envío de formulario (por `fetch` o XHR, comunes en aplicaciones de una página): no se detectan.
- Cuentas que solo usan PIN o Windows Hello: `LogonUserW` no puede comprobarlas y no se muestran las contraseñas (Chrome
  usa Windows Hello; aquí haría falta WinRT).
- La lista de sugerencias no se maneja con el teclado ni se filtra con lo escrito; no hay relleno de un clic en el
  icono de la llave ni aviso de contraseñas filtradas, repetidas o débiles.
- Sin campos de usuario y contraseña en pasos separados (primero el usuario, luego la contraseña en otra página).
- Sin edición de direcciones guardadas (solo añadir y borrar) ni varios países con formatos propios.
- Borrar datos de navegación no ofrece borrar contraseñas (se hace en su página).
