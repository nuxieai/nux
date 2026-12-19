# Third-Party Notices

Nuxie Runtime includes or derives from the third-party projects below. Unless
an entry names another license, the project is under the MIT License and the
complete MIT terms reproduced below apply to its listed copyright holders.
The ISC License text is also reproduced at the end of this file.

Third-party packages vendored in this repository live under `vendor/`. Each of
those folders carries its upstream license file. Where the published package did
not ship one, the file was added from the matching commit or release tag of the
upstream repository. Nuxie's changes to a vendored package are described in the
`NUXIE_PATCH.md` file in its folder.

## Rive Runtime

Copyright (c) 2020 Rive

Source: https://github.com/rive-app/rive-runtime

## luaur

Copyright (c) Pawel Jankiewicz

Source: https://github.com/pjankiewicz/luaur

In-workspace fork in `crates/nux-luau-ast`, `crates/nux-luau-bytecode`,
`crates/nux-luau-common` and `crates/nux-luau-compiler` (derived from
crates.io 0.1.8, upstream commit `f0eac7f7cce691d0cdb0b93c3eef9d599f71d739`).

## Luau and Lua

Copyright (c) 2019-2025 Roblox Corporation

Copyright (c) 1994-2019 Lua.org, PUC-Rio

Source: https://github.com/luau-lang/luau

The upstream conformance scripts are vendored unmodified in
`tests/luau-conformance/upstream/` (commit
`3fc82b1071ab387531175869afc4fb528464afa4`, tag `0.734`) with both license
files.

The upstream benchmark scripts in `tests/luau-bench/upstream/` are copied
unchanged from luau-lang/luau commit
`3fc82b1071ab387531175869afc4fb528464afa4` (tag `0.734`).

## mlua and rlua

Copyright (c) 2019-2021 A. Orlenko

Copyright (c) 2017 rlua

Source: https://github.com/mlua-rs/mlua

## wgpu

Copyright (c) 2025 The gfx-rs developers

Source: https://github.com/gfx-rs/wgpu

Patched wgpu packages were vendored in this repository until 2026-08-24
(removed in commit `522b551fc`). Release tags up to `apple-runtime-v0.7.0`
include them. Those packages are available under either the MIT License below
or the Apache License 2.0 included with each package. Nuxie uses the MIT option.

## Taffy

Copyright the Taffy contributors. Taffy was forked from `stretch`,
copyright 2018 Visly Inc.

Source: https://github.com/DioxusLabs/taffy

Used unmodified from crates.io (`taffy` 0.15.0). A Nuxie-patched
`vendor/taffy-0.12.1-rive-yoga-order` was vendored in this repository until
2026-10-14; earlier release tags include it.

## jpeg-decoder

Copyright (c) 2016 The jpeg-decoder Developers

Source: https://github.com/image-rs/jpeg-decoder

Vendored with Nuxie changes in `vendor/jpeg-decoder-0.3.2-rive-v9f`
(crates.io `jpeg-decoder` 0.3.2). The package is available under either the
MIT License, reproduced below, or the Apache License 2.0. Both license files
are in that folder.

## Skrifa

Copyright (c) 2019 Fontations Developers

Source: https://github.com/googlefonts/fontations

Vendored with Nuxie changes in `vendor/skrifa-0.45.1-rive-harfbuzz`
(crates.io `skrifa` 0.45.1). The package is available under either the MIT
License, reproduced below, or the Apache License 2.0. Both license files are
in that folder.

## vk-mem and Vulkan Memory Allocator

Copyright (c) 2018 Graham Wihlidal

Copyright (c) 2017-2025 Advanced Micro Devices, Inc. All rights reserved.

Sources: https://github.com/gwihlidal/vk-mem-rs and
https://github.com/GPUOpen-LibrariesAndSDKs/VulkanMemoryAllocator

Vendored with Nuxie changes in `vendor/vk-mem-0.5.0` (crates.io `vk-mem`
0.5.0), which builds the Vulkan Memory Allocator 3.3.0 header kept in
`vendor/vk-mem-0.5.0/vendor/VulkanMemoryAllocator`. vk-mem is available under
either the MIT License, reproduced below, or the Apache License 2.0. Both
license files are in `vendor/vk-mem-0.5.0`. Vulkan Memory Allocator is under
the MIT License, and its license file is in the folder that holds the header.

## Vulkan-Headers

Copyright 2015-2025 The Khronos Group Inc. and the other holders named in
each file.

License: Apache License 2.0. Some files are available under either the Apache
License 2.0 or the MIT License, as marked in each file.

Source: https://github.com/KhronosGroup/Vulkan-Headers

The Vulkan SDK 1.4.321 headers are vendored in
`vendor/vk-mem-0.5.0/vendor/Vulkan-Headers`. The upstream license files,
including the Apache License 2.0 text, are in that folder.

## libhydrogen & Curve25519 STROBE ladder

Copyright (c) 2017-2024 Frank Denis (ISC License, reproduced below).
Copyright (c) 2015-2016 Cryptography Research, Inc. (MIT License, reproduced
below; Michael Hamburg's STROBE Curve25519 reference implementation as
incorporated in libhydrogen `impl/x25519.h`).

Source: https://github.com/jedisct1/libhydrogen

`crates/nux-script-signature/src/lib.rs` is a pure-Rust translation of
libhydrogen's signature verifier (`impl/gimli-core/portable.h`, `impl/hash.h`,
`impl/sign.h`, and `impl/x25519.h`). The locked `libhydrogen` crate remains a
native dev-dependency oracle for differential verification tests.

## ed25519-dalek and curve25519-dalek

Copyright (c) 2017-2019 isis agora lovecruft. All rights reserved.
Copyright (c) 2016-2021 isis agora lovecruft. All rights reserved.
Copyright (c) 2016-2021 Henry de Valence. All rights reserved.

Source: https://github.com/dalek-cryptography/curve25519-dalek

Used unmodified from crates.io (`ed25519-dalek` 2.2.0 and `curve25519-dalek`
4.1.3) by `nux-bundle-verify` under the BSD 3-Clause License reproduced below.
Portions of `curve25519-dalek` were originally derived from Adam Langley's Go
ed25519 implementation (https://github.com/agl/ed25519/), Copyright (c) 2012
The Go Authors. All rights reserved., under the BSD 3-Clause License below
(substituting "Google Inc." for the copyright holder name in clause 3).

## subtle

Copyright (c) 2016-2017 Isis Agora Lovecruft, Henry de Valence. All rights reserved.
Copyright (c) 2016-2024 Isis Agora Lovecruft. All rights reserved.

Source: https://github.com/dalek-cryptography/subtle

Used unmodified from crates.io (`subtle` 2.6.1) via `ed25519-dalek` /
`curve25519-dalek` under the BSD 3-Clause License reproduced below.

## base64

Copyright (c) 2015 Alice Maz

Source: https://github.com/marshallpierce/rust-base64

Used unmodified from crates.io (`base64` 0.22.1) by `nux-bundle-verify` under
the MIT License reproduced below (or Apache License 2.0).

## RustCrypto ed25519, signature, and zeroize

Copyright (c) 2018-2023 RustCrypto Developers (`ed25519` 2.2.3, `signature` 2.2.0)
Copyright (c) 2018-2026 The RustCrypto Project Developers (`zeroize` 1.9.0)

Sources: https://github.com/RustCrypto/signatures and
https://github.com/RustCrypto/utils

Used unmodified from crates.io via `ed25519-dalek` / `curve25519-dalek` under
the MIT License reproduced below (or Apache License 2.0).

## BSD 3-Clause License

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

1. Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright
notice, this list of conditions and the following disclaimer in the
documentation and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS
IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED
TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A
PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED
TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## MIT License

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## ISC License

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
