# image

**Resumen:** PNG y APNG, JPEG, GIF, WebP, BMP e ICO; animaciones bajo demanda; codificadores PNG y JPEG (baseline 4:2:0, para el lienzo).

Contrastado con un decodificador independiente: PNG, GIF, BMP, ICO y WebP coinciden; JPEG dentro de ±3 por canal.

AVIF (fase 3 de 5, se anuncia `image/avif` en `Accept`, `<picture>` e `image-set()` como Chrome): contenedor HEIF (elemento principal sencillo o en mosaico `grid`, `ispe`, `pixi`, `av1C`,
`colr` `nclx`, alfa auxiliar con o sin `prem`, `clap`, `irot` e `imir`) y AV1 con [`sillar-av1`](av1.md) (8 a 12
bits, cualquier submuestreo). La conversión de YUV a RGB sigue `colr` (o lo que diga el flujo; si no, BT.601 de rango
completo): BT.601, BT.709, BT.2020, FCC, SMPTE 240M, YCgCo e identidad, rango completo o limitado, 8 a 12 bits,
4:2:0, 4:2:2, 4:4:4 y monocromo, con croma interpolada. En coma fija y fila a fila (enteros con 20 bits de
fracción; la interpolación de la croma es exacta en enteros): a 1 como mucho de las fórmulas de H.273 en coma
flotante (en 4 conjuntos de AVIF reales, el 0,05–0,46 % de los píxeles a 1, el resto igual), y contra capturas
de Chrome de 11 AVIF reales el 85 % de las muestras igual, el 15 % a 1, el 0,6 % a 2 y 15 a 3. La diferencia con
Chrome, de hasta 3, es de Chrome: libyuv aproxima con menos bits de fracción, y la versión anterior en coma
flotante se separaba de él exactamente lo mismo. Se mantiene el resultado exacto. Probado con archivos generados, mutaciones al azar y las
imágenes de muestra de link-u (`SILLAR_AVIF_IMAGENES`, externas): entre 36 y 42 dB de PSNR contra su PNG.

No soportado o pendiente:
- AVIF: lo que AV1 no decodifica (superresolución, capas espaciales) da error ya en `read_info`, y la página
  ve `error` y pasa a su alternativa. El grano de película no se sintetiza. Como Chrome, un `clap` no
  válido o que no empieza en (0, 0) se ignora y se ve la imagen entera. Sin gestión de color: el perfil ICC se ignora y no hay PQ ni HLG. De una secuencia animada
  (`avis`) solo la imagen fija; sin `lsel` ni capas (una propiedad esencial desconocida rechaza el archivo).
- JPEG aritmético, jerárquico, sin pérdida y de 12 bits.
- Perfiles de color ICC (PNG, JPEG, WebP); de PNG solo se expone gAMA.
- La decodificación reducida de JPEG difiere de otras implementaciones en bordes duros.
- Los límites acotan el lienzo, no todos los buffers internos (WebP sin pérdida usa memoria adicional). JPEG sale
  por bandas de una fila de MCU, ya orientado y sin planos de la imagen entera: un baseline de un solo scan guarda
  los coeficientes de una fila (40 MP: el RGBA y 1 MB más, como libjpeg-turbo); uno progresivo o de varios scans,
  los de toda la imagen, 2 bytes por muestra y hasta el doble de `max_bytes` (40 MP 4:2:0: 120 MB más que el
  RGBA, lo mismo que libjpeg-turbo, que también guarda bloques enteros). Reducido (1/2, 1/4, 1/8) el progresivo
  sigue guardando los bloques enteros: bastaría con su esquina y un mapa de los no nulos para refinar.
- Velocidad de decodificación frente a las bibliotecas de referencia, en ciclos y un hilo. JPEG (160×160 y
  1000×1000, calidad 85, 4:2:0 y 4:4:4, línea base y progresivo): entre 0,9 y 1,25 veces libjpeg-turbo a tamaño
  completo y hasta 1,26 a 1/2 y 1/4; a 1/8 la línea base de 1000 px queda en 1,39 (4:2:0) y 1,31 (4:4:4), que es
  casi todo Huffman. Esas cifras son con AVX2; sin ella la IDCT va con SSE4.1 (entre un 12 y un 25 % menos de CPU
  que con la escalar en fotos de 2 y 12 MP). PNG: al 64 % de zlib a 1920×1080 en una medida anterior a las
  últimas mejoras. WebP y GIF van a la par.
- JPEG de línea base de un solo scan y 4 MP o más: con más de un hilo (`set_decode_threads`), la IDCT y el color
  van en un segundo hilo (cerca de 1,4 veces menos de reloj en 12 MP; el pico sube dos filas de MCU y el hilo).
  Los progresivos y los pequeños van en uno.
