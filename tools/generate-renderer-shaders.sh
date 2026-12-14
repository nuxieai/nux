#!/bin/bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
rive_runtime="${RIVE_RUNTIME_DIR:-/Users/levi/dev/oss/rive-runtime}"
source_shader_dir="$rive_runtime/renderer/src/shaders"
output_dir="${RENDERER_SHADER_OUTPUT_DIR:-$root/crates/nux-renderer/src/generated}"
requested_upstream_out="${RENDERER_SHADER_UPSTREAM_OUT:-}"
declared_manifest=""
if [[ "$#" == 2 && "$1" == "--declared-inputs" ]]; then
    declared_manifest="$2"
elif [[ "$#" != 0 ]]; then
    echo "usage: $0 [--declared-inputs manifest.json]" >&2
    exit 1
fi
if [[ -z "$declared_manifest" ]]; then
    export PATH="$HOME/.cargo/bin:$PATH"
fi
# Upstream's WGSL header minifier assigns short identifiers while iterating
# Python sets. Fix the hash seed so its compiler-input headers are byte-stable.
export PYTHONHASHSEED=0

expected_runtime_revision="67946b1396fad83f4c140a38daa43d33e9fd6763"
expected_naga_version="30.0.0"
expected_glslang_version="Glslang Version: 11:16.2.0"
expected_spirv_tools_version="SPIRV-Tools v2026.1 unknown hash, 2026-01-22T19:45:19+00:00"
expected_ply_version="3.11"

for tool in glslangValidator spirv-opt naga; do
    if ! command -v "$tool" >/dev/null; then
        echo "missing shader tool: $tool" >&2
        exit 1
    fi
done

if [[ -n "$declared_manifest" ]]; then
    python3 "$root/tools/shader-generation/verify_inputs.py" \
        --manifest "$declared_manifest" --source-root "$rive_runtime" \
        --revision "$expected_runtime_revision"
else
runtime_revision="$(git -C "$rive_runtime" rev-parse HEAD)"
if [[ "$runtime_revision" != "$expected_runtime_revision" ]]; then
    echo "wrong rive-runtime revision: expected $expected_runtime_revision, got $runtime_revision" >&2
    exit 1
fi
if ! git -C "$rive_runtime" diff --quiet HEAD -- renderer/src/shaders; then
    echo "rive-runtime shader sources have tracked or staged changes" >&2
    exit 1
fi
untracked_runtime_sources="$(
    git -C "$rive_runtime" ls-files --others --exclude-standard -- renderer/src/shaders \
        | grep -v '^renderer/src/shaders/out/' || true
)"
if [[ -n "$untracked_runtime_sources" ]]; then
    echo "rive-runtime shader sources have untracked inputs:" >&2
    printf '%s\n' "$untracked_runtime_sources" >&2
    exit 1
fi
if ! git -C "$root" diff --quiet HEAD -- tools/renderer-shaders tools/rive-runtime-patches; then
    echo "local shader sources or patches have tracked or staged changes" >&2
    exit 1
fi
untracked_local_sources="$(
    git -C "$root" ls-files --others --exclude-standard -- tools/renderer-shaders tools/rive-runtime-patches || true
)"
if [[ -n "$untracked_local_sources" ]]; then
    echo "local shader sources or patches have untracked inputs:" >&2
    printf '%s\n' "$untracked_local_sources" >&2
    exit 1
fi
fi

# Generation writes into the tree and must not dirty the reference checkout,
# so it works from an isolated copy of the verified inputs. That copy carries
# Nuxie's fix to upstream's atomic image shader (docs/PORTING.md's
# image-rect-insets-each-axis), whose patch refuses any atomic_draw.glsl but
# the pinned one.
shader_work="$(mktemp -d "${TMPDIR:-/tmp}/nux-renderer-shader-inputs.XXXXXX")"
trap 'rm -rf "$shader_work"' EXIT
mkdir -p "$shader_work/renderer/src"
cp -R "$source_shader_dir" "$shader_work/renderer/src/shaders"
python3 "$root/tools/rive-runtime-patches/apply_patch.py" --root "$shader_work" \
    "$root/tools/rive-runtime-patches/atomic-draw-image-rect-insets.patch"
shader_dir="$shader_work/renderer/src/shaders"
upstream_out="${requested_upstream_out:-$shader_dir/out/generated}"

naga_version="$(naga --version)"
glslang_version="$(glslangValidator --version | head -n 1)"
spirv_tools_version="$(spirv-opt --version 2>&1 | head -n 1)"
if [[ "$naga_version" != "$expected_naga_version" ]]; then
    echo "wrong naga version: expected $expected_naga_version, got $naga_version" >&2
    exit 1
fi
if [[ "$glslang_version" != "$expected_glslang_version" ]]; then
    echo "wrong glslangValidator version: expected '$expected_glslang_version', got '$glslang_version'" >&2
    exit 1
fi
if [[ "$spirv_tools_version" != "$expected_spirv_tools_version" ]]; then
    echo "wrong spirv-opt version: expected '$expected_spirv_tools_version', got '$spirv_tools_version'" >&2
    exit 1
fi

normalize_wgsl() {
    local path="$1"
    # WebGPU compatibility mode rejects `flat` (and `flat, first`). Rive's
    # flat varyings are constant across each primitive, so match upstream's
    # header generator and choose either provoking vertex explicitly.
    sed -E \
        -e 's/@interpolate\([[:space:]]*flat[[:space:]]*(,[[:space:]]*first[[:space:]]*)?\)/@interpolate(flat, either)/g' \
        -e 's/[[:space:]]+$//' \
        "$path" > "$path.tmp"
    mv "$path.tmp" "$path"
}

generate_clockwise_atomic_shader() {
    local source="$1"
    local stage="$2"
    local output="$3"
    local pls_impl="$4"
    shift 4

    local stem="$output_dir/${output%.wgsl}"
    local unoptimized="$stem.unoptimized.spv"
    local optimized="$stem.spv"
    local naga_stderr="$stem.naga.stderr"
    local source_path
    if [[ -f "$root/$source" ]]; then
        source_path="$root/$source"
    else
        source_path="$shader_dir/$source"
    fi
    local stage_define
    if [[ "$stage" == "vert" ]]; then
        stage_define="-DVERTEX"
    else
        stage_define="-DFRAGMENT"
    fi

    local pls_define="-DPLS_IMPL_$pls_impl"

    glslangValidator \
        -S "$stage" \
        "$stage_define" \
        -DTARGET_SPIRV \
        -DTARGET_WGSL \
        -DUSE_WEBGPU_SAMPLERS \
        -DFIXED_FUNCTION_COLOR_OUTPUT \
        "$pls_define" \
        -I"$upstream_out" \
        -V \
        "$@" \
        -o "$unoptimized" \
        "$source_path"
    spirv-opt --preserve-bindings --preserve-interface -O \
        "$unoptimized" -o "$optimized"
    if ! TERM=dumb naga --keep-coordinate-space "$optimized" "$output_dir/$output" \
        2>"$naga_stderr"; then
        cat "$naga_stderr" >&2
        return 1
    fi
    grep -v "Unknown decoration RelaxedPrecision" "$naga_stderr" >&2 || true
    normalize_wgsl "$output_dir/$output"
    rm -f "$unoptimized" "$optimized" "$naga_stderr"
}

ply_source="$rive_runtime/renderer/dependencies/dabeaz_ply_3.11"
export PYTHONPATH="$ply_source${PYTHONPATH:+:$PYTHONPATH}"
ply_version="$(python3 -c 'import ply; print(ply.__version__)')"
if [[ "$ply_version" != "$expected_ply_version" ]]; then
    echo "wrong ply version: expected $expected_ply_version, got $ply_version" >&2
    exit 1
fi

mkdir -p "$output_dir"
rm -f "$output_dir"/*.wgsl

make -C "$shader_dir" OUT="$upstream_out" wgsl
# Keep the pool's actual minifier identities visible when an overlay needs to
# follow a renamed upstream batch. These are diagnostics, not shader rewrites.
grep -E 'pixelLocalANGLE|pixelLocalLoadANGLE|pixelLocalStoreANGLE|gl_FragCoord|input_attachment_index' "$upstream_out/glsl.minified.glsl" || true
while IFS= read -r header; do
    source="${header%.hpp}.wgsl"
    make -C "$shader_dir" OUT="$upstream_out" "$source"
    output="$output_dir/$(basename "$source")"
    cp "$source" "$output"
    normalize_wgsl "$output"
done < <(find "$upstream_out/wgsl" -maxdepth 1 -name '*.hpp' | sort)

# Upstream does not currently emit WebGPU-flavored clockwiseAtomic modules.
# Compile its path/interior and borrowed-coverage sources with the same
# GLSL -> SPIR-V -> naga pipeline used by the regular WebGPU shader set. These
# modules intentionally remain separate from atomic_draw_*: their coverage
# buffer encoding and pass schedule are incompatible.
generate_clockwise_atomic_shader \
    spirv/draw_clockwise_atomic_path.main vert \
    clockwise_atomic_draw_path.webgpu_vert.wgsl STORAGE_BUFFER
generate_clockwise_atomic_shader \
    spirv/draw_clockwise_atomic_path.main frag \
    clockwise_atomic_draw_path.webgpu_fixedcolor_frag.wgsl STORAGE_BUFFER
generate_clockwise_atomic_shader \
    spirv/draw_clockwise_atomic_borrowed_coverage.frag frag \
    clockwise_atomic_draw_path_borrowed.webgpu_frag.wgsl STORAGE_BUFFER
generate_clockwise_atomic_shader \
    spirv/draw_clockwise_atomic_interior_triangles.main vert \
    clockwise_atomic_draw_interior_triangles.webgpu_vert.wgsl STORAGE_BUFFER
generate_clockwise_atomic_shader \
    spirv/draw_clockwise_atomic_interior_triangles.main frag \
    clockwise_atomic_draw_interior_triangles.webgpu_fixedcolor_frag.wgsl STORAGE_BUFFER
generate_clockwise_atomic_shader \
    spirv/draw_clockwise_atomic_borrowed_coverage_interior_triangles.frag frag \
    clockwise_atomic_draw_interior_triangles_borrowed.webgpu_frag.wgsl STORAGE_BUFFER
generate_clockwise_atomic_shader \
    tools/renderer-shaders/clockwise_atomic_path_webgpu.main frag \
    clockwise_atomic_draw_path_sampled_clip.webgpu_fixedcolor_frag.wgsl NONE
generate_clockwise_atomic_shader \
    tools/renderer-shaders/clockwise_atomic_path_webgpu.main frag \
    clockwise_atomic_draw_interior_triangles_sampled_clip.webgpu_fixedcolor_frag.wgsl NONE \
    -DCWA_INTERIOR_TRIANGLES
generate_clockwise_atomic_shader \
    spirv/draw_clockwise_atomic_clip.frag frag \
    clockwise_atomic_draw_clip.webgpu_fixedcolor_frag.wgsl SUBPASS_LOAD
generate_clockwise_atomic_shader \
    spirv/draw_clockwise_atomic_clip_interior_triangles.frag frag \
    clockwise_atomic_draw_clip_interior_triangles.webgpu_fixedcolor_frag.wgsl SUBPASS_LOAD

echo "generated $(find "$output_dir" -name '*.wgsl' | wc -l | tr -d ' ') WGSL modules"
