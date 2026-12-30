<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/escaparate/wall-dark.png">
    <img src="docs/escaparate/wall-light.png" width="100%" alt="Un muro de 158 piedras, una por cada crate de Sillar, bajo el título: un navegador web escrito desde cero en Rust">
  </picture>
</p>

**Sillar es un navegador web completo escrito desde cero en Rust: 955.568 líneas, 158 crates propios y ninguno
de terceros. Abre Google Maps, VS Code, Photopea y YouTube en 4K, y con cuatro pestañas gasta menos de la mitad de memoria
que Chrome.**

### [Descargar para Windows](https://github.com/sillar-dev/Sillar/releases/latest) · [Versión preliminar para Linux (.deb)](https://github.com/sillar-dev/Sillar/releases/latest) · [sillar.dev](https://sillar.dev/es)

Descomprime y abre `sillar.exe`: un solo archivo, sin instalar nada. O usa el instalador, que se mantiene al día solo. *[Read in English](README.md)*

<p align="center">
  <a href="https://sillar.dev/es"><img src="docs/escaparate/demo.webp" width="960" alt="Sillar abriendo GitHub, Desmos, Google Maps, una escena de three.js, VS Code, Photopea, un PDF y un vídeo de YouTube, uno tras otro"></a>
  <br><sub>Una sola toma, sin cortes y sin acelerar. El muro de arriba también lo ha dibujado Sillar.</sub>
</p>

> [!WARNING]
> **Está empezando.** Abre la web de verdad, pero no ha pasado una auditoría de seguridad externa y no está listo para
> ser tu navegador de diario. El programa aún no lleva firma digital, así que Windows avisará al abrirlo: comprueba el
> SHA-256 que acompaña a la descarga y pulsa *Más información → Ejecutar de todas formas*.

## No es Chromium por dentro

HTML, CSS, maquetación, JavaScript, WebAssembly, red, letras, imágenes, códecs, PDF, gráficos e interfaz: todo el código
está en este repositorio. `Cargo.lock` tiene 158 paquetes y los 158 son nuestros.

| | |
|---|---|
| **JavaScript** | Máquina virtual de bytecode con su propio recolector de memoria. Pasa 47.826 pruebas de test262 (el 97,6 %, sin contar la internacionalización). |
| **WebAssembly** | Intérprete con SIMD, hilos, excepciones y GC. Pasa entera la batería de la especificación básica. |
| **CSS** | Grid, flexbox, container queries, capas, transiciones de vista y animaciones con el desplazamiento. |
| **Gráficos** | Canvas 2D, SVG, WebGL 1 y 2 (más del 99 % de las comprobaciones de conformidad de Khronos). |
| **Vídeo y sonido** | YouTube en 4K a 60 fotogramas por segundo. Descodificadores propios de VP9, VP8, Opus, Vorbis, FLAC y MP3; en 4K ayuda la tarjeta gráfica. |
| **PDF** | Visor propio en su propio proceso aislado. |
| **El navegador** | Pestañas, perfiles, incógnito, descargas, contraseñas, passkeys y vuelta atrás instantánea. |

## Para agentes de IA y guiones

```sh
sillar --headless --screenshot=pagina.png https://example.com
sillar --headless --dump-text https://example.com
sillar mcp        # servidor MCP por la entrada y la salida estándar
```

El servidor MCP habla por la entrada y la salida estándar, no abre ningún puerto y trabaja en un perfil temporal que se
borra al acabar. [Cómo se usa](docs/HEADLESS.md) (en inglés).

## Comparado con Chrome

Los dos en el mismo PC (i5-12600KF) y sin nada más en marcha. Chrome es la versión 159.

| Windows, memoria privada | Sillar | Chrome |
|---|---:|---:|
| Una página de texto | **82 MiB** | 245 MiB |
| Cuatro pestañas | **138 MiB** | 326 MiB |

| Linux, sin ventana | Sillar | Chrome | chrome-headless-shell |
|---|---:|---:|---:|
| Abrir una página pequeña, sacar su HTML y cerrar | **78 ms** | 223 ms | 98 ms |
| Lo mismo, una página de 20.000 elementos en PNG | **224 ms** | 396 ms | 230 ms |
| Memoria máxima en esa página | **101 MiB** | 485 MiB | 296 MiB |
| 200 páginas seguidas | 4,0 s | 2,9 s | **2,0 s** |
| Tamaño instalado | **39 MiB** | 413 MiB | 281 MiB |

JavaScript es donde perdemos. Sillar lo interpreta y no tiene JIT, el compilador que hace tan rápido a Chrome. Con el JIT
de Chrome apagado ganamos cinco de las ocho pruebas; tal como lo usas tú, Chrome gana siete:

| JavaScript | Sillar | Chrome sin JIT | Chrome |
|---|---:|---:|---:|
| Llamadas recursivas | 20,8 ms | **18,2 ms** | 2,7 ms |
| Criba de primos en una matriz tipada | **91 ms** | 109 ms | 15 ms |
| Ordenar 200.000 números | **25 ms** | 90 ms | 50 ms |
| Textos y expresiones regulares | **11,7 ms** | 15,9 ms | 9,7 ms |
| Crear muchos objetos | 96 ms | **59 ms** | 12 ms |
| JSON, ida y vuelta | 18,1 ms | **13,7 ms** | 12,4 ms |
| `Map` con claves de texto | **37 ms** | 43 ms | 27 ms |
| Bucle de coma flotante | **23 ms** | 42 ms | 3,4 ms |

En Windows, Chrome iba sin ventana y sin sus extensiones internas, que es lo más ligero que da. En la tabla de JavaScript
es `chrome-headless-shell`, sin JIT (`--jitless`) y con él.

Cómo se han medido las cifras de Linux y cómo repetirlas: [bench/](bench/).

## Lo que aún no hace

- **Las aplicaciones web pesadas van más lentas que en Chrome.** JavaScript se interpreta: no hay JIT.
- **Solo se actualiza sola la copia instalada de Windows.** El zip únicamente avisa de que hay versión nueva, y el `.deb`
  no lo mira. Sillar pregunta a GitHub una vez al día, sin ningún identificador tuyo; se apaga en Configuración.
- **Sin videollamadas, extensiones ni DRM** (o sea, sin Netflix).
- **Windows todavía ayuda** con H.264, HEVC y AAC, con TLS y los certificados, y al compilar los sombreadores.
- **En Linux es una versión preliminar.** Sin tarjeta gráfica, WebGL, H.264 ni AAC, y no abre las webs que solo hablan
  TLS 1.2. Usa nuestro propio TLS 1.3, que **aún no comprueba si un certificado está revocado ni si aparece en los
  registros públicos de certificados**: no lo uses para nada importante.
- **Algunas webs lo rechazan** porque no conocen su nombre. Hoy le pasa a WhatsApp Web.

¿Una web no se ve bien? [Dinos cuál](https://github.com/sillar-dev/Sillar/issues).

## Quién lo escribe

Una persona marca los objetivos y las normas, y decide qué se publica. Los agentes de IA escriben el código y las
pruebas. En dos semanas: 2.391 commits, 8.601 pruebas propias y 158 millones de tokens, unos 11.700 $ a precio de API.

## Participar

Lo más útil que puedes mandarnos es una web que se rompa. También aceptamos pull requests: lee antes
[CONTRIBUTING.md](CONTRIBUTING.md) (en inglés, con un resumen en español) y abre una incidencia antes de algo grande.

## Compilarlo

Windows 11, Rust estable y las Visual Studio Build Tools:

```
cargo run --release -p sillar
```

[Arquitectura](docs/ARCHITECTURE.md) · [Normas del proyecto](docs/RULES.md) · [Qué funciona, por áreas](docs/STATUS.md).

## Licencia

Copyright (C) 2026 sillar-dev. Software libre bajo la [Mozilla Public License 2.0](LICENSE), sin ninguna garantía:
puedes usar sus piezas en tus programas, y los cambios en estos archivos siguen siendo abiertos. Los datos de terceros
conservan su licencia; la lista está en [docs/RULES.md](docs/RULES.md).
