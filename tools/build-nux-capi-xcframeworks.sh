#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd -P "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd -P "${script_dir}/.." && pwd -P)"
targets=(
    aarch64-apple-ios
    aarch64-apple-ios-sim
    x86_64-apple-ios
    aarch64-apple-darwin
    x86_64-apple-darwin
)

# --simulator-only builds the arm64 iOS simulator slice alone, for local
# simulator runs on Apple-silicon Macs. Its artifact set names one
# `simulator-only` artifact, which the release contract refuses, so it can
# never stand in for the full-apple and ios-only release artifacts.
usage() {
    echo "usage: $0 [--simulator-only] [output-directory] | --plan [--simulator-only]" >&2
    exit 2
}
plan=0
simulator_only=0
requested_output_root=""
output_given=0
while [[ $# -gt 0 ]]; do
    case "$1" in
        --plan) plan=1 ;;
        --simulator-only) simulator_only=1 ;;
        -*) usage ;;
        *)
            [[ "${output_given}" -eq 0 ]] || usage
            requested_output_root="$1"
            output_given=1
            ;;
    esac
    shift
done
if [[ "${plan}" -eq 1 && "${output_given}" -eq 1 ]]; then
    usage
fi
if [[ "${simulator_only}" -eq 1 ]]; then
    targets=(aarch64-apple-ios-sim)
fi

if [[ "${plan}" -eq 1 ]]; then
    printf '%s\n' \
        'build-system: Bazel 9.3.0 / rules_rust 0.74.0' \
        'bazel-target: //crates/nux-apple-product-extension:nux-apple-product-extension__apple__staticlib' \
        'root-package: nux-apple-product-extension' \
        'feature-set: apple-runtime' \
        "thin-builds: ${targets[*]}"
    if [[ "${simulator_only}" -eq 1 ]]; then
        printf '%s\n' 'artifact simulator-only: the one thin build, not a release artifact'
    else
        printf '%s\n' \
            'artifact full-apple: all five thin builds' \
            'artifact ios-only: first three thin builds'
    fi
    exit 0
fi

if [[ "${output_given}" -eq 0 ]]; then
    requested_output_root="${repo_root}/target/nux-capi-apple"
fi
if [[ -z "${requested_output_root}" ]]; then
    echo "refusing an empty output path" >&2
    exit 2
fi
mkdir -p "${requested_output_root}"
output_root="$(cd -P "${requested_output_root}" && pwd -P)"
case "${output_root}" in
    /|"${repo_root}"|"")
        echo "refusing unsafe output path: ${output_root}" >&2
        exit 2
        ;;
esac

profile="${NUX_APPLE_PROFILE:-release-apple}"
deployment_target="${NUX_APPLE_DEPLOYMENT_TARGET:-15.0}"
macos_deployment_target="${NUX_APPLE_MACOS_DEPLOYMENT_TARGET:-12.0}"
rust_toolchain="${NUX_APPLE_RUST_TOOLCHAIN:-1.94.1}"
if [[ "${profile}" != "release-apple" || "${rust_toolchain}" != "1.94.1" ]]; then
    echo "Apple distribution requires release-apple and Rust 1.94.1" >&2
    exit 3
fi
selected_toolchain="$(python3 "${script_dir}/bazel_runtime_build.py" toolchain \
    --repo-root "${repo_root}" \
    --label //crates/nux-apple-product-extension:nux-apple-product-extension__apple__staticlib \
    --target aarch64-apple-ios \
    --output "${output_root}/build/toolchain/llvm-objcopy" \
    --minimum-ios-version "${deployment_target}" \
    --minimum-macos-version "${macos_deployment_target}")"
rust_llvm_objcopy="$(printf '%s' "${selected_toolchain}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["objcopy"])')"
rustc_version="$(printf '%s' "${selected_toolchain}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["version"])')"
xcodebuild_path="$(command -v xcodebuild)"
lipo_path="$(command -v lipo)"
ditto_path="$(command -v ditto)"
swift_path="$(command -v swift)"
clang_path="$(xcrun --find clang)"
strip_path="$(xcrun --find strip)"
nm_path="$(xcrun --find nm)"
runtime_version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "${repo_root}/crates/nux-apple-product-extension/Cargo.toml" | head -1)"
source_revision="$(git -C "${repo_root}" rev-parse --verify HEAD)"
luau_bytecode_bounds_json="$(python3 "${script_dir}/apple_runtime_contract.py" luau-bytecode-bounds --repo-root "${repo_root}")"
luau_bytecode_version_min="$(printf '%s' "${luau_bytecode_bounds_json}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["luauBytecodeVersionMin"])')"
luau_bytecode_version_max="$(printf '%s' "${luau_bytecode_bounds_json}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["luauBytecodeVersionMax"])')"

if [[ -n "$(git -C "${repo_root}" status --porcelain --untracked-files=all)" ]]; then
    echo "refusing to package a dirty runtime tree" >&2
    exit 4
fi
if [[ ! -x "${rust_llvm_objcopy}" ]]; then
    echo "missing pinned llvm-objcopy for Rust ${rust_toolchain}" >&2
    exit 3
fi

build_root="${output_root}/build"
stripped_root="${build_root}/stripped"
headers_dir="${build_root}/Headers"
universal_root="${build_root}/universal"
full_framework="${output_root}/full/Nux.xcframework"
ios_framework="${output_root}/ios/Nux.xcframework"
full_archive="${output_root}/Nux.xcframework.zip"
ios_archive="${output_root}/Nux-iOS.xcframework.zip"
simulator_framework="${output_root}/simulator/Nux.xcframework"
simulator_archive="${output_root}/Nux-simulator.xcframework.zip"
metadata_path="${output_root}/artifact-set.json"
size_report_path="${output_root}/SIZE_REPORT.json"
size_profiles_dir="${output_root}/size-profiles"
build_inputs_path="${build_root}/BUILD_INPUTS.json"

# Either kind of build clears the other's products, so one output directory
# never holds a simulator-only artifact beside a full one.
rm -rf \
    "${stripped_root}" \
    "${headers_dir}" \
    "${universal_root}" \
    "${output_root}/full" \
    "${output_root}/ios" \
    "${output_root}/simulator" \
    "${full_archive}" \
    "${ios_archive}" \
    "${simulator_archive}" \
    "${metadata_path}" \
    "${size_report_path}" \
    "${size_profiles_dir}"
if [[ "${simulator_only}" -eq 1 ]]; then
    mkdir -p \
        "${stripped_root}" \
        "${headers_dir}" \
        "${universal_root}" \
        "$(dirname "${simulator_framework}")"
else
    mkdir -p \
        "${stripped_root}" \
        "${headers_dir}" \
        "${universal_root}" \
        "$(dirname "${full_framework}")" \
        "$(dirname "${ios_framework}")"
fi

contract_fingerprint="$({
    shasum -a 256 \
        "${repo_root}/crates/nux-capi/include/nux_capi.generated.h" \
        "${repo_root}/crates/nux-capi/abi-layout-v4.json" \
        "${repo_root}/crates/nux-capi/exports-v4-portable.txt" \
        "${repo_root}/crates/nux-capi/exports-v4-apple-metal-extension.txt" \
        "${repo_root}/crates/nux-capi/exports-v4-android-vulkan-extension.txt" \
        "${repo_root}/crates/nux-capi/exports-v4-android-authored-wgsl-extension.txt" \
        "${repo_root}/crates/nux-apple-product-extension/include/nux_product_extension.h" \
        "${repo_root}/crates/nux-apple-product-extension/include/module.modulemap" \
        "${repo_root}/crates/nux-apple-product-extension/exports-v1-product-extension.txt" \
        "${repo_root}/crates/nux-machine-capi/include/nux_machine.h" \
        "${repo_root}/crates/nux-machine-capi/exports-v1-machine.txt"
} | shasum -a 256 | awk '{ print $1 }')"

xcode_version="$(xcodebuild -version | sed -n 's/^Xcode //p')"
xcode_build="$(xcodebuild -version | sed -n 's/^Build version //p')"
iphoneos_sdk="$(xcrun --sdk iphoneos --show-sdk-version) ($(xcrun --sdk iphoneos --show-sdk-build-version))"
iphonesimulator_sdk="$(xcrun --sdk iphonesimulator --show-sdk-version) ($(xcrun --sdk iphonesimulator --show-sdk-build-version))"
macos_sdk="$(xcrun --sdk macosx --show-sdk-version) ($(xcrun --sdk macosx --show-sdk-build-version))"
build_inputs_hash="$(
    python3 "${script_dir}/apple_runtime_input_digest.py" \
        write "${build_inputs_path}" \
        --repo-root "${repo_root}" \
        --build-profile "${profile}" \
        --rust-toolchain "${rust_toolchain}" \
        --xcode-version "${xcode_version}" \
        --xcode-build "${xcode_build}" \
        --iphoneos-sdk "${iphoneos_sdk}" \
        --iphonesimulator-sdk "${iphonesimulator_sdk}" \
        --macos-sdk "${macos_sdk}" \
        --minimum-ios-version "${deployment_target}" \
        --minimum-macos-version "${macos_deployment_target}" \
        --tool "llvm-objcopy=${rust_llvm_objcopy}" \
        --tool "strip=${strip_path}" \
        --tool "xcodebuild=${xcodebuild_path}" \
        --tool "lipo=${lipo_path}" \
        --tool "ditto=${ditto_path}" \
        --tool "swift=${swift_path}" \
        --tool "clang=${clang_path}"
)"

for target in "${targets[@]}"; do
    mkdir -p "${stripped_root}/${target}"
    NUX_RUNTIME_BUILD_INPUTS_HASH="${build_inputs_hash}" \
    NUX_RUNTIME_BUILD_PROFILE="${profile}" \
    NUX_RUNTIME_CONTRACT_FINGERPRINT="${contract_fingerprint}" \
    NUX_RUNTIME_RUSTC_VERSION="${rustc_version}" \
    NUX_RUNTIME_SOURCE_REVISION="${source_revision}" \
    NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE="nux-apple-product-extension" \
        python3 "${script_dir}/bazel_runtime_build.py" build \
            --repo-root "${repo_root}" \
            --label //crates/nux-apple-product-extension:nux-apple-product-extension__apple__staticlib \
            --target "${target}" \
            --minimum-ios-version "${deployment_target}" \
            --minimum-macos-version "${macos_deployment_target}" \
            --output "${stripped_root}/${target}/libnux_apple_product_extension.a"
    "${rust_llvm_objcopy}" \
        --remove-section=__LLVM,__bitcode \
        --remove-section=__LLVM,__cmdline \
        "${stripped_root}/${target}/libnux_apple_product_extension.a"
    if [[ "${NUX_SIZE_PROFILE:-0}" == "1" ]]; then
        mkdir -p "${size_profiles_dir}"
        python3 "${script_dir}/size-breakdown.py" \
            "${stripped_root}/${target}/libnux_apple_product_extension.a" \
            --nm "${nm_path}" \
            --json "${size_profiles_dir}/libnux_apple_product_extension.${target}.pre-strip.json" \
            --save-symbols "${size_profiles_dir}/libnux_apple_product_extension.${target}.pre-strip.symbols.txt" \
            --quiet
    fi
    # Verify no compiler-crate symbols were linked BEFORE strip removes local symbols.
    "${nm_path}" -j "${stripped_root}/${target}/libnux_apple_product_extension.a" \
        > "${stripped_root}/${target}/pre-strip.symbols.txt"
    python3 "${script_dir}/apple_runtime_contract.py" compiler-free \
        "${stripped_root}/${target}/pre-strip.symbols.txt"
    rm -f "${stripped_root}/${target}/pre-strip.symbols.txt"
    # Preserve externally linkable symbols and relocations; local/debug symbols
    # are not part of the shipped static-library contract.
    "${strip_path}" -S -x "${stripped_root}/${target}/libnux_apple_product_extension.a"
    if [[ "${NUX_SIZE_PROFILE:-0}" == "1" ]]; then
        python3 "${script_dir}/size-breakdown.py" \
            "${stripped_root}/${target}/libnux_apple_product_extension.a" \
            --nm "${nm_path}" \
            --json "${size_profiles_dir}/libnux_apple_product_extension.${target}.stripped.json" \
            --quiet
    fi
done

cp "${repo_root}/crates/nux-capi/include/nux_capi.h" "${headers_dir}/"
cp "${repo_root}/crates/nux-capi/include/nux_capi.generated.h" "${headers_dir}/"
cp "${repo_root}/crates/nux-capi/include/nux_capi_apple.h" "${headers_dir}/"
cp "${repo_root}/crates/nux-apple-product-extension/include/nux_product_extension.h" "${headers_dir}/"
cp "${repo_root}/crates/nux-apple-product-extension/include/module.modulemap" "${headers_dir}/"
cp "${repo_root}/crates/nux-machine-capi/include/nux_machine.h" "${headers_dir}/"

if [[ "${simulator_only}" -eq 1 ]]; then
    # The slice is the thin build a full run puts in the simulator slice's
    # universal library: same Bazel action, flags, provenance and input
    # digest (which covers all five targets either way). It keeps that
    # library's file name; xcodebuild names the slice ios-arm64-simulator.
    simulator_library="${universal_root}/libnux_apple_product_extension-simulator.a"
    cp "${stripped_root}/aarch64-apple-ios-sim/libnux_apple_product_extension.a" "${simulator_library}"
    xcodebuild -create-xcframework \
        -library "${simulator_library}" -headers "${headers_dir}" \
        -output "${simulator_framework}"
    cp "${repo_root}/LICENSE" "${simulator_framework}/LICENSE"
    cp "${repo_root}/THIRD_PARTY_NOTICES.md" "${simulator_framework}/THIRD_PARTY_NOTICES.md"
    cp "${build_inputs_path}" "${simulator_framework}/BUILD_INPUTS.json"
    ditto -c -k --sequesterRsrc --keepParent "${simulator_framework}" "${simulator_archive}"
    simulator_checksum="$(swift package compute-checksum "${simulator_archive}")"

    python3 - "${metadata_path}" "${runtime_version}" "${source_revision}" \
        "${contract_fingerprint}" "${build_inputs_hash}" "${simulator_checksum}" \
        "${luau_bytecode_version_min}" "${luau_bytecode_version_max}" <<'PY'
import json
import pathlib
import sys

path, version, revision, fingerprint, inputs, checksum, luau_min, luau_max = sys.argv[1:]
document = {
    "schemaVersion": 7,
    "runtimeVersion": version,
    "buildSourceRevision": revision,
    "releaseRevision": revision,
    "runtimeIdentity": f"{version}@{revision}",
    "contractFingerprint": fingerprint,
    "buildInputsHash": inputs,
    "luauBytecodeVersionMin": int(luau_min),
    "luauBytecodeVersionMax": int(luau_max),
    "artifacts": [
        {
            "kind": "simulator-only",
            "archiveName": "Nux-simulator.xcframework.zip",
            "bundleName": "Nux.xcframework",
            "swiftPackageChecksum": checksum,
            "targets": ["aarch64-apple-ios-sim"],
        },
    ],
}
pathlib.Path(path).write_text(json.dumps(document, indent=2) + "\n")
PY

    # What the release verifier proves of each thin slice, for this one:
    # the metadata, archive, layout, architecture, symbol partitions,
    # headers, build inputs and embedded provenance. Size budgets and the
    # consumer links cover the release artifacts and stay with them.
    python3 "${script_dir}/apple_runtime_contract.py" simulator-only "${metadata_path}" --match-checkout
    test "${simulator_checksum}" = "$(swift package compute-checksum "${simulator_archive}")"
    verification_root="$(mktemp -d "${TMPDIR:-/tmp}/nux-capi-simulator.XXXXXX")"
    trap 'rm -rf "${verification_root}"' EXIT
    ditto -x -k "${simulator_archive}" "${verification_root}"
    diff -rq "${simulator_framework}" "${verification_root}/Nux.xcframework" >/dev/null
    plutil -lint "${simulator_framework}/Info.plist" >/dev/null
    test "$(find "${simulator_framework}" -mindepth 1 -maxdepth 1 -exec basename {} \; | LC_ALL=C sort | paste -sd ' ' -)" \
        = "BUILD_INPUTS.json Info.plist LICENSE THIRD_PARTY_NOTICES.md ios-arm64-simulator"
    packaged_library="${simulator_framework}/ios-arm64-simulator/libnux_apple_product_extension-simulator.a"
    test "$(lipo -archs "${packaged_library}")" = "arm64"
    for header in module.modulemap nux_capi.generated.h nux_capi.h nux_capi_apple.h nux_machine.h nux_product_extension.h; do
        cmp "${headers_dir}/${header}" "${simulator_framework}/ios-arm64-simulator/Headers/${header}"
    done
    test "$(find "${simulator_framework}/ios-arm64-simulator/Headers" -mindepth 1 | wc -l | tr -d '[:space:]')" = 6
    rust_compiler="$(rustup which --toolchain "${rust_toolchain}" rustc)"
    rust_host="$("${rust_compiler}" -vV | sed -n 's/^host: //p')"
    rust_bin="$("${rust_compiler}" --print sysroot)/lib/rustlib/${rust_host}/bin"
    sections="$("${rust_bin}/llvm-readobj" --sections "${packaged_library}")"
    if grep -q 'Segment: __LLVM' <<< "${sections}"; then
        echo "embedded LLVM bitcode remains in ${packaged_library}" >&2
        exit 1
    fi
    "${rust_bin}/llvm-nm" -gjU "${packaged_library}" > "${verification_root}/symbols"
    python3 "${script_dir}/apple_runtime_contract.py" symbol-partitions \
        "${verification_root}/symbols" \
        "portable=${repo_root}/crates/nux-capi/exports-v4-portable.txt" \
        "appleExtension=${repo_root}/crates/nux-capi/exports-v4-apple-metal-extension.txt" \
        "productExtension=${repo_root}/crates/nux-apple-product-extension/exports-v1-product-extension.txt" \
        "machine=${repo_root}/crates/nux-machine-capi/exports-v1-machine.txt"
    "${rust_bin}/llvm-nm" -j "${packaged_library}" > "${verification_root}/all-symbols"
    python3 "${script_dir}/apple_runtime_contract.py" compiler-free "${verification_root}/all-symbols"
    python3 "${script_dir}/apple_runtime_contract.py" inputs \
        "${simulator_framework}/BUILD_INPUTS.json" "${build_inputs_hash}"
    strings "${packaged_library}" > "${verification_root}/provenance-strings"
    python3 "${script_dir}/apple_runtime_contract.py" slice-provenance \
        "${verification_root}/provenance-strings" "${metadata_path}" \
        "${simulator_framework}/BUILD_INPUTS.json" aarch64-apple-ios-sim

    printf 'Simulator only: %s\nMetadata: %s\n' "${simulator_archive}" "${metadata_path}"
    exit 0
fi

device_library="${stripped_root}/aarch64-apple-ios/libnux_apple_product_extension.a"
arm_simulator_library="${stripped_root}/aarch64-apple-ios-sim/libnux_apple_product_extension.a"
intel_simulator_library="${stripped_root}/x86_64-apple-ios/libnux_apple_product_extension.a"
arm_macos_library="${stripped_root}/aarch64-apple-darwin/libnux_apple_product_extension.a"
intel_macos_library="${stripped_root}/x86_64-apple-darwin/libnux_apple_product_extension.a"
simulator_library="${universal_root}/libnux_apple_product_extension-simulator.a"
macos_library="${universal_root}/libnux_apple_product_extension-macos.a"
lipo -create "${arm_simulator_library}" "${intel_simulator_library}" -output "${simulator_library}"
lipo -create "${arm_macos_library}" "${intel_macos_library}" -output "${macos_library}"

xcodebuild -create-xcframework \
    -library "${device_library}" -headers "${headers_dir}" \
    -library "${simulator_library}" -headers "${headers_dir}" \
    -library "${macos_library}" -headers "${headers_dir}" \
    -output "${full_framework}"
xcodebuild -create-xcframework \
    -library "${device_library}" -headers "${headers_dir}" \
    -library "${simulator_library}" -headers "${headers_dir}" \
    -output "${ios_framework}"

for framework in "${full_framework}" "${ios_framework}"; do
    cp "${repo_root}/LICENSE" "${framework}/LICENSE"
    cp "${repo_root}/THIRD_PARTY_NOTICES.md" "${framework}/THIRD_PARTY_NOTICES.md"
    cp "${build_inputs_path}" "${framework}/BUILD_INPUTS.json"
done
ditto -c -k --sequesterRsrc --keepParent "${full_framework}" "${full_archive}"
ditto -c -k --sequesterRsrc --keepParent "${ios_framework}" "${ios_archive}"
full_checksum="$(swift package compute-checksum "${full_archive}")"
ios_checksum="$(swift package compute-checksum "${ios_archive}")"

python3 - "${metadata_path}" "${runtime_version}" "${source_revision}" \
    "${contract_fingerprint}" "${build_inputs_hash}" "${full_checksum}" "${ios_checksum}" \
    "${luau_bytecode_version_min}" "${luau_bytecode_version_max}" <<'PY'
import json
import pathlib
import sys

(
    path,
    version,
    revision,
    fingerprint,
    inputs,
    full_checksum,
    ios_checksum,
    luau_min,
    luau_max,
) = sys.argv[1:]
full_targets = sorted([
    "aarch64-apple-darwin", "aarch64-apple-ios", "aarch64-apple-ios-sim",
    "x86_64-apple-darwin", "x86_64-apple-ios",
])
ios_targets = sorted([
    "aarch64-apple-ios", "aarch64-apple-ios-sim", "x86_64-apple-ios",
])
document = {
    "schemaVersion": 7,
    "runtimeVersion": version,
    "buildSourceRevision": revision,
    "releaseRevision": revision,
    "runtimeIdentity": f"{version}@{revision}",
    "contractFingerprint": fingerprint,
    "buildInputsHash": inputs,
    "luauBytecodeVersionMin": int(luau_min),
    "luauBytecodeVersionMax": int(luau_max),
    "artifacts": [
        {
            "kind": "full-apple",
            "archiveName": "Nux.xcframework.zip",
            "bundleName": "Nux.xcframework",
            "swiftPackageChecksum": full_checksum,
            "targets": full_targets,
        },
        {
            "kind": "ios-only",
            "archiveName": "Nux-iOS.xcframework.zip",
            "bundleName": "Nux.xcframework",
            "swiftPackageChecksum": ios_checksum,
            "targets": ios_targets,
        },
    ],
}
pathlib.Path(path).write_text(json.dumps(document, indent=2) + "\n")
PY

python3 "${script_dir}/apple_runtime_contract.py" distribution "${metadata_path}" --match-checkout
"${script_dir}/verify-nux-capi-xcframeworks.sh" \
    "${output_root}" "${metadata_path}" "${build_inputs_hash}" "${size_report_path}"

printf 'Full Apple: %s\niOS only: %s\nMetadata: %s\nSizes: %s\n' \
    "${full_archive}" "${ios_archive}" "${metadata_path}" "${size_report_path}"
