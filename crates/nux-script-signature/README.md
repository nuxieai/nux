# Pure-Rust script-signature verification (libhydrogen format)

This crate implements libhydrogen's `hydro_sign_verify` algorithm (Gimli-24
`hydro_hash` + Curve25519 Montgomery-ladder signature verification) in
dependency-free, constant-time, `#![forbid(unsafe_code)]` Rust.

It preserves libhydrogen's exact wire format and algorithms used by Rive's
`RiveCode` script signatures across every target (iOS, Android, macOS, Linux,
Windows, and host-free `wasm32-unknown-unknown`) without linking C code,
requiring a Wasm Clang toolchain, or pulling in RNG/OS dependencies.

Callers still own envelope parsing, signature length checks, context selection,
key management, and trust admission policy.

## Qualification

Native differential tests compare `verify()` directly against the locked
`libhydrogen = "=0.4.6"` dev-dependency across two contexts, eleven message
lengths (empty through block boundaries and multi-KiB payloads), all 64
single-byte signature mutations, message/context/key mutations, and degenerate
all-zero/all-0xff inputs:

```sh
python3 tools/bazel/runtime.py test -p nuxie-script-signature --lib
node tools/test-script-signature-wasm.mjs
```

Tracked with [UNIV-2813](https://universe.basis.dev/issue/UNIV-2813) and
[UNIV-5732](https://universe.basis.dev/issue/UNIV-5732).
