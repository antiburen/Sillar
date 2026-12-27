# text

**Resumen:** Fuentes OpenType (TrueType, CFF, variables, color, WOFF/WOFF2), base de fuentes, shaping, bidi, saltos de línea y rasterizado de glifos.

Conformidad con los archivos de prueba de Unicode 17.0: grafemas, palabras, saltos de línea y bidi al 100 %.

Las consultas de GSUB y GPOS que aplica cada fuente se deciden una vez por escritura, idioma y dirección (salvo con
rasgos del usuario) y se guardan por hilo, y al elegir la fuente de cada grafema se abre cada candidata una vez por
tramo. En el primer layout de es.wikipedia.org/wiki/España, dar forma a sus 15 000 palabras distintas pasa de unos 75 a
45 ms, y elegir las fuentes, de 40 a 20 ms.

No soportado o pendiente:
- Shaping de escrituras índicas, jemer y birmano; saltos de línea de tailandés, lao y jemer.
- Hinting (el texto se dibuja en escala de grises sin hinting) y texto vertical.
- `font-style: oblique` inclina la recta antes que tomar la cursiva, como pide css-fonts-4 (Chrome las trata igual y
  usa la cursiva). Un lienzo inclina
  y engruesa como la página. Las letras trazadas (`strokeText`, `-webkit-text-stroke`) y las de SVG con
  degradado o trazo no engruesan la negrita simulada.
- `font-synthesis` gobierna la negrita, la inclinación y las versalitas simuladas. `position` no existe (un valor que la
  nombre se rechaza entero) porque no hay `font-variant-position`. Las versalitas simuladas son las mayúsculas de la
  fuente al 70 %, con el grosor que les queda; las mayúsculas salen como en `text-transform`, sin reglas por idioma.
- Lo escrito descompuesto (una letra y sus acentos) se compone si la fuente tiene el carácter, y vale para elegirla
  (css-fonts-4 5.3); no se prueba el prefijo más largo que cubra cada fuente (paso 3).
- Emoji en formatos `sbix`, `CBDT` y `SVG`; variaciones de COLRv1; `MVAR` y `avar` v2.
- Con `font-optical-sizing: auto` el eje `opsz` sigue al tamaño de letra; ningún otro eje se ajusta solo.
- Las genéricas (`sans-serif`, `monospace`...) cambian según el idioma del documento como en Chrome para Windows (árabe,
  persa, japonés, chino, coreano, cirílico, griego), pero no según el `lang` de cada elemento. En chino simplificado
  `serif` y la fuente por defecto son la misma, mientras que en Chrome son SimSun y Microsoft YaHei. El urdu usa
  aún las de los demás idiomas.
- Colecciones dentro de WOFF2. La reconstrucción de `glyf` en WOFF2 y CFF2 con `blend` no están probados con archivos reales.
- En Linux las fuentes del sistema se buscan en `/usr/share/fonts`, `/usr/local/share/fonts`, `$XDG_DATA_HOME/fonts`
  (`~/.local/share/fonts`) y `~/.fonts`, con sus subcarpetas (hasta 8 niveles), sin fontconfig: no se lee su
  configuracion (alias, preferencias, carpetas anadidas). Donde falta una de Windows vale la libre que mide igual
  (Liberation o Arimo/Tinos/Cousine, Carlito, Caladea) y las genericas caen en DejaVu, Noto o FreeFont. El emoji en
  color de las distribuciones (`CBDT`) no se dibuja.
- Las fuentes del sistema se usan mapeadas desde su archivo (solo ocupa memoria lo que se consulta y lo comparten
  todos los procesos); las fuentes web siguen enteras en memoria, dentro de un presupuesto.
