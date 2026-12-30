<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/escaparate/wall-dark.png">
    <img src="docs/escaparate/wall-light.png" width="100%" alt="A wall of 158 stones, one for each of Sillar's crates, under the title: a web browser written from scratch in Rust">
  </picture>
</p>

**Sillar is a complete web browser written from scratch in Rust: 955,568 lines, 158 crates of our own and not a single
third-party one. It opens Google Maps, VS Code, Photopea and YouTube in 4K, and with four tabs open it uses less than
half the memory Chrome does.**

### [Download for Windows](https://github.com/sillar-dev/Sillar/releases/latest) · [Linux preview (.deb)](https://github.com/sillar-dev/Sillar/releases/latest) · [sillar.dev](https://sillar.dev)

Unzip it and run `sillar.exe`: one file, nothing to install. Or use the installer, which keeps itself up to date. *[Leer en español](README.es.md)*

<p align="center">
  <a href="https://sillar.dev"><img src="docs/escaparate/demo.webp" width="960" alt="Sillar opening GitHub, Desmos, Google Maps, a three.js scene, VS Code, Photopea, a PDF and a YouTube video, one after another"></a>
  <br><sub>One take, no cuts, not sped up. The wall above was drawn by Sillar too.</sub>
</p>

> [!WARNING]
> **Early software.** It opens the real web, but it has had no external security audit and is not ready to be your daily
> browser. The program is not digitally signed yet, so Windows will warn you when you open it: check the SHA-256 next to
> the download, then *More info → Run anyway*.

## Not a Chromium shell

HTML, CSS, layout, JavaScript, WebAssembly, networking, fonts, images, codecs, PDF, graphics and the interface: every
line is in this repository. `Cargo.lock` lists 158 packages, and all 158 are ours.

| | |
|---|---|
| **JavaScript** | Bytecode VM with its own garbage collector. Passes 47,826 test262 tests (97.6 % of the suite, internationalisation aside). |
| **WebAssembly** | Interpreter with SIMD, threads, exceptions and GC. Passes the whole core specification suite. |
| **CSS** | Grid, flexbox, container queries, cascade layers, view transitions, scroll-driven animations. |
| **Graphics** | Canvas 2D, SVG, WebGL 1 and 2 (over 99 % of the Khronos conformance checks). |
| **Media** | YouTube in 4K at 60 frames per second. Our own VP9, VP8, Opus, Vorbis, FLAC and MP3 decoders; the graphics card takes over for 4K. |
| **PDF** | A built-in viewer that runs in its own sandboxed process. |
| **The browser** | Tabs, profiles, incognito, downloads, passwords, passkeys, back-forward cache. |

## For AI agents and scripts

```sh
sillar --headless --screenshot=page.png https://example.com
sillar --headless --dump-text https://example.com
sillar mcp        # an MCP server on standard input and output
```

The MCP server speaks over standard input and output, opens no network port, and works in a temporary profile that is
deleted when it ends. [How to use it](docs/HEADLESS.md).

## Compared with Chrome

Both on the same PC (i5-12600KF), with nothing else running. Chrome is version 159.

| Windows, private memory | Sillar | Chrome |
|---|---:|---:|
| One text page | **82 MiB** | 245 MiB |
| Four tabs | **138 MiB** | 326 MiB |

| Linux, without a window | Sillar | Chrome | chrome-headless-shell |
|---|---:|---:|---:|
| Open a small page, print its HTML, exit | **78 ms** | 223 ms | 98 ms |
| Same, a page of 20,000 elements as a PNG | **224 ms** | 396 ms | 230 ms |
| Peak memory on that page | **101 MiB** | 485 MiB | 296 MiB |
| 200 pages one after another | 4.0 s | 2.9 s | **2.0 s** |
| Installed size | **39 MiB** | 413 MiB | 281 MiB |

JavaScript is where we lose. Sillar interprets it and has no JIT, the compiler that makes Chrome so fast. With Chrome's
JIT switched off we win five of the eight tests; the way you actually use it, Chrome wins seven:

| JavaScript | Sillar | Chrome without JIT | Chrome |
|---|---:|---:|---:|
| Recursive calls | 20.8 ms | **18.2 ms** | 2.7 ms |
| Sieve of primes on a typed array | **91 ms** | 109 ms | 15 ms |
| Sort 200,000 numbers | **25 ms** | 90 ms | 50 ms |
| Text and regular expressions | **11.7 ms** | 15.9 ms | 9.7 ms |
| Allocate many objects | 96 ms | **59 ms** | 12 ms |
| JSON, there and back | 18.1 ms | **13.7 ms** | 12.4 ms |
| `Map` with text keys | **37 ms** | 43 ms | 27 ms |
| Floating-point loop | **23 ms** | 42 ms | 3.4 ms |

On Windows, Chrome ran headless and without its built-in extensions, which is the lightest it gets. In the JavaScript
table it is `chrome-headless-shell`, without its JIT (`--jitless`) and with it.

How the Linux figures were measured, and how to repeat them: [bench/](bench/).

## What it cannot do yet

- **Heavy web apps are slower than in Chrome.** JavaScript is interpreted: there is no JIT.
- **Updates are automatic only in the installed Windows copy.** The zip just tells you there is a new version, and the
  `.deb` does not check. Sillar asks GitHub once a day, with no identifier of yours; you can turn it off in Settings.
- **No video calls, no extensions, no DRM** (so no Netflix).
- **Windows still helps** with H.264, HEVC and AAC decoding, TLS and certificates, and shader compilation.
- **Linux is a preview.** No GPU, no WebGL, no H.264 or AAC, and sites that only speak TLS 1.2 do not open. It uses our
  own TLS 1.3, which **does not yet check whether
  a certificate has been revoked, nor the public certificate logs**: do not use it for anything that matters.
- **Some sites turn it away** because they do not know its name. WhatsApp Web does today.

Found a site that breaks? [Tell us which one](https://github.com/sillar-dev/Sillar/issues).

## Who writes it

One person sets the goals and the rules, and decides what is published. AI agents write the code and the tests. In two
weeks: 2,391 commits, 8,601 tests of our own and 158 million tokens, about $11,700 at API list prices.

## Take part

A site that breaks is the most useful thing you can send us. Pull requests are welcome too: read
[CONTRIBUTING.md](CONTRIBUTING.md) first, and open an issue before anything big.

## Build it

Windows 11, stable Rust and the Visual Studio Build Tools:

```
cargo run --release -p sillar
```

[Architecture](docs/ARCHITECTURE.md) · [Project rules](docs/RULES.md) · [What works, area by area](docs/STATUS.md).
Code comments and the per-area notes are in Spanish.

## License

Copyright (C) 2026 sillar-dev. Free software under the [Mozilla Public License 2.0](LICENSE), with no warranty: you
can use its pieces in your own programs, and changes to these files stay open. Third-party data keeps its own licence,
listed in [docs/RULES.md](docs/RULES.md).
