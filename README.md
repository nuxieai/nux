# Nux Runtime

An independent, pure-Rust interactive graphics runtime compatible with the Rive
(`.riv`) file format. This project is not affiliated with or endorsed by Rive
Inc.

The workspace provides file import, artboard instancing, animation and state
machines, data binding, layout and text, scripting, renderer-neutral draw
commands, a public Rust API, and a C ABI for embedded SDK integrations.

## Workspace

- `nux`: public Rust API
- `nux-renderer`: default pure-Rust renderer with native and browser backends
- `nux-runtime`: artboard, animation, state-machine, and draw runtime
- `nux-binary`: `.riv` importer
- `nux-render-api`: renderer-neutral traits
- `nux-scripting`: optional pure-Rust Luau integration
- `nux-capi`: the sole static-library distribution root, exposing the portable
  C API plus narrow Apple Metal and headless Android Vulkan extensions
- `nux-project-data`: authoring/project conversion kept outside baseline
  runtime closures and composed only into product distribution roots
- `primer-compile`, `primer-plan`, `primer-folder`, `primer-web-dom`:
  open-core Primer experience language compiler, bytecode plan format, folder
  packager, and Web DOM emitter
- `nux-machine`, `nux-client-host`, `nux-scene-driver`, `nux-machine-session`,
  `nux-machine-capi`: deterministic experience state machine, client host,
  scene driver, and C ABI (plus the Lean 4 formal model and proofs in
  `crates/nux-machine/lean/`)
- `nux-bundle-verify`: strict cofactorless Ed25519 signing/verification and
  bounded `.nux` archive verifier
- `nux-standalone-harness`, `nux-cli`: standalone test runner and `nux` CLI
  for authoring, checking, testing, building, signing, and verifying Primer
  bundles completely offline without a cloud backend

## Primer & `nux` CLI

Install the `nux` CLI from prebuilt releases or build it directly from source:

```sh
# Prebuilt binary (verifies SHA256SUMS.txt):
curl -fsSL https://raw.githubusercontent.com/nuxieai/nux/main/install.sh | sh

# Or build from source with Rust 1.94+:
cargo install --git https://github.com/nuxieai/nux nux-cli
```

Author, verify, build, and sign standalone Primer bundles locally with zero
cloud account or network access:

```sh
nux init ./my-experience --bundle-id com.example.welcome
nux check ./my-experience --standalone
nux keygen ./signing.pem --key-id prod-2026
nux build ./my-experience ./welcome.nux --standalone --archive --version 1 \
  --sign-key ./signing.pem --key-id prod-2026
nux verify ./welcome.nux --public-key "prod-2026=<base64-pubkey>"
```

## Formal Model (Lean 4)

The formal specification and proofs for `nux-machine` live in
`crates/nux-machine/lean/`. With Lean 4 installed (matching
`crates/nux-machine/lean/lean-toolchain`), check the proofs via:

```sh
cd crates/nux-machine/lean && lake build
```

## Development

The compatibility oracle uses a separate checkout of the upstream C++ runtime,
at the commit the Makefile pins as `RIVE_RUNTIME_REF`. Tests read upstream
fixtures from it, so `tools/bazel/runtime.py test` refuses any other commit.
`make test` also builds the pinned C++ probe (`make cpp-probe`) and passes it
as `RIVE_CPP_PROBE`; a comparison test fails, never passes, without it:

```sh
tools/bazel/install.sh
export RIVE_RUNTIME_DIR=/path/to/rive-runtime
make fixtures
make test
make golden-compare
make scripted-golden-compare
make capi-smoke
```

Rust compilation uses Bazel 9.3.0 and `rules_rust` with Rust 1.94.1. Each crate,
build script, test, and executable is a direct Bazel target. The package frontend
keeps familiar selectors and stages complete artifacts under `target/` for the
existing native and browser consumers:

```sh
tools/bazel/runtime.py build -p nux-capi
tools/bazel/runtime.py test -p nux-capi --lib --test capi
tools/bazel/runtime.py run -p nux-codegen -- --help
```

`nux-runtime` has two unit test targets over the same crate, each under
Bazel's default time limit. `nux-runtime__oracle_test` runs the oracle
sweeps, tests over a corpus of scenes, which are marked
`#[ignore = "oracle: runs in nux-runtime__oracle_test"]`; it runs the
crate's ignored tests (`--ignored`). `nux-runtime__unit_test` runs every
other test and leaves the ignored ones out, as it always has. `--lib` and a
whole-package `test` run both targets, and a name filter
(`--lib -- some_test_name`) reaches a test in either. A run that asks for
ignored tests itself (`-- --ignored`, `-- --include-ignored`) runs only
`nux-runtime__unit_test`, which then has them all.

In `crates/nux-runtime/src`, an ignored test takes one of two forms:

- An oracle sweep: `#[ignore = "oracle: <what it sweeps>"]`. It runs in
  `nux-runtime__oracle_test`.
- Any other ignored test, whether disabled until a fix lands or run only on
  request (such as an upstream hidden sweep):
  `#[cfg_attr(not(nuxie_oracle_tests), ignore = "<why>")]`. It runs in
  neither target.

A plain `#[ignore]`, or one with another reason, would run in the oracle
target, so the unit test
`ignore_marks_test::every_ignored_unit_test_is_an_oracle_sweep_or_ignored_in_both_targets`
fails on it and names the form to use. It reads the files compiled into the
unit tests: `src`, and the files outside it that a `#[path]` there names.
Integration tests (`crates/nux-runtime/tests/*.rs`) are separate targets
that never run ignored tests, so a plain `#[ignore]` there is fine.
`tools/bazel/emit.py` describes the mechanism.

Rust builds and tests carry no debug info by default, so test binaries do not
each write a large `.dSYM` on macOS. Panic messages keep their file and line.
For backtraces with line numbers or source-level debugging, pass
`--config=debuginfo` to Bazel, or set `RUSTFLAGS=-Cdebuginfo=line-tables-only`
for `tools/bazel/runtime.py`.

With the installed Nuxie homelab client, compilation and tests use the shared
pool automatically. Artifact builds download products for the caller's OS;
Wasm products remain portable. `run` executes remotely only when that tool's
complete input/output contract is declared. Initially this covers
`nux-codegen` schema generation, `changed-callbacks`, and `fixture` commands.
Other tools build remotely, then run their downloaded executable in this
checkout with the original arguments and environment. This preserves external
corpus companions, positional directories, native devices, and local outputs
until those tools receive explicit remote contracts. No local compilation is
needed for these runs.

Without a configured pool (or when explicitly building locally), the runtime
shares Bazel action, dependency-download, and fetched repository caches with
other Nuxie Bazel workspaces under `~/.cache/nuxie/bazel`. Each Git worktree
retains its own Bazel output base and `target/` products. Set an absolute
`NUXIE_BAZEL_CACHE_DIR` when using the package or distribution frontends to
relocate reusable caches; leave the output base at its checkout-specific
default. Test the cache override with
`python3 -B -m unittest discover -s tools -p 'test_bazel_cache.py'`.

Cargo manifests remain the dependency and feature authority. Run
`python3 tools/bazel/generate.py` after changing them and use `--check` to verify
checked-in targets. `bazel/cargo` contains dependency-resolution stubs;
compilation always uses the original sources. Patched dependency defaults apply
through incoming edges, and their tests and examples stay outside the authored
workspace. Dependency changes require repinning `bazel/cargo/Cargo.Bazel.lock`;
`--reset-lock` seeds its Cargo input from the authored lockfile. Cargo also remains
available for formatting and the mandatory compatibility tests.

Video qualification and renderer replay compile their Rust products through the
same Bazel frontend. `tools/bazel/browser-tools.py` prepares checksum-pinned
wasm-bindgen 0.2.126 from Bazel into this checkout's `target/browser-tools`;
the tool archive reuses the shared download cache across worktrees.

The diagnostic `renderer-native-metal-platform-matrix` uses Bazel for its five
macOS/iOS configurations. It reports the four remaining tvOS/visionOS standard
library toolchains as unqualified and fails until
[UNIV-4184](https://universe.basis.dev/issue/UNIV-4184) is complete. The renderer
size-report entrypoint also needs its missing independently authored root
harness restored in [UNIV-4195](https://universe.basis.dev/issue/UNIV-4195).
Cargo builds the frozen historical WebGL2 source oracle and drives `cargo-fuzz`;
these specialist paths remain outside normal artifact builds.

The `audio-device`, native Metal replay, and `scriptnet` tool cuts resolve through
`bazel/native-tools-cargo` and `runtime_native_tools_crates`. Their optional
external features stay separate from the SDK shipping dependency pins. Repin
each changed registry independently with `CARGO_BAZEL_REPIN_ONLY` set to its
repository name.

`make golden-compare` compares deterministic render-call streams from the Rust
runtime and the upstream C++ reference. The C++ runtime is a development and CI
dependency only; it is not linked into or shipped with the Nuxie SDK.
The fixture bootstrap pins and verifies the small upstream test-asset set;
those `.riv` binaries are intentionally not stored in this repository.

Nuxie-specific experience, package, authentication, and SDK-session behavior
lives above this repository's shipped runtime. `nux-capi` is the sole static
library distribution root: its portable base composes generic scripting; the
Apple Metal and Android Vulkan extensions share portable image/asset hooks.
Apple owns Metal presentation, while Android returns owned headless Vulkan
frames for an SDK to blit. See [Apple C runtime distribution](docs/nux-capi-apple-release.md).
The iOS SDK consumes the published binary through a pure Swift package layer
and does not compile Rust.

## License

MIT. See [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
