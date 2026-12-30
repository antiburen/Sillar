# Contributing to Sillar

Thanks for having a look. Sillar is a young project with one maintainer, so small and clear wins.

## The most useful thing: a site that breaks

[Open an issue](https://github.com/sillar-dev/Sillar/issues) with the address, what you expected and what you saw. A
screenshot helps. Security problems go by e-mail instead: see [SECURITY.md](SECURITY.md).

## Pull requests

- **Small fixes:** send them directly. One problem per pull request.
- **Anything big** (a new API, a new crate, a change of design): open an issue first, so nobody works for nothing.
- **No third-party code.** Nothing from crates.io and nothing copied or translated from another project, whatever its
  license. Public specifications are the source. Data tables need approval first. It is rule 1 of the
  [project rules](docs/RULES.md); have a look at the rest too.
- **Every fix brings its test**, one that fails without the fix. Tests are not relaxed to make them pass.
- **Written with AI?** That is fine, this browser is too. Say so, and only send what you have read, understood and run.
- What gets merged, and when, is the maintainer's decision. A no is about the project, not about you.

Before sending it:

```
cargo x comprobar
cargo x probar afectado <the files you changed>
```

The first one checks format, lints, layers, sizes and where `unsafe` may live. The second one runs the tests your change can
affect. The same runs on GitHub; the first time you contribute, someone has to approve that run.

How the crates fit together is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Code comments are in Spanish; yours can be
in English.

## License and sign-off

Sillar is under the [Mozilla Public License 2.0](LICENSE), and so is what you contribute. You keep your copyright. There is
no contract to sign, but every commit needs a `Signed-off-by` line, which `git commit -s` adds for you:

```
Signed-off-by: Your Name <you@example.com>
```

With it you certify the [Developer Certificate of Origin 1.1](https://developercertificate.org/): that the work is yours, or
that you have the right to send it under this license. The name and e-mail stay public in the history; the
`noreply` address GitHub gives you is fine.

---

**En español:** lo más útil es que nos digas qué web se rompe. Aceptamos pull requests, mejor pequeños; para algo grande,
abre antes una incidencia. Nada de código de terceros, cada arreglo con su prueba, y si lo has hecho con IA, dilo y revísalo
antes. Cada commit lleva `Signed-off-by` (`git commit -s`). Puedes escribirnos en español.
