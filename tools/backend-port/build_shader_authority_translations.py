#!/usr/bin/env python3
"""Generate exact compiled owners for every pinned shader source input."""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path


# Nuxie's fix to upstream's atomic image shader (docs/PORTING.md's
# image-rect-insets-each-axis), applied to its owner's verified bytes.
PATCHER = "tools/rive-runtime-patches/apply_patch.py"
PATCH = "tools/rive-runtime-patches/atomic-draw-image-rect-insets.patch"


@dataclass(frozen=True)
class Output:
    path: Path
    content: bytes


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser()
    parser.add_argument("--repo-root", type=Path, required=True)
    parser.add_argument(
        "--upstream-root", type=Path, required=True,
        help="a rive-runtime git repository holding every owner's pinned commit",
    )
    parser.add_argument("--check", action="store_true")
    return parser.parse_args()


def sha256(content: bytes) -> str:
    return hashlib.sha256(content).hexdigest()


def pinned_source(upstream: Path, commit: str, source_path: str) -> bytes:
    """An owner's source bytes at the upstream commit that owner pins.

    Owners pin several upstream commits, so no single checkout's working tree
    holds every owner's bytes; each is read from its own commit instead.
    """
    held = subprocess.run(
        ["git", "-C", str(upstream), "cat-file", "-e", f"{commit}^{{commit}}"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    if held.returncode != 0:
        raise ValueError(
            f"upstream root {upstream} does not hold commit {commit}, which the "
            f"owner of {source_path} pins; --upstream-root must be a rive-runtime "
            "git repository holding every owner's pinned commit"
        )
    shown = subprocess.run(
        ["git", "-C", str(upstream), "show", f"{commit}:{source_path}"],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    if shown.returncode != 0:
        detail = shown.stderr.decode(errors="replace").strip()
        raise ValueError(f"upstream commit {commit} has no {source_path}: {detail}")
    return shown.stdout


def load_patch(repo: Path):
    spec = importlib.util.spec_from_file_location("apply_patch", repo / PATCHER)
    patcher = importlib.util.module_from_spec(spec)
    # Its dataclasses resolve their annotations through sys.modules.
    sys.modules[spec.name] = patcher
    spec.loader.exec_module(patcher)
    return patcher, patcher.load(repo / PATCH)


def logical_line_count(content: bytes) -> int:
    return len(content.splitlines())


def rust_string(value: str) -> str:
    return '"' + value.replace("\\", "\\\\").replace('"', '\\"') + '"'


def target_content(owner: dict[str, str], snapshot_name: str, content: bytes) -> bytes:
    line_count = logical_line_count(content)
    text = f'''//! Exact generated-input translation of {owner["source_path"]}.
//!
//! Shader behavior is retained as the unchanged pinned byte program. Backend
//! compilers consume generated artifacts from this authority; no Rust or
//! legacy-WGPU shader is substituted here.

#![allow(dead_code)]

pub const PINNED_UPSTREAM_COMMIT: &str = {rust_string(owner["upstream_commit"])};
pub const PINNED_SOURCE_PATH: &str = {rust_string(owner["source_path"])};
pub const PINNED_SOURCE_SHA256: &str = {rust_string(owner["source_sha256"])};
pub const OWNERSHIP_UNIT: &str = {rust_string(owner["ownership_unit"])};
pub const PINNED_SOURCE_LINE_COUNT: usize = {line_count};
pub const PINNED_SOURCE_BYTE_COUNT: usize = {len(content)};
pub const PINNED_SOURCE: &[u8] = include_bytes!({rust_string("source/" + snapshot_name)});

const _: [(); PINNED_SOURCE_BYTE_COUNT] = [(); PINNED_SOURCE.len()];
'''
    return text.encode()


def render(repo: Path, upstream: Path) -> list[Output]:
    # The translated shader owners retain their own commits, source paths and
    # hashes. Reuse that executable provenance instead of a completed campaign
    # ledger: each owner's bytes are read at its own pinned commit.
    target_dir = repo / "crates/nux-renderer/src/mechanical_port/shader-build-authority"
    shader_owners = []
    for target in target_dir.glob("*__generated_input.rs"):
        text = target.read_text()
        def constant(name: str) -> str:
            match = re.search(rf'pub const {name}: &str = "([^"\n]+)";', text)
            if not match:
                raise ValueError(f"missing {name} in {target}")
            return match[1]
        shader_owners.append({
            "upstream_commit": constant("PINNED_UPSTREAM_COMMIT"),
            "source_path": constant("PINNED_SOURCE_PATH"),
            "source_sha256": constant("PINNED_SOURCE_SHA256"),
            "ownership_unit": constant("OWNERSHIP_UNIT"),
            "target_path": str(target.relative_to(repo)),
        })
    if len(shader_owners) != 83:
        raise ValueError(f"pinned shader source owner count drift: {len(shader_owners)} != 83")
    patcher, patched_files = load_patch(repo)
    unowned = set(patched_files) - {owner["source_path"] for owner in shader_owners}
    if unowned:
        raise ValueError(f"{PATCH} patches files no shader owner pins: {', '.join(sorted(unowned))}")
    outputs: list[Output] = []
    inventory_lines = [
        "//! @generated exact shader source-owner module inventory.",
        "#![allow(dead_code)]", "",
    ]
    for index, owner in enumerate(sorted(shader_owners, key=lambda row: row["source_path"])):
        content = pinned_source(upstream, owner["upstream_commit"], owner["source_path"])
        if sha256(content) != owner["source_sha256"]:
            raise ValueError(f"upstream shader source drift: {owner['source_path']}")
        if owner["source_path"] in patched_files:
            content = patcher.apply_bytes(patched_files[owner["source_path"]], content)
        target = repo / owner["target_path"]
        snapshot_name = f"{target.stem}.source"
        outputs.extend([
            Output(target_dir / "source" / snapshot_name, content),
            Output(target, target_content(owner, snapshot_name, content)),
        ])
        inventory_lines.extend([
            f'#[path = "shader-build-authority/{target.name}"]',
            f"mod shader_source_owner_{index:03d};", "",
        ])
    inventory = repo / "crates/nux-renderer/src/mechanical_port/backend_shader_authority_inventory.rs"
    outputs.append(Output(inventory, ("\n".join(inventory_lines)).encode()))
    return outputs


def main() -> int:
    args = parse_args()
    repo = args.repo_root.resolve()
    upstream = args.upstream_root.resolve()
    outputs = render(repo, upstream)
    stale = [output for output in outputs if not output.path.is_file() or output.path.read_bytes() != output.content]
    if args.check:
        if stale:
            print("backend shader authority translations are stale:", file=sys.stderr)
            for output in stale:
                print(f"- {output.path.relative_to(repo)}", file=sys.stderr)
            return 1
        print("backend shader authority translations clean: exact source owners")
        return 0
    for output in outputs:
        output.path.parent.mkdir(parents=True, exist_ok=True)
        output.path.write_bytes(output.content)
    print(f"wrote {len(outputs)} exact shader authority artifacts from translated source owners")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, KeyError) as error:
        print(f"backend shader authority generation failure: {error}", file=sys.stderr)
        raise SystemExit(1)
