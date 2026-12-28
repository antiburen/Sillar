# actualizaciones

**Resumen:** primeras piezas de las actualizaciones firmadas. El navegador **no busca, descarga ni instala
nada**: no hay peticiones, ni interfaz, ni nada en el arranque.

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

Formato y verificacion, sin red ni disco; el navegador todavia no lo usa. Dos niveles de clave: las raices A y B,
cuyas publicas van en el programa (`TRUST`), solo autorizan una clave de publicacion con un numero de epoca; la de
publicacion firma cada manifiesto (Ed25519, con prefijo de dominio y la epoca dentro de lo firmado).

**Las raices estan sin definir: verificar falla siempre.** Ponerlas es un cambio propio con las publicas del dueno.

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
- `--raices` es una carpeta con `raiz-a.publica` y `raiz-b.publica`; hara falta mientras `TRUST` este sin definir.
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
publicado no se sobrescribe, ni un borrador hecho desde otro commit. El permiso de escritura solo llega
al paso que publica. No se ha ejecutado en GitHub.

Entre comprobar los archivos del borrador y publicarlo, quien tenga permiso de escritura puede
cambiarlos: despues de publicar, volver a bajar el instalador publico y pasarle
`publicacion comprobar <manifiesto> --artefacto <descargado>` antes de subir el manifiesto.
