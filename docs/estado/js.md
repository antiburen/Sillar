# js

**Resumen:** ES2023, y parte de lo posterior (`Temporal` incluido), en scripts y módulos ES: parser, bytecode, VM, GC propio, builtins, RegExp e `Intl`; API para clases y funciones del anfitrión.

Conformidad medida con test262 (`language`, `built-ins` y `annexB`): 47 748 de 47 852 pruebas aplicables (99,78 %),
incluidas las de módulos, `import()`, `import.meta`, `await` de nivel superior y módulos JSON.
De lo posterior a ES2023 están los ayudantes de iteradores (con `concat`, `zip`, `join` e `includes`), las operaciones
de `Set`, `getOrInsert`, `Promise.try`, `RegExp.escape`, `Error.isError` (también con `DOMException`),
`Math.sumPrecise` y `f16round`, los buffers redimensionables (`SharedArrayBuffer` crecible) con `transfer`,
`Float16Array` y `DataView` de 16 bits, base64 y hexadecimal en `Uint8Array`, `Atomics.waitAsync` y `pause`, `JSON.rawJSON` y el texto original en el `reviver` (solo se prepara si la función puede
leer su tercer argumento; si lo lee, analizar así cuesta más del doble que antes), `using` y `await using` con
`DisposableStack`, `AsyncDisposableStack` y `SuppressedError`, y en RegExp los modificadores `(?i:…)`, los nombres
repetidos en alternativas distintas y el modo `v` entero, con `\q{…}` y las propiedades de secuencias (`RGI_Emoji`…, los
emoji de Emoji 17.0).
Contando como fallo las 1 145 omitidas por características no soportadas, 97,45 %. Sin compilación JIT, por seguridad:
el renderer prohíbe el código dinámico, así que el cálculo intensivo será bastante más lento que en Chrome.

La recursión por funciones nativas (`apply`, `forEach`, getters, conversiones, trampas de `Proxy`, generadores) la
corta la pila gastada, no un número de niveles: cada hilo que ejecuta scripts dice cuánta pueden gastar
(`set_thread_stack_budget`; la página y los workers lo dicen). Un hilo que no lo dice se queda en 200 reentradas.

La pila de los errores (`stack`) lista las funciones de la biblioteca como V8 (`at Array.map (<anonymous>)`,
`at g.next (<anonymous>)`), sin las del anfitrión ni las que solo pasan la llamada. El código de `eval` y
`Function` sale como en V8 (`at eval (eval at f (URL:4:28), <anonymous>:1:6)`), y un error de sintaxis al compilarlo
lleva los marcos de quien lo pidió. Los marcos se
nombran como en V8, con el nombre inferido de donde se guardó la función (`obj.metodo`, `Clase.metodo`), y tras un
`await` salen quienes esperan (`at async f`, `at async Promise.all (index 1)`). Difiere de Chrome: en esos errores la columna del que llama a `eval` es la de
la llamada, y un `setTimeout` con texto se nombra `<eval>`; `'' + array` muestra `join` y `toString` cuando V8 no los muestra, y
`x is not a constructor` nombra por su valor lo que no es una cadena de nombres e índices simples (el `super` sin
constructor dice otra cosa que V8).

`stack` es, como en V8, un accesor propio que va antes que `message`; las `DOMException` que lanza la plataforma lo
tienen y las de `new DOMException` no. `Error.captureStackTrace`, `Error.stackTraceLimit` y
`Error.prepareStackTrace` con sus `CallSite` funcionan como en Chrome: el último solo cuesta si la página lo pone, y
no entrega funciones ni receptores de código estricto, de guiones del navegador ni de guiones de otro origen sin CORS.
Difiere: `prepareStackTrace` tiene que estar puesto al capturar el error (V8 basta con que lo esté al leer), la
cabecera se escribe al capturar (V8 lee `name` en la primera lectura) y `getScriptHash` devuelve la cadena vacía.

Compilación fuera del hilo que ejecuta (`Prepared`): el análisis y la compilación no dependen del heap, así que un
script o módulo se prepara en otro hilo y el runtime solo lo carga y lo ejecuta, con el mismo resultado y los mismos
errores. El motor lo usa con los scripts y módulos externos de 4 KiB o más: hasta que se compilan no están listos y la
página sigue con lo suyo. Hay como mucho 3 hilos de compilación por proceso, con la pila amplia del análisis, prioridad
por debajo de la normal y dos colas: lo que espera para ejecutarse va antes. La API permite además compilar allí por
adelantado las funciones aplazadas (`Prepared::lazy_work`), cediendo a lo urgente; el motor no lo usa, porque dejaba
7-10 MB más por página aun soltando lo no usado al acabar la carga. No hay caché de código de las páginas: su bytecode
no se guarda entre cargas.

Lo que se compila en el hilo que ejecuta (scripts en línea, `eval`, `new Function`, funciones aplazadas, todo lo de los
workers) se hace en él, sea cual sea su tamaño, mientras el anidamiento quepa (48 niveles al analizar, 96 al compilar) y
el hilo no lleve más de 256 KiB de pila gastada desde que entró en el motor; lo demás va a un hilo nuevo con pila amplia.
Crear y esperar un hilo por fuente costaba de 45 a 135 ms con el equipo cargado, decenas de veces por carga en una web
real. Con ello la CPU de compilar cuenta en el presupuesto de la tarea (20 s): un script de 4,5 MB gasta 0,24 s.

Guiones del navegador (`Runtime::eval_internal`, solo fuentes estáticas): se analizan y compilan una vez por proceso y
los runtimes comparten texto, instrucciones y posiciones; cada uno tiene sus constantes, objetos y estado. Todos los
guiones de las ligaduras entran por ahí: una ventana más cuesta unos 14 ms de CPU y un marco en blanco 13 ms (antes 33).
En ellos una `function` no construye ni tiene `prototype` (son los métodos y accesores de la plataforma), salvo que su
texto mire `new.target`: así se escribe un constructor que no sea una `class`. Tampoco pasan por el iterador de la
página: al desestructurar, con `...` o con `for of`, un array corriente se recorre con el de fábrica aunque la página
haya cambiado `Array.prototype[Symbol.iterator]`. Lo que la página entrega como secuencia se recorre con su iterador
(función `sequence` del guion que la recibe).

Numeros a texto: los digitos minimos salen de una implementacion propia de Ryu (Adams, PLDI 2018) con las tablas de
potencias de 5 calculadas al primer uso; se comprueba contra la biblioteca estandar con 200 millones de doubles al azar
y barridos de exponentes. Unica diferencia: justo en medio de dos candidatos se elige el par, como recomienda la
especificacion y hace V8 (la biblioteca estandar redondea hacia arriba).

Textos y JSON: `JSON.parse` se compila una vez para texto estrecho y otra para texto ancho, sin mirar la anchura en
cada caracter; `JSON.stringify` escribe los enteros en el propio resultado; cadena mas entero (`'k' + i`) crea solo la
cadena final si cabe en la celda (22 unidades), y `join` anade las cadenas planas del array sin copiarlas antes.
`/re/.test(x)` no crea el objeto mientras `test` y `exec` de `RegExp.prototype` sean los de fabrica y el argumento sea
una cadena (`RegExpCallee` y `RegExpTest`); en cuanto algo pudiera verlo, se crea y se llama como siempre.

Probado y descartado: crear de una vez, con su forma final guardada por sitio, el objeto de un literal sencillo
(`nombre: valor`, hasta 16). En el caso `objects` gana con PGO un 3 % por minimos y un 5 % por medianas (tres compilaciones
de cada lado), por debajo del 5 % que se pedia. En un bucle que solo crea objetos gana un 10 % con 2 propiedades, un 21 %
con 6 y un 29 % con 12: merece volver a mirarlo si pesan los literales anchos.

Probado y descartado: en las completas, recorrer los objetos corrientes aparte y seguir el ultimo hijo nuevo sin pasar
por la pila de marcado. Sin PGO marcar pasaba de unos 57 a 28 ns por objeto; con PGO, que es como se publica, el marcado
de siempre ya esta en 33 y quedaba en 32. Precargar el objeto al apilarlo no cambiaba nada. Marcar en las completas es
alrededor del 9 % del caso `objects`: para ganar un 5 % habria que quitar mas de la mitad.

Probado y descartado: saltarse las menores cuando no liberan nada y la completa siguiente libera justo despues (un
arbol que mide lo que el presupuesto de lo nuevo vive entero en cada menor). El caso `objects` pasa de 39
recolecciones a 24, pero solo gana un 4 % de tiempo (1 % con PGO): lo que pesa es marcar en las completas.

Recolector generacional sin mover objetos: las recolecciones menores (cada 1-3 MiB nuevos, una fraccion del limite del heap)
solo recorren lo creado desde la anterior, lo viejo modificado (barrera de escritura en objetos y celdas) y las raices; la
completa llega cuando el heap supera su umbral. En el modo de estres cada menor se comprueba con un marcado completo.
Los slots y elementos se cuentan por capacidad, igual al crearlos que al recolectarlos. Reserva de vectores pequenos
(4 valores) que llenan los barridos y toman los objetos nuevos; cuenta en el heap y `trim` la vacia en reposo (un realm
sin basura no guarda nada). Tope: un octavo de lo vivo, al menos min(presupuesto de lo nuevo / 2, 2 MiB) y nunca mas de
4 MiB. El suelo es lo que rota entre dos menores: un objeto con vector de la reserva cuesta al menos 64 + 32 bytes, asi
que un presupuesto gastado solo en ellos libera como mucho un tercio en vectores; con un cuarto, los objetos pequenos de
vida corta volvian a pedir memoria al sistema en cada menor (+14 % de ciclos). Caches
de propiedades: dos entradas por clave en cada funcion y una cache comun de 4 096 entradas (128 KiB por runtime, al primer
uso) para los sitios con mas formas; se invalidan por clave y sobreviven a la recoleccion. Los objetivos de `WeakRef` creados o leidos
se conservan hasta el final del punto de microtareas (KeepDuringJob, como en la especificacion): un bucle de microtareas que
nunca vacia la cola los retiene todos hasta agotar el limite de memoria.

Reparto del heap: `Runtime::heap_stats` da cuantos y cuantos bytes hay de cada tipo con las cuentas del recolector, y en
el modo de prueba la orden `js %heap` lo escribe en la consola de la pagina tras una recoleccion completa. Lo vivo tras
cargar (diciembre de 2026): YouTube 8,9 MiB, Google (busqueda) 10,4 MiB, react.dev 22 MiB. El bytecode con sus fuentes es lo
mayor (30-49 %), luego cadenas (9-19 %), funciones (8-17 %), formas (8-13 %) y vectores de ranuras (7-15 %); los objetos
corrientes, 3-11 %.

Memoria del codigo (un guion grande de 3 MB cargado sin interaccion): el texto fuente es un tercio; las funciones
compiladas que no se ejecutan, la mitad (las de menos de 160 caracteres y los constructores de clase se compilan al
cargar); las aplazadas sin compilar, un 11 % (unos 260 bytes cada una). El analisis completo, que se hace siempre para
dar los errores al cargar, es la mayor parte del tiempo de compilacion.

Probado y descartado por ahora: ranuras dentro del objeto (hasta 2, sin vector; el objeto sigue en 64 bytes). Ahorra
memoria donde hay muchos objetos pequenos (pico del caso `objects` -17 %, `json` -13 %), pero la lectura de cada ranura
pasa por un `match` y cambia el codigo de `run_fast`: `objects` +2 %, `calls` +5 %, `typed` +7 % en ciclos (`json` -4 %).
Con 3 ranuras el objeto crecia a 72 bytes, con el mismo coste. En paginas reales lo que ahorraria es poco: los vectores
de objetos con 2 ranuras o menos (funciones flecha incluidas) son un 1-3 % del heap JS. Siguiente paso si `objects` sigue por encima de Chrome sin
JIT: un vivero que copie (la menor movería lo vivo y soltaria el resto de golpe), solo cuando el interprete no de mas.

`Temporal`: completo con los calendarios `iso8601`, `gregory`, `japanese`, `roc`, `buddhist`, `coptic`, `ethiopic`,
`ethioaa`, `indian`, `islamic-civil`, `islamic-tbla`, `persian` y `hebrew`, con `Date.prototype.toTemporalInstant` y la
integración con `Intl`; las zonas con nombre son las de `Intl` (ver abajo). test262: `built-ins/Temporal` 4 628 de 4 628;
`intl402/Temporal` 1 521 de 2 066 (de lo que falla, casi todo son los calendarios sin soporte y las zonas con nombre,
cuyas reglas pone el navegador y el corredor de test262 no). La lógica está en el crate
`sillar-temporal`, con aritmética entera de 128 bits en nanosegundos; `Temporal.Now` tiene la resolución de `Date.now`.
Un runtime que no lo usa solo paga una función y una propiedad del global; la primera lectura de `Temporal` en un realm
crea sus clases (57 KiB de heap).

`Intl` (ECMA-402): 2 759 de 3 384 pruebas aplicables de `intl402` (81,53 %); contando como fallo las 37 omitidas, 80,65 %.
La mayoría de los fallos son de `Temporal` con calendarios y zonas que faltan (ver abajo). Contrastado además con Chrome 159 en 1 539 expresiones propias: 1 520 coinciden y las
otras 19 están en `crates/js/tests/intl/diferencias.txt`. Incluye `Locale`, `Collator`, `NumberFormat`, `DateTimeFormat`,
`PluralRules`, `RelativeTimeFormat`, `ListFormat`, `DisplayNames`, `Segmenter`, `DurationFormat` y los métodos `toLocale*` y
`localeCompare`. Los `get*` de `Locale` (`getWeekInfo` y compañía) son datos de CLDR sobre lo habitual en cada región e
idioma, como los de Chrome 159 salvo donde test262 pide otra cosa (dirección `undefined` si la escritura no se conoce): no
prometen que `Collator` ordene con `emoji`, `eor` o `phonebk` ni que `NumberFormat` escriba otras cifras.
- Idiomas: es (es-419, es-MX), en (en-GB), fr, de, it, pt (pt-PT), ca, gl y eu. Una variante regional sin datos usa la más
  cercana; un idioma sin datos, el del navegador o `en-US`, y `supportedLocalesOf` no lo anuncia. Gallego y euskera no
  están contrastados: Chrome no trae sus datos.
- Datos: CLDR 48.1 y Unicode 17 en 646 044 bytes dentro del ejecutable, generados por `crates/js/tools/gen_intl.py`. Se
  leen sin copiarlos y solo si la página los usa. Los objetos de `Intl` añaden 19 KiB de heap y unos 0,05 ms a cada runtime
  (de 312 a 331 KiB y de 0,54 a 0,60 ms).
- `Math`: `cbrt`, `expm1` y `log1p` redondeadas correctamente y `asinh`, `acosh` y `atanh` con sus fórmulas sobre ellas
  (bit a bit como Chrome salvo en menos de un argumento de cada 5 000, donde Chrome no redondea bien). El resto son las de
  la biblioteca del sistema: `sin`, `cos`, `tan` y las hiperbólicas difieren de Chrome en el último bit en parte de los
  argumentos, como Firefox.
- Privacidad: el idioma sale del de `navigator.language` como en Chrome, que usa el de su interfaz (`es-ES` da `es`;
  `es-AR`, `es-419`; `en-IN`, `en-GB`), y la zona, como en Chrome, la de Windows por su nombre IANA.
- Zonas: las 418 de CLDR y sus alias, con el nombre canónico que anuncia Chrome (`Asia/Kolkata` es `Asia/Calcutta`). Sus
  cambios de hora, de 1800 a 2101, salen del ICU de Windows a través del navegador (`set_zone_rules`; el script espera la
  respuesta la primera vez, y el navegador carga entonces `icu.dll`). La base es la que traiga Windows: a `America/Coyhaique`,
  `Antarctica/Vostok` y `Asia/Urumqi`, que hoy no están, se les da su desplazamiento actual en cualquier fecha. Sin ICU o
  sin fuente, solo unas sesenta zonas con la regla de hoy.
- Varios realms por runtime, cada uno con su global e intrínsecos; una función corre en el suyo, y de él salen su
  `prototype` (aunque lo pida primero otro) y lo que `new` construye con ella. Las pruebas `cross-realm`
  de test262 (que la cifra de arriba omite): 178 de 187 y las de `intl402`, 10 de 10. Hasta 4 096 realms a la vez: los huecos de
  los que se sueltan (y los de sus clases del anfitrión) se reutilizan, con una generación que invalida los identificadores
  viejos. Uno retirado sigue funcionando mientras se alcance algo suyo desde fuera y el recolector lo suelta cuando no; lo que
  el anfitrión guarda de él (raíces y clases) no lo mantiene vivo.
- Para el anfitrión, propiedades perezosas: los accesores de sus clases se crean al leerlos por primera vez, y
  una clase puede además dejar sus miembros para cuando se construya (`ClassBuilder::deferred_members`, lo que hacen
  todas las ligaduras: una ventana declara unas 440 clases, construye unas 80 y de las demás no crea envoltorios ni
  interna los nombres de sus unos 2 200 miembros).
  `define_lazy_property` publica una propiedad de datos cuyo valor crea el anfitrión en la primera lectura; hasta
  entonces `in`, las claves, borrarla, asignarla o congelar el objeto no la crean.

No soportado o pendiente:
- Módulos: `import defer`, `import source` y los de texto o bytes. Un módulo vive tanto como el runtime.
- `Intl`: `v8BreakIterator`, calendarios distintos del gregoriano, dígitos no latinos
  y variantes de colación; fuera de latín, griego y cirílico se ordena por punto de código. `Segmenter` no usa diccionarios
  (chino, japonés, tailandés). Sin las mayúsculas propias del turco, azerí y lituano.
- `ShadowRealm`. `SharedArrayBuffer`
  solo existe si el anfitrion lo publica (`crossOriginIsolated`, como Chrome); `Atomics` siempre. `FinalizationRegistry` limpia en una microtarea tras la recolección.
- Diferencias conocidas entre realms, de uso raro: un constructor de la plataforma al que `Reflect.construct` da un
  `newTarget` de otro realm sin `prototype` objeto toma el de su clase (no el del realm de `newTarget`); el resultado de
  `next()` de un generador asíncrono y las funciones de resolver que recibe un `then` ajeno son del realm de quien
  llama; y los accesores heredados de `RegExp` y `compile` no miran el realm.
- `Atomics.waitAsync` resuelve su promesa como tarea del anfitrion (`settle_async_waits`): ventanas y workers lo hacen;
  `evaluate` y las pruebas sin bucle tienen que llamarlo ellos.
- `DataView.prototype.byteLength` y `byteOffset` devuelven 0 con el buffer separado o la vista fuera de el, como pide hoy
  test262; Chrome 159 todavia lanza `TypeError`.
- Posterior a ES2023: de los iteradores no hay `chunks` ni `windows` (Chrome tampoco).
- `Temporal`: calendarios `chinese`, `dangi` e `islamic-umalqura` (piden datos astronómicos o tablas que no hay): dan
  RangeError y no salen en `Intl.supportedValuesOf`. `Intl.DateTimeFormat` (y con él `toLocaleString`) solo escribe en
  gregoriano: las fechas de calendarios que no sean `gregory` o `iso8601` dan RangeError. Los mensajes de error no son los de
  Chrome, salvo los de receptor, `valueOf` y constructor sin `new`.
- `using`: en el nivel superior de un guion (y de `eval`) es error de sintaxis, como en Chrome. Un generador que se abandona
  sin cerrar no libera sus recursos (la especificación tampoco).
- `f.caller` y `f.arguments` de una función no estricta se leen de la pila, como en Chrome (no son el `%ThrowTypeError%`
  de la especificación). Dos diferencias: un parámetro capturado y reasignado sale con su valor actual (V8 da el
  recibido), y de los argumentos que sobran respecto a los parámetros solo se guardan si la función usa `arguments`,
  tiene resto o su código lee algún `.arguments`; en las demás, `f.arguments` tiene la longitud correcta y esos
  elementos salen `undefined`.
- RegExp: sí están `RegExp.$1`…`$9`, `input`, `lastMatch`, `lastParen`, `leftContext` y `rightContext` (los usan detectores de
  navegador como Detectizr), con setters que no hacen nada como en V8 (la propuesta dice que no los haya, y 5 pruebas
  de test262 lo comprueban) y sin su matiz de realms y subclases.
- `Date` aplica la tabla de cambios de hora que le dé el anfitrión; sin ella, un desplazamiento fijo.
- Un patrón `v` maneja como mucho 524 288 caracteres de cadenas (unos 40 `\p{RGI_Emoji}`); más es un `SyntaxError`.
- Topes de una búsqueda de `RegExp`: 12 millones de pasos, más 16 por unidad del texto cuando la puede cortar la
  interrupción (se pregunta cada 65 536 pasos), y una pila de retroceso de 4 millones de entradas de 16 bytes (64 MiB),
  que no cuenta en el montón de la página y no queda reservada. Las repeticiones cuyas alternativas empiezan por
  caracteres distintos, como `(?:a|b)*`, `([^"\\]|\\.)*` o `(.|\n)*?`, no guardan una entrada por iteración, aunque
  el cuerpo entero sea un grupo que captura; con capturas o miradas dentro del cuerpo, sí.
- El límite de memoria es una estimación del motor, no contrastada con la RAM real del proceso.
