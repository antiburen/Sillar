# WebCrypto

**Resumen:** `crypto.subtle` completo (W3C WebCrypto) en ventanas y workers, solo en contextos seguros, con la logica de
`sillar-crypto` sobre las primitivas de CNG (`sillar-sys`) donde las hay (Windows) y propias donde no (ver «Sin CNG»).

Algoritmos: SHA-1/256/384/512; HMAC; AES-CBC, AES-CTR, AES-GCM (etiquetas de 32 a 128 bits, IV de cualquier longitud) y
AES-KW; PBKDF2 y HKDF; ECDSA y ECDH en P-256, P-384 y P-521; RSASSA-PKCS1-v1_5, RSA-PSS y RSA-OAEP; Ed25519 y X25519.
Operaciones: `encrypt`, `decrypt`, `sign`, `verify`, `digest`, `generateKey`, `deriveKey`, `deriveBits`, `importKey`,
`exportKey` (raw, spki, pkcs8 y jwk), `wrapKey` y `unwrapKey`. `CryptoKey` con `type`, `extractable`, `algorithm` y `usages`
(los dos ultimos, el mismo objeto en cada lectura). Los errores son los de la especificacion, en su orden. `CryptoKey` se puede
clonar (`structuredClone`, `postMessage` a workers y a otras ventanas, IndexedDB): lleva su material, como en Chrome. Fuera de
un contexto seguro no existen `crypto.subtle`, `SubtleCrypto` ni `CryptoKey`. Una clave, un `SubtleCrypto` o su `this` de
otro documento del mismo origen (un marco en blanco) sirven como en Chrome, con la ventana duena del objeto.

En Windows todo es de CNG salvo la composicion de modos (CTR y AES-KW sobre AES-ECB, HKDF sobre HMAC, etiquetas cortas de GCM),
Ed25519 (CNG no lo tiene) y X25519 (el de CNG rechaza claves publicas que RFC 7748 admite), en Rust y en tiempo constante
(verificacion estricta de Ed25519, como Chrome). Los puntos comprimidos de ECDSA y ECDH se importan (se descomprimen en Rust y
los valida CNG).

Lo costoso (generar e importar RSA, operaciones con la privada RSA, PBKDF2 con mas de 10.000 iteraciones, datos de mas de
1 MiB) se hace en un grupo de hilos para todo el renderer (la mitad de los nucleos, entre 2 y 8; como mucho 4 a la vez de
una misma ventana), que atiende las ventanas por turnos; lo demas espera en cola. Las promesas se resuelven en el hilo de la ventana, en el orden en que se pidieron. Por ventana, como mucho 4096
operaciones pendientes y 256 MiB retenidos por ellas (datos, parametros y la cota de su resultado); lo que se pase da
`OperationError`, salvo la primera pendiente de la ventana, que siempre pasa. Al cerrar la ventana se descarta lo que no empezo y los hilos tiran lo que tenian a medias; un PBKDF2 y, sin CNG, una
generacion RSA se cortan (la generacion mira la bandera en cada candidato y en cada ronda de Miller-Rabin). Como CNG hace
cada operacion de una vez y no se puede interrumpir, el trabajo de cada una esta acotado: claves HMAC de hasta 64 KiB
(generadas o derivadas), PBKDF2 con salida de hasta 64 KiB e iteraciones por bloques de salida hasta 2^24 (600.000
iteraciones de un bloque, lo de los gestores de contrasenas, caben de sobra) y generacion RSA hasta 8192 bits, y hasta 4096
donde no hay hilos (workers y documentos en blanco: alli nadie puede cortarla); por encima, `OperationError`. Al importar, claves HMAC de hasta 64 KiB y datos de clave (bytes o texto de un JWK) de hasta 1 MiB; por
encima, `DataError`. Chrome no tiene estos topes.

Vectores de Wycheproof por la misma interfaz (`cargo x suites`, `crypto-vectores`): 6970 casos, todos conformes.

Conformidad con web-platform-tests (`WebCryptoAPI`, por el motor; minimo en `pruebas/minimos.txt`): ver la cifra alli. Lo que
falla depende sobre todo del arnes y del motor de JavaScript: `ArrayBuffer.prototype.transfer` no existe aun, el arnes no
aplica las variantes `?1-1000` (`pbkdf2`, `hkdf`) y los workers del arnes agotan su plazo en los archivos largos.

## Sin CNG (Linux)
`sillar-crypto` es la unica puerta (`fachada` y `seal`): pregunta por `sillar_sys::crypto::system_crypto()` y, si no
hay, usa lo propio. `sillar-sys` solo da el azar (`random`), el sellado del perfil (DPAPI) y ese rasgo, temporal, que
implementa CNG. `cargo x comprobar` rechaza que otro crate nombre `sillar_sys::crypto` (regla `puerta`). Lo propio cubre
los resumenes (SHA-1 de FIPS 180-4 y SHA-2), HMAC, PBKDF2 (RFC 8018), la verificacion ECDSA y, en P-256, P-384 y P-521,
generar, ECDH y firmar; RSA entero (verificar, generar, importar, firmar, cifrar y descifrar OAEP, ver «RSA con la
privada»); y, para lo que piden los demas crates, AES-CBC y AES-GCM sobre el AES propio y, solo como
herencia de PDF (no se ofrecen a las paginas), MD5 (RFC 1321) y RC4 (RFC 6229), este con cada acceso a su permutacion
recorriendo los 256 bytes. Con CNG, todo eso sigue siendo de CNG.

Un fallo del sistema nunca acaba en un valor fijo: `sha256` y `hmac_sha256` de la puerta (nombres de carpetas y de
archivos, rellenos, identificadores de dispositivos) pasan a lo propio, que da el mismo valor; sin azar, Cache Storage no
crea la particion, no se guarda ninguna opaca aparcada, el renderer no arranca y el aviso silencioso se deniega ya. La
excepcion es el identificador de una entrada del historial, que se queda vacio.

Los topes de PBKDF2, HMAC y RSA de arriba no cambian, y `SubtleCrypto.supports` contesta lo mismo que con CNG (tambien
`true` para generar 8192 bits sin hilos, donde `generateKey` da `OperationError`).

**Datos guardados en Linux: sellados con una clave del perfil** (`seal::profile_key`). El perfil guarda 256 bits del
azar del sistema en `llave/clave` (carpeta 0700, archivo 0600; `sillar_sys::secret`) y, en `llave.marca`,
`HKDF-Expand(clave, "sillar-perfil-v1 comprobacion")`. **No protege de otros programas del mismo usuario**, que pueden
leer el archivo, ni de quien copie la carpeta del perfil entera: solo evita que lo guardado sirva sin la clave (una copia
suelta de un archivo, o el perfil sin `llave/`) y detecta cambios. Los procesos aislados no llegan a ella
(`crates/browser/tests/linux_llave.rs`).

- La clave se crea con `O_EXCL` en un temporal, va a disco y se pone con un enlace que no pisa otra; dos arranques a la
  vez acaban con la misma. Se lee sin seguir enlaces y ha de ser un archivo normal, del mismo usuario, sin permisos de
  grupo ni de otros y de 32 bytes; no se arregla nada que no cumpla.
- En memoria va en una pagina propia que no entra en los volcados (`MADV_DONTDUMP`), llega vacia a los hijos de `fork`
  (`MADV_WIPEONFORK`) y se borra al soltarla. Puede quedar algun resto de las claves derivadas en la pila.
- Lo sellado: `SLLV`, version 1, origen 1 (el archivo), identificador de la clave (8), sal (32), cifrado y etiqueta.
  Cada vez se deriva de la sal una clave de un solo uso (`HKDF-Expand`) para AES-256-GCM con nonce cero; la cabecera y
  la entropia van como dato asociado. El llavero del escritorio sera otro origen: lo de ahora se seguira abriendo.
- Nunca se crea una clave encima de otra: con la marca puesta, o con algo sellado en el perfil o en `red/`, si la clave
  falta, no cuadra o no se puede usar (permisos, disco lleno, solo lectura, un sistema de archivos sin permisos POSIX o
  sin enlaces duros) se avisa por la salida de errores, no se guarda nada cifrado y lo que hay no se toca. Vuelve a
  servir en cuanto vuelve la clave. Si se pierde del todo, no se guarda nada cifrado hasta que el usuario borre lo
  sellado antiguo: no hay orden en el navegador que lo haga.
- En Linux lo que no se descifra no se da nunca por perdido (`sillar-replace`): tampoco lo que se haya
  estropeado en disco, que se queda como esta.
- Una clave por proceso (`seal::open`, al abrir el perfil). Lo sellado con DPAPI en un perfil traido de Windows no se
  abre.

Sin clave que usar, `seal::protect` y `unprotect` contestan que no estan y nada se guarda en claro en su lugar.
IndexedDB, Cache Storage, el sistema de archivos privado y los service workers del perfil no montan su almacen en disco
(`seal::available()`) y funcionan en memoria; lo demas que va sellado falla al guardar y no escribe nada.

Para probar lo propio donde hay CNG (solo en `cfg(test)` o con la funcion `pruebas`), `SILLAR_CRIPTO=propio` hace como
un sistema sin CNG; `SILLAR_CRIPTO=parcial` hoy es lo mismo, porque a lo propio ya no le falta nada. Vectores de RFC 1321
(A.5), 2202 (3) y 6070 (2, sin el de 2^24 iteraciones) y contraste con CNG con semilla (`prim/viejos_tests.rs`).

## Base criptografica de TLS (`prim` y `x509`)
Fase 1 del TLS 1.3 propio (sustituto de Schannel). `sillar_crypto::prim` ofrece lo que necesita TLS con una interfaz que no
depende del sistema. Propio, en Rust seguro y en tiempo constante: SHA-256/384/512 (estado clonable, para el resumen del
transcript), HMAC, HKDF con `HKDF-Expand-Label` y `Derive-Secret`, ChaCha20-Poly1305, el contador y GHASH de AES-GCM, y
X25519 (rechaza el secreto todo ceros). Con CNG, detras de la misma interfaz van a CNG ECDH en P-256 y P-384 y la
operacion de clave publica de ECDSA (firmas DER) y de RSA (PKCS #1 v1.5 y PSS con sal del tamano del resumen); sin ella,
a lo propio. El azar es siempre el del sistema.

AES propio (paso B1 de la fase 3 de TLS): `prim::Aes` en tiempo constante, bitsliced o con AES-NI; AES-GCM de `prim` ya no usa el
cifrado de bloque de CNG. Pruebas, mutaciones y medidas en [tls](tls.md). Los modos AES de WebCrypto (`aes.rs`: CBC con relleno PKCS #7,
CTR, GCM con IV de cualquier longitud y etiquetas cortas, AES-KW) van tambien sobre el AES propio, con descifrado bitsliced
(S-box inversa con el mismo circuito y dos capas lineales); el relleno de CBC se comprueba sin ramas. Pruebas: S-box inversa
completa, FIPS 197 apendice C y SP 800-38A F.1 al reves, contraste con CNG (ECB en los dos sentidos, CBC con relleno alterado,
GCM con IV de 1 a 60 bytes y etiquetas de 4 a 16), y Wycheproof por WebCrypto: aes-cbc 216, aes-gcm 316 y aes-kw 165
conformes, 0 no. Mutaciones detectadas: plano de la constante de la S-box inversa, InvMixColumns, InvShiftRows, `J0` sin la
longitud del IV, relleno sin comprobar sus bytes o admitiendo mas de 16, etiqueta corta comparada a medias. El cifrado CBC va
bloque a bloque (cada bloque depende del anterior), asi que aprovecha uno de los cuatro carriles del bitslicing. Ya no queda
AES de CNG en `sillar-crypto`; el resto de WebCrypto (curvas, RSA, HMAC, PBKDF2, resumenes) usa CNG donde la hay.

`sillar_crypto::x509` lee certificados con DER estricto (version 1 o 3, mismo algoritmo de firma dentro y fuera, extensiones
sin duplicados, fechas `UTCTime`/`GeneralizedTime` validas) y comprueba su firma (ECDSA con SHA-2, RSA PKCS #1 v1.5 con SHA-2
y RSA-PSS con los parametros de TLS; nunca SHA-1). `x509::policy::check_leaf` aplica a la hoja lo que hace Chrome: nombre solo
contra `subjectAltName` (el `CN` no cuenta), comodin solo como etiqueta izquierda completa con al menos dos etiquetas
detras que no sean un sufijo publico de la seccion ICANN ni un TLD desconocido (`*.co.uk` no, `*.github.io` si), IP literales contra `iPAddress`; `serverAuth` si hay uso extendido (`anyExtendedKeyUsage` sola no basta);
`digitalSignature` si hay `KeyUsage`; RSA de al menos 2048 bits; ninguna extension critica desconocida; y fechas. `validity_too_long` da los cortes de
`ERR_CERT_VALIDITY_TOO_LONG`, los topes de los requisitos del CA/B Forum (47 dias desde 2029-03-15, 100 desde 2027-03-15,
200 desde 2026-03-15, 398 desde 2020-09-01, 825 desde 2018-03-01, 39 meses desde 2015-04-01, 120 antes; copiados de
memoria de la votacion SC-081, sin el documento delante). La usa el TLS propio de `sillar-net`. La expansion de la clave
AES va en un arreglo fijo, sin realojar (no deja copias de la clave en memoria liberada).

`x509::chain::verify_server` construye y valida la cadena (RFC 5280) contra un juego de anclas; solo se usa donde no hay
validador del sistema (Linux) y en pruebas (las anclas, en «Autoridades en las que se confia»). Busca con vuelta atras entre lo que manda el servidor, en cualquier orden y
con certificados de sobra; topes: 16 certificados enviados, 8 intermedios, 32 firmas, 256 pasos y 65536 comparaciones de
nombres por conexion. Cada eslabon: firma (RSA PKCS #1 v1.5 y PSS con SHA-2, ECDSA con SHA-2 en P-256/384/521, Ed25519;
nunca SHA-1 ni MD5), clave admitida (RSA de 2048 o mas), fechas, `basicConstraints` y longitud, `keyUsage`, uso extendido
`serverAuth`, restricciones de nombre (`dNSName`, `iPAddress`, `directoryName` y correo del sujeto; una restriccion sobre
otra forma rechaza si hay un nombre de esa forma) y extensiones criticas desconocidas; la hoja, ademas, `check_leaf`.
La del ancla tambien cumple sus propias restricciones (no se comprueba su firma sobre si misma). `policyConstraints` se
rechaza. OCSP grapado (RFC 6960), solo de la hoja: firmado por el emisor o por un delegado suyo; `revoked` rechaza aunque
haya vencido, `good` vigente confirma y lo demas se ignora. El `CertID` puede ir con SHA-1 o SHA-2. Una hoja con
"must-staple" (RFC 7633) solo vale con un `good` vigente. No se piden intermedios por AIA.

### Autoridades en las que se confia (sin validador del sistema)
`x509::roots` junta la lista propia (la de Mozilla, `data/autoridades.bin`, con `cargo x autoridades <certdata.txt>
--fecha AAAA-MM-DD [--comprobar]`; procedencia en `data/AVISO.txt`) con lo que digan los ficheros del sistema
(`sillar_sys::tls::trust_files`: se leen, no se ejecuta nada):
- Vale cada autoridad de la lista que siga en el fichero PEM de la distribucion (se compara nombre y clave); sin fichero,
  todas. Lo que el fichero traiga y no este en la lista no cuenta.
- Ademas, las del administrador: `/usr/local/share/ca-certificates/*.crt` (Debian),
  `/etc/pki/ca-trust/source[/anchors]` (Fedora) y `/etc/ca-certificates/trust-source[/anchors]` (Arch), en DER, PEM,
  `TRUSTED CERTIFICATE` o p11-kit (fuera de `anchors` solo lo marcado como de confianza).
- No valen en ningun sitio del camino las claves y los numeros de serie marcados como no fiables por la lista (hoy
  ninguno para servidores), las carpetas `blocklist`/`blacklist` o las marcas de desconfianza de los ficheros de la
  distribucion y del administrador. Si algo que pueda quitar confianza no se puede leer, no se conecta.

Son publicas las de la lista (tambien si el administrador las vuelve a poner) y solo a ellas se aplican la vida maxima, la
fecha de desconfianza y Certificate Transparency, lo diga o no la hoja. La fecha (`CKA_NSS_SERVER_DISTRUST_AFTER`) rechaza
la cadena si el `notBefore` de la hoja es posterior; si hay otro camino valido, vale.

Mozilla limita ademas alguna autoridad en su codigo y no en la lista: hoy una, la de TUBITAK, solo para nombres `.tr`. Aqui
va en `IMPOSED_NAMES` (`x509::roots`), que hay que repasar al regenerar la lista.

**Lista vieja**: no hay corte por antiguedad. La distribucion sigue quitando raices de una lista propia atrasada, pero las
raices nuevas no valen hasta actualizar el navegador y las fechas de desconfianza nuevas no se aplican. Hay que regenerarla
en cada version.

**Certificate Transparency** (`x509::ct`, RFC 6962 y la politica de Chrome): SCT incrustados, de la extension de TLS y de
la respuesta OCSP grapada, contra una lista de registros que da quien monta las anclas (`TrustAnchors::set_ct_logs`).
**El navegador no lleva ninguna, asi que no se exige ni se pide** (decidir de donde sale es cosa del dueno). Sin mirar: el
operador que tenia cada registro en cada fecha (se toma el actual) ni el intervalo de fechas de los registros fragmentados.

Con x509-limbo (perfil de servidor, variable `SILLAR_LIMBO_DIR`, `tests/limbo.rs`): 9800 casos, 9740 coinciden, 46
aceptados que la suite rechaza y 14 rechazados que acepta; cada uno esta anotado con su motivo en la prueba.

Lo que Chrome exige o hace y aqui no:
- Certificate Transparency: sin lista de registros no se piden ni se exigen SCT (ver arriba).
- Revocacion: ni CRLSets, ni CRL, ni OCSP en linea, ni estado de los intermedios. Sin respuesta grapada, un certificado
  revocado se acepta.
- Reglas por autoridad de Chrome Root Store (restricciones de nombres o de SCT por raiz): solo la fecha de desconfianza
  de Mozilla.

Pruebas: vectores de RFC 6234/FIPS 180-4, 4231, 5869, 7748, 8439, la especificacion de GCM y los primeros secretos de RFC 8448;
comparacion con CNG (SHA-2, HMAC y AES-GCM en muchas longitudes); certificados construidos en la propia prueba; DER al azar
sin panicos. Wycheproof por `prim` (familias `tls-*` de `crypto-vectores`): 7412 casos, todos conformes.

Pendiente o no soportado en esta base: comodines sobre un sufijo publico (Chrome los rechaza con la lista de sufijos; aqui
solo se exigen dos etiquetas detras del comodin), PSS con parametros distintos de los de TLS y claves Ed25519 o P-521 en
la hoja (valen en las CA, pero el TLS propio no las ofrece en CertificateVerify).

## Instrucciones de la CPU (entrega 6)
`prim` usa AES-NI (cifrar, descifrar y el contador de GCM, de ocho en ocho bloques), PCLMULQDQ (GHASH, ocho bloques por
reduccion) y las extensiones SHA (SHA-1 y SHA-256) a traves de `sillar-arch`, solo con registros de 128 bits (sin AVX).
Cada instruccion se detecta por separado; sin ella, y en otra arquitectura, va el codigo portatil, que no ha cambiado.
La expansion de la clave AES es la misma en los dos caminos (la S-box en tiempo constante). Las claves de ronda y las
potencias de `H` se borran al soltarse; lo que quede en registros o en la pila, no. SHA-512 y SHA-384 siguen portatiles.

**Que cambia en Windows** (lo demas sigue en CNG): el AES de WebCrypto (`aes.rs`: CBC, CTR, GCM y AES-KW) y el TLS 1.3
propio, apagado por defecto (registros AES-GCM, SHA-256 del transcript y de HKDF, y el resumen de las firmas que verifica
`prim`), usan las instrucciones si la CPU las tiene. Los resultados son los mismos; cambia la velocidad. `SHA-256` propio
tambien es el respaldo de `fachada::sha256` y `hmac_sha256` si CNG falla. No se ha compilado ni probado en Windows.

Medida (release, un hilo, x86_64 de la generacion Sandy Bridge, sin SHA-NI, a unos 2 GHz y con la maquina muy cargada; MB/s, portatil -> con instrucciones;
16 KiB por operacion):

| Operacion | Portatil | Con instrucciones |
|---|---|---|
| AES-128-GCM cifrar / descifrar | 37 / 37 | 690 / 670 |
| AES-256-GCM cifrar / descifrar | 32 / 31 | 630 / 610 |
| AES-128-CTR (WebCrypto) | 57 | 820 |
| AES-128-CBC cifrar / descifrar (WebCrypto) | 15 / 46 | 300 / 980 |

SHA-1 (114), SHA-256 (76), SHA-512 (120) y PBKDF2 (600 000 iteraciones: 1,1 s con SHA-256, 0,8 s con SHA-1) no cambian:
esta CPU no tiene las extensiones SHA. **El camino SHA-NI esta compilado y no medido ni ejecutado**: su reparto de rondas
se prueba con un modelo en Rust de cada instruccion, y las instrucciones de verdad solo en una CPU que las tenga
(`cargo test -p sillar-arch -p sillar-crypto` alli lo hace solo).

**El diseno pedia 1 GB/s en AES-128-GCM acelerado y aqui no se cumple.** GHASH solo va a 1,09 GB/s en esta CPU
(`pclmulqdq` es muy lento en Sandy Bridge) y el contador solo a 2,0 GB/s; en serie dan los 690. Entrelazarlos en un
mismo nucleo (probado, 640) y precalcular los terminos de Karatsuba no lo mejoran. En CPU mas nuevas no esta medido.
El portatil tampoco llega a los 100 MB/s del diseno en AES-128-GCM en esta maquina (37, igual que antes).

RSA con la privada: guardar los contextos de Montgomery entre operaciones no se ha hecho. Prepararlos es el 2,8 % de
firmar con 2048 bits (117 us de 4,2 ms) y el 1,3 % con 4096, y obligaria a tener los secretos preparados dentro de `Key`.

Pruebas: cada vector de las primitivas y Wycheproof pasan por los dos caminos; contraste entre ellos en longitudes,
fronteras de bloque y grupo, datos sin alinear, contador al dar la vuelta y las cuatro combinaciones de cifrado y GHASH.
`SILLAR_CRIPTO_CPU=portatil` fuerza el portatil en todo el proceso (solo pruebas). El ensamblador de release de los
nucleos de AES y GHASH solo salta por longitudes y numero de claves (mirado a mano en Linux).

## Aritmetica de clave publica propia (solo sin CNG)
En Rust seguro: `num` (enteros grandes, Montgomery), `curvas` (P-256, P-384 y P-521 con formulas completas; validar puntos
y verificar ECDSA), `curvas::privado` (generar claves, la publica desde la privada, ECDH y firmar ECDSA) y `rsa_nucleo`
(RSAVP1, PKCS #1 v1.5 y PSS). **En Windows el producto sigue usando CNG**: se compilan siempre, pero `fachada` solo
llega a ellos sin CNG.

Pruebas (`cargo test -p sillar-crypto --lib`): contraste con CNG con semilla (`SILLAR_SEMILLA`), leyes de grupo, los
vectores de RFC 6979 (A.2.5 a A.2.7) y Wycheproof (`SILLAR_WYCHEPROOF_DIR`): ecdsa, rsa-pss, rsa-pkcs1 y sus `tls-*`,
caso a caso contra CNG y con las mismas cifras. Sin CNG ni Wycheproof quedan vectores fijos de un modelo propio para
cada comprobacion de limite (`curvas/tests.rs`, `rsa_nucleo/tests.rs`).

Diferencias con CNG conocidas:
- CNG acepta una firma PKCS #1 v1.5 cuyo `DigestInfo` no lleva el `NULL` (marca `MissingNull`, `acceptable`); lo propio
  la rechaza, como pide la codificacion de RFC 8017.
- La clave publica RSA propia se acota (modulo impar de 512 a 16384 bits; exponente impar, mayor que 1 y de hasta 8
  bytes), como hace `rsa.rs` antes de llamar a CNG; lo que CNG admite por si solo en esos bordes no se ha contrastado.

El resumen vacio lo rechazan los dos (CNG con error): daria `e = 0` y una firma valida sin la privada. Cualquier otra
longitud se admite, como CNG: FIPS 186-5 (6.4) toma los bits de la izquierda del resumen, sea cual sea su funcion.

### Claves privadas de curva
- **Nonce de ECDSA**: el generador de RFC 6979, 3.2 (HMAC_DRBG), con la privada y el resumen, mas 32, 48 o 66 bytes de azar
  nuevo del sistema como dato adicional `k'` (3.6) en los pasos d y f. El HMAC es SHA-256, SHA-384 o SHA-512 segun la
  curva (no el del mensaje, que puede ser SHA-1). Si el azar falla no se firma; si fuera constante, mensajes distintos
  siguen dando nonces distintos. La forma determinista solo la alcanzan las pruebas (vectores).
- **Claves**: muestreo por rechazo (FIPS 186-5, A.2.2). **ECDH** (SP 800-56A): el punto ajeno se valida siempre.
- **Tiempo**: ventana fija de 4 bits leyendo la tabla entera con mascaras; solo se ramifica sobre rechazar un candidato,
  sobre `r` o `s` cero y sobre longitudes y contadores. Mirado en el desensamblado de x86-64 en release con LTO (no es una
  prueba automatica: hay que repetirlo al encender y al cambiar de compilador).
- **Borrado**: escalares, nonces y puntos se borran al soltarse, y cada operacion publica limpia al salir 32 KiB de la
  pila que uso. Barrida la pila con un arnes: sin la limpieza quedaban el secreto de ECDH y, al calcular la publica, la
  privada; al firmar, ademas, el nonce, su inverso y el estado del HMAC (cualquiera de ellos da la privada). Con ella,
  nada. No se alcanzan los registros ni lo que copie quien recibe el resultado. Todo borrado de `sillar-crypto` va por las
  escrituras volatiles de `sillar_sys::memory`, no por `black_box`, que no garantiza nada; `borrado_tests.rs` falla si se
  quita la limpieza de una operacion publica, si su tramo baja de 32 KiB, si una funcion `*_en` puede insertarse o si un
  tipo secreto deja de borrarse. Es una comprobacion del texto, no de la memoria.
- Medida (release, un hilo, maquina de desarrollo con otras compilaciones; propio / CNG, en microsegundos): firmar
  P-256 107-120 / 146, P-384 340-370 / 315, P-521 930 / 1200; ECDH 100 / 147, 320 / 330, 870 / 1200; generar 100 / 215,
  310 / 505, 850 / 1820. Verificar es mas lento que CNG: 1,2 (P-256) a 2 (P-384) veces.
- Pruebas: RFC 6979 A.2.5 a A.2.7 (18 firmas), escalares de borde, puntos ajenos malos, muestreo y nonce fuera de rango
  (`curvas/privado/tests.rs`); contraste con CNG en los dos sentidos y Wycheproof `ecdh` (ficheros `webcrypto` y
  `ecpoint`) caso a caso (`propio_tests.rs`). Sin prueba: la reduccion de `r` cuando `x(kG) >= n` (probabilidad 2^-128).

Falta que un revisor independiente mire todo lo anterior antes de usarlo donde hoy va CNG. El desensamblado de la firma, ECDH y la limpieza de la pila se miraron en
Windows, antes de conectarlos; no en Linux. `ecpoint.rs` (descompresion) aun lleva su propia aritmetica de campo.

### RSA con la privada
`rsa_privado`, solo sin CNG: generar, importar, firmar PKCS #1 v1.5 y PSS, cifrar y descifrar OAEP.
- **Operacion**: Montgomery de longitud fija (`num::secreto`), ventana fija de 4 bits leyendo la tabla entera, cegado de
  la base con un `r` nuevo cada vez, CRT y comprobacion con la publica antes de entregar (si no cuadra, `OperationError`
  y no sale nada). Sin azar no hay operacion. OAEP da un solo error y junta sus comprobaciones sin ramas.
- **Generacion** (FIPS 186-5, A.1.3 y B.3.1; `e = 65537`): primos de al menos `raiz(2) 2^(n-1)`, separados mas de
  `2^(n-100)`, con `n` sus bits; `d` modulo `mcm(p-1, q-1)` y mayor que `2^n`; Miller-Rabin con bases al azar, 16 rondas
  desde 1024 bits por primo y 40 por debajo. **Importacion**: `n = p q`, y `dp`, `dq` y `qi` los que salen de `p`, `q`
  y `e`, con los mismos errores que con CNG (no contrastado en Windows).
- **Tiempo**: sin ramas, indices ni divisiones sobre secretos. Se ramifica sobre longitudes (tambien las de `p` y `q`),
  sobre rechazar un valor al azar, sobre aceptar o no una clave y sobre el resultado de cada comprobacion. Excepcion
  buscada: el inverso del cegado va en tiempo variable sobre `r s`, con `s` otro valor al azar, que no dice nada de `r`.
  El exponente no se ciega. En el desensamblado de x86-64 en release (Linux) las divisiones son todas sobre longitudes o
  primos publicos; **los saltos condicionales no se han repasado** y otra version del compilador podria introducirlos.
  Medidas con claves distintas (CRT solo y operacion completa, unas 4000 muestras por clase): sin diferencia fuera del
  ruido. Por WebCrypto firmar varia hasta un 0,3 % entre claves, en el orden de la tasa de rechazo de `r`, que depende
  de `n` (publico); la causa es la mas probable, no esta demostrada.
- **Borrado**: enteros y bytes secretos se borran al soltarse (escritura volatil) y cada operacion publica limpia al
  salir 32 KiB de pila. A diferencia de las curvas, la pila **no se ha barrido** para comprobarlo, y la prueba es del
  texto: falla si se quita un borrado conocido, no si aparece una copia nueva. No se alcanzan los registros. Exportar
  (PKCS #8 de RSA y EC, y el JSON de `wrapKey`), leer el JSON de `unwrapKey` e importar a medias no dejan copias:
  los bufers se reservan enteros y lo leido va a algo que se borra (`tests/borrado_memoria.rs` lo mira en la memoria,
  solo en Linux). Aun quedan copias: el texto descifrado se entrega en un `Vec` corriente, los miembros de un JWK que
  llega como objeto de la pagina se convierten en el motor, y la pagina tiene las suyas.
- Medida (release, un hilo, maquina de desarrollo antigua y muy cargada; 2048 / 3072 / 4096 bits): generar (mediana)
  0,2-0,3 s / 0,9 s / 2,7-2,9 s (hasta 9 s); firmar 4,3 / 12 / 32-35 ms; descifrar 4,3-7 / 12 / 33 ms; importar 5,4 / 15
  / 36 ms; verificar 0,15-0,23 / 0,33 / 0,6-0,7 ms. El diseno pedia en 2048 firmar en menos de 3 ms y verificar en menos
  de 0,1 ms: **aqui no se cumple**. Generar 8192 bits tarda de 20 a 90 s (cinco claves).
- Pruebas: vectores fijos de un modelo propio (firmas exactas, OAEP bueno y malo), fallo inyectado en `dp`, `dq`, `qi` y
  `e`, claves hostiles, primos conocidos, y con `SILLAR_WYCHEPROOF_DIR` las firmas PKCS #1 v1.5 (134), OAEP (366) y la
  primalidad. Sin prueba: el numero de rondas de Miller-Rabin ni la distancia entre `p` y `q` de lo generado (quitar la
  exigencia no hace fallar nada).

## SHA-3 y ML-KEM-768 (para TLS)
`keccak` (FIPS 202: SHA3-256/512, SHAKE128/256) y `mlkem` (FIPS 203, solo ML-KEM-768), propios, en Rust seguro. No se
ofrecen a las paginas por WebCrypto. Pruebas: ejemplos de NIST de SHA-3 y SHAKE, la clave de RFC 9935 desde su semilla, ida y
vuelta, rechazo implicito y cada comprobacion de entrada; Wycheproof (`tls-mlkem768`): 575 casos, todos conformes.
Sin ramas ni divisiones sobre secretos, mirado en el ensamblador de x86-64 en release (no es una prueba automatica: otra
version del compilador podria introducirlas). Medida (release, un hilo, maquina de desarrollo con otras compilaciones en
marcha): generar 31 us, encapsular 34 us, desencapsular 42 us (X25519: 69 us por operacion); SHA3-256 unos 350 MB/s.
No hay: ML-KEM-512 y 1024, ML-DSA, comprobacion por pares de una clave importada.

## No soportado
- `generateKey` de RSA con exponente distinto de 65537 (ni CNG ni lo propio generan otros) y modulos que no son multiplo de 64 bits entre
  512 y 8192: `OperationError`. Importar claves con otros exponentes, y de hasta 16384 bits, si funciona.
- Lo barato (y, sin hilos, todo) se resuelve en la misma llamada, no en una tarea aparte como pide la especificacion: el
  resultado ya esta cuando vuelve la llamada y sus reacciones corren en el siguiente punto de control de microtareas.
- En workers y en documentos en blanco las operaciones se hacen en la llamada (sin hilos aparte).
- Algoritmos modernos (ML-KEM, ML-DSA, AES-OCB, ChaCha20-Poly1305, SHA-3, Argon2, KMAC), Ed448 y X448.

## `SubtleCrypto.supports`
Contesta por lo que hay aqui, mirando nombres y parametros sin claves ni datos (y donde no hay hilos, como en un
worker, generar un RSA de mas de 4096 bits es `false`, lo que dara `generateKey`). Por eso no coincide con Chrome donde lo
que se puede hacer no coincide: aqui es `true` AES de 192 bits, y `false` pedir a ECDH o X25519 mas bits de los que da el
secreto, a HKDF mas de 255 resumenes, PBKDF2 con cero iteraciones, AES-GCM con `iv` vacio o envolver y derivar hacia un
algoritmo que no sirve para eso. `encapsulate*`, `decapsulate*` y `getPublicKey` son `false`.
