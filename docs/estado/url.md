# url

**Resumen:** URL Standard completo, IDNA, orígenes y sitios (Public Suffix List).

Conformidad medida con los datos de web-platform-tests: urltestdata 987/987, setters 284/284,
toascii 87/87, IdnaTestV2 2675/2675.

La consulta en la codificación del documento (`Url::parse_with_base_encoded`) y los formularios
(`form_urlencoded::serialize_encoded`) reciben el codificador de `sillar-encoding`.

La PSL distingue las secciones ICANN y PRIVATE (las reglas PRIVATE llevan ` p` en
`data/public_suffix_list.txt`, generado por `tools/gen_tables.py` del mismo commit de la lista):
`psl::is_icann_suffix` cuenta solo la seccion ICANN y la regla implicita, como Chrome para los
comodines de los certificados; el dominio registrable (cookies, sitio) sigue con la lista entera.

`URLPattern` (ventana y workers): el análisis y la forma canónica de los patrones están en `sillar_url::pattern`; las
expresiones las compila y ejecuta el motor (`sillar_js::Matcher`), con los topes de `RegExp` por ejecución y sin tocar
`RegExp.$1` ni nada que la página pueda cambiar. Topes propios: 64 KiB por patrón y 1024 partes por componente.
En `wpt/urlpattern` pasan 1514 de 1632 subpruebas por el motor (ventana y workers) y 758 de 821 en `sillar-webapi`. Faltan
`compareComponent` y `generate`, propuestas que Chrome 159 no tiene, y el archivo del marco desconectado: los arneses no
disparan `load` en un marco con `srcdoc` (el mismo archivo con el marco en blanco pasa entero).
