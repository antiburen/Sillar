# gfx

**Resumen:** Display list con formato binario validado y rasterizador por software en paralelo, por tiles y por zonas dañadas.

Cifras medidas a 1920×1080 con texto denso (13 000 glifos): 1,9 ms por fotograma con 16 hilos y 5,7 ms con uno.

Desenfoques (`blur()`, `backdrop-filter`, sombras): tres cajas por eje, la vertical fila a fila. Con `sigma` desde 6 se
desenfoca a resolución reducida (a la mitad, a un cuarto desde 12 y a un octavo desde 24) y se amplía con interpolación
bilineal, como Skia: frente al desenfoque a resolución completa, de 0,2 a 1,9 niveles de 255 de media y 7 como mucho
en una escena de bordes duros y ruido; el de `blur(20px)` sobre 1920x400 baja de 44-93 ms a 6-10 ms. En la barra de
apple.com, el fotograma del compositor al abrir los desplegables bajó de 18 ms de mediana (p95 26-31) a 6,5-7.

La forma de una `box-shadow` desenfocada a resolución reducida se rasteriza ya reducida y solo se amplía lo que se ve:
el coste va con la zona pintada, no con el cuadrado de `sigma` (que ya se acota a 100).

La capa de un filtro cubre lo que se pinta y de donde lo toma cada paso (de `drop-shadow`, de donde viene la sombra).
Límite: si no cabe en 64 Mpx (un `drop-shadow` desplazado miles de píxeles en los dos ejes a la vez, desde unos 7000 en
una ventana grande), la forma se pinta sin sombra. La salida, si importa, es pintar forma y sombra en dos capas, sin el
hueco de en medio.

Filtros de SVG (`filter.rs`): grafo de primitivas sobre la superficie de la capa, recortada a la region del filtro y
al trozo que se pinta mas su alcance (512 px como mucho). Topes: 32 pasos, 4 M pixeles por superficie y 16 M entre las
que viven a la vez (64 MB por hilo); si no caben, se pinta sin filtrar. Pico de memoria medido al pintar la ventana
entera con 16 hilos: una matriz de color, +1 MB; una sombra con `sigma` 4, +31 MB a 1920x1080 y +71 MB a 3840x2160; con
`sigma` 40, +65 MB y +248 MB.

Lo que pasa por un filtro (grafo, funciones de CSS y `backdrop-filter`) no puede tardar según lo que haya en los
píxeles, porque puede ser una imagen de otro origen: sin atajos para lo transparente o lo opaco, sin divisiones ni
coma flotante por píxel en matriz, tablas, conversión de color, aritmética y morfología, y las mezclas sin ramas según
el color. La mezcla normal de fuera de los filtros conserva sus atajos. Medido con contenidos vacío, negro, opaco,
medio, ruido y damero.

Lienzo (`sillar-canvas`): rellenos, trazos, texto e imágenes se pintan por baldosas sobre el propio lienzo y se reparten en
hilos solo a partir de 1 Mpx por hilo de más. Las imágenes sin giro se muestrean con SSSE3 (`sillar-arch`), con las
mismas cuentas enteras que la vía escalar, así que dan los mismos píxeles.

No soportado o pendiente:
- `Renderer::render` arranca y espera sus hilos en cada llamada, también al pintar páginas. Con la máquina cargada eso
  pesa más que pintar: unos 220 000 px tardan 16,6 ms con 4 hilos y 11,0 con uno. Falta medirlo con la máquina
  tranquila y la pantalla encendida antes de cambiarlo.
- Sin aceleración por GPU: todo el rasterizado es por software (la composición por GPU está diseñada en `docs/GPU.md`).
- Bordes `dotted`, `dashed`, `groove` y `ridge` aproximados; las uniones de trazos pueden oscurecerse ligeramente.
- Los glifos de color de COLR rotados o sesgados se dibujan como contorno en el color del texto (los de PNG, no).
