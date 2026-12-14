#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd -P "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd -P "${script_dir}/.." && pwd -P)"
expected_tag="$(python3 "${script_dir}/android_runtime_contract.py" release-tag)"

if [[ "${1:-}" == "--plan" ]]; then
    printf '%s\n' \
        '1. require clean source commit landed on origin/main' \
        "2. require local and remote ${expected_tag} tags at that source commit" \
        '3. verify ABI4, ELF, provenance, checksums, and size evidence' \
        '4. create a GitHub draft with the immutable archive and three evidence assets' \
        '5. download every draft asset and compare it byte-for-byte with the qualified local asset' \
        '6. verify the downloaded artifact independently' \
        '7. publish the already-verified draft without replacing any asset'
    exit 0
fi

release_tag="${1:-}"
artifact_root="${2:-${repo_root}/target/nux-capi-android}"
if [[ -z "${release_tag}" || $# -gt 2 ]]; then
    echo "usage: $0 ${expected_tag} [artifact-directory] | --plan" >&2
    exit 2
fi
if [[ "${release_tag}" != "${expected_tag}" ]]; then
    echo "release tag ${release_tag} does not match immutable ${expected_tag}" >&2
    exit 3
fi

archive="${artifact_root}/NuxRuntimeAndroid.zip"
metadata="${artifact_root}/NuxRuntimeAndroid.json"
build_inputs="${artifact_root}/NuxRuntimeAndroid-BUILD_INPUTS.json"
size_report="${artifact_root}/NuxRuntimeAndroid-SIZE_REPORT.json"
assets=("${archive}" "${metadata}" "${build_inputs}" "${size_report}")
for path in "${assets[@]}"; do
    if [[ ! -f "${path}" ]]; then
        echo "required Android release asset is missing: ${path}" >&2
        exit 3
    fi
done

source_revision="$(git -C "${repo_root}" rev-parse --verify HEAD)"
if [[ -n "$(git -C "${repo_root}" status --porcelain --untracked-files=all)" ]]; then
    echo "refusing to publish from a dirty runtime tree" >&2
    exit 4
fi
git -C "${repo_root}" fetch --no-tags origin refs/heads/main:refs/remotes/origin/main
main_revision="$(git -C "${repo_root}" rev-parse refs/remotes/origin/main)"
if ! git -C "${repo_root}" merge-base --is-ancestor "${source_revision}" "${main_revision}"; then
    echo "release source must have landed on origin/main" >&2
    exit 4
fi
tagged_revision="$(git -C "${repo_root}" rev-list -n 1 "refs/tags/${release_tag}")"
if [[ "${tagged_revision}" != "${source_revision}" ]]; then
    echo "local ${release_tag} does not resolve to the release source" >&2
    exit 4
fi
remote_tag_records="$(git -C "${repo_root}" ls-remote --exit-code origin \
    "refs/tags/${release_tag}" "refs/tags/${release_tag}^{}")"
remote_tag_revision="$(awk '$2 ~ /\^\{\}$/ { print $1 }' <<< "${remote_tag_records}")"
if [[ -z "${remote_tag_revision}" ]]; then
    remote_tag_revision="$(awk '$2 !~ /\^\{\}$/ { print $1 }' <<< "${remote_tag_records}")"
fi
if [[ "${remote_tag_revision}" != "${source_revision}" ]]; then
    echo "remote ${release_tag} does not resolve to the release source" >&2
    exit 4
fi

verify_cross_host_args=()
if [[ -L "${artifact_root}/build/cross-host-report.json" ]]; then
    echo "refusing symlinked cross-host report: ${artifact_root}/build/cross-host-report.json" >&2
    exit 4
elif [[ -f "${artifact_root}/build/cross-host-report.json" ]]; then
    verify_cross_host_args=(--cross-host-report "${artifact_root}/build/cross-host-report.json")
fi

python3 "${script_dir}/android_runtime_contract.py" verify \
    --repo-root "${repo_root}" \
    --artifact-root "${artifact_root}" \
    --release-revision "${source_revision}" \
    ${verify_cross_host_args[@]+"${verify_cross_host_args[@]}"}

if gh release view "${release_tag}" --repo nuxieai/nux >/dev/null 2>&1; then
    echo "release ${release_tag} already exists; immutable assets are never replaced" >&2
    exit 5
fi

notes="$(mktemp "${TMPDIR:-/tmp}/nuxie-android-release-notes.XXXXXX")"
downloads="$(mktemp -d "${TMPDIR:-/tmp}/nuxie-android-release-download.XXXXXX")"
cleanup() {
    rm -f "${notes}"
    rm -rf "${downloads}"
}
trap cleanup EXIT
python3 "${script_dir}/android_runtime_contract.py" release-notes \
    --artifact-root "${artifact_root}" "${notes}"

gh release create "${release_tag}" \
    "${archive}#NuxRuntimeAndroid.zip" \
    "${metadata}#NuxRuntimeAndroid.json" \
    "${build_inputs}#NuxRuntimeAndroid-BUILD_INPUTS.json" \
    "${size_report}#NuxRuntimeAndroid-SIZE_REPORT.json" \
    --repo nuxieai/nux \
    --draft \
    --verify-tag \
    --title "Nux Android runtime ${release_tag#android-runtime-v}" \
    --notes-file "${notes}"

for asset in \
    NuxRuntimeAndroid.zip \
    NuxRuntimeAndroid.json \
    NuxRuntimeAndroid-BUILD_INPUTS.json \
    NuxRuntimeAndroid-SIZE_REPORT.json
do
    gh release download "${release_tag}" \
        --repo nuxieai/nux \
        --dir "${downloads}" \
        --pattern "${asset}"
    cmp "${artifact_root}/${asset}" "${downloads}/${asset}"
done

python3 "${script_dir}/android_runtime_contract.py" verify \
    --repo-root "${repo_root}" \
    --artifact-root "${downloads}" \
    --release-revision "${source_revision}" \
    ${verify_cross_host_args[@]+"${verify_cross_host_args[@]}"}
gh release edit "${release_tag}" \
    --repo nuxieai/nux \
    --draft=false
echo "Published immutable ${release_tag} after download and independent verification"
