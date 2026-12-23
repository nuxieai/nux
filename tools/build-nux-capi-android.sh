#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd -P "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd -P "${script_dir}/.." && pwd -P)"
rust_toolchain="1.94.1"
ndk_version="29.0.14206865"
android_api="23"
features="android-vulkan,scripting,android-authored-wgsl,machine"
targets=(aarch64-linux-android x86_64-linux-android)
abis=(arm64-v8a x86_64)

plan_only=0
requested_output_root=""
output_given=0
nested_source_revision=""
nested_source_date_epoch=""
nested_rev_given=0
nested_epoch_given=0
expect_source_revision=""
expect_source_date_epoch=""
expect_rev_given=0
expect_epoch_given=0

while [[ $# -gt 0 ]]; do
    case "$1" in
        --plan)
            if [[ "${output_given}" -ne 0 || "${nested_rev_given}" -ne 0 || "${nested_epoch_given}" -ne 0 || "${expect_rev_given}" -ne 0 || "${expect_epoch_given}" -ne 0 || $# -ne 1 ]]; then
                echo "usage: $0 [output-directory] | --plan" >&2
                exit 2
            fi
            plan_only=1
            shift
            ;;
        --nested-source-revision)
            if [[ "${_NUXIE_POOL_NESTED:-}" != "1" ]]; then
                echo "--nested-source-revision is only allowed when _NUXIE_POOL_NESTED=1" >&2
                exit 2
            fi
            if [[ $# -lt 2 || "${nested_rev_given}" -ne 0 ]]; then
                echo "usage: $0 [output-directory] | --plan" >&2
                exit 2
            fi
            nested_source_revision="$2"
            nested_rev_given=1
            shift 2
            ;;
        --nested-source-date-epoch)
            if [[ "${_NUXIE_POOL_NESTED:-}" != "1" ]]; then
                echo "--nested-source-date-epoch is only allowed when _NUXIE_POOL_NESTED=1" >&2
                exit 2
            fi
            if [[ $# -lt 2 || "${nested_epoch_given}" -ne 0 ]]; then
                echo "usage: $0 [output-directory] | --plan" >&2
                exit 2
            fi
            nested_source_date_epoch="$2"
            nested_epoch_given=1
            shift 2
            ;;
        --expect-source-revision)
            if [[ $# -lt 2 || "${expect_rev_given}" -ne 0 ]]; then
                echo "usage: $0 [output-directory] | --plan" >&2
                exit 2
            fi
            expect_source_revision="$2"
            expect_rev_given=1
            shift 2
            ;;
        --expect-source-date-epoch)
            if [[ $# -lt 2 || "${expect_epoch_given}" -ne 0 ]]; then
                echo "usage: $0 [output-directory] | --plan" >&2
                exit 2
            fi
            expect_source_date_epoch="$2"
            expect_epoch_given=1
            shift 2
            ;;
        -*)
            echo "usage: $0 [output-directory] | --plan" >&2
            exit 2
            ;;
        *)
            if [[ "${output_given}" -ne 0 ]]; then
                echo "usage: $0 [output-directory] | --plan" >&2
                exit 2
            fi
            requested_output_root="$1"
            output_given=1
            shift
            ;;
    esac
done

if [[ "${plan_only}" -eq 1 ]]; then
    luau_bounds_json="$(python3 "${script_dir}/android_runtime_contract.py" luau-bytecode-bounds --repo-root "${repo_root}")"
    luau_bounds_range="$(printf '%s' "${luau_bounds_json}" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(str(d["luauBytecodeVersionMin"]) + "..=" + str(d["luauBytecodeVersionMax"]))')"
    printf '%s\n' \
        'artifact: NuxAndroid.zip' \
        "release-tag: $(python3 "${script_dir}/android_runtime_contract.py" release-tag)" \
        'root-package: nux-capi' \
        'rust-toolchain: 1.94.1' \
        'build-system: Bazel 9.3.0 / rules_rust 0.74.0' \
        'bazel-target: //crates/nux-capi:nux-capi__android__cdylib' \
        'android-ndk: 29.0.14206865' \
        'android-api: 23' \
        'targets: aarch64-linux-android x86_64-linux-android' \
        'abis: arm64-v8a x86_64' \
        'features: android-vulkan,scripting,android-authored-wgsl,machine' \
        "luau-bytecode-versions: ${luau_bounds_range}" \
        'archive-tree: THIRD_PARTY_NOTICES.md, include/nux_capi.generated.h, include/nux_machine.h, plus libnux_capi.so for each ABI' \
        'qualification: ABI5 layout/header/exports, machine header/exports, ELF architecture/DT_NEEDED/API 23 loader checks, 16-KiB LOAD alignment, compiler-free, provenance, checksums, size budget'
    exit 0
fi

if [[ "${nested_rev_given}" -ne "${nested_epoch_given}" ]]; then
    echo "--nested-source-revision and --nested-source-date-epoch must be provided together" >&2
    exit 2
fi
if [[ "${nested_rev_given}" -eq 1 && ( "${expect_rev_given}" -eq 1 || "${expect_epoch_given}" -eq 1 ) ]]; then
    echo "--nested-source-* and --expect-source-* are mutually exclusive" >&2
    exit 2
fi
if [[ "${expect_rev_given}" -eq 1 && ! "${expect_source_revision}" =~ ^[0-9a-f]{40}$ ]]; then
    echo "expected source revision is not a full Git SHA: ${expect_source_revision}" >&2
    exit 3
fi
if [[ "${expect_epoch_given}" -eq 1 && ! "${expect_source_date_epoch}" =~ ^[0-9]+$ ]]; then
    echo "expected source date epoch is not a non-negative integer: ${expect_source_date_epoch}" >&2
    exit 3
fi

if [[ "${output_given}" -eq 0 ]]; then
    requested_output_root="${repo_root}/target/nux-capi-android"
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

nested_metadata_mode=0
if [[ "${nested_rev_given}" -eq 1 ]]; then
    source_revision="${nested_source_revision}"
    source_date_epoch="${nested_source_date_epoch}"
    if [[ ! "${source_revision}" =~ ^[0-9a-f]{40}$ ]]; then
        echo "nested source revision is not a full Git SHA: ${source_revision}" >&2
        exit 3
    fi
    if [[ ! "${source_date_epoch}" =~ ^[0-9]+$ ]]; then
        echo "nested source date epoch is not a non-negative integer: ${source_date_epoch}" >&2
        exit 3
    fi
    nested_metadata_mode=1
else
    source_revision="$(git -C "${repo_root}" rev-parse --verify HEAD)"
    if [[ ! "${source_revision}" =~ ^[0-9a-f]{40}$ ]]; then
        echo "source revision is not a full Git SHA: ${source_revision}" >&2
        exit 3
    fi
    if [[ -n "$(git -C "${repo_root}" status --porcelain --untracked-files=all)" ]]; then
        echo "refusing to package a dirty runtime tree" >&2
        exit 4
    fi
    source_date_epoch="$(git -C "${repo_root}" show -s --format=%ct HEAD)"
    if [[ "${expect_rev_given}" -eq 1 && "${source_revision}" != "${expect_source_revision}" ]]; then
        echo "HEAD source revision changed from expected ${expect_source_revision} to ${source_revision}" >&2
        exit 4
    fi
    if [[ "${expect_epoch_given}" -eq 1 && "${source_date_epoch}" != "${expect_source_date_epoch}" ]]; then
        echo "HEAD source date epoch changed from expected ${expect_source_date_epoch} to ${source_date_epoch}" >&2
        exit 4
    fi
fi

for variable in \
    AR ARFLAGS CC CFLAGS CPPFLAGS CXX CXXFLAGS LD LDFLAGS LIBRARY_PATH \
    RANLIB RUSTC RUSTC_BOOTSTRAP RUSTC_LINKER RUSTC_WRAPPER \
    RUSTC_WORKSPACE_WRAPPER RUSTFLAGS CARGO_BUILD_RUSTFLAGS \
    CARGO_ENCODED_RUSTFLAGS CARGO_INCREMENTAL NUX_CAPI_UPDATE_HEADER
do
    if [[ -n "${!variable:-}" ]]; then
        echo "release build has unaudited compiler override: ${variable}" >&2
        exit 4
    fi
done
while IFS='=' read -r variable _; do
    case "${variable}" in
        CARGO_TARGET_*_LINKER|CARGO_TARGET_*_RUNNER|CARGO_TARGET_*_RUSTFLAGS|\
        HOST_AR|HOST_AR_*|HOST_CC|HOST_CC_*|HOST_CFLAGS|HOST_CFLAGS_*|\
        HOST_CXX|HOST_CXX_*|HOST_CXXFLAGS|HOST_CXXFLAGS_*|HOST_RANLIB|HOST_RANLIB_*|\
        TARGET_AR|TARGET_AR_*|TARGET_CC|TARGET_CC_*|TARGET_CFLAGS|TARGET_CFLAGS_*|\
        TARGET_CXX|TARGET_CXX_*|TARGET_CXXFLAGS|TARGET_CXXFLAGS_*|TARGET_RANLIB|TARGET_RANLIB_*|\
        AR_*|CC_*|CFLAGS_*|CXX_*|CXXFLAGS_*|RANLIB_*)
            echo "release build has unaudited target compiler override: ${variable}" >&2
            exit 4
            ;;
    esac
done < <(env)

ndk_root="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [[ -z "${ndk_root}" && -n "${ANDROID_HOME:-}" ]]; then
    ndk_root="${ANDROID_HOME}/ndk/${ndk_version}"
fi
if [[ -z "${ndk_root}" || ! -f "${ndk_root}/source.properties" ]]; then
    echo "set ANDROID_NDK_HOME to Android NDK ${ndk_version}" >&2
    exit 3
fi
resolved_ndk_root="$(cd -P "${ndk_root}" && pwd -P)"
actual_ndk_version="$(sed -n 's/^Pkg\.Revision[[:space:]]*=[[:space:]]*//p' "${resolved_ndk_root}/source.properties")"
if [[ "${actual_ndk_version}" != "${ndk_version}" ]]; then
    echo "Android NDK must be ${ndk_version}, found ${actual_ndk_version:-unknown}" >&2
    exit 3
fi

shopt -s nullglob
ndk_prebuilts=("${resolved_ndk_root}"/toolchains/llvm/prebuilt/*)
if [[ ${#ndk_prebuilts[@]} -ne 1 || ! -d "${ndk_prebuilts[0]}" ]]; then
    echo "Android NDK must expose exactly one host prebuilt" >&2
    exit 3
fi
ndk_prebuilt="$(cd -P "${ndk_prebuilts[0]}" && pwd -P)"
ndk_host_tag="$(basename "${ndk_prebuilt}")"
ndk_bin="${ndk_prebuilt}/bin"

export ANDROID_NDK_HOME="${resolved_ndk_root}"
export ANDROID_NDK_ROOT="${resolved_ndk_root}"

for path in \
    "${ndk_bin}/aarch64-linux-android${android_api}-clang" \
    "${ndk_bin}/x86_64-linux-android${android_api}-clang" \
    "${ndk_bin}/llvm-ar" \
    "${ndk_bin}/llvm-nm" \
    "${ndk_bin}/llvm-readelf" \
    "${ndk_bin}/llvm-strings" \
    "${ndk_bin}/llvm-strip"
do
    if [[ ! -f "${path}" ]]; then
        echo "pinned Android toolchain input is missing: ${path}" >&2
        exit 3
    fi
done

for relative in \
    crates/nux-capi/abi-layout-v5.json \
    crates/nux-capi/exports-v5-portable.txt \
    crates/nux-capi/exports-v5-apple-metal-extension.txt \
    crates/nux-capi/exports-v5-android-vulkan-extension.txt \
    crates/nux-capi/exports-v5-android-authored-wgsl-extension.txt \
    crates/nux-machine-capi/exports-v1-machine.txt \
    crates/nux-machine-capi/include/nux_machine.h
do
    if [[ ! -f "${repo_root}/${relative}" ]]; then
        echo "ABI-v5 release contract is missing: ${relative}" >&2
        exit 3
    fi
done

if [[ "${_NUXIE_POOL_NESTED:-}" != "1" && "${_NUXIE_LOCAL_FIRST_DECISION:-}" != "local" ]]; then
    dist_status=0
    python3 "${script_dir}/bazel_runtime_build.py" android-distribution \
        --repo-root "${repo_root}" \
        --output-root "${output_root}" \
        --source-revision "${source_revision}" \
        --source-date-epoch "${source_date_epoch}" \
        --ndk-root "${resolved_ndk_root}" || dist_status=$?
    if [[ "${dist_status}" -eq 0 ]]; then
        rm -rf "${output_root}/size-profiles"
        exit 0
    elif [[ "${dist_status}" -ne 10 ]]; then
        exit "${dist_status}"
    fi
fi

runtime_version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "${repo_root}/crates/nux-capi/Cargo.toml" | head -1)"
contract_fingerprint="$(python3 "${script_dir}/android_runtime_contract.py" fingerprint --repo-root "${repo_root}")"
rustc_version="$(python3 "${script_dir}/bazel_runtime_build.py" toolchain \
    --repo-root "${repo_root}" --label //crates/nux-capi:nux-capi__android__cdylib \
    --target aarch64-linux-android | python3 -c 'import json,sys; print(json.load(sys.stdin)["version"])')"

build_root="${output_root}/build"
prebuilt_root="${build_root}/prebuilt"
build_inputs="${build_root}/BUILD_INPUTS.json"
archive="${output_root}/NuxAndroid.zip"
metadata="${output_root}/NuxAndroid.json"
published_inputs="${output_root}/NuxAndroid-BUILD_INPUTS.json"
size_report="${output_root}/NuxAndroid-SIZE_REPORT.json"
size_profiles_dir="${output_root}/size-profiles"

rm -rf "${build_root}" "${size_profiles_dir}"
rm -f "${archive}" "${metadata}" "${published_inputs}" "${size_report}"
mkdir -p \
    "${prebuilt_root}/include" \
    "${prebuilt_root}/jniLibs/arm64-v8a" \
    "${prebuilt_root}/jniLibs/x86_64"

build_inputs_hash="$(
    python3 "${script_dir}/android_runtime_contract.py" inputs "${build_inputs}" \
        --repo-root "${repo_root}" \
        --source-revision "${source_revision}" \
        --runtime-version "${runtime_version}" \
        --source-date-epoch "${source_date_epoch}" \
        --ndk-root "${resolved_ndk_root}" \
        --ndk-host-tag "${ndk_host_tag}"
)"

for index in "${!targets[@]}"; do
    NUX_RUNTIME_SOURCE_REVISION="${source_revision}" \
    NUX_RUNTIME_BUILD_INPUTS_HASH="${build_inputs_hash}" \
    NUX_RUNTIME_CONTRACT_FINGERPRINT="${contract_fingerprint}" \
    NUX_RUNTIME_BUILD_PROFILE="release" \
    NUX_RUNTIME_RUSTC_VERSION="${rustc_version}" \
    NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE="nux-capi" \
        python3 "${script_dir}/bazel_runtime_build.py" build \
            --repo-root "${repo_root}" \
            --label //crates/nux-capi:nux-capi__android__cdylib \
            --target "${targets[index]}" \
            --output "${prebuilt_root}/jniLibs/${abis[index]}/libnux_capi.so"
done

cp "${repo_root}/THIRD_PARTY_NOTICES.md" \
    "${prebuilt_root}/THIRD_PARTY_NOTICES.md"
cp "${repo_root}/crates/nux-capi/include/nux_capi.generated.h" \
    "${prebuilt_root}/include/nux_capi.generated.h"
cp "${repo_root}/crates/nux-machine-capi/include/nux_machine.h" \
    "${prebuilt_root}/include/nux_machine.h"
if [[ "${NUX_SIZE_PROFILE:-0}" == "1" ]]; then
    mkdir -p "${size_profiles_dir}"
    for abi in "${abis[@]}"; do
        python3 "${script_dir}/size-breakdown.py" \
            "${prebuilt_root}/jniLibs/${abi}/libnux_capi.so" \
            --nm "${ndk_bin}/llvm-nm" \
            --json "${size_profiles_dir}/libnux_capi.${abi}.pre-strip.json" \
            --save-symbols "${size_profiles_dir}/libnux_capi.${abi}.pre-strip.symbols.txt" \
            --quiet
    done
fi
for abi in "${abis[@]}"; do
    # Verify no compiler-crate symbols were linked BEFORE llvm-strip removes local symbols.
    "${ndk_bin}/llvm-nm" -j "${prebuilt_root}/jniLibs/${abi}/libnux_capi.so" \
        > "${build_root}/pre-strip.${abi}.symbols.txt"
    python3 "${script_dir}/android_runtime_contract.py" compiler-free \
        "${build_root}/pre-strip.${abi}.symbols.txt"
    rm -f "${build_root}/pre-strip.${abi}.symbols.txt"
    "${ndk_bin}/llvm-strip" --strip-unneeded \
        "${prebuilt_root}/jniLibs/${abi}/libnux_capi.so"
    if [[ "${NUX_SIZE_PROFILE:-0}" == "1" ]]; then
        python3 "${script_dir}/size-breakdown.py" \
            "${prebuilt_root}/jniLibs/${abi}/libnux_capi.so" \
            --nm "${ndk_bin}/llvm-nm" \
            --json "${size_profiles_dir}/libnux_capi.${abi}.stripped.json" \
            --quiet
    fi
done

python3 "${script_dir}/android_runtime_contract.py" package \
    --repo-root "${repo_root}" \
    --artifact-root "${output_root}" \
    --prebuilt-root "${prebuilt_root}" \
    --build-inputs "${build_inputs}" \
    --source-revision "${source_revision}" \
    --runtime-version "${runtime_version}"
verify_args=(
    --repo-root "${repo_root}"
    --artifact-root "${output_root}"
    --ndk-root "${resolved_ndk_root}"
)
if [[ "${nested_metadata_mode}" -eq 1 ]]; then
    verify_args+=(--expected-source-revision "${source_revision}")
fi
python3 "${script_dir}/android_runtime_contract.py" verify "${verify_args[@]}"
# Render the publisher's release notes from this build's evidence now, so an
# evidence schema change fails the build rather than a publish after tagging.
release_notes_check="$(mktemp "${TMPDIR:-/tmp}/nux-android-release-notes.XXXXXX")"
python3 "${script_dir}/android_runtime_contract.py" release-notes \
    --artifact-root "${output_root}" "${release_notes_check}"
rm -f "${release_notes_check}"

printf 'Android archive: %s\nMetadata: %s\nBuild inputs: %s\nSizes: %s\n' \
    "${archive}" "${metadata}" "${published_inputs}" "${size_report}"
