"""Hermetic Rust 1.94.1 -Cpanic=immediate-abort / -Copt-level=z replacement sysroot.

Builds std + panic_abort offline from pinned rust-src-1.94.1 and the 40 checksummed
registry crates from library/Cargo.lock using rules_rust's pinned 1.94.1 host compiler.
Activated only for target builds via --//bazel/immediate-abort-sysroot:enabled=true;
Bazel's exec transition resets the bool_flag to False so proc-macros and build scripts
continue using the stock unwind host toolchain.
"""

load("@rules_rust//rust/platform:triple.bzl", "triple")
load(
    "@rules_rust//rust/platform:triple_mappings.bzl",
    "system_to_binary_ext",
    "system_to_dylib_ext",
    "system_to_staticlib_ext",
    "system_to_stdlib_linkflags",
    "triple_to_constraint_set",
)

RUST_VERSION = "1.94.1"
_RUST_SRC_URL = "https://static.rust-lang.org/dist/rust-src-{}.tar.xz".format(RUST_VERSION)
_RUST_SRC_SHA256 = "cb3756156fe6d2d6cedad327c94ad3721b612c4cd20dfb226d7543250788b66c"

# Exact external registry packages from rust-src-1.94.1/library/Cargo.lock.
_STD_VENDOR_CRATES = [
    ("addr2line", "0.25.1", "1b5d307320b3181d6d7954e663bd7c774a838b8220fe0593c86d9fb09f498b4b"),
    ("adler2", "2.0.1", "320119579fcad9c21884f5c4861d16174d0e06250625266f50fe6898340abefa"),
    ("cc", "1.2.0", "1aeb932158bd710538c73702db6945cb68a8fb08c519e6e12706b94263b36db8"),
    ("cfg-if", "1.0.4", "9330f8b2ff13f34540b44e946ef35111825727b38d33286ef986142615121801"),
    ("dlmalloc", "0.2.11", "06cdfe340b16dd990c54cce79743613fa09fbb16774f33a77c9fd196f8f3fa30"),
    ("foldhash", "0.2.0", "77ce24cb58228fbb8aa041425bb1050850ac19177686ea6e0f41a70416f56fdb"),
    ("fortanix-sgx-abi", "0.6.1", "5efc85edd5b83e8394f4371dd0da6859dff63dd387dab8568fece6af4cde6f84"),
    ("getopts", "0.2.24", "cfe4fbac503b8d1f88e6676011885f34b7174f46e59956bba534ba83abded4df"),
    ("gimli", "0.32.3", "e629b9b98ef3dd8afe6ca2bd0f89306cec16d43d907889945bc5d6687f2f13c7"),
    ("hashbrown", "0.16.1", "841d1cc9bed7f9236f321df977030373f4a4163ae1a7dbfe1a51a2c1a51d9100"),
    ("hermit-abi", "0.5.2", "fc0fef456e4baa96da950455cd02c081ca953b141298e41db3fc7e36b1da849c"),
    ("libc", "0.2.178", "37c93d8daa9d8a012fd8ab92f088405fb202ea0b6ab73ee2482ae66af4f42091"),
    ("memchr", "2.7.6", "f52b00d39961fc5b2736ea853c9cc86238e165017a493d1d5c8eac6bdc4cc273"),
    ("miniz_oxide", "0.8.9", "1fa76a2c86f704bdb222d66965fb3d63269ce38518b83cb0575fca855ebb6316"),
    ("moto-rt", "0.16.0", "29aea9f7dfeb258e030a84e0ec38a9c2ec2063d4f45eb2db31445cfc40b3dba1"),
    ("object", "0.37.3", "ff76201f031d8863c38aa7f905eca4f53abbfa15f609db4277d44cd8938f33fe"),
    ("r-efi", "5.3.0", "69cdb34c158ceb288df11e18b4bd39de994f6657d83847bdffdbd7f346754b0f"),
    ("r-efi-alloc", "2.1.0", "dc2f58ef3ca9bb0f9c44d9aa8537601bcd3df94cc9314a40178cadf7d4466354"),
    ("rand", "0.9.2", "6db2770f06117d490610c7488547d543617b21bfa07796d7a12f6f1bd53850d1"),
    ("rand_core", "0.9.3", "99d9a13982dcf210057a8a78572b2217b667c3beacbf3a0d8b454f6f82837d38"),
    ("rand_xorshift", "0.4.0", "513962919efc330f829edb2535844d1b912b0fbe2ca165d613e4e8788bb05a5a"),
    ("rustc-demangle", "0.1.26", "56f7d92ca342cea22a06f2121d944b4fd82af56988c270852495420f961d4ace"),
    ("rustc-literal-escaper", "0.0.7", "8be87abb9e40db7466e0681dc8ecd9dcfd40360cb10b4c8fe24a7c4c3669b198"),
    ("shlex", "1.3.0", "0fda2ff0d084019ba4d7c6f371c95d8fd75ce3524c3cb8fb653a3023f6323e64"),
    ("unwinding", "0.2.8", "60612c845ef41699f39dc8c5391f252942c0a88b7d15da672eff0d14101bbd6d"),
    ("vex-sdk", "0.27.1", "79e5fe15afde1305478b35e2cb717fff59f485428534cf49cfdbfa4723379bf6"),
    ("wasi", "0.11.1+wasi-snapshot-preview1", "ccf3ec651a847eb01de73ccad15eb7d99f80485de043efb2f370cd654f4ea44b"),
    ("wasi", "0.14.4+wasi-0.2.4", "88a5f4a424faf49c3c2c344f166f0662341d470ea185e939657aaff130f0ec4a"),
    ("windows-link", "0.2.1", "f0805222e57f7521d6a62e36fa9163bc891acd422f971defe97d64e70d0a4fe5"),
    ("windows-sys", "0.60.2", "f2f500e4d28234f72040990ec9d39e3a6b950f9f22d3dba18416c35882612bcb"),
    ("windows-targets", "0.53.5", "4945f9f551b88e0d65f3db0bc25c33b8acea4d9e41163edf90dcd0b19f9069f3"),
    ("windows_aarch64_gnullvm", "0.53.1", "a9d8416fa8b42f5c947f8482c43e7d89e73a173cead56d044f6a56104a6d1b53"),
    ("windows_aarch64_msvc", "0.53.1", "b9d782e804c2f632e395708e99a94275910eb9100b2114651e04744e9b125006"),
    ("windows_i686_gnu", "0.53.1", "960e6da069d81e09becb0ca57a65220ddff016ff2d6af6a223cf372a506593a3"),
    ("windows_i686_gnullvm", "0.53.1", "fa7359d10048f68ab8b09fa71c3daccfb0e9b559aed648a8f95469c27057180c"),
    ("windows_i686_msvc", "0.53.1", "1e7ac75179f18232fe9c285163565a57ef8d3c89254a30685b57d83a38d326c2"),
    ("windows_x86_64_gnu", "0.53.1", "9c3842cdd74a865a8066ab39c8a7a473c0778a3f29370b5fd6b4b9aa7df4a499"),
    ("windows_x86_64_gnullvm", "0.53.1", "0ffa179e2d07eee8ad8f57493436566c7cc30ac536a3379fdf008f47f6bb7ae1"),
    ("windows_x86_64_msvc", "0.53.1", "d6bbff5f0aada427a1e5a6da5f1f98158182f26556f345ac9e04d36d0ebed650"),
    ("wit-bindgen", "0.45.1", "5c573471f125075647d03df72e026074b7203790d41351cd6edc96f46bcccd36"),
]

# Rlibs produced by `-Zbuild-std=std,panic_abort -Zbuild-std-features=optimize_for_size`
# for all supported Unix (Apple & Android) targets.
STD_RLIB_CRATES = [
    "alloc",
    "cfg_if",
    "compiler_builtins",
    "core",
    "hashbrown",
    "libc",
    "panic_abort",
    "panic_unwind",
    "proc_macro",
    "rustc_demangle",
    "rustc_literal_escaper",
    "rustc_std_workspace_alloc",
    "rustc_std_workspace_core",
    "std",
    "std_detect",
    "unwind",
]

TARGET_TRIPLES = [
    "aarch64-apple-ios",
    "aarch64-apple-ios-sim",
    "x86_64-apple-ios",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-linux-android",
    "x86_64-linux-android",
]

HOST_CONFIGS = [
    ("macos_aarch64", "aarch64-apple-darwin", "rust_macos_aarch64__aarch64-apple-darwin__stable_tools"),
    ("macos_x86_64", "x86_64-apple-darwin", "rust_macos_x86_64__x86_64-apple-darwin__stable_tools"),
    ("linux_x86_64", "x86_64-unknown-linux-gnu", "rust_linux_x86_64__x86_64-unknown-linux-gnu__stable_tools"),
    ("linux_aarch64", "aarch64-unknown-linux-gnu", "rust_linux_aarch64__aarch64-unknown-linux-gnu__stable_tools"),
]

def _immediate_abort_rust_stdlib_impl(ctx):
    target_triple = ctx.attr.target_triple
    outputs = [
        ctx.actions.declare_file("lib/rustlib/{}/lib/lib{}.rlib".format(target_triple, crate))
        for crate in ctx.attr.rlib_crates
    ]
    out_dir = outputs[0].dirname
    src_marker = ctx.file.src_marker
    src_root = src_marker.dirname

    extra_target_rustflags = []
    if target_triple == "aarch64-linux-android":
        # NDK clang compiles C/C++ deps (e.g. vk-mem) with -moutline-atomics on aarch64;
        # enable compiler_builtins' pure-Rust aarch64_outline_atomics so __aarch64_*
        # helpers are provided without llvm-project compiler-rt C sources.
        extra_target_rustflags.append("-Ctarget-feature=+outline-atomics")

    env = {
        "RUSTC_BOOTSTRAP": "1",
        "TARGET_TRIPLE": target_triple,
        "OUT_DIR": out_dir,
        "SRC_ROOT": src_root,
        "CARGO_BIN": ctx.file.cargo.path,
        "RUSTC_BIN": ctx.file.rustc.path,
        "EXPECTED_CRATES": " ".join(ctx.attr.rlib_crates),
        "EXTRA_TARGET_RUSTFLAGS": " ".join(extra_target_rustflags),
    }

    if target_triple.endswith("apple-ios") or target_triple.endswith("apple-ios-sim"):
        if ctx.fragments.apple.ios_minimum_os_flag:
            env["IPHONEOS_DEPLOYMENT_TARGET"] = str(ctx.fragments.apple.ios_minimum_os_flag)
    elif target_triple.endswith("apple-darwin"):
        if ctx.fragments.apple.macos_minimum_os_flag:
            env["MACOSX_DEPLOYMENT_TARGET"] = str(ctx.fragments.apple.macos_minimum_os_flag)

    command = """set -euo pipefail
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER
ROOT="$PWD"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/nux-build-std.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

export CARGO_HOME="$WORK/cargo-home"
export HOME="$WORK/home"
export CARGO_TARGET_DIR="$WORK/target"
export RUSTC="$ROOT/$RUSTC_BIN"
export __CARGO_TESTS_ONLY_SRC_ROOT="$ROOT/$SRC_ROOT/rust-src/library"
mkdir -p "$CARGO_HOME" "$HOME" "$CARGO_TARGET_DIR"

TARGET_ENV_KEY="$(printf '%s' "$TARGET_TRIPLE" | tr 'a-z-' 'A-Z_')"
export "CARGO_TARGET_${TARGET_ENV_KEY}_RUSTFLAGS=-Copt-level=z -Cdebuginfo=0 -Cembed-bitcode=yes -Zunstable-options -Cpanic=immediate-abort ${EXTRA_TARGET_RUSTFLAGS} --remap-path-prefix=$ROOT=/nux-sysroot --remap-path-prefix=$WORK=/nux-sysroot-work"

(
    cd "$ROOT/$SRC_ROOT/probe"
    "$ROOT/$CARGO_BIN" build \
        --offline \
        --release \
        --target "$TARGET_TRIPLE" \
        -Zbuild-std=std,panic_abort \
        -Zbuild-std-features=optimize_for_size
)

DEPS_DIR="$CARGO_TARGET_DIR/$TARGET_TRIPLE/release/deps"
mkdir -p "$ROOT/$OUT_DIR"

ACTUAL=""
for rlib in "$DEPS_DIR"/lib*.rlib; do
    base="$(basename "$rlib")"
    crate="${base#lib}"
    crate="${crate%-[0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f].rlib}"
    if [ "$crate" = "nux_std_probe" ]; then
        continue
    fi
    ACTUAL="$ACTUAL $crate"
    cp "$rlib" "$ROOT/$OUT_DIR/lib${crate}.rlib"
done

ACTUAL_SORTED="$(printf '%s\n' $ACTUAL | LC_ALL=C sort | tr '\n' ' ' | sed 's/ $//')"
EXPECTED_SORTED="$(printf '%s\n' $EXPECTED_CRATES | LC_ALL=C sort | tr '\n' ' ' | sed 's/ $//')"
if [ "$ACTUAL_SORTED" != "$EXPECTED_SORTED" ]; then
    echo "immediate-abort sysroot crate set mismatch for $TARGET_TRIPLE" >&2
    echo "  expected: $EXPECTED_SORTED" >&2
    echo "  actual:   $ACTUAL_SORTED" >&2
    exit 1
fi
"""

    inputs = depset(
        direct = [ctx.file.cargo, ctx.file.rustc, src_marker],
        transitive = [
            ctx.attr.rust_std_src.files,
            ctx.attr.rustc_lib.files,
            ctx.attr.host_std.files,
            ctx.attr.rust_lld.files,
            ctx.attr.rust_lld[DefaultInfo].default_runfiles.files,
        ],
    )

    ctx.actions.run_shell(
        outputs = outputs,
        inputs = inputs,
        command = command,
        env = env,
        use_default_shell_env = True,
        mnemonic = "RustBuildStdImmediateAbort",
        progress_message = "Building immediate-abort Rust stdlib for {}".format(target_triple),
    )

    return [DefaultInfo(files = depset(outputs))]

immediate_abort_rust_stdlib = rule(
    implementation = _immediate_abort_rust_stdlib_impl,
    fragments = ["apple"],
    attrs = {
        "target_triple": attr.string(mandatory = True),
        "rlib_crates": attr.string_list(default = STD_RLIB_CRATES),
        "rust_std_src": attr.label(mandatory = True),
        "src_marker": attr.label(allow_single_file = True, mandatory = True),
        "cargo": attr.label(allow_single_file = True, cfg = "exec", mandatory = True),
        "rustc": attr.label(allow_single_file = True, cfg = "exec", mandatory = True),
        "rustc_lib": attr.label(cfg = "exec", mandatory = True),
        "host_std": attr.label(cfg = "exec", mandatory = True),
        "rust_lld": attr.label(cfg = "exec", mandatory = True),
    },
)

def _filtered_rustc_lib_impl(ctx):
    """Strip stock target-triple stdlib rmeta/dylib entries when target_triple == exec_triple."""
    excluded_prefix = "/lib/rustlib/{}/lib/".format(ctx.attr.target_triple)
    ws_root = ctx.attr.rustc_lib.label.workspace_root
    outputs = []
    for f in ctx.attr.rustc_lib.files.to_list():
        rel = f.path.split(ws_root, 1)[-1] if ws_root else f.path
        if excluded_prefix in rel:
            continue
        out = ctx.actions.declare_file(rel.lstrip("/"))
        ctx.actions.symlink(output = out, target_file = f)
        outputs.append(out)
    return [DefaultInfo(files = depset(outputs))]

filtered_rustc_lib = rule(
    implementation = _filtered_rustc_lib_impl,
    attrs = {
        "rustc_lib": attr.label(cfg = "exec", mandatory = True),
        "target_triple": attr.string(mandatory = True),
    },
)

def _rust_std_src_repo_impl(ctx):
    ctx.download_and_extract(
        url = _RUST_SRC_URL,
        sha256 = _RUST_SRC_SHA256,
        stripPrefix = "rust-src-{}/rust-src/lib/rustlib/src/rust".format(RUST_VERSION),
        output = "rust-src",
    )
    for name, version, sha256 in _STD_VENDOR_CRATES:
        ctx.download_and_extract(
            url = "https://static.crates.io/crates/{name}/{name}-{version}.crate".format(
                name = name,
                version = version,
            ),
            sha256 = sha256,
            type = "tar.gz",
            stripPrefix = "{name}-{version}".format(name = name, version = version),
            output = "vendor/{name}-{version}".format(name = name, version = version),
        )
        ctx.file(
            "vendor/{name}-{version}/.cargo-checksum.json".format(name = name, version = version),
            '{{"files":{{}},"package":"{sha256}"}}\n'.format(sha256 = sha256),
        )

    ctx.file(
        "probe/Cargo.toml",
        """[package]
name = "nux-std-probe"
version = "0.0.0"
edition = "2024"

[lib]
path = "src/lib.rs"
""",
    )
    ctx.file(
        "probe/src/lib.rs",
        "pub fn _probe() {}\n",
    )
    ctx.file(
        "probe/.cargo/config.toml",
        """[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "../vendor"
""",
    )
    ctx.file("SRC_MARKER", "rust-src-{}\n".format(RUST_VERSION))
    ctx.file(
        "BUILD.bazel",
        """package(default_visibility = ["//visibility:public"])

exports_files(["SRC_MARKER"])

filegroup(
    name = "all_srcs",
    srcs = glob(["**"], exclude = ["BUILD.bazel"]),
)
""",
    )
    return ctx.repo_metadata(reproducible = True)

_rust_std_src_repo = repository_rule(
    implementation = _rust_std_src_repo_impl,
)

def _immediate_abort_toolchains_repo_impl(ctx):
    exec_triple = ctx.attr.exec_triple
    host_tools_repo = ctx.attr.host_tools_repo
    exec_constraints = triple_to_constraint_set(exec_triple)

    blocks = [
        'load("@nux//bazel:immediate-abort-sysroot.bzl", "filtered_rustc_lib", "immediate_abort_rust_stdlib")',
        'load("@rules_rust//rust:toolchain.bzl", "rust_stdlib_filegroup", "rust_toolchain")',
        "",
        'package(default_visibility = ["//visibility:public"])',
        "",
    ]

    for target_triple_str in TARGET_TRIPLES:
        t = triple(target_triple_str)
        target_constraints = triple_to_constraint_set(target_triple_str)
        stdlib_linkflags = system_to_stdlib_linkflags(t.system, t.abi)
        binary_ext = system_to_binary_ext(t.system)
        staticlib_ext = system_to_staticlib_ext(t.system, t.abi)
        dylib_ext = system_to_dylib_ext(t.system)
        same_triple = (target_triple_str == exec_triple)
        rustc_lib_label = ":filtered_rustc_lib_{}".format(target_triple_str) if same_triple else "@{}//:rustc_lib".format(host_tools_repo)
        if same_triple:
            blocks.append("""
filtered_rustc_lib(
    name = "filtered_rustc_lib_{target}",
    rustc_lib = "@{host_repo}//:rustc_lib",
    target_triple = "{target}",
)
""".format(target = target_triple_str, host_repo = host_tools_repo))

        blocks.append("""
immediate_abort_rust_stdlib(
    name = "stdlib_{target}",
    target_triple = "{target}",
    rust_std_src = "@nux_rust_std_src//:all_srcs",
    src_marker = "@nux_rust_std_src//:SRC_MARKER",
    cargo = "@{host_repo}//:cargo",
    rustc = "@{host_repo}//:rustc",
    rustc_lib = "@{host_repo}//:rustc_lib",
    host_std = "@{host_repo}//:rust_std-{exec_triple}",
    rust_lld = "@{host_repo}//:rust-lld",
)

rust_stdlib_filegroup(
    name = "rust_std-{target}",
    srcs = [":stdlib_{target}"],
)

rust_toolchain(
    name = "rust_toolchain_{target}",
    rust_doc = "@{host_repo}//:rustdoc",
    rust_std = ":rust_std-{target}",
    rustc = "@{host_repo}//:rustc",
    linker = "@{host_repo}//:rust-lld",
    linker_type = "direct",
    rust_objcopy = "@{host_repo}//:rust-objcopy",
    rustfmt = "@{host_repo}//:rustfmt_bin",
    cargo = "@{host_repo}//:cargo",
    clippy_driver = "@{host_repo}//:clippy_driver_bin",
    cargo_clippy = "@{host_repo}//:cargo_clippy_bin",
    llvm_cov = "@{host_repo}//:llvm_cov_bin",
    llvm_profdata = "@{host_repo}//:llvm_profdata_bin",
    llvm_lib = "@{host_repo}//:llvm_lib",
    rustc_lib = "{rustc_lib_label}",
    allocator_library = None,
    global_allocator_library = None,
    binary_ext = {binary_ext},
    staticlib_ext = {staticlib_ext},
    dylib_ext = {dylib_ext},
    stdlib_linkflags = {stdlib_linkflags},
    default_edition = "2024",
    env = {{"RUSTC_BOOTSTRAP": "1"}},
    exec_triple = "{exec_triple}",
    target_triple = "{target}",
    extra_rustc_flags = [
        "-Zunstable-options",
        "-Cpanic=immediate-abort",
    ],
    extra_exec_rustc_flags = [],
    opt_level = None,
    strip_level = None,
    version = "{version}",
    channel = "stable",
    iso_date = None,
    tags = ["rust_version={version}"],
)

toolchain(
    name = "toolchain_{target}",
    exec_compatible_with = {exec_constraints},
    target_compatible_with = {target_constraints},
    target_settings = [
        "@rules_rust//rust/toolchain/channel:stable",
        "@nux//bazel/immediate-abort-sysroot:enabled_setting",
    ],
    toolchain = ":rust_toolchain_{target}",
    toolchain_type = "@rules_rust//rust:toolchain",
)
""".format(
            target = target_triple_str,
            host_repo = host_tools_repo,
            rustc_lib_label = rustc_lib_label,
            exec_triple = exec_triple,
            binary_ext = repr(binary_ext),
            staticlib_ext = repr(staticlib_ext),
            dylib_ext = repr(dylib_ext),
            stdlib_linkflags = repr(stdlib_linkflags),
            version = RUST_VERSION,
            exec_constraints = repr(exec_constraints),
            target_constraints = repr(target_constraints),
        ))

    ctx.file("BUILD.bazel", "\n".join(blocks))
    return ctx.repo_metadata(reproducible = True)

_immediate_abort_toolchains_repo = repository_rule(
    implementation = _immediate_abort_toolchains_repo_impl,
    attrs = {
        "exec_triple": attr.string(mandatory = True),
        "host_tools_repo": attr.string(mandatory = True),
    },
)

def _immediate_abort_sysroot_extension_impl(_ctx):
    _rust_std_src_repo(name = "nux_rust_std_src")
    for host_key, exec_triple, host_tools_repo in HOST_CONFIGS:
        _immediate_abort_toolchains_repo(
            name = "nux_immediate_abort_" + host_key,
            exec_triple = exec_triple,
            host_tools_repo = host_tools_repo,
        )

immediate_abort_sysroot = module_extension(
    implementation = _immediate_abort_sysroot_extension_impl,
)
