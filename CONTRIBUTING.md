# Contributing to Nux

Thanks for your interest in contributing to Nux! This guide covers the local toolchain, building and testing crates, running the Lean 4 formal model, and working with the C ABI and renderer contracts.

For deeper architecture notes, porting guides, and validation contracts, see **[docs/README.md](docs/README.md)**.

---

## Toolchain

This repository builds Rust (edition 2024) with **Bazel 9.3.0**, `rules_rust`, and a pinned **Rust 1.94.1** toolchain (see `.bazelversion` and `MODULE.bazel`).

- Every workspace crate, build script, test, and binary is a direct Bazel target.
- `Cargo.toml` manifests are the source of truth for dependencies and features; `tools/bazel/generate.py` syncs Bazel targets from Cargo.
- `cargo` also works directly for formatting (`cargo fmt`), quick checks, and installing `nux-cli` from source.

Install the pinned Bazel launcher:

```sh
tools/bazel/install.sh
```

---

## Common build & test commands

`tools/bazel/runtime.py` provides a familiar Cargo-style package and feature interface over Bazel and stages built artifacts under `target/`:

```sh
# Build the `nux` CLI
tools/bazel/runtime.py build -p nux-cli

# Test the Primer compiler and standalone CLI
tools/bazel/runtime.py test -p primer-compile
tools/bazel/runtime.py test -p primer-folder
tools/bazel/runtime.py test -p primer-web-dom
tools/bazel/runtime.py test -p nux-cli

# Test the state machine and Ed25519 bundle verifier
tools/bazel/runtime.py test -p nux-machine
tools/bazel/runtime.py test -p nux-bundle-verify

# Build and test the C ABI distribution root
tools/bazel/runtime.py build -p nux-capi
tools/bazel/runtime.py test -p nux-capi --lib --test capi
```

### Debug info & backtraces

Rust builds and tests omit debug info by default to avoid writing large `.dSYM` bundles on macOS (panic messages still include file and line numbers). For full backtraces or source-level debugging:

```sh
RUSTFLAGS=-Cdebuginfo=line-tables-only tools/bazel/runtime.py test -p primer-compile
```

Or pass `--config=debuginfo` when invoking Bazel directly.

### Bazel cache configuration

By default, local builds share Bazel action, download, and repository caches under `~/.cache/nuxie/bazel` while keeping per-worktree output bases and `target/` directories isolated. Set an absolute `NUXIE_BAZEL_CACHE_DIR` to relocate reusable caches.

Test cache overrides with:

```sh
python3 -B -m unittest discover -s tools -p 'test_bazel_cache.py'
```

---

## Updating Cargo dependencies & Bazel targets

`Cargo.toml` files remain the authority for workspace dependencies and features. Whenever you add a crate, binary, test, or dependency:

1. Update the relevant `Cargo.toml` (and `Cargo.lock`).
2. Regenerate checked-in Bazel targets:
   ```sh
   python3 tools/bazel/generate.py
   python3 tools/bazel/generate.py --check
   ```
3. If dependencies changed, repin `bazel/cargo/Cargo.Bazel.lock` (`--reset-lock` seeds its input from `Cargo.lock`).
4. Optional native-tool crates (`audio-device`, native Metal replay, `scriptnet`) resolve separately through `bazel/native-tools-cargo` so their dependencies never enter SDK shipping closures. Repin only the changed registry using `CARGO_BAZEL_REPIN_ONLY`.

---

## Panic-freedom & safety discipline

Core runtime, compiler, verification, and state-machine crates maintain strict safety and panic-freedom rules:

- `#![forbid(unsafe_code)]` on pure-Rust crates (`primer-compile`, `primer-plan`, `primer-folder`, `primer-web-dom`, `nux-machine`, `nux-bundle-verify`, `nux-cli`, and others).
- Workspace Clippy lints (`unwrap_used`, `expect_used`, `indexing_slicing`, `panic`, `unreachable`, `arithmetic_side_effects`, `unwrap_in_result`) are denied on clean crates and enforced via `make lint-gate`.
- Customer-facing FFI boundaries (`nux-capi`, `nux-machine-capi`) contain panics at the C boundary rather than aborting the host app.

---

## Formal model (Lean 4)

The formal specification and proofs for `nux-machine` live in `crates/nux-machine/lean/`.

With [elan](https://github.com/leanprover/elan) installed (matching `crates/nux-machine/lean/lean-toolchain`), verify the proofs with:

```sh
cd crates/nux-machine/lean && lake build
```

See [crates/nux-machine/lean/README.md](crates/nux-machine/lean/README.md) for differential testing against the Rust state machine.

---

## C ABI & platform distributions

`nux-capi` is the distribution root consumed by Nuxie's native and cross-platform SDKs:

- **Apple (iOS & macOS):** Composed through `nux-apple-product-extension` into `Nux.xcframework.zip` and `Nux-iOS.xcframework.zip` exposing the `NuxC` Clang module with Metal presentation. See [docs/nux-capi-apple-release.md](docs/nux-capi-apple-release.md).
- **Android:** Packaged directly from `nux-capi` into `NuxAndroid.zip` (`arm64-v8a` + `x86_64`, API 23+, headless Vulkan frames). See [docs/nux-capi-android-release.md](docs/nux-capi-android-release.md).
- **Browser (WASM):** Explicit WebGPU and WebGL2 `wasm32-unknown-unknown` builds, prepared with checksum-pinned `wasm-bindgen` via `tools/bazel/browser-tools.py`. See [docs/browser-renderer-wasm-packaging.md](docs/browser-renderer-wasm-packaging.md).

---

## Upstream renderer parity & oracle suites

Renderer differential and parity suites compare deterministic render outputs against the pinned upstream reference commit (`RIVE_RUNTIME_REF` in `Makefile`). The upstream C++ runtime is strictly a development and CI oracle — it is never linked into or shipped with Nux or any Nuxie SDK.

```sh
export RIVE_RUNTIME_DIR=/path/to/rive-runtime
make fixtures
make capi-smoke
```

See [docs/PARITY_WORKFLOW.md](docs/PARITY_WORKFLOW.md), [docs/renderer-parity-workflow.md](docs/renderer-parity-workflow.md), and [docs/METAL_RENDERER_VALIDATION.md](docs/METAL_RENDERER_VALIDATION.md) for full oracle workflows.

---

## Submitting a pull request

1. Keep pull requests focused on a single concern.
2. Run formatting (`make fmt-check`) and scoped tests for every crate you touch.
3. Use [Conventional Commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `docs:`, `refactor:`, `test:`).
4. Include the exact test commands and results in your PR description.
