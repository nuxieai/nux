<p align="center">
  <img src="./assets/nux.png" height="270" alt="Nuxie surfs upside down inside a rainbow wave rising from a phone.">
</p>

<div align="center">

# Nux

**The open-source engine that powers [Nuxie](https://nuxie.ai) Experiences.**

Native GPU rendering on **Metal**, **Vulkan**, and **WebGPU** · Compact bytecode · Our own safe scripting VM · Zero JIT, zero AOT

[Nuxie](https://nuxie.ai) · [Primer Guide](PRIMER.md) · [Docs](https://nuxie.ai/docs) · [Showcase](https://nuxie.ai/showcase) · [Discord](https://discord.gg/gjKzuEmdnJ) · [X](https://x.com/nuxieai)

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust 1.94+](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](Cargo.toml)
[![Lean 4 Modeled](https://img.shields.io/badge/state%20machine-Lean%204%20modeled-6e56cf.svg)](crates/nux-machine/lean/README.md)

</div>

---

**Nux** is the pure-Rust engine that powers [Nuxie](https://nuxie.ai) — rendering onboardings, paywalls, offers, surveys, and interactive in-app Experiences across iOS, Android, and the web without shipping a new app build.

Anyone can drop a web view into a mobile app and call it dynamic UI. We wanted something far better: screens that feel genuinely native at 120fps, load almost instantly, barely touch memory, and stay cleanly inside Apple's rules for remotely updated apps.

So we built Nux from the ground up:

- **Down to the metal.** Nux draws directly on the device's own graphics API — **Metal** on iOS and macOS, **Vulkan** on Android, and **WebGPU / WebGL2** on the web (with compiled pure HTML/CSS DOM output for lightweight web screens). No web view overhead, no frame drops, low memory impact, and fast startup.
- **Built for App Store rules from day one.** Apple places strict limits on remotely executed code — no JIT compilation and no downloaded AOT native binaries. Nux runs a compact, deterministic bytecode (`plan.bin`) inside a pure-Rust interpreter and executes custom interactive graphics inside our own memory-safe, panic-free scripting VM. **No JIT. No AOT.**
- **Compact and fast to load.** Compiled `.nux` bundles are dramatically smaller than JS runtimes or web bundles, with content-addressed assets and precompiled GPU shaders so devices never ship or invoke a shader compiler at runtime.
- **Open source, all the way down.** Nux drives everything you build in [Nuxie](https://nuxie.ai), so you can inspect every line of the engine running inside your app — and if you ever want to compile, test, sign, and run Experiences on your own without Nuxie, you can do that too.

---

## What's inside the engine

- **Native GPU rendering & rich visual craft** — CSS-aligned flexbox and grid layout (via our Taffy fork), custom font shaping with Skrifa, **WGSL shaders** compiled at build time into Metal / SPIR-V / WGSL / GLSL, **3D PBR glTF/GLB** scenes, in-place **Magic Move** transitions between screens, and our own memory-safe, panic-free **Luau scripting VM** (`nux-luau-vm`) for custom procedural graphics and animations.
- **Real native platform behavior** — Native OS text inputs (with the phone's own keyboard and autofill), VoiceOver and TalkBack accessibility, safe areas, Dynamic Type, `light-dark()` theming, `prefersReducedMotion`, plus built-in `nux/*` bindings for StoreKit 2, Play Billing, OS permissions, HealthKit / Health Connect, Sign in with Apple / Google, Passkeys, and native share/media pickers.
- **Fail-closed Ed25519 verification** — Every bundle is verified with strict cofactorless Ed25519 (`nux-bundle-verify`) over verbatim `manifest.json` bytes *before* JSON parsing, followed by in-memory SHA-256 and byte-length checks (no TOCTOU re-reads) and Zip Slip / decompression-bomb protection.
- **Formally modeled state machine** — The deterministic experience machine (`nux-machine`) forbids `unsafe` code, enforces panic-freedom lints, and ships with a **[Lean 4 formal model](crates/nux-machine/lean/README.md)** differentially tested against the Rust runtime.

---

## Primer: the language that drives Nux

To make an engine like Nux work cleanly — compact bytecode, strict App Store compliance, and effortless authoring — we built **Primer**, a small, token-efficient declarative language designed for agents (and easy for humans to read top to bottom).

Every `.pr` file describes what's on screen, what capabilities it requires (`needs`), and what a tap does. Its compiler communicates how to write the language — naming the exact line, the rule, and the fix on every refusal, with `nux explain`, `nux fix`, and `nux migrate` on tap — so an agent that has never seen Primer before can be productive with it from day one. Headless `.test.pr` files verify complete user journeys without a phone or simulator. Primer is inspired by [Exact](https://github.com/expo/exact)'s Contract lang, but designed for server-driven UIs.

**`main.pr`**

```primer
use Purchase, product, purchase from "nux/store"

theme
  surface = "light-dark(#FAF7F2, #0E1014)"
  ink = "light-dark(#1A1917, #F5F5F7)"
  accent = "#6E56CF"

routes nav
  offer "/"
  done "/done"

event client opened()

component App
  resource annual = product(ios="com.example.pro.annual", android="pro:annual")
  state declined = false
  mutation bought: Purchase  then landed

  on opened
    start

  action start
    nav = push(nav, path("offer"))

  action buy
    declined = false
    send bought = purchase(annual)

  action landed
    match bought
      case some(result)
        if result.status == "completed"
          nav = replace(nav, path("done"))
        else if result.status == "failed"
          declined = true
      case none

  action close
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == "offer"
        Offer(
          price=annual.price,
          busy=pending(bought),
          failed=declined or failed(bought),
          buy=buy,
          close=close
        )  presentation="sheet" swipe="close"
      if e.name == "done"
        Done(close=close)

component Offer
  props
    price: string
    busy: boolean
    failed: boolean
    buy: action
    close: action

  view
    column padding=24 gap=16 background-color="surface"
      text "Unlock everything" id="title" font-size=28 color="ink"
      text `Start your 7-day free trial, then ${price}/year.` id="subtitle" color="ink"
      button id="buy" disabled=busy press=buy background-color="accent" border-radius=14 padding=16
        text (busy ? "Starting trial..." : "Start free trial")
      if failed
        text "Purchase did not complete. Please try again." id="error"
      button id="close" press=close
        text "Not now"

component Done
  props
    close: action

  view
    column padding=24 gap=16 background-color="surface"
      text "Welcome to Pro!" id="done_title" font-size=28 color="ink"
      button id="finish" press=close
        text "Continue"
```

**`main.test.pr`**

```primer
test "starts trial and lands on done"
  given annual.price = "$59.99"
  event opened
  expect route offer
  expect text "subtitle" == "Start your 7-day free trial, then $59.99/year."
  tap "buy"
  purchase answers status="completed"
  expect route done
  tap "finish"
  expect ended

test "handles a failed purchase and lets the user retry"
  given annual.price = "$59.99"
  event opened
  tap "buy"
  purchase answers status="failed"
  expect has "error"
  tap "buy"
  expect missing "error"
  purchase answers status="completed"
  expect route done
```

Want to dive deeper into Primer syntax, libraries, tests, and compiler refusals? **[Read `PRIMER.md` →](PRIMER.md)**

---

## Using Nux with Nuxie

Nux is built for **[Nuxie](https://nuxie.ai)** — the platform for creating, testing, and shipping in-app Experiences without waiting on app releases.

When you use Nuxie, Nux runs inside your app via one of our lightweight SDKs while Nuxie handles authoring (visual Canvas and Primer code side by side, plus coding-agent MCP/CLI workflows), your Brand Kit, remote delivery, Server Experiences (multi-day waits, pushes, emails, cross-device state), Web ↔ App flows, A/B experiments, analytics, and billing.

The SDKs consume prebuilt C ABI binaries from this repository — **you never have to install or compile Rust** to drop Nuxie into your app.

| Platform | Repository | Stack |
| :--- | :--- | :--- |
| **iOS & macOS** | [nuxieai/nuxie-ios](https://github.com/nuxieai/nuxie-ios) | SwiftUI & UIKit · iOS 15+ · Metal · StoreKit 2 |
| **Android** | [nuxieai/nuxie-android](https://github.com/nuxieai/nuxie-android) | Jetpack Compose & Views · API 23+ · Vulkan · Play Billing |
| **React Native** | [nuxieai/nuxie-react-native](https://github.com/nuxieai/nuxie-react-native) | Bare React Native & Expo (Fabric / TurboModule) |
| **Flutter** | [nuxieai/nuxie-flutter](https://github.com/nuxieai/nuxie-flutter) | Inline `NuxView` widget & modal presenter (iOS + Android) |
| **Unity** | [nuxieai/nuxie-unity](https://github.com/nuxieai/nuxie-unity) | Unity 6 · IL2CPP iOS & Android · C# async API |
| **Unreal Engine** | [nuxieai/nuxie-ue](https://github.com/nuxieai/nuxie-ue) | UE 5.8 · Blueprint & C++ (`UNuxieSubsystem`) |
| **Godot** | [nuxieai/nuxie-godot](https://github.com/nuxieai/nuxie-godot) | Godot 4 · GDScript addon for iOS & Android |

---

## Running Nux on your own (`nux` CLI)

While Nux is built to power Nuxie, you can also use the `nux` CLI and SDKs standalone — authoring, testing, compiling, signing, and loading `.nux` bundles completely offline or from your own host.

Install the prebuilt `nux` binary (macOS & Linux, verifies `SHA256SUMS.txt` automatically):

```sh
curl -fsSL https://raw.githubusercontent.com/nuxieai/nux/main/install.sh | sh
```

Or build from source with Rust 1.94+:

```sh
cargo install --git https://github.com/nuxieai/nux nux-cli
```

Scaffold, check, test, and package an Experience locally:

```sh
# 1. Create a starter Experience (nux.toml, main.pr, main.test.pr)
nux init ./my-experience --bundle-id com.example.welcome

# 2. Type-check, validate assets/shaders, and run every .test.pr suite
nux check ./my-experience

# 3. Compile into a single deterministic .nux bundle archive
nux build ./my-experience ./welcome.nux --archive --version 1
```

### Signing & verifying bundles for self-hosted delivery

If you host `.nux` bundles on your own CDN or storage bucket, sign them with Ed25519 so your app verifies every byte before parsing JSON, running scripts, or registering native GPU shaders:

```sh
# Generate an Ed25519 signing keypair (writes 0600 PKCS#8 PEM, prints nuxpub1:... public key)
nux keygen ./signing.pem --key-id prod-2026

# Build and sign the .nux archive
nux build ./my-experience ./welcome.nux --archive --version 1 \
  --sign-key ./signing.pem --key-id prod-2026

# Verify offline (strict Ed25519 + SHA-256 + byte lengths on every file)
nux verify ./welcome.nux --public-key "prod-2026=nuxpub1:<your-public-key>"
```

For zero-downtime key rotation, co-sign an existing bundle with a second key using `nux sign ./welcome.nux --key ./next.pem --key-id prod-2027 --append`.

### CLI commands at a glance

Every command accepts `--json`, making it straightforward to drive `nux` from coding agents or CI scripts.

| Command | What it does |
| :--- | :--- |
| `nux init [dir]` | Scaffolds `nux.toml`, `main.pr`, and `main.test.pr` (pass `--nuxie` when targeting Nuxie) |
| `nux check <dir>` | Compiles all `.pr` files, validates assets/WGSL/GLB, and runs all `.test.pr` tests |
| `nux test <dir>` | Runs `.test.pr` stories and `take` blocks headlessly (`--filter <pattern>` supported) |
| `nux build <dir> <out>` | Compiles to format-38 `plan.bin` + content-addressed assets (`--archive`, `--web-dom`, `--sign-key`) |
| `nux fix <folder>` | Applies machine-applicable compiler fixes across an `[app]` folder (`--write` / `--diff`) |
| `nux migrate <id> <paths...>` | Runs versioned Primer codemods (`capabilities-v1`, etc.) across `.pr` files and Markdown (`--write`, `--verify`, `--markdown`) |
| `nux keygen <out.pem>` | Generates a fresh Ed25519 signing keypair and prints its `nuxpub1:...` public key |
| `nux sign <bundle>` | Signs or co-signs (`--append`) a `.nux` directory or archive |
| `nux verify <bundle>` | Runs strict fail-closed Ed25519 + SHA-256 + policy verification offline |
| `nux explain [topic]` | Prints docs, rules, and wrong→right examples for any Primer keyword, library, or refusal ID |
| `nux ask <file>` | Inspects `.wgsl`, `.luau`, `.glb`/`.gltf`, audio, or `.pr` files and evaluates layout/steps headlessly (`--eval`) |

---

## Workspace map

This repository is organized into focused Rust crates (edition 2024):

### Native graphics engine & scripting
- `crates/nux` — Public Rust runtime API
- `crates/nux-engine`, `crates/nux-kernels` — Scene graph, layout (Taffy), text shaping (Skrifa), animation, Magic Move, and motion tracks
- `crates/nux-renderer`, `crates/nux-render-api`, `crates/nux-ore-metal`, `crates/nux-model3d`, `crates/nux-video-host`, `crates/nux-image-codec` — Pure-Rust GPU renderer backends (Metal, Vulkan, WebGPU, WebGL2), PBR 3D glTF/GLB, video, and image decoding
- `crates/nux-luau-ast`, `crates/nux-luau-bytecode`, `crates/nux-luau-common`, `crates/nux-luau-compiler`, `crates/nux-luau-vm`, `crates/nux-scripting` — Pure-Rust Luau toolchain and memory-safe, panic-free scripting VM (interpreted, no JIT)
- `crates/nuxie-scene-compiler`, `crates/rive-compiler-svg`, `crates/scripted-resource-compiler` — Scene, SVG, and multi-target WGSL shader compilation (`RSTB` v4)

### Experience state machine & verification
- `crates/nux-machine` — Pure, panic-free deterministic experience state machine (`#![forbid(unsafe_code)]`) + [Lean 4 formal model](crates/nux-machine/lean/)
- `crates/nux-bundle-verify` — Strict cofactorless Ed25519 signing/verification and bounded `.nux` archive verifier
- `crates/nux-client-host`, `crates/nux-scene-driver`, `crates/nux-machine-session`, `crates/nux-wire`, `crates/nux-conversation` — Client host persistence, scene binding, and sync wire primitives
- `crates/nux-standalone-harness`, `crates/nux-cli` — Headless single-device test runner and the `nux` CLI binary

### Primer compiler & packaging
- `crates/primer-compile` — Lexer, parser, type/rule checker, built-in `nux/*` & `nuxie/*` library registry, and bytecode plan emitter
- `crates/primer-plan` — Compact binary plan format (`plan.bin`, format 38) and deterministic encoder/decoder
- `crates/primer-codemod` — Pure, idempotent static codemod engine (`nux fix` and `nux migrate`)
- `crates/primer-folder` — Multi-file folder compiler, `nux.toml` manifest & external library resolver, and `.nux` packager
- `crates/primer-web-dom` — Primer-to-Web DOM & CSS compiler (zero WebAssembly for pure-DOM screens)
- `crates/primer-map` — Lightweight editor source maps, spans, and keyable property metadata

### C ABI & SDK distribution
- `crates/nux-capi`, `crates/nux-machine-capi`, `crates/nux-apple-product-extension` — Stable C ABI static/dynamic libraries powering `nuxie-ios`, `nuxie-android`, and every wrapper SDK

---

## Building & contributing

Contributions, bug reports, and ideas are always welcome.

- **Build & test with Bazel** (Bazel `9.3.0`, Rust `1.94.1`):
  ```sh
  tools/bazel/install.sh
  tools/bazel/runtime.py build -p nux-cli
  tools/bazel/runtime.py test -p primer-compile
  tools/bazel/runtime.py test -p nux-capi --lib --test capi
  ```
- **Check the Lean 4 formal proofs** (with [elan](https://github.com/leanprover/elan) installed):
  ```sh
  cd crates/nux-machine/lean && lake build
  ```

For the full contributor guide — including C ABI packaging, Apple/Android distribution builds, Bazel target regeneration, cache configuration, and compatibility suites — see **[CONTRIBUTING.md](CONTRIBUTING.md)** and **[docs/README.md](docs/README.md)**.

---

## Community

- **Discord:** [Join the Nuxie Discord](https://discord.gg/gjKzuEmdnJ)
- **X:** [@nuxieai](https://x.com/nuxieai)
- **Docs:** [nuxie.ai/docs](https://nuxie.ai/docs)
- **Issues & feedback:** [GitHub Issues](https://github.com/nuxieai/nux/issues) or [support@nuxie.ai](mailto:support@nuxie.ai)
