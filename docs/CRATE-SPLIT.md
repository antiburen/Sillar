# Proposal: splitting the large crates

Status: proposal; done so far: the browser split (sillar-strings, -mediaproc, -gpuproc, -renderer, -profile,
-host) and the cuts of css (sillar-css-syntax, sillar-selectors, sillar-css-values), of js
(sillar-js-base, sillar-js-syntax, sillar-js-compiler) and the first round of webapi (sillar-webapi-host, -core,
-webgl, -idb, -media, -crypto). Figures from December 2026 (lines in `src/`, excluding tests).

| Crate | Lines | Problem |
|---|---|---|
| js | 39 300 | a change in one builtin recompiles the parser, the compiler and the VM; the largest files in the repository (`parser.rs`, `interp.rs`, `heap.rs`) |
| webapi | 37 400 (+ in-house JS) | two knots (`cx.rs`, `obj.rs`) that everything depends on and that depend on everything |
| browser | 22 000 | UI, orchestration, renderer and media process in a single crate: the sandbox boundary is not visible in the graph |
| engine | 18 700 | resources, forms, SVG, canvas and media mixed with the page lifecycle |
| css | 17 100 | already has clean layers; it can be cut with almost no code changes |

Why split: incremental compilation (cargo recompiles per crate, not per module), a finer `cargo x probar afectado`
(a change in `Intl` should not test the parser), agents working in parallel without stepping on each other (each crate
has its crate sheet and its owner during a task) and security boundaries visible in the `Cargo.toml` files.

## Rules for every cut
1. **The public API does not change.** The original crate stays as a facade that re-exports (`pub use sillar_js_base::Value;`):
   no dependent is touched in the same step. Dependents are migrated later, if worthwhile, one by one.
2. **Move without rewriting.** Each step moves whole files (git sees the rename, and in-flight branches that
   touch those files merge with rename detection) and only changes `crate::` paths and visibilities.
   No refactoring in the same change.
3. **One step, one new crate, one merge.** The coordinator freezes the affected crate during the merge (no
   agent works on it), splits it, runs `cargo x comprobar` and `cargo x probar completo`, and releases it. Anything
   half-done is rebased onto the new tree.
4. Every new crate is born with its `README.md` (crate sheet), `[lints] workspace = true`, its entry in the table in
   `docs/ARCHITECTURE.md` and its file in `docs/estado/` if it has its own status.
5. Visibility: whatever is `pub(crate)` today and crosses the cut becomes `pub` with `#[doc(hidden)]` and a comment
   "internal to sillar-js"; the real interface is not widened.

## js (39 300 -> 5 crates)
Measured internal graph (`crate::x` per file): the basic pieces (`value`, `strings`, `numconv`, `bigint`,
`unicode`) depend on nothing; the front end (`lexer`, `ast`, `parser`, `regexp`) only on them; the compiler
(`bytecode`, `compiler`, `compile_*`) on the front end; the VM (`heap`, `object`, `interp`, `fast`, `ops`, `runtime`,
`api`, `eval`, `modules`, `builtins`) on everything; `intl` only on `numconv`, `unicode` and the builtins registry.

| New crate | Contents | Depends on | Lines |
|---|---|---|---|
| `sillar-js-base` | `value`, `strings`, `numconv`, `bigint`, `unicode`, `unicode_data` (generated) | - | 5 400 |
| `sillar-js-syntax` | `lexer`, `ast`, `parser`, `regexp` (parsing and engine) | base | 5 700 |
| `sillar-js-compiler` | `bytecode`, `compiler`, `compile_expr`, `compile_stmt` | base, syntax | 4 200 |
| `sillar-intl` | algorithms and data from `intl/` (number and date formatting, plurals, collation, segmentation, locales) as pure Rust functions | base | 4 900 |
| `sillar-js` (facade and VM) | `heap`, `object`, `interp`, `fast`, `ops`, `runtime`, `api`, `eval`, `modules`, `builtins/`, and the bindings of `Intl` to the VM | all of the above | 19 200 |

Order: base -> syntax -> compiler -> intl. `intl` needs a preliminary step inside `sillar-js`: separating, in each
file of `intl/`, the pure part (computation) from the part that registers objects in the runtime (today `intl/mod.rs` and
`datetime.rs` use `builtins`); the registration part stays in the VM. `heap.rs` uses `intl` and `regexp` only
for internal object types: it stays as is because those crates sit below it.

**`sillar-intl` done, in two steps.** First the data (`intl.bin` and its generators), language tags, region information,
collation, plural rules and segmentation; then number formatting, lists, relative times, display names and date
formatting (the engine lends its time zones through `ZoneClock`). The `Intl.*` objects and the reading of their
options stay in `sillar-js/intl`.

Next level, when needed: `builtins/` in its own crate requires an interface between builtins and the VM
(registration of native functions through a table), which does not exist today; it is not proposed yet. `parser.rs` (3 082 lines) and
`interp.rs` (2 324) are split into modules within their crate (expressions / statements / classes; loop /
calls / exceptions) before or after the cut, in separate changes.

## webapi (37 400 -> facade + 9 crates)

**Plan in progress (measured on 2026-12-19 at 44 900 lines, 2 170 of them in-house JS).** Phase 0
below does not work as is: besides `cx.rs` and `obj.rs`, `bind`, `events`, `eventloop` and `classes` depend on
`forms`, `scripts`, `worker`, `window_api`, `document` and `shadow`, so a base layer below the areas would
take almost the whole DOM core with it. It is done the other way round: the bulk stays as the core, and the areas
the core barely names move up above it.

1. `sillar-webapi-host` (leaf, move only): `host.rs`, `canvas_api.rs`, `canvas_path.rs` and the WebGL backend
   types (`gl_backend.rs`: `GlPixels`, `WebGlBackend`, `RemoteGl`). About 1 950 lines.
2. Minimal phase 0, without changing behavior: the `ObjData` variants for webgl, media/mse and `CryptoKey` become
   a generic one with checked access (the same error as today if the object is not of the expected type, never a
   panic, no new path between areas or between realms); a table of hooks from the core into those areas,
   filled once when the window is created and inaccessible from JS; the `register` calls of those areas move to the
   facade in the same order; the state types `IdbState` and `media::Pending` stay in the core.
3. Cut (done): `sillar-webapi-core` (34 300, exception of 36 000 until 2027-06-30), and above it
   `sillar-webapi-webgl` (4 000), `sillar-webapi-idb` (1 950 including `idb.js`), `sillar-webapi-media` (1 770) and
   `sillar-webapi-crypto` (500); `sillar-webapi` stays as the facade (1 000: `Window`, the worker thread and the
   hooks table). Installing the global (`global.rs`) goes to the core because blank frames use it;
   a worker's thread creates its `Window`, so it goes to the facade, and the core starts it through the
   `worker_main` hook.
4. `sillar-webapi-frames` (about 950): what a page sees of other windows (`parent`, `top`, `contentWindow` and
   `postMessage`, `window.open` and `opener`) and the creation of the initial blank document of frames. The registry of
   the windows of one runtime stays in the core (`blank.rs`), because every platform method consults it.
5. `sillar-webapi-fullscreen` (about 500): the Fullscreen API. The state of the document stays in the core, which style
   matching reads.

**Later (done, move only):** `sillar-webapi-forms` (about 2 900): forms and popover. The core keeps the state of the
controls, the pure queries over the document (form owner, selected options, disabled controls) and the `multipart`
body, and calls the rest through `areas.rs` (`Forms`). Pointer Lock went to `sillar-webapi-fullscreen` the same way
(`PointerLock`).

**Later (done, move only):** `sillar-webapi-dialogs` (about 900): `dialog`, popover, command buttons and the close
watcher stack, out of `sillar-webapi-forms`, which had passed its budget. Both fill `Forms` in `areas.rs`
(`sillar_webapi_dialogs::hooks`) and reach each other only through it.

**Later (done, move only):** `sillar-webapi-net` (about 2 100): `fetch`, `Request`, `Response`, `Headers`,
`XMLHttpRequest` and `sendBeacon`. The object data, the requests in flight and the reading of `data:` and `blob:`
stay in the core (`net.rs`); the core and `sillar-webapi-cache` call it through the hooks.

**Pending issues in their areas (they already existed; found during the phase 0 review, not part of the split):**
- WebGL: the state of an extension object (`GlExt`) only stores its context, not which extension it is; the
  methods of one extension accept as `this` the object of another extension from the same context.
- `TextTrackList.length` does not check its `this`; the `MediaSource` and the `CryptoKey` of a blank frame are accepted
  by the window's methods (same `Cx`). This is pinned by `crates/webapi/tests/areas.rs`.

**Later (done, move only):** the data interfaces (`Blob`, `File`, `FileReader`, `URL`, `FormData`, `TextDecoder`,
`Storage`) went to `sillar-webapi-data`; their types and what other areas do with them stay in the core (`data.rs`).

**Later (done, move only):** the pure part of the engine's autofill (roles of the fields and what was submitted) went to
`sillar-formvalue` (`autofill`). The state and what reads the document stay in `sillar-engine`.

**Later (done, move only):** the web fonts of a document went to `sillar-webfonts`, and the decoding threads with `Waker`
to `sillar-pool`, both out of `sillar-engine`.

**Later (done, move only):** the script API of `Range`, `StaticRange` and `Selection` went to `sillar-webapi-dom`; the
live ranges, their updates on every mutation and the selection points stay in the core (`range.rs`). The `HTML*Element`,
`SVGElement` and `MathMLElement` classes, their reflected attribute tables, links and tables followed; attribute
reflection itself, focus, editing and element text stay in the core (`elements.rs`).

**Done later (move only):** the workers and the loading of scripts (`worker`, `scripts`, `modules`) went to
`sillar-webapi-scripts`, and the interfaces of `Window` (the registration part of `window_api`) to
`sillar-webapi-window`; core went from 31 945 to 27 895 lines. Their state stays in the core (`PageState.scripts`,
`Cx.wk`), with messaging between threads, `AudioWorklet`, navigation, identity and the clock, which other areas use.
The areas below call into them through `areas.rs` (`Scripts`, `WindowApi`).

**Second round (planned, partly executed):** with the same hooks pattern, move out of `sillar-webapi-core`
`net` + `websocket` + `eventsource.js` (about 2 400), `canvas.rs` (done: the 2D context and its
interfaces are in `sillar-webapi-canvas`; the surfaces, `ImageData`, `ImageBitmap` and their transfer between
threads, which `worker` and webgl use, stay in the core),
`forms` (2 511) and the workers (`worker`, `modules`, `scripts`: done, see above), until the core is below
25 000 and its exception can be removed (27 895 now). Moving the in-house JS into a data crate would lower the figure without untangling anything: it
is not done.

**Original proposal (superseded by the above):**
`cx.rs` (the window context) and `obj.rs` (enum of every object type) depend on almost every
module and almost every module depends on them. Splitting without solving that only moves the cycle. Hence a phase 0
inside the crate:

**Phase 0 (inside `sillar-webapi`, no new crates):**
- `obj.rs`: from a closed enum to a per-area class registry (each area declares its types and their `trace` for
  the GC); `obj.rs` stops naming `canvas`, `net`, `media`...
- `cx.rs`: each area's state (timers, workers, IndexedDB, canvases, sockets) moves into a structure
  owned by the area, stored in the context by type; `cx.rs` stops knowing about them.
- `Host`: split into per-area subtraits (`HostRed`, `HostAlmacen`, `HostMarcos`, `HostMedios`...) with a
  `Host` trait that groups them, so that each area asks only for what it needs. The embedders (`sillar-engine`, tests) do not
  change: they keep implementing `Host`.

**Phase 1 (leaves without JS bindings):**

| New crate | Contents | Depends on |
|---|---|---|
| `sillar-csp` | `csp.rs` (without `window_api`: receives the already parsed policy) | url |
| `sillar-clone` | structured clone format (`message.rs`) | - |
| `sillar-canvas-model` | `canvas_api`, `canvas_path`, `canvas_style` (canvas state and paths, no JS) | - |

**Phase 2 (per-area bindings, on a common base):**

| New crate | Contents | Depends on |
|---|---|---|
| `sillar-webapi-base` | `cx`, `obj` (registry), `bind`, `exc`, `classes` (registry), `events`, `eventloop`, `limits`, `Host` traits | js, dom |
| `sillar-webapi-dom` | `node`, `element`, `document`, `domcore`, `attrs`, `collections`, `insertion`, `markup`, `mutation`, `range`, `traversal`, `shadow`, `custom`, `state`, `geometry`, `observers` | base, html |
| `sillar-webapi-cssom` | `cssom` | base, dom, css |
| `sillar-webapi-forms` | `forms`, `elements`, `input`, `focus` | base, dom |
| `sillar-webapi-net` | `net` (fetch, XHR), `websocket`, `streams.js`, `eventsource.js` | base, url, csp |
| `sillar-webapi-workers` | `worker`, `modules`, `scripts` | base, clone, csp |
| `sillar-webapi-storage` | `idb`, `idb.js`, `data` (Storage, Blob) | base, idb, clone |
| `sillar-webapi-media` | `media`, `mse` | base, media |
| `sillar-webapi-canvas` | `canvas` (bindings) | base, canvas-model |
| `sillar-webapi` (facade) | `window`, `window_api`, `page`, `frames`, `blank`, `extras`, `matrix`, registration of every area | all |

Order: complete phase 0 (several small changes, each one with `probar completo` and the webapi WPT suite not
dropping below its minimums) -> phase 1 -> `sillar-webapi-base` -> areas from the most isolated to the most connected:
storage, media, canvas, net, workers, cssom, forms, dom. `forms.rs` (2 500) and `canvas.rs` (2 320) are split
into modules before they are moved.

## browser (22 000 -> 5 crates)

**Plan in progress (measured on 2026-12-19 at 26 200 lines).** Steps, one snapshot each: 0) transitive forbidden
edges in `cargo x comprobar` (`prohibido` in `pruebas/capas.txt`); 1) `sillar-strings`
(texts without broker types); 2) `sillar-mediaproc`; 3) `sillar-gpuproc` (`gpu/`, new since the proposal);
4) `sillar-renderer` (with the part of `identity` that the renderer reads and the `Shm` wrapper in a crate that
both already use); 5) `sillar-profile`; 6) `sillar-host` (on top of `sillar-webapi` instead of `sillar-engine`). Independent
security review after steps 4 and 6. Done up to step 6: sillar is down to about 9 100 lines (app/, ui/,
testmode, `UaVariant`, `main_entry`); `sillar-host` carries the module exception `sillar-host/host` (formerly
`sillar/host`) until `host/mod.rs` and `frames` are split. Limitation: it is still a single executable, so the renderer
process loads the whole binary; the split guarantees at compile time that its code does not call the broker's.

**Cut of `sillar-host` (done, move only), when it passed its 25 000 lines:** `sillar-host-base` (startup, hang, sending
to a renderer, inbox, the WebAssembly memory ledger), `sillar-gpuhost` (the browser's side of the GPU process, without the WebGL contexts of pages,
which are part of the broker's `Processes`) and `sillar-mediahost` (playback). What playback asked the broker about
opaque responses moved to `sillar_net::orb::withheld`. Later, at 97 % of the budget: `sillar-headerpolicy` (`embed.rs` and the
header and list half of `csp.rs`; the redirect checks and workers, which use `sillar-net`, stay). Then `sillar-host-sw`: the
service worker registrations on disk (`store.rs` and `disk.rs`); the rest of the service workers is tied to the
broker's `Processes` and stays. Then `sillar-nettiming` (`timing.rs`, move only).

**Next work (noted, not done):**
- Separate executables per process (renderer, media, GPU), so that the broker's code is not even
  loaded in the isolated processes.
- Move the startup contract of `sillar-mediaproc` and `sillar-gpuproc` (arguments, environment,
  channel limits, version) into `sillar-protocol`, so that `sillar-host` does not depend on those crates.
- Split `sillar-sys`: the renderer links it for IPC, sandbox, windows and processes, and with that also TLS and
  networking. Today `sillar-engine` reaches `sillar-sys` through `sillar-webapi-core -> sillar-crypto`. Done so far: the raw FFI
  that `sillar-sys` shares with the other crates with `unsafe` (Win32 types and `kernel32`, COM, loading system libraries)
  is `sillar-sys-ffi`, Direct3D 11 and DirectComposition are `sillar-sys-gpu`, and speech, location, sensors, game pads
  and passkeys are `sillar-sys-devices`, which only the browser side links.
- The leaf `sillar-clone` (structured clone format), so that the broker can validate messages and extract
  IndexedDB keys without linking the `sillar-webapi` core. Until then, `sillar-host` can use
  `sillar-webapi-core` (and the IndexedDB area) instead of the `sillar-webapi` facade for `validate_message`,
  and thus reduce attack surface (not done).

**Original proposal:**
Measured: `renderer/` only uses `strings` and `media` from the rest of the crate; `media/` (media process) nothing;
`host/` uses `strings`, `media`, `storage`, `inbox`, `idb`; `app/` uses everything.

| New crate | Contents | Depends on |
|---|---|---|
| `sillar-renderer` | `renderer/` (renderer process: engine, compositor, fonts) | engine, protocol, sys (IPC), gfx, text |
| `sillar-mediaproc` | `media/` (media process: Media Foundation, players) | sys, media, protocol |
| `sillar-profile` | `profile`, `storage`, `idb` (the browser's store), `passwords`, `downloads`, `locale` | sys, codec, idb, url |
| `sillar-host` | `host/` (process orchestration, network broker, frames, ports, sockets) | net, protocol, profile, sys, url |
| `sillar` | `app/`, `ui/`, `strings`, `inbox`, `testmode`, `main` | all |

Security gain: `sillar-renderer` is everything that runs in the sandbox, and its `Cargo.toml` proves that it does not
depend on `sillar-net` or on the profile. `cargo x comprobar` can forbid those dependencies (a short list of forbidden
edges next to the graph). Preliminary step: `strings` (UI texts) is used by both renderer and host; the
part the renderer needs (page error messages) is split off or passed through the protocol.
Order: mediaproc (depends on nothing in the crate) -> renderer -> profile -> host.

## engine (18 700 -> facade + 5 crates)

**Phase 1 (done, move only):** `sillar-canvas` (`canvas2d`), `sillar-anim` (`anim`) and `sillar-editing` (`edit`,
`fieldtext`, `forms`, `selection`), in layer 4, with no JavaScript, web API or networking (`prohibido`). Their limits go
with them and `sillar_engine::limits` re-exports them. The engine drops from 19 900 to about 16 800 lines.

**Done later (move only):** `sillar-compose` (`compose` and `display`, on gfx, layout and text), in layer 4; the engine
re-exports it as `sillar_engine::compose`, and `limits` re-exports `MAX_FRAMES`.

**Done later (move only):** the `Host` contract (`host.rs`, with the clipboard types and `FocusedField`) went to
`sillar-engine-host`, in layer 7; the engine re-exports it as `sillar_engine::host`.

**Phase 2 (designed, not executed; changes code):**
- `sillar-svg` (done, about 3 600 lines): the view is behind a small trait (`Resources`: base URL, the page's
  images and the sprites of `<use href=file#id>`) that the engine implements; `hit::refine` and the box
  functions of `paint` stay in the engine (`src/svg.rs`); the raster helpers of `images` moved with it
  (`sillar_svg::pixels`) and `data:` URLs to `sillar-url`. The trait gives the same data as before (no wider access
  to other origins) and `MAX_SVG_ITEMS` and `MAX_SVG_BYTES` moved with the same values.
- `sillar-pictures` (done, move only, about 850 lines): `images` and `handoff`, in layer 5; the engine lends it its
  decoding threads.
- `sillar-resources` (`images`, `fonts`, `preload`, `pool`, about 1 470): their base (`Host` in `sillar-engine-host`, `Waker`
  in `sillar-pool`) is already outside the engine. `pictures` depends on `page` and
  `view` and stays in the engine.
Measured: `canvas2d` depends on nothing in the crate; `anim` only on `limits`; `edit`, `fieldtext`, `forms`,
`selection` only on `limits` and `util`; `svg` on `limits`, `util` and `view` (one type).

| New crate | Contents | Depends on |
|---|---|---|
| `sillar-canvas` | `canvas2d` (canvas rasterization on top of gfx) | gfx, text |
| `sillar-anim` | `anim` (CSS transitions and animations) | css |
| `sillar-svg` | `svg/` (done) | gfx, css, dom, html, image, layout, text, url |
| `sillar-editing` | `edit`, `fieldtext`, `forms`, `selection` | text, layout |
| `sillar-resources` | `images`, `fonts`, `pictures`, `preload`, `pool` | image, text, svg, url |
| `sillar-engine` (facade) | `page`, `view`, `paint/`, `script`, `scripted`, `input`, `controls`, `media`, `mediaui`, `frames`, `dom`, `autofill`, `host` | all |

Order: canvas -> anim -> editing -> svg -> resources. `page.rs` (1 968) is split into modules (loading, resources,
timers) in a separate change.

## css (17 100 -> 4 crates)
Measured: layers without cycles. `token`, `parser`, `util`, `limits` depend on nothing; `selector` and `matching` only
on them; the values (`calc`, `color`, `values/`, `properties`, `shorthand`, `declaration`, `media`,
`custom`, `context`, `device`, `hints`) do not depend on the cascade.

| New crate | Contents | Depends on | Lines |
|---|---|---|---|
| `sillar-css-syntax` | `token`, `parser`, `util`, `limits` | - | 1 000 |
| `sillar-selectors` | `selector`, `matching` | syntax, dom | 1 900 |
| `sillar-css-values` | values, properties, shorthands, declarations, media queries | syntax | 9 900 |
| `sillar-css` (facade) | `stylesheet`, `stylist`, `cascade`, `engine`, `shadow` | the three above | 4 300 |

Only one preliminary fix: `declaration.rs` calls `stylesheet::parse_declarations_only` (parsing of declaration
blocks for `style=""`); that function moves to `sillar-css-values` together with `declaration`. It is the cheapest cut: it can be done first, to test the procedure.

## Global order
1. **css** (no preliminary phase; validates the procedure of freezing, moving, re-exporting and releasing).
2. **js** base -> syntax -> compiler -> intl (done).
3. **engine** leaves (canvas, anim, editing), then svg and resources.
4. **browser**: mediaproc and renderer (security gain), then profile and host.
5. **webapi**: phase 0 in small changes; then phases 1 and 2. It is the longest one and the one that can break the most
   work in progress: it is scheduled when there are no open tasks in `sillar-webapi`.

Each step leaves the tree compiling, with a clean `cargo x comprobar`, a green `cargo x probar completo` and the nightly
suites not dropping below `pruebas/minimos.txt`. If a step forces a change in behavior, it is not a split
step: it stops and is handled separately.

## Pending: `sillar-cache-wire` without the IndexedDB engine
`tlv` (tag-length lists and their chunked stream) now lives in `sillar-store` (layer 0), which `sillar-idb` re-exports.
`sillar-cache-wire` still links `sillar-idb` only for that; depending on `sillar-store` instead is not done yet.
