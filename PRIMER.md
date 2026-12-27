<p align="center">
  <img src="./assets/primer.png" height="270" alt="Nuxie twists into an upside-down blue wireframe version of himself, joined by rainbow strands.">
</p>

<div align="center">

# Primer

**The small, declarative language that compiles to [Nux](README.md).**

Designed for agents, readable by humans — token-efficient, self-teaching at compile time, and compiled into compact bytecode that runs cleanly inside mobile apps with zero JIT and zero AOT.

[Back to Nux README](README.md) · [Primer on nuxie.ai](https://nuxie.ai/product/primer) · [Live Showcase](https://nuxie.ai/showcase) · [Docs](https://nuxie.ai/docs)

</div>

---

## Why Primer?

An **Experience** — an onboarding flow, a paywall, a timed offer, a survey, a web-to-app funnel — isn't a whole app. Primer is the tool we built to author Experiences cleanly for the [Nux](README.md) engine:

- **Designed for agents, from day one.** Primer is compact and token-efficient — no braces, semicolons, or boilerplate. Its compiler actively communicates how to write the language: every refusal names the exact line, the rule, and the fix, and `nux explain` prints worked examples on demand, so an agent that has never seen Primer before can be productive immediately.
- **Built for App Store execution rules.** Primer compiles to Nux's compact, deterministic bytecode (`plan.bin`), executed by a pure-Rust interpreter and our safe scripting VM — **no JIT and no downloaded AOT native code**.
- **Readable top to bottom.** Two-space indentation and plain words. Every line is either something on screen or something a tap does.
- **Every story has a headless test.** Write user journeys in `.test.pr` files and run `nux test` with no phone, no simulator, and no flaky UI test runner.
- **One program, client + server.** When running in [Nuxie](https://nuxie.ai), the exact same `.pr` program splits cleanly into an on-device **Client Experience** and a durable **Server Experience** that handles multi-day waits, pushes, emails, and cross-device sync while the user is away. In standalone mode, it compiles purely into a local `.nux` bundle.

---

## Anatomy of an Experience

An Experience is a folder of `.pr` files rooted at `main.pr`, with optional tests beside it in `main.test.pr` and an optional `nux.toml` manifest. Primer is inspired by [Exact](https://github.com/expo/exact)'s Contract lang, but designed for server-driven UIs.

```text
my-experience/
├── nux.toml        # Optional: bundle ID, platform mode, external libraries, signing config
├── main.pr         # Root component, routes, entry events, state, actions, and views
├── main.test.pr    # Headless tests telling every user story
└── shaders/        # Optional: WGSL shaders, images, fonts, or 3D GLB assets
```

Let's walk through a real, standalone Experience line by line.

### 1. Imports, theme tokens, and routes

```primer
use Purchase, product, purchase, restore from "nux/store"
use open_link from "nux/app"

theme
  paper = "light-dark(#F6F4EF, #101216)"
  card = "light-dark(#FFFFFF, #181B22)"
  ink = "light-dark(#1A1917, #F5F5F7)"
  muted = "light-dark(#6B655D, #9CA3AF)"
  accent = "#6E56CF"

style PlanCard
  padding=16 border-radius=16 background-color="card" border-width=1 border-color="muted"
  :checked
    border-color="accent" border-width=2

style PrimaryButton
  width="100%" height=54 border-radius=16 background-color="accent" align-items="center" justify-content="center"
  :active
    opacity=0.82

routes nav
  paywall "/"
  done "/done"

event client upgrade_tapped()
```

- **`use ... from "nux/store"`** imports built-in engine libraries (always available offline).
- **`theme`** defines named color tokens — including automatic `light-dark(light, dark)` pairs that follow the device's appearance.
- **`style`** defines reusable visual styles (applied with `class=...`) with interactive states like `:active`, `:checked`, and `:disabled`.
- **`routes nav`** declares the navigation router and every screen the Experience can show.
- **`event client upgrade_tapped()`** declares the event from your app that starts the Experience.

### 2. Root component: state, resources, actions, and stack

In Primer, **only the root component** talks to the outside world (`resource`, `send`, `nav = ...`, `exit`). Child components stay pure: they receive values and `action` props, render views, and report taps back up.

```primer
component UpgradeFlow
  resource annual = product(ios="com.example.pro.annual", android="pro:annual")
  resource monthly = product(ios="com.example.pro.monthly", android="pro:monthly")

  state selected: enum<"annual", "monthly"> = "annual"
  state notice = ""

  mutation payment: Purchase  then on_payment
  derive chosen = selected == "annual" ? annual : monthly
  derive busy = pending(payment)

  on upgrade_tapped
    start

  action start
    nav = push(nav, path("paywall"))

  action pick(plan: enum<"annual", "monthly">)
    selected = plan
    notice = ""

  action buy
    if not busy
      notice = ""
      send payment = purchase(chosen)

  action on_payment
    match payment
      case some(result)
        if result.status == "completed"
          nav = replace(nav, path("done"))
        else if result.status == "failed"
          notice = "Purchase did not complete. Please try again."
        else if result.status == "pending"
          notice = "Awaiting store approval."
      case none
        notice = "Store unavailable. Please try again."

  action recover
    if not busy
      notice = ""
      send payment = restore()

  action terms
    open_link("https://example.com/terms")

  action close
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(
          selected=selected,
          annual_price=annual.price,
          monthly_price=monthly.price,
          busy=busy,
          notice=notice,
          pick=pick,
          buy=buy,
          recover=recover,
          terms=terms,
          close=close
        )  presentation="sheet" swipe="close"
      if e.name == "done"
        Done(close=close)
```

A few details that make Primer straightforward once you see them:

- **Actions never block.** When `buy` runs `send payment = purchase(chosen)`, `pending(payment)` turns `true` immediately, and `on_payment` runs automatically when the store answers.
- **No `null` surprises.** Values that may be absent use `option<T>` (`some(v)` or `none`), and the compiler requires an explicit `match` before you read inside them.
- **Native presentations out of the box.** Each stack row sets `presentation="sheet"`, `"push"`, `"cover"`, `"fade"`, `"custom"` (for Magic Move), or `"none"` — plus `detent=` and `swipe="close"` so swiping down triggers the exact same action as tapping `"close"`.

### 3. Presentational views

```primer
component Paywall
  props
    selected: enum<"annual", "monthly">
    annual_price: string
    monthly_price: string
    busy: boolean
    notice: string
    pick: action(enum<"annual", "monthly">)
    buy: action
    recover: action
    terms: action
    close: action

  view
    column id="paywall" width="100%" height="100%" padding=24 gap=16 background-color="paper"
      text "Go Pro" id="title" font-size=30 font-weight=600 color="ink"
      row role="radiogroup" label="Plan" gap=12 width="100%"
        button id="pick_annual" class=PlanCard role="radio" checked=(selected == "annual") press=pick("annual")
          column gap=4
            text "Annual" color="ink" font-weight=600
            text annual_price id="annual_price" color="muted"
        button id="pick_monthly" class=PlanCard role="radio" checked=(selected == "monthly") press=pick("monthly")
          column gap=4
            text "Monthly" color="ink" font-weight=600
            text monthly_price id="monthly_price" color="muted"
      if notice != ""
        text notice id="notice" color="ink"
      button id="buy" class=PrimaryButton disabled=busy press=buy
        text (busy ? "Connecting..." : "Continue")
      row gap=16 justify-content="center" width="100%"
        button id="restore" press=recover
          text "Restore" color="muted"
        button id="terms" press=terms
          text "Terms" color="muted"
        button id="close" press=close
          text "Not now" color="muted"

component Done
  props
    close: action

  view
    column id="done" width="100%" height="100%" padding=24 gap=16 background-color="paper" justify-content="center"
      text "You're all set!" id="done_title" font-size=28 font-weight=600 color="ink"
      button id="finish" class=PrimaryButton press=close
        text "Start exploring"
```

---

## Every story has a test

Write tests beside `main.pr` in `main.test.pr`. Tests tap buttons, type into inputs, simulate store replies, move the clock forward, toggle offline/online, and assert exactly what the user sees.

```primer
test "switches to monthly and completes purchase"
  given annual.id = "com.example.pro.annual"
  given annual.price = "$59.99"
  given monthly.id = "com.example.pro.monthly"
  given monthly.price = "$7.99"
  event upgrade_tapped
  expect route paywall
  expect text "annual_price" == "$59.99"
  tap "pick_monthly"
  tap "buy"
  expect called purchase product.id="com.example.pro.monthly"
  purchase answers status="completed"
  expect route done
  tap "finish"
  expect ended

test "shows a helpful message when a purchase fails, then recovers on retry"
  given annual.id = "com.example.pro.annual"
  given annual.price = "$59.99"
  given monthly.id = "com.example.pro.monthly"
  given monthly.price = "$7.99"
  event upgrade_tapped
  tap "buy"
  purchase answers status="failed"
  expect route paywall
  expect text "notice" == "Purchase did not complete. Please try again."
  tap "buy"
  expect missing "notice"
  purchase answers status="completed"
  expect route done
```

Run them anywhere — your laptop, CI, or inside a coding agent loop — with zero phone or simulator:

```sh
nux test ./my-experience
```

```text
ok    test "switches to monthly and completes purchase"
ok    test "shows a helpful message when a purchase fails, then recovers on retry"

2 files read; the program compiles, and its 2 tests pass.
```

---

## Compiler refusals that teach their fix

When something is wrong, Primer doesn't dump a cryptic stack trace. Every refusal names the exact line, the refusal ID, the rule, and the fix.

For instance, if you try to read `payment.status` inside `if payment != none` without unpacking the `option<Purchase>` via `match`:

```text
main.pr:42:10 optional.unguarded
  42 |       if payment.status == "completed"
     |          ^^^^^^^
  this may be `none`: take it apart with `match` before reading `.status`
  fix: Write `match payment { case some(payment) => payment.status, case none => … }`, with the value to use when it is `none`.

optional.unguarded: An `option<T>` may be `none`, so it stands where a `T` is needed only through a `match`: `case some(x)` reads the value.

1 refusal. Read and checked; the plan is written once this is fixed.
`nux explain optional.unguarded` shows a program refused with that id and the same program corrected.
```

Whenever you want to look up *any* keyword, library, or refusal ID, ask the CLI directly:

```sh
nux explain optional.unguarded
nux explain presentation
nux explain "nux/store"
nux explain             # lists every keyword, refusal ID, and warning ID
```

---

## Libraries: built-in (`nux/*`) vs. Nuxie (`nuxie/*`)

Primer splits its built-in libraries cleanly between engine primitives (`nux/*`) and Nuxie platform capabilities (`nuxie/*`).

### Built-in engine libraries (`nux/*`) — always available offline

| Library | What it gives you |
| :--- | :--- |
| `nux/app` | `app` (`app.open` presence fact), `device` (`onLine`, `prefersReducedMotion`, `platform`, `supportsHaptics`), app lifecycle events, `navigate`, `open_link`, and native OS permissions (notifications, tracking, camera, mic, photos, location, contacts) |
| `nux/store` | `product`, `purchase`, `restore`, `requestReview`, `manageSubscriptions`, `redeemOfferCode` (backed by StoreKit 2 on iOS, Play Billing on Android, or your own custom delegate) |
| `nux/graphics` | `shader` (WGSL), `shader-effect`, `shader-paint`, `canvas` (Luau), `model3d`, and `scene3d` |
| `nux/text` | `text-motion` and `text-range` for per-word / per-letter kinetic typography |
| `nux/health` | `healthAvailability` and `requestHealthAccess` (HealthKit & Health Connect) |
| `nux/auth` | `signInWithApple`, `signInWithGoogle`, `authenticatePasskey`, `authenticateWeb`, and biometrics |
| `nux/system` | Native `share` sheet, `pickMedia`, and `pickContact` |
| `nux/recording` | Authoring/preview device frames, camera rigs, and export controls (never shipped to devices) |

### Nuxie libraries (`nuxie/*`)

When building Experiences for [Nuxie](https://nuxie.ai), `nuxie/*` libraries connect your Primer code to customer state, experiments, messaging, and generated media:

| Library | What it gives you |
| :--- | :--- |
| `nuxie/person` | `customer()`, `access("pro")`, `last_seen`, `away`, `count(...)`, `sum(...)`, `last(...)`, `track(...)`, `update_customer(...)`, `unset_customer(...)` |
| `nuxie/experiments` | `assigned("headline")` and `exposed("headline")` for A/B tests and holdouts |
| `nuxie/segments` | `in_segment("vip")` for live audience targeting |
| `nuxie/responses` | `submit(answers)` and `response()` with shared client + server validation rules (`required`, `min=`, `max=`, `format="email"`) |
| `nuxie/messages` | `push(...)`, `email(...)`, and `sms(...)` triggered straight from actions or server tasks |
| `nuxie/media` | `picture(...)`, `video(...)`, and `model3d(...)` for publish-time or runtime generative media |

Running `nux check --standalone` (or setting `platform = "standalone"` in `nux.toml`) enforces a strict compile-time gate ensuring **zero `nuxie/*` dependencies** and **zero server bytecode**.

### Your own libraries (`nux.toml`) & capabilities (`needs` / `provide`)

You can declare custom host hooks directly in `.pr` files using `needs` to specify their required capabilities (`needs client`, `needs ui`, `needs server`, or domain capabilities like `needs drafts.read`), or share reusable Primer packages via `nux.toml`:

```primer
resource member_name: string  needs client
source check_handle(handle: string): Availability  needs client
send record_upgrade(tier: string)  needs ui, client
```

In `.test.pr` files, `provide ui, client` (or `provide none`) configures which capabilities are available during a test. Share reusable packages via `nux.toml`:

```toml
[app]
root = "main"
bundle_id = "com.acme.onboarding"
platform = "standalone" # or "nuxie"

[dependencies]
"acme" = "./libs/acme"

[signing]
key_env = "NUX_SIGNING_KEY"
key_id = "acme-prod-2026"
```

---

## Going beyond static screens

- **Custom WGSL shaders & 3D:** Drop a `.wgsl` shader or `.glb` model into your folder and bind its uniforms directly to Primer state (`shader "shaders/aurora.wgsl" speed=speed`). `nux build` compiles WGSL at build time for Metal, Vulkan, WebGPU, and WebGL2 so mobile apps never ship a shader compiler.
- **Animations & Magic Move:** Define `keyframes` and `animator` state machines, or use `presentation="custom"` with `shared-element=` to morph elements, text, images, and live 3D scenes seamlessly between screens.
- **Server Experiences (with [Nuxie](https://nuxie.ai)):** Mark state with `persist` and add `task` blocks — like waiting until tomorrow at 6 PM (`after(next 18:00, show_offer)  within 6h  else give_up`), gating foreground tasks with `needs ui`, or reacting when a user is away (`when not app.open` / `when away >= 3d`) to send a push or show an offer when they return. The compiler checks capability requirements (`needs`) and determines automatically what runs on device and what runs on the server.
- **Web ↔ App screens (with [Nuxie](https://nuxie.ai)):** Tag a route with `surface="web"` or start from a hosted URL with `event web landed(...)` to build web-to-app flows and Stripe checkouts that hand state directly into your native app.

---

## Rules that differ from what you might expect

A quick cheat sheet if you're coming from Swift, Kotlin, or TypeScript:

- **Indentation is block syntax:** 2 spaces per level. No braces, no semicolons, no tabs.
- **Boolean & equality words:** `and`, `or`, `not`, `==`, `!=` (never `&&`, `||`, `!`, `===`).
- **Hyphens join names:** `background-color`, `font-size`, `space-between` are identifiers, so subtraction uses spaces: `days - 1`, never `days-1`.
- **View expressions with operators use parentheses:** `text (busy ? "Working..." : "Continue")`.
- **String templates use backticks:** `` `Hello, ${name}` ``.
- **Comments start with `//`** on their own line.
- **Exhaustive options:** Every `option<T>` must be unpacked with `match` (`case some(x)` and `case none`).

---

## Working with Primer

- **In your terminal or coding agent:** Install `nux`, scaffold with `nux init`, and iterate with `nux check --json`, `nux test`, `nux explain`, `nux fix`, and `nux migrate` in Claude Code, Codex, Cursor, or any editor.
- **In [Nuxie](https://nuxie.ai):** Open the exact same `.pr` files on the visual Canvas — layouts, timelines, themes, and code stay in sync on one source of truth.

Questions or something cool you built with Nux? Come say hi in the **[Nuxie Discord](https://discord.gg/gjKzuEmdnJ)**.
