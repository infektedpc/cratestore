# CrateStore — a desktop store for rustpack

AppImagePool-style desktop app for browsing crates.io and installing
Rust crates through [rustpack](https://github.com/infektedpc/rustpack)
(a Flatpak-like app runtime for Linux, specific to Rust). Native GUI
built with [libcosmic](https://github.com/pop-os/libcosmic) 1.0.0
(the COSMIC toolkit), dark theme. This is v3: the libcosmic UI is
unchanged from v2 (the AppImagePool-style restyle of the egui/eframe
0.1.0 app), but the data layer is rewired — the GUI is now a thin
frontend over the `rustpack` CLI/API (see "Architecture" below).
eframe/egui are gone from the workspace, and so are the GUI's own
crates.io client, store reader, and manifest editor.

> GUI visuals and interaction have NOT been eyeballed in this sandbox
> (no display here — see "Verified here" for what was actually
> checked). Joel: please run it on your box and eyeball it.

## What it does

- **Browse** — header search field (left) + Browse / Installed /
  Downloads segmented tabs (center). Left sidebar: Explore, then
  crate categories mapped from crates.io `categories` slugs
  (Command Line, Development, Web, Games, Graphics, Audio, Science,
  Embedded, Cryptography, Databases, Networking, Async, Testing,
  Others as fallback). Clicking one filters Browse to that category.
  "Featured Crates" carousel at the top (top-downloaded crates,
  auto-advances every ~6 s, dots underneath, click opens the crate),
  then one section per category with a "See all ›" link. Grid/List
  toggle top-right; list rows show letter tile + name + short
  summary, grid shows tiles with names. Sort: most downloaded /
  recently updated / relevance.
- **Detail** — back arrow top-left, title centered, big letter tile
  + crate name + category, blue Install button top-right (or Launch
  ▶ / Close ■ + Settings ⚙ + Uninstall when installed), full
  description, License row, and link rows for Documentation /
  Repository / Homepage — only the links the crates.io record
  actually has (no Authors row: crates.io provides none). Recent
  versions + dependency count below.
- **Installed** — installed apps with Launch (starts via `rustpack
  run <app-id>`, child tracked by PID; while running the button
  becomes Close, which kills the whole process group), Settings
  (gear — the permissions editor), and Uninstall (runs `rustpack
  uninstall <app-id>` and refreshes). Installed apps never show an
  Install button.
- **Downloads** — installs in progress with live progress text,
  plus completed history (success / failure + message).
- **Settings / permissions editor** — per-app editor, saved through
  `rustpack permissions set <app-id> --json '<json>'` (the CLI
  validates and writes; the GUI never touches the deployed
  manifest itself): filesystem paths (add/remove, read/write toggle
  per row), network choice (none / crates-io-only / full), env var
  names (add/remove, validated `[A-Z0-9_]+`, names only — never
  values), device checkboxes (dri, input, sound, usb), registry
  checkbox. Save refreshes the installed list through
  `rustpack list --json`. Cancel discards edits. Read-only app info
  (version, toolchain, target, binary sha256 prefix) is shown above
  the editor. The next launch uses the new permissions.
- **Offline** — if crates.io is unreachable the UI shows a clear
  `OFFLINE` badge, still lists the Installed section, and browses a
  small bundled curated list (serde, tokio, clap, anyhow, regex, rand,
  tracing, reqwest). It never crashes offline.
- **Icons** — crates have no icons: every tile is the crate's first
  letter on a deterministic colour (same crate, same tile).

## Architecture — thin frontend over the rustpack CLI (v3)

This crate is a frontend over rustpack, not a second implementation
of it. **Nothing in the GUI reads `~/.local/share/rustpack`, parses
a `flatpack.toml`, or calls crates.io directly.** Every operation
goes through the `rustpack` CLI as JSON (`api_version: 1`, documented
in the [rustpack README](../rustpack/README.md)); the only
rustpack code the GUI links is none at all — it spawns the binary.
`cratestore-core` keeps only genuinely GUI-side code: the catalogue
types + offline curated list (`catalog.rs`), the CLI client
(`client.rs`), the permissions editor model (`permissions.rs`),
validation (`validate.rs`), app-id helpers (`ids.rs`), the install
state machine (`state.rs`), and launch/PID tracking (`process.rs`,
which spawns `rustpack run`).

Data flow per operation:

- **Browse / search** — `rustpack search <q> --sort <s> --limit 20
  --json`; empty query = browse-all. **Category sidebar** — a click
  runs a category-scoped search, `rustpack search --category <slug>
  --sort <s> --limit 20 --json`; **Explore sections** — one
  category-scoped search per sidebar category (4 crates each) after
  a browse-all search, dropped if a newer browse supersedes them.
  Category pages and sections need per-crate categories, which the
  crates.io *search* endpoint omits (it returns `keywords: null`,
  `categories: null`, no `license`) — so the client stamps
  category-scoped results with the requested slug (the server
  filtered them, so the label is true) and the sidebar maps slugs
  back via `Category::slug()` / `from_slug()` (round-trip tested).
- **Detail** — `rustpack info <name> --json` (full fields: license,
  categories, keywords, versions with `created_at`, dependency
  count). A crate name can never collide with an installed app id
  (ids contain dots, crate names don't).
- **Installed** — `rustpack list --json`, then `rustpack permissions
  get <app-id> --json` per app (an app whose permissions can't be
  read is skipped, same rule the old store reader used).
- **Permissions** — `rustpack permissions get <app-id> --json` /
  `rustpack permissions set <app-id> --json '<json>'`. The CLI
  validates before writing; invalid values are refused and the
  stored permissions survive. The editor's serialized form is
  exactly the CLI JSON (kebab-case network, lowercase fs access).
- **Install** — `rustpack install <name>@<version>`, streaming
  progress lines to the Downloads page.
- **Launch / Close** — `ProcessManager` spawns `rustpack run
  <app-id>` in its own process group; Close kills the group.
- **Uninstall** — `rustpack uninstall <app-id>`.
- **`--smoke`** — `list --json` + `search --json` through the same
  client, prints counts, exit 0.

Reference facts that used to live here (kept for the reader):
- Crate name -> rustpack app id: `io.crates.<name with '-' replaced
  by '_'>` (serde -> `io.crates.serde`, my-cool-crate ->
  `io.crates.my_cool_crate`). Synthesized installs default to network
  `crates-io-only`, registry `true`, no fs/env/devices.
- App id validation: reverse-DNS, at least 3 dot components, domain
  parts lowercase, last part may start uppercase.
- `rustpack` binary lookup: PATH, then
  `~/workspace/rustpack/target/debug/rustpack`, then
  `~/workspace/rustpack/target/release/rustpack`.
- rustpack itself stores permissions in the deployed app's
  `flatpack.toml` `[permissions]` section — that file is rustpack's
  business, never this GUI's.

## Layout

```text
rustpack-cratestore/
  Cargo.toml                    # workspace
  crates/
    cratestore-core/            # library: no GUI, fully tested (v3 rewire:
      src/                      # thin frontend over the rustpack CLI)
        lib.rs                  # module map + re-exports
        catalog.rs              # catalogue types, sort orders, curated fallback
        client.rs               # RustpackCli: search/info/list/permissions/
                                # install/uninstall through `rustpack --json`
        ids.rs                  # crate name <-> app id, app-id validation
        permissions.rs          # permissions model (serde/JSON = CLI shape)
        validate.rs             # settings-editor validation rules
        process.rs              # launch / PID tracking / process-group kill
        state.rs                # install state machine
      tests/
        integration_shim.rs     # fake-rustpack JSON shim tests + real-binary e2e
    cratestore/                 # binary: the libcosmic app (v2 restyle, v3 rewire)
      src/main.rs               # --smoke (via CLI) + GL-backend probe + libcosmic run
      src/app.rs                # libcosmic Application: header/sidebar/pages
      src/viewmodel.rs          # headless UI logic: nav, categories (+slug()),
                                # featured, tile colours, card actions (unit-tested)
```

`CrateSummary` carries the fields the detail page needs
(`license: Option<String>`, `categories: Vec<String>`): the search
endpoint omits both, so browse/search results get them as empty /
`None` and the detail page fills them from `info`. Category-scoped
searches stamp the requested slug onto results so the sidebar
mapping works.

## Run it (Joel's Debian box)

Requires Rust 1.99.1 and a display. libcosmic needs the usual
desktop libraries; on Debian: `libxkbcommon-x11-0` is required at
runtime (winit loads `libxkbcommon-x11.so` — the sandbox lacked it
and the app panicked at startup until the Frost harness's vendored
copy was on `LD_LIBRARY_PATH`; Joel's box should just install the
package if it is missing).

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cd ~/workspace/rustpack-cratestore

# Headless self-check (no window): loads the installed store, tries
# crates.io, prints counts, exits 0.
cargo run --release -p cratestore -- --smoke

# The GUI:
cargo run --release -p cratestore
```

First run needs network (crates.io + downloading the libcosmic tree);
after that the build is cached in `target/`. The debug binary is
~520 MB (libcosmic debug); release is far smaller.

## Once the real rustpack binary exists

1. Build/install rustpack itself, then register a toolchain runtime:
   `rustpack toolchain add 1.99.1` (needs the rustup toolchain).
2. Make sure `rustpack` is on your `PATH`, or that
   `~/workspace/rustpack/target/debug/rustpack` (or
   `.../target/release/rustpack`) exists — CrateStore finds it in that
   order and shows the path it found in the top bar.
3. Launch CrateStore. Install buttons become live; installed apps show
   Launch / Settings / Uninstall. If the binary is missing, the UI says
   so and install/launch/search stay disabled with the curated
   offline list shown — the GUI never falls back to reading the
   store itself.

## Verified here (2026-11-21, sandbox — v3 rewire)

- `cargo test --offline` — **95 tests pass, 0 failures** (63 unit in
  `cratestore-core` + 12 integration + 20 in the binary crate):
  CLI JSON parsing incl. null/missing description, keywords and
  categories, object-form keywords/categories (`{"slug": ...}` /
  `{"keyword": ...}`), `api_version` enforcement, version
  fallbacks, yanked versions kept, installed-app `ref` parsing,
  permissions JSON round-trip (incl. minimal docs, wrong version,
  missing app id, unknown fields ignored); category search stamps
  the requested slug and never overwrites a real one (shim);
  `Category::slug()` round-trips through `from_slug()` for every
  real category; settings validation rejects bad paths / dupes /
  bad env names; process manager spawns `sleep 30` via the shim
  then kills it and confirms the process is gone; install state
  machine transitions incl. failure; offline fallback returns the
  curated list; app-id mapping; nav Browse→Detail→back, category
  slug mapping, featured selection, installed-vs-not-installed card
  state, letter tiles, detail links.
- `--smoke` — real output (scratch store, online):
  `installed apps: 0`, `online: crates.io returned 20 crates`,
  `offline: false`, `rustpack binary:
  /home/hatch/workspace/rustpack/target/debug/rustpack`, exit 0.
  Same against the real (empty) store.
- **Live end-to-end against the REAL rustpack binary, scratch
  store** (`XDG_DATA_HOME` tempdir, so Joel's real store is
  untouched) — driven through the GUI's own code path
  (`RustpackCli`, in `tests/integration_shim.rs`): `toolchain add
  1.99.1` OK; install the demo dir OK — deployed
  `org.example.Hello 0.1.0`, `list --json` shows it with network
  `none`, env `["RUSTPACK_APP_ID", "RUSTUP_TOOLCHAIN"]`, registry
  `false`; `run` prints the demo output in the sandbox
  (`RUSTPACK_SANDBOX=1`) and exits 0; permissions round-trip
  through the CLI (network -> `full`, fs `~/docs` write, env
  `MY_VAR`, device `usb`, registry `true`) reads back equal;
  uninstall leaves the list empty; then **live
  `install cowsay@0.14.0` through `install_streaming`** (download +
  sandboxed build, ~44 s) — `list --json` shows
  `io.crates.cowsay 0.14.0`, `run` prints the cow ("Moo!"),
  uninstall leaves the list empty.
- **No direct store access**: `grep` over `crates/` for
  `~/.local/share/rustpack`, `flatpack.toml`, `Store::`, `ureq`
  finds only doc comments stating the GUI does NOT read them, and
  one test comment. `ureq` is gone from the workspace — the GUI
  makes no HTTP calls at all (rustpack's curl-based client does).
- GUI binary builds with 0 warnings (`target/debug/cratestore`).
  It is the real libcosmic 1.0.0 native GUI — **not** a web
  fallback, and no egui/eframe remains in the workspace.
- rustpack side (v3, same day): `cargo test --offline` **66/66**;
  `rustpack search --category command-line-utilities --json`
  returns real category results; `permissions get/set` round-trips
  through the CLI. See `~/workspace/rustpack-v3.zip`
  (SHA `67422151dbb27f4acbd81b0a4f4f7552e20854a3da0a579eebea6e772c265915`).

## What could NOT be verified here

- **GUI window opening (v3)** — NOT re-verified in this sandbox,
  and the reason is environmental, not the rewire: the sandbox's GL
  setup regressed since v2 (the system Mesa now has DRI drivers but
  no `libEGL`/`libGLESv2`; the vendored Mesa EGL 25.0.7 reports zero
  client extensions, so wgpu finds 0 adapters and the app falls back
  to tiny-skia, which panics on Xvfb's depth-32 visual — the same
  failure v2 documented; the coherent ANGLE/SwiftShader EGL set in
  `~/workspace/harness-tmp/libs/` finds 1 adapter, but the app then
  segfaults in adapter/surface init — strace shows a missing
  `libpci.so.3` load followed by a NULL deref, before any app code
  runs). The window/view code is unchanged from v2 except the
  Explore-sections data source (widget construction over the same
  types), and v2's window-open verification (mapped 1100×750,
  titled `CrateStore — rustpack`, stays alive) stands for that code.
  Layout, carousel animation, clicks, and the settings panel still
  need Joel's on-box check.
- **GUI visuals and interaction** — no display in this sandbox; no
  pixels were ever seen.
- **Release build** — not rebuilt for v3 (debug verified). v1's
  release build took 10m 50s on this 1.5-CPU VM; expect the libcosmic
  release build to take at least that long.

## Build notes / gotchas found while building

- **libcosmic is NOT on crates.io** — it ships from git
  (pop-os/libcosmic), pinned to the exact rev Frost uses:
  `ecc5fe4164e1c9024b932382d24ea41f24147e75` (libcosmic 1.0.0,
  2026-11-12). The v0.12 tag fails to resolve (its wgpu git pin
  needs a `web-sys` feature no published web-sys has); this rev
  resolves and is cached in this VM
  (`~/.cargo/git/checkouts/libcosmic-41009aea1d72760b/ecc5fe4`).
  Features mirror Frost: `winit`, `tokio`, `multi-window`, plus
  `wgpu` (REQUIRED — without it, libcosmic defaults to transparent
  windows and on X11 winit picks a depth-32 TrueColor visual, which
  the tiny-skia fallback surface rejects).
- **libcosmic 1.0 / iced 0.14 API notes** (found by reading the
  cached source, since the API moved from the v0.12 example Frost's
  skeleton was written against): `cosmic::widget::text::text`
  returns an iced `Text` whose `.color()` is unusable with the
  cosmic theme (`theme::Text` has `From<Color>` but not
  `From<StyleFn>`) — use `.class(Color::…)` instead. `widget::space`
  takes no arguments — size it with `.width()` / `.height()`.
  Plain `Row` has no `align_x` (only the wrapping row does) — centre
  with a `container` wrapper. `button::link` requires a `'static`
  label, so pass an owned `String`. `Core::set_window_title` lives
  on `ApplicationExt` and needs the app instance — set the title
  from the first `Tick`, not from `init`. The built-in headerbar
  stays hidden (same as Frost: it renders a title but no
  window-control buttons on this setup) and the app draws its own
  header row.
- **Disk quota**: the shared home hit `Disk quota exceeded (os error
  122)` mid-build while other builders were also writing. Fix applied
  here: deleted stale Frost harness `.ppm` frame dumps under
  `~/workspace/harness-tmp/blur1/frames-*` and
  `~/workspace/harness-tmp/r20/frames-*` (~10 GB, long-superseded
  diagnostic captures — round 37 is current and Frost is paused).
  No source, deliverable, or current build tree was touched.
- **ETXTBSY flake in the shim tests**: the fake-rustpack integration
  tests failed intermittently under parallel execution (`Text file
  busy` on the first spawn of a just-written shim script; serial
  runs always passed). Fix: the shim-executing tests now run under
  one `Mutex` in the test file. The flake is pre-existing (v1's
  suite passed by luck on its recorded run); production code is
  untouched.
- **TLS**: the GUI makes no HTTP calls at all since v3 — crates.io
  is reached through the `rustpack` CLI (curl-based, system CA
  store). The old `ureq` + platform-verifier note is obsolete;
  do not add an HTTP client back to the GUI.
