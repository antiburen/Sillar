# actualizaciones

**Resumen:** el navegador publicado busca una vez al dia si hay version nueva y avisa; la copia instalada
ademas la descarga, la comprueba, la pone y vuelve a la anterior si no arranca. Solo acepta lo firmado por una
clave que autorice una de las dos raices del dueno (`TRUST`, puestas el 2026-12-29; sus privadas, fuera de
linea). **No se ha probado aun con una version publicada de verdad.**

## Buscar y avisar (`sillar-updater`)

Solo se pregunta si se cumple todo: compilacion de publicacion (`SILLAR_PUBLICACION=1`, que
pone `release.yml`, y sin aserciones de depuracion), sin modo de prueba y en Windows. En Linux no se compila:
Configuracion dice que las actualizaciones llegan con el sistema.

- Una consulta al dia: entre 2 y 10 minutos tras arrancar y cada 24 h; tras un fallo, a la hora, a las 4 h y
  luego cada 24 h. Reiniciar no repite. Nunca antes de haber pintado el aviso de la primera vez, ni con el
  interruptor apagado (salvo el boton).
- Cliente propio: sin perfil, cookies, cache, `Referer`, `Accept-Language` ni Client Hints,
  `User-Agent: SillarUpdate`, sin parametros; lleva `accept`, `accept-encoding` y `Sec-Fetch-*` como cualquier
  peticion de `sillar-net`. Solo HTTPS, tambien en cada redireccion (5 como mucho) y nunca hacia la red local;
  16 KiB y 60 s por origen como mucho.
- No comparte la sesion TLS con la navegacion: usa credenciales de Schannel propias en cada conexion
  (`Config::tls_apart`), asi que ni reanuda una sesion anterior ni deja la suya. Sin ello se reanudaban
  (medido en 127.0.0.1 con TLS 1.2 y 1.3) y el servidor podia unir la consulta con la visita.
- Primero GitHub; `sillar.dev` solo si lo primero falla, no verifica, es mas viejo que lo visto o ha caducado.
- Estado en `%LOCALAPPDATA%\Sillar\Actualizaciones\estado`, uno por instalacion (lo comparten los perfiles).
  Danado: cuenta como apagado. De un formato posterior: ni se usa ni se pisa, y no se busca.
- Interfaz: Configuracion > Acerca de (version, estado, boton e interruptor), punto y entrada en el menu cuando hay
  version nueva o van 30 dias sin noticias, aviso no modal la primera vez (no en incognito ni a pantalla
  completa). «Obtener» abre `https://sillar.dev/` en una pestana.

## Descargar (solo la copia instalada)

Instalada: el programa es `sillar.exe` en la carpeta donde instala `sillar-setup` y esta su `install.list`. La
suelta solo avisa, como antes. Se descarga solo con el interruptor puesto y el aviso ya visto; apagado, ni
tras buscar con el boton.

- En `%LOCALAPPDATA%\Sillar\Actualizaciones`, con nombres nuestros: `manifiesto` (el firmado, tal cual llego),
  `sillar-<version>.parcial` y, comprobado, `sillar-<version>.paquete`; `descarga` (validador e intentos) y
  `cerrojo`. El manifiesto se vuelve a verificar y el paquete se vuelve a resumir cada vez que se usan.
- Mismo cliente aparte que la consulta. Reanuda con `Range` e `If-Range` (solo con `ETag` fuerte; sin el, de
  cero); un 200 empieza de cero; un 206 ha de ser justo el resto. Se corta al pasar del tamano firmado (tope
  de 200 MiB) y al final se comprueba tamano y SHA-256: si no cuadran se borra, dos veces al dia como mucho.
  Un corte se reintenta a la hora. Un intento dura 4 h como mucho.
- Antes de pedir nada: libre 3 veces el tamano mas 200 MiB.
- Red de uso medido (`sillar_sys::net::metered_connection`): no sale sola, hay boton «Descargar»; se vuelve a
  mirar cada 30 s. Si Windows no lo sabe, cuenta como normal.
- Uno a la vez: `cerrojo` se abre sin compartir; otro proceso o perfil ensena el avance y lo deja.
- La carpeta y la de encima no pueden ser enlace ni union. No se sigue ningun enlace puesto dentro y se escribe
  siempre en un archivo recien creado (lo de antes se copia: el nombre podria ser un enlace fisico).
- Restos: se quita lo de versiones ya puestas, retiradas o sustituidas; lo que no lleva nuestros nombres no se
  toca.

Falta o no cubre:
- «Obtener» solo queda cuando lo descargado no se puede poner (una version mala o que ha de esperar, o la
  puesta aun sin tres arranques buenos); entonces la linea de estado sigue diciendo «listo para instalar».
- No se guarda que la descarga fallo: tras reiniciar se ve «hay version nueva» hasta el siguiente intento.
- El cerrojo y los intentos valen por instalacion, no entre usuarios (cada uno tiene su carpeta).
- No se ha probado contra los servidores de publicacion de verdad ni con una red de uso medido real.
- `notas`, `rampa-horas` y `urgente` se guardan o se usan solo para avisar; «urgente» no tiene boton propio en
  la barra, solo el punto en otro color y su texto.
- Lo que cambie en una ventana de otro proceso (otro perfil) no se ve hasta la siguiente vuelta (15 min como
  mucho), y dos perfiles abiertos a la vez pueden preguntar dos veces.
- En una red que resuelva esos dos nombres a direcciones locales la consulta se rechaza.

## Poner la version nueva y volver (`sillar-upgrade`, `sillar-setup`)

Solo la copia instalada (`sillar.exe` en la carpeta del instalador, con su `install.list`) y solo con raices en el
programa. En la carpeta de instalacion, ademas de `sillar.exe`: `sillar-nuevo.exe`, `sillar-anterior.exe`,
`cambio.estado` y dos cerrojos que se borran al cerrarse (`cambio.cerrojo`, `cambio.arranque`). El cerrojo del
instalador solo vale en su sesion de Windows; el archivo vale tambien entre sesiones del mismo usuario. Un
`cambio.estado` que no se puede leer no se toma por vacio (se olvidarian las versiones malas).

1. El programa viejo, sin otra copia abierta y con el cerrojo del instalador, vuelve a verificar el manifiesto
   guardado (firma, epoca, serie, caducidad, version mayor, que no sea una mala), copia el paquete a
   `sillar-nuevo.exe` y comprueba tamano y SHA-256 desde un manejador que no deja escribir, borrar ni renombrar y
   que no suelta hasta salir.
2. Lo lanza con `--ensayo` (60 s). Si falla, se borra y no se ha cambiado nada. Si muere o se cuelga se
   reintenta al dia siguiente y a la tercera es mala. Si el sistema no lo deja arrancar (Smart App Control,
   antivirus) o no hay sitio en el disco, **no cuenta contra la version**: se reintenta a los 7 dias. Sin sitio
   es: no cabe la copia, el ensayo sale con 112 o muere con menos de 200 MiB libres.
3. Copia `sillar.exe` a `sillar-anterior.exe`, lo apunta y lanza `sillar-nuevo.exe --activar <argumentos>`.
4. Este espera a que su entrada estandar se cierre (el viejo ha salido), se abre sin dejar escribir ni borrar, se
   resume y se renombra **por ese manejador** sobre `sillar.exe`. Pone licencias y version en el registro y lo
   lanza. Si no puede en 30 s (algo tiene abierto el programa), lanza el que habia y no insiste en una hora.
5. La nueva cuenta cada arranque al empezar y lo pone a cero cuando esta bien. Tras dos seguidos sin llegar,
   el tercero abre **sin restaurar la sesion** y la ofrece en la barra de avisos; la guardada no se pisa hasta
   que ese arranque este bien. Tras tres, lanza `sillar-anterior.exe --activar`, que vuelve por el mismo camino;
   su version queda apuntada como mala. Una vuelta que no se consigue en 3 dias se abandona: se sigue con la
   puesta, se guarda la anterior y puede entrar una version mas nueva, que volveria a la anterior y no a la rota.
   Otro arranque mientras el primero aun no esta bien (dos pulsaciones del icono) no cuenta, salvo pasados dos
   minutos. Si el que activa nunca llega a apuntar como acabo, se cuenta, y a la tercera la version es mala.
6. La anterior se borra con la nueva puesta hace 7 dias y 3 arranques buenos. Hasta esos 3 arranques buenos no
   se pone otra encima.

Nunca falta `sillar.exe`: el unico cambio es un renombrado. Cortado en cualquier paso, el arranque siguiente lo
termina o lo deshace (probado cortando el proceso en cada uno, a la ida y a la vuelta).

Comprobado con un prototipo en Windows: un programa en marcha se puede renombrar; **no** se puede renombrar otro
encima de el, salvo que tenga un segundo enlace fisico, y entonces si. Por eso la anterior es una copia y no un
enlace duro.

Contrato entre versiones: `--ensayo`, `--activar` (primer argumento; espera al cierre de la entrada) y
`cambio.estado`, al que solo se le anaden lineas (la primera no cambia; lineas nuevas: `aviso vuelta <v>` y
`aviso bloqueada <v>`).

### En el navegador (`Keeper`, de `sillar-upgrade`)

- Orden del proceso principal: instalar o desinstalar, `--activar`, `--ensayo` y, solo entonces, contar el
  arranque. Ni los procesos aislados ni el ensayo lo cuentan; la copia suelta y el modo de prueba no hacen nada.
- Al arrancar, si hay una version descargada que se puede poner, se pone antes de abrir, sin preguntar. Con el
  interruptor apagado, nada.
- `--ensayo` es el navegador entero en modo de prueba sobre un perfil desechable en temporales, con la ventana
  sin mostrar y sin GPU: un renderizador aislado carga una pagina `data:` y ha de pintar un fotograma en 40 s.
- Bien: al minuto de pintar la primera ventana, o antes si el usuario cierra con ella pintada.
- «Reiniciar para actualizar» (Configuracion y menu): cierre normal, con las preguntas de las paginas con cambios
  (quedarse lo anula), y vuelve la sesion aunque no este puesto «continuar donde lo dejaste», con las cookies de
  sesion. Con descargas en curso o incognito, la primera vez solo avisa. Si no se puede poner, se vuelve a abrir
  la que habia. Un lector de pantalla no lo pulsa solo: se hace con el teclado.
- La barra de avisos dice que se volvio a la anterior o que el sistema bloqueo la nueva, una vez.
- Desinstalar borra de `Actualizaciones` solo lo nuestro, por nombre, y la carpeta si queda vacia.

Falta o no cubre:
- No se ha probado con la copia instalada de verdad ni en un equipo real (Defender, Smart App Control), ni
  `Env::installed` ni el registro real. De punta a punta, con el navegador, solo en la compilacion de ensayo.
- Las pruebas del navegador fingen lo que hay que ensenar (`version.prueba` en el perfil): no instalan.
- Un programa que corre como el mismo usuario puede cambiar `sillar.exe` directamente; esto no lo evita.
- Con otra copia abierta, los arranques no se cuentan.
- No distingue por que no llego a estar bien: tres caidas seguidas del navegador en el primer minuto tambien
  vuelven atras.
- Los lanzamientos no van aislados y heredan los manejadores heredables del que lanza
  (`sillar_sys::install::program_command`): se llama sin renderizadores en creacion.
- Instalar a mano borra el estado del cambio, tambien las versiones malas.
- Poner la version al arrancar o al reiniciar tarda (copiar, resumir y ensayar) sin ninguna ventana a la vista.
- Si el que activa no puede abrirse (no es la copia instalada), no lanza nada.

## Ensayo de punta a punta (`cargo x ensayo-actualizacion`)

Compila el navegador **de ensayo**, instala la A con su instalador, sirve la B en 127.0.0.1 y recorre el cambio
entero y los malos caminos: encontrar, descargar, ensayar, reiniciar con su sesion y con la A guardada; una B que
no arranca, que falla o se cuelga en el ensayo; paquete cambiado (en el servidor o ya descargado), firma mala,
otras claves, manifiesto caducado, version menor; corte de red y del programa a media descarga; corte en cada
paso del cambio, a la ida y a la vuelta; desinstalar. `--solo <camino,...>`, `--conservar`, `--sin-compilar`.
La primera compilacion tarda unos minutos (perfil `ensayo`, carpeta aparte); las siguientes la reutilizan y todos
los caminos son unos seis minutos.

La de ensayo es `--profile ensayo --features ensayo` (`sillar-rehearsal`):

- Lleva dentro la marca `SILLAR-COMPILACION-DE-ENSAYO`, y «Acerca de» dice «compilacion de ensayo».
  `release.yml` y `package-release.ps1` rechazan un ejecutable con ella, `cargo x comprobar` tambien si la
  encuentra en `release/` o `debug/`, y con `SILLAR_PUBLICACION` puesta no compila.
- Las raices, la version, el puerto y la carpeta van en un sello pegado al ejecutable. Sin sello, o fuera de su
  carpeta, no arranca. Solo descarga de 127.0.0.1 (por HTTP: el HTTPS lo prueban los tests de `sillar-updater`).
- No toca el registro (usa un archivo), ni las carpetas del usuario, ni ensena ventanas o cuadros de mensaje.
- Las claves privadas solo estan en la memoria de `cargo x`, una vez por ejecucion.

Una compilacion normal no enlaza `sillar-rehearsal`: sus raices son `TRUST` y sus origenes, los fijos. Ni una
variable de entorno, ni un argumento, ni un archivo se los cambia; forzar el `cfg` a mano sin la funcion no
compila.

No cubre: la copia instalada de verdad (registro, menu Inicio, accesos, `%LOCALAPPDATA%`), Defender, Smart App
Control, los servidores de publicacion, el perfil de la version anterior publicada, ni Linux.

## Guia del dueno: crear las claves y sacar la primera version

Las ordenes, en PowerShell desde el repositorio. `X:` es una memoria USB; mejor en un ordenador sin red.

**Una vez**

1. `cargo x clave nueva raiz-a X:\a` y `cargo x clave nueva raiz-b Y:\b`, cada una en una memoria que se guarda en
   un sitio distinto. Copiar en papel la semilla que ensena y la publica.
2. `cargo x clave nueva publicacion Z:\pub` (la memoria de uso diario), con otra frase.
3. `cargo x clave autorizar --raiz X:\a\raiz-a.clave --publica Z:\pub\publicacion.publica --epoca 1 --salida Z:\pub\autorizacion`.
4. Poner las dos publicas en `TRUST` (`crates/update/src/signed.rs`): `roots: [Some([0x.., ...]), Some([...])]`.
   Para escribir los bytes: `((Get-Content raiz-a.publica).Trim() -split '(..)' -ne '') -replace '^','0x' -join ', '`.
   Hecho para la epoca 1; una prueba de `sillar-update` comprueba la autorizacion en uso. Si se cambian, comparar
   los bytes con los archivos **antes** de publicar nada: una version que salga sin ellas no se actualizara nunca.

**La primera version**

5. Con ese cambio en `main`: `cargo x comprobar`, `cargo x ensayo-actualizacion`, etiqueta `v` + la version de
   `Cargo.toml` y subirla. `release.yml` deja la release en borrador.
6. Antes de firmar, comprobar:
   - la etiqueta es el commit propio (`git rev-parse v0.1.0`) y Actions esta en verde;
   - se baja del borrador `sillar-setup-v0.1.0-windows-x64.exe`, y su `Get-FileHash` es el de su `.sha256`;
   - el borrador trae tambien el zip con su `.sha256`, y nada mas que lo esperado;
   - probar ese instalador en un equipo o maquina virtual limpios: instala, abre, «Acerca de» dice la version
     (sin «compilacion de ensayo») y desinstala.
7. `cargo x publicacion preparar v0.1.0 --artefacto sillar-setup-v0.1.0-windows-x64.exe --primera --salida cuerpo.txt`
8. `cargo x publicacion firmar cuerpo.txt --clave Z:\pub\publicacion.clave --autorizacion Z:\pub\autorizacion --salida estable.manifest`.
   Ensena version, commit, tamano, resumen y direccion: el resumen ha de ser el del paso 6.
9. `cargo x publicacion comprobar estable.manifest --artefacto sillar-setup-v0.1.0-windows-x64.exe`
10. Publicar el borrador. Volver a bajar el instalador publico y repetir el paso 9 con el.
11. Crear (una vez) la release `actualizaciones` y subirle el archivo con el nombre `estable.manifest`; copiarlo
    tambien a `https://sillar.dev/update/estable.manifest`.

**Despues**: en cada version, pasos 5 a 10 con `--anterior <estable.manifest publicado>` en lugar de `--primera`,
y sustituir el manifiesto en los dos sitios. Cada 30 dias, `publicacion renovar` (caduca a los 60). Guardar el
ultimo manifiesto publicado.

## Volver a una version anterior (perfil con formato mas nuevo)

Un archivo del perfil escrito con un formato posterior ni se aparta ni se pisa: cuenta como uno que no se puede
leer. La sesion sigue sin el, lo nuevo va al lado (`<archivo>.entretanto`) y al volver a la version nueva se
junta. Vale para los archivos `SILP` (ajustes, historial, marcadores, descargas, sesion y sus pestañas,
`localStorage`, contrasenas), cookies y HSTS (`SILN`), IndexedDB, OPFS, Cache Storage, service workers y las
listas de borrados pendientes.

Regla para quien cambie un formato: subir el numero de la cabecera de ese archivo, y en dos entregas (primero
leerlo, despues escribirlo). Un cambio que no suba el numero se sigue tomando por un archivo danado.

Si lo posterior son los apuntes de borrados de cookies o HSTS (`.borrar`), lo que se pida borrar se
borra igual; "todo" se lleva tambien los apuntes.

No cubre:
- Los ajustes: lo que se cambie mientras `ajustes.bin` sea de un formato posterior no se guarda al
  lado y se pierde al cerrar (lo mismo si un archivo danado dice ser posterior).
- El borrado por sitio no alcanza a IndexedDB ni a los service workers de un formato posterior (no se
  sabe de quien son); "todo" si.
- La cache HTTP (`SILC3`): es una cache; lo de otra version se descarta o se sobrescribe.
- Lo que no se puede leer solo se borra con borrados que no necesiten leerlo (todo, el sitio, el historial).
- IndexedDB y OPFS de un origen con formato posterior dan error a la pagina; los service workers empiezan de
  cero y, al volver, gana lo ultimo escrito.
- No hay prueba con el ejecutable publicado anterior: hace falta que exista uno con esto.

## Manifiesto firmado (`sillar-update`)

Formato, verificacion, calendario y estado, sin red ni disco. Dos niveles de clave: las raices A y B,
cuyas publicas van en el programa (`TRUST`), solo autorizan una clave de publicacion con un numero de epoca; la de
publicacion firma cada manifiesto (Ed25519, con prefijo de dominio y la epoca dentro de lo firmado).

Cambiar una raiz es un cambio propio, revisado, con la publica que de el dueno.

```text
sillar-firmado 1
autorizacion <A|B> <epoca> <clave-publica-hex> <firma-raiz-hex>
firma ed25519 <firma-hex>
---
producto sillar
canal estable
serie 42
emitido 1800000000
caduca 1805184000
version 0.3.0
publicado 1799900000
windows-min 10.0.22000
rampa-horas 72
urgente no
detenido no
notas https://...
artefacto windows-x64 <tamano> <sha256-hex> <url-https>
```

- Lineas acabadas en `\n`, 16 KiB como mucho. Clave repetida, numero escrito de otra forma o campo que falta:
  se rechaza entero. Una clave desconocida se salta (va firmada). Un cambio incompatible sube el numero de la
  primera linea.
- No se vuelve a una epoca ni a una serie anteriores, ni a otro contenido con la misma serie. Una epoca nueva
  empieza de cero: asi se sale de lo que hubiera firmado una clave robada. Lo visto con una raiz
  que el programa ya no lleva tampoco cuenta: asi se sale tras robarse una raiz.
- Caduca como mucho a los 90 dias; con el reloj atrasado cuenta lo ultimo emitido. La version igual o menor no se
  pone nunca.
- Rampa: un sorteo de 0 a 99 guardado solo en disco decide la tanda a lo largo de `rampa-horas` desde
  `publicado`. El sorteo lo hara el cliente; aqui solo se compara.

## Claves y firma (`cargo x`)

Desde PowerShell, cmd o Windows Terminal: la frase se teclea sin eco y con la entrada redirigida (Git Bash
incluido) no se lee. Las carpetas de claves estan fuera de cualquier repositorio de git.

```text
cargo x clave nueva raiz-a <carpeta-a>          una vez; ensena la semilla para copiarla en papel
cargo x clave nueva raiz-b <carpeta-b>          una vez; guardarla en otro sitio
cargo x clave nueva publicacion <carpeta>
cargo x clave recuperar raiz-a <carpeta> --publica <hex|archivo>   desde el papel, si se pierde el archivo
cargo x clave autorizar --raiz <carpeta-a>/raiz-a.clave --publica <carpeta>/publicacion.publica --epoca 1 --salida <auth>

cargo x publicacion preparar v0.3.0 --artefacto <instalador> --primera --salida <cuerpo>
cargo x publicacion firmar <cuerpo> --clave <carpeta>/publicacion.clave --autorizacion <auth> --raices <dir> --salida <m>
cargo x publicacion comprobar <m> --raices <dir> --artefacto <instalador>
```

- Las siguientes versiones se preparan con `--anterior <manifiesto publicado>` (la serie sigue a la suya).
- `renovar <m>` cada 30 dias (el manifiesto caduca a los 60) y `detener <m>` para retirar una version; los dos
  comprueban antes las firmas del manifiesto que se les da, que ha de ser el ultimo publicado.
- `--raices` es una carpeta con `raiz-a.publica` y `raiz-b.publica`; sin ella, las del programa.
- Cambiar de clave de publicacion: `clave nueva publicacion` en otra carpeta y `clave autorizar` con la epoca
  siguiente.
- El archivo `.clave` lleva la semilla cifrada con PBKDF2-HMAC-SHA-512 (1.000.000 de iteraciones) y
  AES-256-GCM, con la cabecera autenticada.
- La copia en papel de una raiz son cuatro lineas de cinco grupos; el ultimo grupo de cada una es de
  control. Apuntar tambien la publica. `recuperar` pide las lineas sin eco (con o sin espacios), dice
  cual no cuadra y la vuelve a pedir, y solo escribe si la publica que sale es la esperada: la de
  `--publica` o, cuando esten puestas, la del programa. Con una linea vacia se deja.
- Falta: `publicacion reproducir`.
- La lectura sin eco de Linux (`getpass`) no se ha ejecutado.

## Publicacion

`release.yml` falla si la etiqueta no es `v` + la version de `Cargo.toml` y deja la release en borrador; lo ya
publicado no se sobrescribe, ni un borrador hecho desde otro commit. Deja el instalador y el zip, cada uno con su
`.sha256`, y antes comprueba que el ejecutable no es de ensayo ni pide `VCRUNTIME140`. El permiso de escritura solo llega
al paso que publica. No se ha ejecutado en GitHub.

Entre comprobar los archivos del borrador y publicarlo, quien tenga permiso de escritura puede
cambiarlos: despues de publicar, volver a bajar el instalador publico y pasarle
`publicacion comprobar <manifiesto> --artefacto <descargado>` antes de subir el manifiesto.
