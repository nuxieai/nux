import copy
import io
import json
import os
import pathlib
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import tools.android_runtime_contract as android_runtime_contract
from tools.android_runtime_contract import ABIS
from tools.android_runtime_contract import ANDROID_API_LEVEL
from tools.android_runtime_contract import ANDROID_NDK_VERSION
from tools.android_runtime_contract import ARTIFACT_NAME
from tools.bazel_runtime_build import ANDROID_LABEL, BAZEL_VERSION
from tools.android_runtime_contract import CONTRACT_INPUTS
from tools.android_runtime_contract import ContractError
from tools.android_runtime_contract import DISTRIBUTION_INPUTS
from tools.android_runtime_contract import EXPECTED_FILES
from tools.android_runtime_contract import FEATURES
from tools.android_runtime_contract import RELEASE_TAG
from tools.android_runtime_contract import ROOT_RESOLVED_FEATURES
from tools.android_runtime_contract import RUST_TOOLCHAIN
from tools.android_runtime_contract import TARGETS
from tools.android_runtime_contract import TOOL_ROLES
from tools.android_runtime_contract import ZIP_TIMESTAMP
from tools.android_runtime_contract import canonical_json
from tools.android_runtime_contract import contract_fingerprint
from tools.android_runtime_contract import create_deterministic_zip
from tools.android_runtime_contract import export_partitions
from tools.android_runtime_contract import file_records
from tools.android_runtime_contract import layout_assertions
from tools.android_runtime_contract import luau_bytecode_version_bounds
from tools.android_runtime_contract import metadata_document
from tools.android_runtime_contract import parse_needed
from tools.android_runtime_contract import parse_nm_symbols
from tools.android_runtime_contract import release_notes
from tools.android_runtime_contract import sha256_bytes
from tools.android_runtime_contract import size_report
from tools.android_runtime_contract import validate_budget
from tools.android_runtime_contract import validate_build_inputs
from tools.android_runtime_contract import validate_compiler_free
from tools.android_runtime_contract import validate_cross_host_report
from tools.android_runtime_contract import validate_elf_header
from tools.android_runtime_contract import validate_headers
from tools.android_runtime_contract import validate_metadata
from tools.android_runtime_contract import validate_provenance
from tools.android_runtime_contract import validate_size_report
from tools.android_runtime_contract import validate_zip
from tools.android_runtime_contract import verify_artifact
from tools.android_runtime_contract import verify_cross_host_inputs
from tools.android_runtime_contract import verify_cross_host_report_outputs
from tools.android_runtime_contract import verify_current_inputs


REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]


def valid_inputs() -> dict[str, object]:
    return {
        "configuration": {
            "androidApiLevel": ANDROID_API_LEVEL,
            "androidNdk": ANDROID_NDK_VERSION,
            "androidNdkHostTag": "darwin-x86_64",
            "androidNdkSourcePropertiesSha256": "5" * 64,
            "buildEnvironment": {},
            "buildProfile": "release",
            "buildSystem": "bazel",
            "bazel": f"bazel {BAZEL_VERSION}",
            "bazelTarget": ANDROID_LABEL,
            "bazelPlatforms": {target: f"//bazel/platforms:{target}" for target in TARGETS},
            "bazelToolBinaries": {"bazel-launcher": "6" * 64},
            "python": "Python 3.14.0; zlib 1.3.1",
            "rustToolchain": RUST_TOOLCHAIN,
            "rustc": f"rustc {RUST_TOOLCHAIN} (b" + "2" * 39 + ")",
            "sourceDateEpoch": 1_800_000_000,
        },
        "features": FEATURES,
        "files": [
            {"path": path, "sha256": "1" * 64}
            for path in sorted(set(DISTRIBUTION_INPUTS))
        ],
        "packages": [{
            "name": "nux-capi", "version": "0.14.0", "source": None,
            "checksum": None, "lockEntryHash": None, "resolvedSourceHash": None,
            "manifestPath": "crates/nux-capi/Cargo.toml",
            "targets": {target: ROOT_RESOLVED_FEATURES for target in TARGETS},
        }],
        "rootPackage": "nux-capi",
        "runtimeVersion": "0.14.0",
        "rustLibraries": {target: "3" * 64 for target in TARGETS},
        "schemaVersion": 3,
        "sourceRevision": "a" * 40,
        "targets": TARGETS,
        "tools": [
            {
                "name": role,
                "role": role,
                "sha256": "4" * 64,
                "version": (
                    f"bazel {BAZEL_VERSION}"
                    if role in ("bazel-launcher", "bazel-server")
                    else f"rustc {RUST_TOOLCHAIN} (b" + "2" * 39 + ")"
                    if role == "rustc"
                    else "Python 3.14.0; zlib 1.3.1"
                    if role == "python"
                    else "version"
                ),
            }
            for role in sorted(TOOL_ROLES)
        ],
    }


def write_prebuilt(root: pathlib.Path) -> None:
    for index, relative in enumerate(EXPECTED_FILES):
        path = root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes((f"{index}:{relative}\n" * (index + 1)).encode())


def fake_elf(machine: int) -> bytes:
    value = bytearray(64)
    value[:7] = b"\x7fELF\x02\x01\x01"
    struct.pack_into("<HH", value, 16, 3, machine)
    return bytes(value)


def fake_elf_with_load_segments(
    machine: int, segments: list[tuple[int, int, int]]
) -> bytes:
    program_header_size = 56
    value = bytearray(64 + program_header_size * len(segments))
    value[:64] = fake_elf(machine)
    struct.pack_into("<Q", value, 32, 64)
    struct.pack_into("<HH", value, 54, program_header_size, len(segments))
    for index, (offset, virtual_address, alignment) in enumerate(segments):
        entry = 64 + index * program_header_size
        struct.pack_into("<I", value, entry, 1)
        struct.pack_into("<Q", value, entry + 8, offset)
        struct.pack_into("<Q", value, entry + 16, virtual_address)
        struct.pack_into("<Q", value, entry + 48, alignment)
    return bytes(value)


class BuildInputContractTests(unittest.TestCase):
    def test_exact_pinned_cut_passes(self) -> None:
        document = valid_inputs()
        encoded = canonical_json(document)
        self.assertEqual(validate_build_inputs(document, encoded), document)

    def test_every_pinned_dimension_fails_closed(self) -> None:
        mutations = (
            ("configuration", "androidApiLevel", 24),
            ("configuration", "androidNdk", "27.0.0"),
            ("configuration", "buildProfile", "release-size"),
            ("configuration", "bazel", "bazel 9.2.0"),
            ("configuration", "rustToolchain", "stable"),
        )
        for _, key, replacement in mutations:
            with self.subTest(key=key):
                document = valid_inputs()
                document["configuration"][key] = replacement
                with self.assertRaises(ContractError):
                    validate_build_inputs(document)
        for key, replacement in (
            ("features", ["android-vulkan", "scripting"]),
            ("targets", ["aarch64-linux-android"]),
            ("sourceRevision", "a" * 8),
        ):
            with self.subTest(key=key):
                document = valid_inputs()
                document[key] = replacement
                with self.assertRaises(ContractError):
                    validate_build_inputs(document)

    def test_manifest_requires_canonical_bytes_and_every_tool(self) -> None:
        document = valid_inputs()
        with self.assertRaisesRegex(ContractError, "canonical JSON"):
            validate_build_inputs(document, json.dumps(document, indent=2).encode())
        document = valid_inputs()
        document["tools"] = document["tools"][:-1]
        with self.assertRaisesRegex(ContractError, "exact tool set"):
            validate_build_inputs(document)


class DeterministicArchiveTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temporary = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.temporary.name)
        self.prebuilt = self.root / "prebuilt"
        write_prebuilt(self.prebuilt)

    def tearDown(self) -> None:
        self.temporary.cleanup()

    def test_same_tree_produces_identical_exact_three_file_zip(self) -> None:
        first = self.root / "first.zip"
        second = self.root / "second.zip"
        create_deterministic_zip(self.prebuilt, first)
        create_deterministic_zip(self.prebuilt, second)
        self.assertEqual(first.read_bytes(), second.read_bytes())
        contents = validate_zip(first)
        self.assertEqual(list(contents), list(EXPECTED_FILES))
        with zipfile.ZipFile(first) as archive:
            self.assertEqual(len(archive.infolist()), 5)
            for record in archive.infolist():
                self.assertEqual(record.date_time, ZIP_TIMESTAMP)
                self.assertEqual(stat.S_IMODE(record.external_attr >> 16), 0o644)

    def test_extra_tree_file_and_noncanonical_zip_fail(self) -> None:
        extra = self.prebuilt / "README"
        extra.write_text("not shipped")
        with self.assertRaisesRegex(ContractError, "artifact tree differs"):
            create_deterministic_zip(self.prebuilt, self.root / "extra.zip")

        malformed = self.root / "malformed.zip"
        with zipfile.ZipFile(malformed, "w") as archive:
            archive.writestr("../escape", b"x")
        with self.assertRaisesRegex(ContractError, "exact five-file tree"):
            validate_zip(malformed)


class AbiAndElfContractTests(unittest.TestCase):
    def test_layout_size_calls_are_android_exports(self):
        partitions = export_partitions(REPO_ROOT)
        self.assertIn("nux_player_layout_size", partitions["portable"])
        self.assertIn("nux_player_layout_size_set", partitions["portable"])
        self.assertIn("nux_player_set_global_view_model", partitions["portable"])
        self.assertIn("nux_player_trust_pointer_times", partitions["portable"])
        self.assertIn("nux_player_set_reduce_motion", partitions["portable"])
        self.assertIn("nux_player_set_drag_start_distance", partitions["portable"])
        self.assertIn("nux_file_set_value_markers", partitions["portable"])
        self.assertIn("nux_file_set_value_rules", partitions["portable"])
        self.assertIn("nux_file_set_rule_groups", partitions["portable"])
        self.assertIn("nux_file_set_value_rules_with_result", partitions["portable"])
        self.assertIn("nux_player_step_result_rule_report", partitions["portable"])
        self.assertIn("nux_player_step_result_rule_report_list_item", partitions["portable"])
        self.assertIn("nux_view_model_mutation_result_rule_report", partitions["portable"])
        self.assertIn("nux_view_model_mutation_result_rule_report_list_item", partitions["portable"])
        self.assertIn("nux_scene_writer_apply_commands", partitions["portable"])

    def test_contract_fingerprint_covers_header_layout_and_all_four_partitions(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            for relative in CONTRACT_INPUTS:
                path = root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(relative + "\n")
            baseline = contract_fingerprint(root)
            header = root / "crates/nux-capi/include/nux_capi.generated.h"
            header.write_text(header.read_text() + "changed\n")
            self.assertNotEqual(baseline, contract_fingerprint(root))

    def test_partition_inventory_rejects_unsorted_and_invalid_overlap(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory) / "crates/nux-capi"
            root.mkdir(parents=True)
            machine_root = pathlib.Path(directory) / "crates/nux-machine-capi"
            machine_root.mkdir(parents=True)
            files = {
                "exports-v4-portable.txt": "nux_a\n",
                "exports-v4-apple-metal-extension.txt": "nux_shared\n",
                "exports-v4-android-vulkan-extension.txt": "nux_shared\n",
                "exports-v4-android-authored-wgsl-extension.txt": "nux_wgsl\n",
            }
            for name, contents in files.items():
                (root / name).write_text(contents)
            (machine_root / "exports-v1-machine.txt").write_text("nux_machine_a\n")
            partitions = export_partitions(root.parents[1])
            self.assertEqual(partitions["portable"], ["nux_a"])
            self.assertEqual(partitions["machine"], ["nux_machine_a"])
            (root / "exports-v4-portable.txt").write_text("nux_z\nnux_a\n")
            with self.assertRaisesRegex(ContractError, "unique and sorted"):
                export_partitions(root.parents[1])
            (root / "exports-v4-portable.txt").write_text("nux_shared\n")
            with self.assertRaisesRegex(ContractError, "overlap"):
                export_partitions(root.parents[1])

    def test_elf64_architecture_is_exact(self) -> None:
        validate_elf_header(fake_elf(183), 183, "arm64")
        validate_elf_header(fake_elf(62), 62, "x86_64")
        with self.assertRaises(ContractError):
            validate_elf_header(fake_elf(62), 183, "wrong")

    def test_android_load_segments_require_16_kib_alignment(self) -> None:
        aligned = (
            "Elf file type is DYN (Shared object file)\n"
            "  LOAD 0x000000 0x0000000000000000 0x0000000000000000 "
            "0x001000 0x001000 R E 0x4000\n"
            "  LOAD 0x001000 0x0000000000005000 0x0000000000005000 "
            "0x000800 0x000800 RW  0x10000\n"
        )
        android_runtime_contract.validate_load_segment_alignment(aligned, "aligned.so")

        too_small = aligned.replace("0x4000", "0x1000", 1)
        with self.assertRaisesRegex(ContractError, "0x1000.*0x4000"):
            android_runtime_contract.validate_load_segment_alignment(
                too_small, "four-kib.so"
            )

    def test_android_load_segment_output_fails_closed(self) -> None:
        with self.assertRaisesRegex(ContractError, "no LOAD"):
            android_runtime_contract.validate_load_segment_alignment(
                "There are no program headers in this file.\n", "empty.so"
            )
        with self.assertRaisesRegex(ContractError, "malformed LOAD"):
            android_runtime_contract.validate_load_segment_alignment(
                "  LOAD definitely-not-a-program-header\n", "malformed.so"
            )

    def test_android_load_segments_reject_invalid_alignment_contracts(self) -> None:
        non_power_of_two = (
            "  LOAD 0x000000 0x0000000000000000 0x0000000000000000 "
            "0x001000 0x001000 R E 0x5000\n"
        )
        with self.assertRaisesRegex(ContractError, "0x5000.*power of two"):
            android_runtime_contract.validate_load_segment_alignment(
                non_power_of_two, "non-power.so"
            )

        incongruent = (
            "  LOAD 0x001000 0x0000000000000000 0x0000000000000000 "
            "0x001000 0x001000 R E 0x4000\n"
        )
        with self.assertRaisesRegex(ContractError, "not congruent modulo 0x4000"):
            android_runtime_contract.validate_load_segment_alignment(
                incongruent, "incongruent.so"
            )

    def test_real_elf_program_headers_are_qualified(self) -> None:
        aligned = fake_elf_with_load_segments(
            183, [(0x0000, 0x0000, 0x4000), (0x1000, 0x5000, 0x10000)]
        )
        android_runtime_contract.validate_elf_load_segments(aligned, "aligned.so")

        too_small = fake_elf_with_load_segments(183, [(0, 0, 0x1000)])
        with self.assertRaisesRegex(ContractError, "0x1000.*0x4000"):
            android_runtime_contract.validate_elf_load_segments(
                too_small, "four-kib.so"
            )

        truncated = aligned[:-1]
        with self.assertRaisesRegex(ContractError, "truncated ELF program-header"):
            android_runtime_contract.validate_elf_load_segments(truncated, "truncated.so")

    def test_compiler_free_validation_and_cli_fail_closed(self) -> None:
        validate_compiler_free("nux_player_create\nnux_machine_create\n")
        with self.assertRaisesRegex(ContractError, "empty"):
            validate_compiler_free("   \n\n")
        with self.assertRaisesRegex(ContractError, "forbidden compiler crate symbols"):
            validate_compiler_free("nux_player_create\n_ZN14primer_compile4emit17h0123456789abcdefE\n")
        for compiler_sym in (
            "_ZN17nux_luau_compiler7compile17h0123456789abcdefE",
            "_ZN12nux_luau_ast5parse17h0123456789abcdefE",
            "_ZN17nux_luau_bytecode6encode17h0123456789abcdefE",
            "_ZN15nux_luau_common4hash17h0123456789abcdefE",
            "_ZN20nuxie_scene_compiler5lower17h0123456789abcdefE",
            "_ZN14primer_web_dom12compile_plan17h0123456789abcdefE",
            "_ZN17rive_compiler_svg7compile17h0123456789abcdefE",
            "_ZN26scripted_resource_compiler5build17h0123456789abcdefE",
        ):
            with self.assertRaisesRegex(ContractError, "forbidden compiler crate symbols"):
                validate_compiler_free(f"nux_player_create\n{compiler_sym}\n")
        for pkg in (
            "nux-luau-common",
            "nuxie-scene-compiler",
            "primer-web-dom",
            "rive-compiler-svg",
            "scripted-resource-compiler",
        ):
            self.assertIn(pkg, android_runtime_contract.FORBIDDEN_COMPILER_PACKAGES)

        with tempfile.TemporaryDirectory() as directory:
            clean = pathlib.Path(directory) / "clean.txt"
            clean.write_text("nux_player_create\nnux_machine_create\n", encoding="utf-8")
            subprocess.run(
                [sys.executable, str(REPO_ROOT / "tools/android_runtime_contract.py"),
                 "compiler-free", str(clean)],
                check=True, capture_output=True, text=True,
            )
            leaked = pathlib.Path(directory) / "leaked.txt"
            leaked.write_text(
                "nux_player_create\n_ZN18rive_compiler_core7compile17h0123456789abcdefE\n",
                encoding="utf-8",
            )
            rejected = subprocess.run(
                [sys.executable, str(REPO_ROOT / "tools/android_runtime_contract.py"),
                 "compiler-free", str(leaked)],
                capture_output=True, text=True,
            )
            self.assertNotEqual(rejected.returncode, 0)
            self.assertIn("forbidden compiler crate symbols", rejected.stderr)

    def test_android_elf_api23_rejects_dt_rel_and_verneed_hash_mismatch(self) -> None:
        from tools import android_elf_api23

        api23_syms = android_elf_api23._load_android_api23_symbols()
        self.assertNotIn("__android_log_is_loggable_len", api23_syms["liblog.so"][""])
        self.assertIn(0x6000000F, android_elf_api23.DISALLOWED_POST_API23_DYNAMIC_TAGS)
        self.assertIn(0x6FFFE000, android_elf_api23.DISALLOWED_POST_API23_DYNAMIC_TAGS)
        self.assertNotIn(0x60000011, android_elf_api23.DISALLOWED_POST_API23_DYNAMIC_TAGS)
        self.assertNotIn(0x60000012, android_elf_api23.DISALLOWED_POST_API23_DYNAMIC_TAGS)

        def encode_sleb128(value: int) -> bytes:
            out = bytearray()
            while True:
                byte = value & 0x7F
                value >>= 7
                if (value == 0 and (byte & 0x40) == 0) or (value == -1 and (byte & 0x40) != 0):
                    out.append(byte)
                    return bytes(out)
                out.append(byte | 0x80)

        # Valid APS2 table with 2 R_AARCH64_RELATIVE (1027) relocations grouped by info & offset delta.
        valid_aps2 = b"".join([
            b"APS2",
            encode_sleb128(2),     # num_relocs
            encode_sleb128(0x100), # base offset
            encode_sleb128(2),     # group_size
            encode_sleb128(1 | 2 | 8),  # grouped_by_info | grouped_by_offset_delta | has_addend
            encode_sleb128(8),     # offset delta
            encode_sleb128(1027),  # R_AARCH64_RELATIVE
            encode_sleb128(0x10),  # addend 0
            encode_sleb128(0x20),  # addend 1
        ])
        self.assertEqual(
            android_elf_api23._decode_android_packed_rela_types(valid_aps2, "test.so"),
            {1027},
        )
        # LLD zero-padding suffix after layout convergence must be accepted, non-zero trailing bytes rejected.
        self.assertEqual(
            android_elf_api23._decode_android_packed_rela_types(valid_aps2 + b"\x00\x00\x00", "test.so"),
            {1027},
        )
        with self.assertRaisesRegex(ValueError, "non-zero trailing bytes"):
            android_elf_api23._decode_android_packed_rela_types(valid_aps2 + b"\x00\x01", "test.so")
        # Fully grouped APS2 entry with huge group_size must verify in O(1) without materializing entries.
        huge_grouped_aps2 = b"".join([
            b"APS2",
            encode_sleb128(10**9),     # num_relocs
            encode_sleb128(0x100),     # base offset
            encode_sleb128(10**9),     # group_size
            encode_sleb128(1 | 2),     # grouped_by_info | grouped_by_offset_delta (no per-entry bytes)
            encode_sleb128(8),         # offset delta
            encode_sleb128(1027),      # R_AARCH64_RELATIVE
        ])
        self.assertEqual(
            android_elf_api23._decode_android_packed_rela_types(huge_grouped_aps2, "test.so"),
            {1027},
        )
        # APS2 table containing a native TLS relocation (R_AARCH64_TLSDESC = 1031) must be rejected.
        tls_aps2 = b"".join([
            b"APS2",
            encode_sleb128(1),
            encode_sleb128(0x100),
            encode_sleb128(1),
            encode_sleb128(1),
            encode_sleb128(1031),
            encode_sleb128(8),
        ])
        tls_elf = fake_elf(183)
        tls_off = len(tls_elf)
        tls_buf = tls_elf + tls_aps2
        with self.assertRaisesRegex(ValueError, "native ELF TLS relocation R_AARCH64_TLSDESC"):
            android_elf_api23._validate_no_native_elf_tls(
                data=tls_buf,
                e_machine=183,
                sections=[
                    android_elf_api23._ElfSection(
                        sh_type=0x60000002,
                        sh_flags=0x2,
                        sh_offset=tls_off,
                        sh_size=len(tls_aps2),
                        sh_link=0,
                        sh_entsize=0,
                        sh_name=0,
                        sh_addr=0x1000,
                        sh_info=0,
                        sh_addralign=1,
                    )
                ],
                dt_rela=None,
                dt_relasz=None,
                dt_relaent=None,
                dt_rel=None,
                dt_relsz=None,
                dt_relent=None,
                dt_jmprel=None,
                dt_pltrelsz=None,
                dt_pltrel=None,
                label="test.so",
            )
        with self.assertRaisesRegex(ValueError, "APS2 magic"):
            android_elf_api23._decode_android_packed_rela_types(b"BAD!", "test.so")
        # Out-of-range 10-byte SLEB128 values (e.g. 2**64) must be rejected.
        with self.assertRaisesRegex(ValueError, "out-of-range 64-bit SLEB128"):
            android_elf_api23._decode_sleb128(b"\x80" * 9 + b"\x02", 0, "test.so")
        with self.assertRaisesRegex(ValueError, "out-of-range 64-bit SLEB128"):
            android_elf_api23._decode_sleb128(b"\x80" * 9 + b"\x7e", 0, "test.so")
        self.assertEqual(
            android_elf_api23._decode_sleb128(encode_sleb128((1 << 63) - 1), 0, "test.so")[0],
            (1 << 63) - 1,
        )
        self.assertEqual(
            android_elf_api23._decode_sleb128(encode_sleb128(-(1 << 63)), 0, "test.so")[0],
            -(1 << 63),
        )
        # Independent DT_RELA and DT_ANDROID_RELA dynamic tables are both accepted by Android API 23 linker.
        rela_entry = struct.pack("<QQq", 0x1000, 1027, 0)
        mixed_payload = rela_entry + valid_aps2
        ph_off = 64
        ph_size = 56
        rela_off = ph_off + ph_size
        aps2_off = rela_off + len(rela_entry)
        total_size = aps2_off + len(valid_aps2)
        mixed_hdr = bytearray(64)
        mixed_hdr[0:4] = b"\x7fELF"
        mixed_hdr[4:7] = bytes([2, 1, 1])
        struct.pack_into("<H", mixed_hdr, 16, 3)       # ET_DYN
        struct.pack_into("<H", mixed_hdr, 18, 183)     # EM_AARCH64
        struct.pack_into("<Q", mixed_hdr, 32, ph_off)  # e_phoff
        struct.pack_into("<HH", mixed_hdr, 54, ph_size, 1)  # e_phentsize, e_phnum
        pt_load = struct.pack("<IIQQQQQQ", 1, 4, 0, 0, 0, total_size, total_size, 0x4000)
        mixed_buf = bytes(mixed_hdr) + pt_load + mixed_payload
        android_elf_api23._validate_no_native_elf_tls(
            data=mixed_buf,
            e_machine=183,
            sections=[],
            dt_rela=rela_off,
            dt_relasz=len(rela_entry),
            dt_relaent=24,
            dt_android_rela=aps2_off,
            dt_android_relasz=len(valid_aps2),
            dt_rel=None,
            dt_relsz=None,
            dt_relent=None,
            dt_jmprel=None,
            dt_pltrelsz=None,
            dt_pltrel=None,
            label="test.so",
        )
        # Overstated DT_ANDROID_RELASZ / p_filesz past EOF must be rejected rather than silently truncated.
        overstated_pt_load = struct.pack(
            "<IIQQQQQQ", 1, 4, 0, 0, 0, total_size + 1, total_size + 1, 0x4000
        )
        overstated_buf = bytes(mixed_hdr) + overstated_pt_load + mixed_payload
        with self.assertRaisesRegex(ValueError, "exceeds ELF file size"):
            android_elf_api23._validate_no_native_elf_tls(
                data=overstated_buf,
                e_machine=183,
                sections=[],
                dt_rela=None,
                dt_relasz=None,
                dt_relaent=None,
                dt_android_rela=aps2_off,
                dt_android_relasz=len(valid_aps2) + 1,
                dt_rel=None,
                dt_relsz=None,
                dt_relent=None,
                dt_jmprel=None,
                dt_pltrelsz=None,
                dt_pltrel=None,
                label="test.so",
            )

        empty_elf = fake_elf(183)
        with self.assertRaisesRegex(ValueError, "DT_REL relocations are unsupported"):
            android_elf_api23._validate_no_native_elf_tls(
                data=empty_elf,
                e_machine=183,
                sections=[],
                dt_rela=None,
                dt_relasz=None,
                dt_relaent=None,
                dt_rel=0x1000,
                dt_relsz=16,
                dt_relent=16,
                dt_jmprel=None,
                dt_pltrelsz=None,
                dt_pltrel=None,
                label="test.so",
            )
        with self.assertRaisesRegex(ValueError, "invalid DT_PLTREL"):
            android_elf_api23._validate_no_native_elf_tls(
                data=empty_elf,
                e_machine=183,
                sections=[],
                dt_rela=None,
                dt_relasz=None,
                dt_relaent=None,
                dt_rel=None,
                dt_relsz=None,
                dt_relent=None,
                dt_jmprel=0x1000,
                dt_pltrelsz=16,
                dt_pltrel=17,
                label="test.so",
            )
        with self.assertRaisesRegex(ValueError, "allocated SHT_REL section is unsupported"):
            android_elf_api23._validate_no_native_elf_tls(
                data=empty_elf,
                e_machine=183,
                sections=[
                    android_elf_api23._ElfSection(
                        sh_type=9,
                        sh_flags=0x2,
                        sh_offset=0x1000,
                        sh_size=16,
                        sh_link=0,
                        sh_entsize=16,
                        sh_name=0,
                        sh_addr=0x1000,
                        sh_info=0,
                        sh_addralign=8,
                    )
                ],
                dt_rela=None,
                dt_relasz=None,
                dt_relaent=None,
                dt_rel=None,
                dt_relsz=None,
                dt_relent=None,
                dt_jmprel=None,
                dt_pltrelsz=None,
                dt_pltrel=None,
                label="test.so",
            )

        # Build a minimal ELF buffer with 1 PT_LOAD + VERNEED/VERNAUX having a bad vna_hash.
        dynstr = b"\x00libc.so\x00LIBC\x00"
        vn_file = dynstr.index(b"libc.so")
        vna_name = dynstr.index(b"LIBC")
        buf = bytearray(0x200)
        buf[:7] = b"\x7fELF\x02\x01\x01"
        struct.pack_into("<HH", buf, 16, 3, 183)
        struct.pack_into("<Q", buf, 32, 64)
        struct.pack_into("<HH", buf, 54, 56, 1)
        # PT_LOAD mapping [0, 0x200) -> vaddr [0, 0x200)
        struct.pack_into("<IIQQQQQQ", buf, 64, 1, 5, 0, 0, 0, 0x200, 0x200, 0x4000)
        verneed_off = 0x100
        # Elf64_Verneed(vn_version=1, vn_cnt=1, vn_file, vn_aux=16, vn_next=0)
        struct.pack_into("<HHIII", buf, verneed_off, 1, 1, vn_file, 16, 0)
        # Elf64_Vernaux with deliberately wrong vna_hash
        bad_hash = android_elf_api23._elf_sysv_hash("LIBC") ^ 1
        struct.pack_into("<IHHII", buf, verneed_off + 16, bad_hash, 0, 2, vna_name, 0)
        with self.assertRaisesRegex(ValueError, "VERNEED hash mismatch"):
            android_elf_api23._validate_elf_verneed(
                bytes(buf), verneed_off, 1, dynstr, [], "test.so"
            )
        # With the exact SysV hash it passes.
        good_hash = android_elf_api23._elf_sysv_hash("LIBC")
        struct.pack_into("<IHHII", buf, verneed_off + 16, good_hash, 0, 2, vna_name, 0)
        parsed = android_elf_api23._validate_elf_verneed(
            bytes(buf), verneed_off, 1, dynstr, [], "test.so"
        )
        self.assertEqual(parsed, {2: ("libc.so", "LIBC")})

        # Unsupported x86_64 dynamic relocation types (R_X86_64_COPY=5, R_X86_64_TPOFF32=23) fail closed.
        for bad_rtype in (5, 23):
            rel_buf = bytearray(0x200)
            rel_buf[:7] = b"\x7fELF\x02\x01\x01"
            struct.pack_into("<HH", rel_buf, 16, 3, 62)
            struct.pack_into("<Q", rel_buf, 32, 64)
            struct.pack_into("<HH", rel_buf, 54, 56, 1)
            struct.pack_into("<IIQQQQQQ", rel_buf, 64, 1, 5, 0, 0, 0, 0x200, 0x200, 0x4000)
            # Single Elf64_Rela at 0x100 with r_info = bad_rtype
            struct.pack_into("<QQq", rel_buf, 0x100, 0, bad_rtype, 0)
            with self.assertRaisesRegex(ValueError, "unsupported Android API 23 dynamic relocation type"):
                android_elf_api23._validate_no_native_elf_tls(
                    data=bytes(rel_buf),
                    e_machine=62,
                    sections=[],
                    dt_rela=0x100,
                    dt_relasz=24,
                    dt_relaent=24,
                    dt_rel=None,
                    dt_relsz=None,
                    dt_relent=None,
                    dt_jmprel=None,
                    dt_pltrelsz=None,
                    dt_pltrel=None,
                    label="test.so",
                )

    def test_every_packaged_shared_library_is_alignment_qualified(self) -> None:
        aligned = (
            "  LOAD 0x000000 0x0000000000000000 0x0000000000000000 "
            "0x001000 0x001000 R E 0x4000\n"
        )
        outputs = {
            path: aligned for path in EXPECTED_FILES if path.endswith(".so")
        }
        android_runtime_contract.validate_packaged_load_segment_alignments(outputs)

        bad_so = dict(outputs)
        bad_path = "jniLibs/x86_64/libnux_capi.so"
        bad_so[bad_path] = aligned.replace("0x4000", "0x1000")
        with self.assertRaisesRegex(
            ContractError, r"x86_64/libnux_capi\.so.*0x1000.*0x4000"
        ):
            android_runtime_contract.validate_packaged_load_segment_alignments(
                bad_so
            )

        missing = dict(outputs)
        del missing[bad_path]
        with self.assertRaisesRegex(ContractError, "missing=.*libnux_capi"):
            android_runtime_contract.validate_packaged_load_segment_alignments(missing)

    def test_dynamic_dependencies_and_exports_parse_exactly(self) -> None:
        needed = parse_needed(
            "0x1 (NEEDED) Shared library: [libc++_shared.so]\n"
            "0x1 (NEEDED) Shared library: [libc.so]\n"
        )
        self.assertEqual(needed, {"libc++_shared.so", "libc.so"})
        symbols = parse_nm_symbols(
            "0000 T nux_file_import\n0001 T unrelated\n0002 T nux_player_step\n"
        )
        self.assertEqual(symbols, {"nux_file_import", "nux_player_step"})

    def test_committed_android_header_exports_focus_step_accessors(self) -> None:
        header = REPO_ROOT / "crates/nux-capi/include/nux_capi.generated.h"
        selected = subprocess.run(
            ["clang", "-E", "-P", "-D__ANDROID__", "-DNUX_CAPI_ANDROID_VULKAN",
             "-DNUX_CAPI_ANDROID_AUTHORED_WGSL", "-x", "c", str(header)],
            check=True, capture_output=True, text=True,
        ).stdout
        exports = validate_headers(
            header.read_text(), selected, export_partitions(REPO_ROOT)
        )
        self.assertTrue({
            "nux_player_focus_state", "nux_player_step_result_focus_input",
        }.issubset(exports))

    def test_full_and_android_selected_header_unions_are_distinct_and_exact(self) -> None:
        partitions = {
            "portable": ["nux_portable"],
            "androidVulkan": ["nux_android"],
            "androidAuthoredWgsl": ["nux_wgsl"],
            "appleMetal": ["nux_apple"],
        }
        raw = (
            "#define NUX_CAPI_ABI_VERSION 4\n"
            "void nux_portable(void); void nux_android(void);\n"
            "void nux_wgsl(void); void nux_apple(void);\n"
        )
        selected = "void nux_portable(void); void nux_android(void); void nux_wgsl(void);\n"
        self.assertEqual(
            validate_headers(raw, selected, partitions),
            {"nux_portable", "nux_android", "nux_wgsl"},
        )
        with self.assertRaisesRegex(ContractError, "ABI version 4"):
            validate_headers(raw.replace("VERSION 4", "VERSION 3"), selected, partitions)

    def test_layout_oracle_covers_full_header_but_emits_android_selected_types(self) -> None:
        raw = (
            "typedef struct NuxCommon { unsigned value; } NuxCommon;\n"
            "typedef struct NuxAppleOnly { void *device; } NuxAppleOnly;\n"
        )
        selected = "typedef struct NuxCommon { unsigned value; } NuxCommon;\n"
        oracle = {
            "schemaVersion": 1,
            "dataModel": "apple-lp64",
            "types": [
                {
                    "name": "NuxAppleOnly",
                    "size": 8,
                    "alignment": 8,
                    "fields": [{"name": "device", "offset": 0}],
                },
                {
                    "name": "NuxCommon",
                    "size": 4,
                    "alignment": 4,
                    "fields": [{"name": "value", "offset": 0}],
                },
            ],
        }
        source = layout_assertions(raw, oracle, selected)
        self.assertIn("sizeof(NuxCommon)", source)
        self.assertNotIn("sizeof(NuxAppleOnly)", source)
        oracle["types"][1]["fields"][0]["name"] = "wrong"
        with self.assertRaisesRegex(ContractError, "fields differ"):
            layout_assertions(raw, oracle, selected)


class EvidenceContractTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temporary = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.temporary.name)
        prebuilt = self.root / "prebuilt"
        write_prebuilt(prebuilt)
        self.archive = self.root / ARTIFACT_NAME
        create_deterministic_zip(prebuilt, self.archive)
        self.contents = validate_zip(self.archive)
        self.records = file_records(self.contents)
        self.inputs = valid_inputs()
        self.input_bytes = canonical_json(self.inputs)
        self.fingerprint = "b" * 64
        self.metadata = metadata_document(
            runtime_version="0.14.0",
            source_revision="a" * 40,
            fingerprint=self.fingerprint,
            build_inputs_hash=sha256_bytes(self.input_bytes),
            archive=self.archive,
            records=self.records,
        )
        self.budget = {
            "schemaVersion": 1,
            "releaseTag": RELEASE_TAG,
            "maximums": {
                "archiveBytes": self.archive.stat().st_size + 100,
                "expandedBytes": sum(record["sizeBytes"] for record in self.records) + 100,
                "fileBytes": {
                    record["path"]: record["sizeBytes"] + 100
                    for record in self.records
                },
            },
        }

    def tearDown(self) -> None:
        self.temporary.cleanup()

    def test_metadata_binds_every_byte_and_full_source_revision(self) -> None:
        validate_metadata(
            self.metadata,
            archive=self.archive,
            records=self.records,
            build_inputs=self.inputs,
            build_inputs_hash=sha256_bytes(self.input_bytes),
            fingerprint=self.fingerprint,
            release_revision="a" * 40,
        )
        changed = copy.deepcopy(self.metadata)
        changed["buildSourceRevision"] = "a" * 8
        with self.assertRaisesRegex(ContractError, "full lowercase"):
            validate_metadata(
                changed,
                archive=self.archive,
                records=self.records,
                build_inputs=self.inputs,
                build_inputs_hash=sha256_bytes(self.input_bytes),
                fingerprint=self.fingerprint,
                release_revision=None,
            )
        changed = copy.deepcopy(self.metadata)
        changed["artifact"]["files"][0]["sha256"] = "c" * 64
        with self.assertRaisesRegex(ContractError, "exact bytes"):
            validate_metadata(
                changed,
                archive=self.archive,
                records=self.records,
                build_inputs=self.inputs,
                build_inputs_hash=sha256_bytes(self.input_bytes),
                fingerprint=self.fingerprint,
                release_revision=None,
            )

    def test_metadata_emits_and_validates_luau_bytecode_version_bounds(self) -> None:
        live_min, live_max = luau_bytecode_version_bounds(REPO_ROOT)
        self.assertGreaterEqual(live_min, 1)
        self.assertLessEqual(live_min, live_max)
        self.assertLessEqual(live_max, 255)
        self.assertEqual(self.metadata["luauBytecodeVersionMin"], live_min)
        self.assertEqual(self.metadata["luauBytecodeVersionMax"], live_max)
        self.assertEqual(self.metadata["schemaVersion"], 2)
        validate_metadata(
            self.metadata,
            archive=self.archive,
            records=self.records,
            build_inputs=self.inputs,
            build_inputs_hash=sha256_bytes(self.input_bytes),
            fingerprint=self.fingerprint,
            release_revision="a" * 40,
            expected_luau_bytecode_bounds=(live_min, live_max),
        )
        legacy_schema = copy.deepcopy(self.metadata)
        legacy_schema["schemaVersion"] = 1
        with self.assertRaisesRegex(ContractError, "wrong schema"):
            validate_metadata(
                legacy_schema,
                archive=self.archive,
                records=self.records,
                build_inputs=self.inputs,
                build_inputs_hash=sha256_bytes(self.input_bytes),
                fingerprint=self.fingerprint,
                release_revision=None,
            )
        different_max = live_max + 1 if live_max < 255 else live_max - 1
        with self.assertRaisesRegex(ContractError, "do not match"):
            validate_metadata(
                self.metadata,
                archive=self.archive,
                records=self.records,
                build_inputs=self.inputs,
                build_inputs_hash=sha256_bytes(self.input_bytes),
                fingerprint=self.fingerprint,
                release_revision="a" * 40,
                expected_luau_bytecode_bounds=(
                    min(live_min, different_max),
                    max(live_min, different_max),
                ),
            )
        for key in ("luauBytecodeVersionMin", "luauBytecodeVersionMax"):
            with self.subTest(missing=key):
                missing = copy.deepcopy(self.metadata)
                del missing[key]
                with self.assertRaisesRegex(ContractError, "incomplete or unknown schema"):
                    validate_metadata(
                        missing,
                        archive=self.archive,
                        records=self.records,
                        build_inputs=self.inputs,
                        build_inputs_hash=sha256_bytes(self.input_bytes),
                        fingerprint=self.fingerprint,
                        release_revision=None,
                    )
        for field, bad_value in (
            ("luauBytecodeVersionMin", 0),
            ("luauBytecodeVersionMin", -1),
            ("luauBytecodeVersionMin", 256),
            ("luauBytecodeVersionMin", True),
            ("luauBytecodeVersionMin", "3"),
            ("luauBytecodeVersionMax", 0),
            ("luauBytecodeVersionMax", False),
            ("luauBytecodeVersionMax", 256),
            ("luauBytecodeVersionMax", 11.0),
        ):
            with self.subTest(field=field, bad_value=bad_value):
                mutated = copy.deepcopy(self.metadata)
                mutated[field] = bad_value
                with self.assertRaisesRegex(ContractError, field):
                    validate_metadata(
                        mutated,
                        archive=self.archive,
                        records=self.records,
                        build_inputs=self.inputs,
                        build_inputs_hash=sha256_bytes(self.input_bytes),
                        fingerprint=self.fingerprint,
                        release_revision=None,
                    )
        inverted = copy.deepcopy(self.metadata)
        inverted["luauBytecodeVersionMin"] = 12
        inverted["luauBytecodeVersionMax"] = 11
        with self.assertRaisesRegex(ContractError, "must be <="):
            validate_metadata(
                inverted,
                archive=self.archive,
                records=self.records,
                build_inputs=self.inputs,
                build_inputs_hash=sha256_bytes(self.input_bytes),
                fingerprint=self.fingerprint,
                release_revision=None,
            )
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            mod_rs = root / "crates/nux-luau-vm/src/bytecode/mod.rs"
            mod_rs.parent.mkdir(parents=True)
            mod_rs.write_text(
                "\n".join(
                    [
                        "// pub const VERSION_MIN: u8 = 99;",
                        "/* nested /* comment */ pub const VERSION_MAX: u8 = 99; */",
                        'const QUOTE: char = \'"\';',
                        'const DOC: &str = "pub const VERSION_MIN: u8 = 98;";',
                        'const RAW: &str = r#"/* still raw */ pub const VERSION_MAX: u8 = 98;"#;',
                        "pub const VERSION_MIN: u8 /* inline */ = 4; // floor",
                        "pub const VERSION_MAX: u8 = /* nested /* ok */ */ 12; /* ceiling */",
                    ]
                )
                + "\n"
            )
            self.assertEqual(luau_bytecode_version_bounds(root), (4, 12))
            mod_rs.write_text(
                "/* unterminated\npub const VERSION_MIN: u8 = 3;\npub const VERSION_MAX: u8 = 11;\n"
            )
            with self.assertRaisesRegex(ContractError, "unterminated block comment"):
                luau_bytecode_version_bounds(root)
        self.assertIn(
            "tools/luau_bytecode_contract.py",
            android_runtime_contract.DISTRIBUTION_INPUTS,
        )
        self.assertIn(
            "crates/nux-luau-vm/src/bytecode/mod.rs",
            android_runtime_contract.DISTRIBUTION_INPUTS,
        )
        # package_artifact must refuse stale BUILD_INPUTS.json whose VM source hash differs from checkout
        # before creating any archive or receipt files.
        stale_inputs_path = self.root / "stale-build-inputs.json"
        stale_inputs_path.write_bytes(self.input_bytes)
        out_dir = self.root / "stale-package-out"
        with self.assertRaisesRegex(ContractError, "does not match checkout"):
            android_runtime_contract.package_artifact(
                repo_root=REPO_ROOT,
                artifact_root=out_dir,
                prebuilt_root=self.root / "prebuilt",
                build_inputs_path=stale_inputs_path,
                source_revision=self.inputs["sourceRevision"],
                runtime_version=self.inputs["runtimeVersion"],
            )
        self.assertFalse(out_dir.exists())

    def test_size_budget_reports_headroom_and_fails_overage(self) -> None:
        budget = validate_budget(self.budget)
        encoded_budget = (json.dumps(budget) + "\n").encode()
        report = size_report(
            self.archive, self.records, budget, sha256_bytes(encoded_budget)
        )
        validate_size_report(
            report,
            budget,
            sha256_bytes(encoded_budget),
            self.archive,
            self.records,
        )
        smaller_budget = copy.deepcopy(budget)
        smaller_budget["maximums"]["archiveBytes"] = 1
        oversized = size_report(
            self.archive,
            self.records,
            smaller_budget,
            sha256_bytes(encoded_budget),
        )
        with self.assertRaisesRegex(ContractError, "aggregate"):
            validate_size_report(
                oversized,
                smaller_budget,
                sha256_bytes(encoded_budget),
                self.archive,
                self.records,
            )

    def test_embedded_provenance_is_exact(self) -> None:
        expected = {
            "schemaVersion": 6,
            "rootPackage": "nux-capi",
            "runtimeVersion": "0.14.0",
            "buildSourceRevision": "a" * 40,
            "target": "aarch64-linux-android",
            "profile": "release",
            "features": "android-vulkan,android-authored-wgsl,scripting,machine",
            "rustc": self.inputs["configuration"]["rustc"],
            "buildInputsHash": self.metadata["buildInputsHash"],
            "contractFingerprint": self.metadata["contractFingerprint"],
        }
        strings = "prefix\n" + json.dumps(expected, separators=(",", ":")) + "\nsuffix\n"
        validate_provenance(
            strings,
            metadata=self.metadata,
            build_inputs=self.inputs,
            target="aarch64-linux-android",
        )
        with self.assertRaisesRegex(ContractError, "exactly one"):
            validate_provenance(
                strings + strings,
                metadata=self.metadata,
                build_inputs=self.inputs,
                target="aarch64-linux-android",
            )

    def release_evidence(self) -> dict[str, object]:
        budget = validate_budget(self.budget)
        encoded_budget = (json.dumps(budget) + "\n").encode()
        return size_report(self.archive, self.records, budget, sha256_bytes(encoded_budget))

    def test_release_notes_render_from_the_current_build_input_schema(self) -> None:
        sizes = self.release_evidence()
        notes = release_notes(self.metadata, self.inputs, sizes)
        luau_min, luau_max = luau_bytecode_version_bounds(REPO_ROOT)
        for expected in (
            f"Nux Android {self.metadata['artifactVersion']}",
            f"Source: `{'a' * 40}`",
            f"- Rust {RUST_TOOLCHAIN}",
            f"- Bazel {BAZEL_VERSION} (`{ANDROID_LABEL}`)",
            f"- Android NDK {ANDROID_NDK_VERSION}",
            f"- Android API {ANDROID_API_LEVEL}",
            f"- ABIs: {', '.join(ABIS)}",
            f"- Features: {', '.join(FEATURES)}",
            f"- Luau bytecode versions: {luau_min}..={luau_max}",
            f"Archive bytes: {self.archive.stat().st_size}",
            f"Archive SHA-256: `{self.metadata['artifact']['sha256']}`",
        ):
            self.assertIn(expected, notes)
        self.assertNotIn("cargo-ndk", notes)
        # Notes read the configuration only through the build-input contract,
        # so evidence from another schema fails before any release draft.
        retired = copy.deepcopy(self.inputs)
        retired["configuration"]["cargoNdk"] = "cargo-ndk 4.1.2"
        with self.assertRaisesRegex(ContractError, "configuration"):
            release_notes(self.metadata, retired, sizes)

    def test_release_notes_cli_reads_the_release_assets_the_publisher_uploads(self) -> None:
        assets = self.root / "assets"
        assets.mkdir()
        (assets / android_runtime_contract.METADATA_NAME).write_text(json.dumps(self.metadata))
        (assets / android_runtime_contract.BUILD_INPUTS_NAME).write_bytes(self.input_bytes)
        (assets / android_runtime_contract.SIZE_REPORT_NAME).write_text(
            json.dumps(self.release_evidence())
        )
        output = self.root / "notes.md"
        subprocess.run(
            [sys.executable, str(REPO_ROOT / "tools/android_runtime_contract.py"),
             "release-notes", "--artifact-root", str(assets), str(output)],
            check=True, capture_output=True, text=True,
        )
        self.assertEqual(
            output.read_text(),
            release_notes(self.metadata, self.inputs, self.release_evidence()),
        )


class PipelineContractTests(unittest.TestCase):
    def test_committed_budget_is_a_frozen_exact_tree_budget(self) -> None:
        budget = validate_budget(
            json.loads((REPO_ROOT / "tools/android-runtime-size-budget-v4.json").read_text())
        )
        self.assertEqual(budget["releaseTag"], RELEASE_TAG)
        self.assertEqual(list(budget["maximums"]["fileBytes"]), list(EXPECTED_FILES))

    def test_builder_plan_exposes_every_pinned_dimension(self) -> None:
        self.assertEqual(ANDROID_NDK_VERSION, "29.0.14206865")
        plan = subprocess.run(
            [str(REPO_ROOT / "tools/build-nux-capi-android.sh"), "--plan"],
            check=True,
            capture_output=True,
            text=True,
        ).stdout
        luau_min, luau_max = luau_bytecode_version_bounds(REPO_ROOT)
        for expected in (
            "NuxAndroid.zip",
            RELEASE_TAG,
            "Rust".lower(),
            "1.94.1",
            "9.3.0",
            ANDROID_LABEL,
            "29.0.14206865",
            "android-api: 23",
            "arm64-v8a x86_64",
            "android-vulkan,scripting,android-authored-wgsl,machine",
            "THIRD_PARTY_NOTICES.md",
            f"luau-bytecode-versions: {luau_min}..={luau_max}",
            "ABI4",
            "DT_NEEDED",
        ):
            self.assertIn(expected, plan.lower() if expected == "rust" else plan)

    def test_release_tag_cli_and_publisher_reject_an_old_cut(self) -> None:
        tag = subprocess.run(
            [sys.executable, str(REPO_ROOT / "tools/android_runtime_contract.py"), "release-tag"],
            check=True, capture_output=True, text=True,
        ).stdout.strip()
        self.assertEqual(tag, "nux-android-v0.14.0")
        with tempfile.TemporaryDirectory() as directory:
            rejected = subprocess.run(
                [str(REPO_ROOT / "tools/publish-nux-capi-android-release.sh"),
                 "nux-android-v0.4.3", directory],
                capture_output=True, text=True,
            )
            self.assertEqual(rejected.returncode, 3)
            self.assertIn("does not match immutable " + tag, rejected.stderr)
            candidate = subprocess.run(
                [str(REPO_ROOT / "tools/publish-nux-capi-android-release.sh"), tag, directory],
                capture_output=True, text=True,
            )
            self.assertEqual(candidate.returncode, 3)
            self.assertIn("required Android release asset is missing", candidate.stderr)

    def test_publisher_orders_draft_download_verify_before_publish(self) -> None:
        publisher = (REPO_ROOT / "tools/publish-nux-capi-android-release.sh").read_text()
        self.assertIn("rev-parse refs/remotes/origin/main", publisher)
        self.assertIn("ls-remote --exit-code origin", publisher)
        self.assertIn("gh release create", publisher)
        self.assertIn("--draft", publisher)
        self.assertIn("gh release download", publisher)
        self.assertIn("cmp ", publisher)
        self.assertIn("--draft=false", publisher)
        self.assertLess(publisher.index("gh release create"), publisher.index("gh release download"))
        self.assertLess(publisher.index("gh release download"), publisher.rindex(" verify "))
        self.assertLess(publisher.rindex(" verify "), publisher.index("--draft=false"))

    def test_builder_and_publisher_render_notes_through_the_contract(self) -> None:
        notes_command = 'android_runtime_contract.py" release-notes'
        publisher = (REPO_ROOT / "tools/publish-nux-capi-android-release.sh").read_text()
        self.assertIn(notes_command, publisher)
        self.assertNotIn("configuration[", publisher)
        self.assertLess(publisher.index(notes_command), publisher.index("gh release create"))
        builder = (REPO_ROOT / "tools/build-nux-capi-android.sh").read_text()
        self.assertIn(notes_command, builder)
        self.assertLess(builder.index('android_runtime_contract.py" verify'), builder.index(notes_command))

    def test_publisher_forwards_retained_cross_host_report_to_both_verify_calls(self) -> None:
        publisher = (REPO_ROOT / "tools/publish-nux-capi-android-release.sh").read_text()
        self.assertIn('${artifact_root}/build/cross-host-report.json', publisher)
        self.assertIn('--cross-host-report "${artifact_root}/build/cross-host-report.json"', publisher)
        self.assertEqual(publisher.count('${verify_cross_host_args[@]+"${verify_cross_host_args[@]}"}'), 2)

    def test_builder_rejects_nested_flags_outside_nested_execution(self) -> None:
        env = {k: v for k, v in os.environ.items() if k != "_NUXIE_POOL_NESTED"}
        for flag, value in (
            ("--nested-source-revision", "a" * 40),
            ("--nested-source-date-epoch", "1700000000"),
        ):
            with self.subTest(flag=flag):
                rejected = subprocess.run(
                    [str(REPO_ROOT / "tools/build-nux-capi-android.sh"), flag, value],
                    env=env,
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(rejected.returncode, 2)
                self.assertIn("_NUXIE_POOL_NESTED=1", rejected.stderr)

        partial = subprocess.run(
            [str(REPO_ROOT / "tools/build-nux-capi-android.sh"), "--nested-source-revision", "a" * 40],
            env=dict(env, _NUXIE_POOL_NESTED="1"),
            capture_output=True,
            text=True,
        )
        self.assertEqual(partial.returncode, 2)
        self.assertIn("must be provided together", partial.stderr)


class CrossHostAndNestedVerificationTests(unittest.TestCase):
    @staticmethod
    def _write_homelab_receipt(
        repo: pathlib.Path,
        run_id: str,
        report_bytes: bytes,
        *,
        call_id: str = "fc-modal-test-1",
        exit_code: int = 0,
        embed_as_symlink: bool = False,
    ) -> tuple[pathlib.Path, pathlib.Path]:
        run_dir = repo / ".nuxie/homelab" / run_id
        run_dir.mkdir(parents=True, exist_ok=True)
        tarball_path = run_dir / "result.tar.gz"
        buffer = io.BytesIO()
        with tarfile.open(fileobj=buffer, mode="w:gz") as archive:
            info = tarfile.TarInfo("evidence/report.json")
            if embed_as_symlink:
                info.type = tarfile.SYMTYPE
                info.linkname = "/etc/passwd"
                archive.addfile(info)
            else:
                info.size = len(report_bytes)
                archive.addfile(info, io.BytesIO(report_bytes))
        tarball_bytes = buffer.getvalue()
        tarball_path.write_bytes(tarball_bytes)
        receipt = {
            "runId": run_id,
            "exitCode": exit_code,
            "callId": call_id,
            "resultSha256": sha256_bytes(tarball_bytes),
        }
        receipt_path = run_dir / "modal-result.json"
        receipt_path.write_text(json.dumps(receipt), encoding="utf-8")
        return receipt_path, tarball_path

    def _build_fixture(self, root: pathlib.Path):
        repo = root / "repo"
        repo.mkdir()
        (repo / "src.rs").write_text("pub fn ok() {}\n", encoding="utf-8")
        subprocess.run(["git", "-C", str(repo), "init", "-q"], check=True)
        subprocess.run(["git", "-C", str(repo), "config", "user.email", "test@example.invalid"], check=True)
        subprocess.run(["git", "-C", str(repo), "config", "user.name", "Test"], check=True)
        subprocess.run(["git", "-C", str(repo), "add", "src.rs"], check=True)
        commit_env = dict(
            os.environ,
            GIT_AUTHOR_DATE="1700000000 +0000",
            GIT_COMMITTER_DATE="1700000000 +0000",
        )
        subprocess.run(["git", "-C", str(repo), "commit", "-q", "-m", "init"], env=commit_env, check=True)
        head = subprocess.check_output(["git", "-C", str(repo), "rev-parse", "--verify", "HEAD"], text=True).strip()
        epoch = int(subprocess.check_output(["git", "-C", str(repo), "show", "-s", "--format=%ct", "HEAD"], text=True).strip())

        ndk = root / "ndk/29.0.14206865"
        local_prebuilt = ndk / "toolchains/llvm/prebuilt/darwin-x86_64"
        local_prebuilt.mkdir(parents=True)
        (ndk / "source.properties").write_text(f"Pkg.Revision = {ANDROID_NDK_VERSION}\n", encoding="utf-8")

        document = valid_inputs()
        document["sourceRevision"] = head
        document["configuration"]["sourceDateEpoch"] = epoch
        document["configuration"]["androidNdkHostTag"] = "linux-x86_64"
        document["configuration"]["rustc"] = (
            f"rustc {RUST_TOOLCHAIN} (e408947bf) host: x86_64-unknown-linux-gnu release: {RUST_TOOLCHAIN}"
        )
        document["files"] = [{"path": "src.rs", "sha256": sha256_bytes((repo / "src.rs").read_bytes())}]

        artifact_root = root / "artifacts"
        artifact_root.mkdir()
        outputs = {}
        for filename in (
            android_runtime_contract.ARTIFACT_NAME,
            android_runtime_contract.METADATA_NAME,
            android_runtime_contract.BUILD_INPUTS_NAME,
            android_runtime_contract.SIZE_REPORT_NAME,
        ):
            payload = f"artifact-bytes-{filename}".encode("utf-8")
            (artifact_root / filename).write_bytes(payload)
            outputs[f"products/{filename}"] = sha256_bytes(payload)

        run_id = "11111111-2222-4333-8444-abcdef012345"
        report_data = {
            "schema": "nuxie-android-distribution-result.v1",
            "runId": run_id,
            "exitCode": 0,
            "invocation": {
                "platform": "linux",
                "sourceRevision": head,
                "sourceDateEpoch": epoch,
                "ndkVersion": ANDROID_NDK_VERSION,
            },
            "hostAdmission": {"owner": "modal"},
            "outputs": outputs,
        }
        report_path = root / "report.json"
        report_bytes = json.dumps(report_data).encode("utf-8")
        report_path.write_bytes(report_bytes)
        self._write_homelab_receipt(repo, run_id, report_bytes)
        return repo, ndk, local_prebuilt, artifact_root, document, report_path, report_data

    def test_cross_host_verification_passes_on_matching_linux_evidence_and_fails_closed_on_mismatches(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory).resolve()
            repo, ndk, local_prebuilt, artifact_root, document, report_path, report_data = self._build_fixture(root)

            # Valid Linux-attested cross-host evidence authenticated by local homelab receipt passes.
            report = validate_cross_host_report(report_path, repo_root=repo, artifact_root=artifact_root)
            verify_cross_host_report_outputs(artifact_root, report)
            verify_cross_host_inputs(repo, document, ndk, local_prebuilt, report)

            # Trusted homelab receipts must be completely separate from imported artifact_root trees,
            # including case-insensitive APFS aliases and matching filesystem (st_dev, st_ino) identities.
            run_id = report_data["runId"]
            other_homelab = repo / ".nuxie/homelab/other-run/products"
            other_homelab.mkdir(parents=True)
            for overlapping_root in (
                repo,
                repo.parent,
                repo / ".nuxie",
                repo / ".nuxie/homelab",
                repo / ".nuxie/homelab" / run_id,
                repo / ".nuxie/homelab" / run_id / "products",
                other_homelab,
            ):
                with self.subTest(overlapping_root=str(overlapping_root)):
                    with self.assertRaisesRegex(ContractError, "must be separate from trusted homelab receipts"):
                        validate_cross_host_report(report_path, repo_root=repo, artifact_root=overlapping_root)

            # Case-insensitive filesystem alias (e.g. APFS .NUXIE/HOMELAB) when supported by host FS.
            upper_homelab = repo / ".NUXIE/HOMELAB"
            if upper_homelab.exists():
                with self.assertRaisesRegex(ContractError, "must be separate from trusted homelab receipts"):
                    validate_cross_host_report(report_path, repo_root=repo, artifact_root=upper_homelab)

            # Portable (st_dev, st_ino) identity overlap check (works on both case-sensitive Linux & APFS,
            # without calling Path.resolve() inside the patched os.stat hook which recurses on Python 3.12).
            alias_dir = root / "aliased-homelab"
            alias_dir.mkdir()
            expected_alias_str = os.path.normpath(str(alias_dir.resolve()))
            homelab_stat = os.stat(repo / ".nuxie/homelab")
            real_stat = os.stat

            def fake_stat(path, *args, **kwargs):
                if os.path.normpath(os.fspath(path)) == expected_alias_str:
                    return homelab_stat
                return real_stat(path, *args, **kwargs)

            with patch("tools.bazel_runtime_build.os.stat", side_effect=fake_stat):
                with self.assertRaisesRegex(ContractError, "must be separate from trusted homelab receipts"):
                    validate_cross_host_report(report_path, repo_root=repo, artifact_root=alias_dir)

            # Symlink report is rejected.
            link = root / "report-link.json"
            link.symlink_to(report_path)
            with self.assertRaisesRegex(ContractError, "ordinary file"):
                validate_cross_host_report(link, repo_root=repo)

            # Missing/extra/bad outputs, bad runId, missing owner, wrong platform, wrong schema, non-zero exitCode fail closed.
            for patch_fn, pattern in (
                (lambda r: r.update(schema="other.v1"), "unexpected cross-host distribution report schema"),
                (lambda r: r.update(exitCode=1), "non-zero exitCode"),
                (lambda r: r.pop("runId"), "canonical UUID"),
                (lambda r: r.update(runId="not-a-uuid"), "invalid runId"),
                (lambda r: r.update(runId=r["runId"].upper()), "canonical UUID"),
                (lambda r: r["invocation"].update(platform="macos"), "must execute on 'linux'"),
                (lambda r: r["hostAdmission"].update(owner=""), "missing verified hostAdmission\\.owner"),
                (lambda r: r.pop("outputs"), "missing outputs map"),
                (lambda r: r["outputs"].pop("products/NuxAndroid.zip"), "differ from expected 4 assets"),
                (lambda r: r["outputs"].update({"products/extra.bin": "a" * 64}), "differ from expected 4 assets"),
                (lambda r: r["outputs"].update({"products/NuxAndroid.zip": "not-a-sha"}), "SHA-256"),
            ):
                with self.subTest(pattern=pattern):
                    bad = copy.deepcopy(report_data)
                    patch_fn(bad)
                    bad_path = root / "bad-report.json"
                    bad_path.write_text(json.dumps(bad), encoding="utf-8")
                    with self.assertRaisesRegex(ContractError, pattern):
                        validate_cross_host_report(bad_path, repo_root=repo)

            # Receipt authentication failures:
            # 1. Forged report with valid schema & UUID but no local .nuxie/homelab/<runId>/ directory.
            forged = copy.deepcopy(report_data)
            forged["runId"] = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
            forged_path = root / "forged-report.json"
            forged_path.write_text(json.dumps(forged), encoding="utf-8")
            with self.assertRaisesRegex(ContractError, "not authenticated by local homelab run directory"):
                validate_cross_host_report(forged_path, repo_root=repo)

            # 2. Report differs by 1 byte from evidence/report.json inside result.tar.gz.
            modified_report = root / "one-byte-off.json"
            modified_report.write_bytes(report_path.read_bytes() + b"\n")
            with self.assertRaisesRegex(ContractError, "differs byte-for-byte from authenticated evidence/report\\.json"):
                validate_cross_host_report(modified_report, repo_root=repo)

            # 3. Missing modal-result.json, mismatched resultSha256, missing result.tar.gz, symlink member in tarball.
            run_id = report_data["runId"]
            receipt_path = repo / ".nuxie/homelab" / run_id / "modal-result.json"
            tarball_path = repo / ".nuxie/homelab" / run_id / "result.tar.gz"
            original_receipt = receipt_path.read_bytes()
            original_tarball = tarball_path.read_bytes()
            try:
                receipt_path.unlink()
                with self.assertRaisesRegex(ContractError, "modal-result\\.json is missing"):
                    validate_cross_host_report(report_path, repo_root=repo)

                receipt_path.write_bytes(original_receipt)
                tarball_path.write_bytes(original_tarball + b"x")
                with self.assertRaisesRegex(ContractError, "result\\.tar\\.gz SHA-256 mismatch"):
                    validate_cross_host_report(report_path, repo_root=repo)

                tarball_path.unlink()
                with self.assertRaisesRegex(ContractError, "result\\.tar\\.gz is missing"):
                    validate_cross_host_report(report_path, repo_root=repo)

                self._write_homelab_receipt(repo, run_id, report_path.read_bytes(), embed_as_symlink=True)
                with self.assertRaisesRegex(ContractError, "ordinary regular file"):
                    validate_cross_host_report(report_path, repo_root=repo)

                # 4. Authenticated Beam receipts (beam-result.json) pass with provider=="beam" and non-empty vmId,
                # and reject missing vmId, wrong provider, or simultaneous modal+beam receipts.
                self._write_homelab_receipt(repo, run_id, report_path.read_bytes())
                beam_receipt_path = repo / ".nuxie/homelab" / run_id / "beam-result.json"
                tarball_sha = sha256_bytes(tarball_path.read_bytes())
                beam_receipt = {
                    "runId": run_id,
                    "exitCode": 0,
                    "provider": "beam",
                    "vmId": "vm-test-1234",
                    "resultSha256": tarball_sha,
                }
                beam_receipt_path.write_text(json.dumps(beam_receipt), encoding="utf-8")
                with self.assertRaisesRegex(ContractError, "both modal-result\\.json and beam-result\\.json"):
                    validate_cross_host_report(report_path, repo_root=repo)

                receipt_path.unlink()
                validated_beam = validate_cross_host_report(report_path, repo_root=repo)
                self.assertEqual(validated_beam["runId"], run_id)

                beam_receipt_path.write_text(
                    json.dumps({**beam_receipt, "vmId": "   "}), encoding="utf-8"
                )
                with self.assertRaisesRegex(ContractError, "missing non-empty vmId"):
                    validate_cross_host_report(report_path, repo_root=repo)

                beam_receipt_path.write_text(
                    json.dumps({**beam_receipt, "provider": "other"}), encoding="utf-8"
                )
                with self.assertRaisesRegex(ContractError, "provider 'beam'"):
                    validate_cross_host_report(report_path, repo_root=repo)

                beam_receipt_path.unlink()
            finally:
                beam_receipt_path = repo / ".nuxie/homelab" / run_id / "beam-result.json"
                if beam_receipt_path.exists() or beam_receipt_path.is_symlink():
                    beam_receipt_path.unlink()
                receipt_path.write_bytes(original_receipt)
                tarball_path.write_bytes(original_tarball)

            # Tampering with any of the 4 artifact files fails verify_cross_host_report_outputs.
            for filename in (
                android_runtime_contract.ARTIFACT_NAME,
                android_runtime_contract.METADATA_NAME,
                android_runtime_contract.BUILD_INPUTS_NAME,
                android_runtime_contract.SIZE_REPORT_NAME,
            ):
                with self.subTest(tampered=filename):
                    target = artifact_root / filename
                    original = target.read_bytes()
                    target.write_bytes(original + b"tampered")
                    try:
                        with self.assertRaisesRegex(ContractError, f"SHA-256 mismatch for {filename}"):
                            verify_cross_host_report_outputs(artifact_root, report)
                    finally:
                        target.write_bytes(original)

            # Mismatched git HEAD.
            bad_rev = copy.deepcopy(document)
            bad_rev["sourceRevision"] = "b" * 40
            with self.assertRaisesRegex(ContractError, "differs from the artifact source revision"):
                verify_cross_host_inputs(repo, bad_rev, ndk, local_prebuilt, report)

            # Mismatched sourceDateEpoch.
            bad_epoch = copy.deepcopy(document)
            bad_epoch["configuration"]["sourceDateEpoch"] = 1700000001
            with self.assertRaisesRegex(ContractError, "commit timestamp differs"):
                verify_cross_host_inputs(repo, bad_epoch, ndk, local_prebuilt, report)

            # Mismatched rustc host vs report platform.
            bad_rustc = copy.deepcopy(document)
            bad_rustc["configuration"]["rustc"] = (
                f"rustc {RUST_TOOLCHAIN} (e408947bf) host: aarch64-apple-darwin release: {RUST_TOOLCHAIN}"
            )
            with self.assertRaisesRegex(ContractError, "differs from report platform 'linux'"):
                verify_cross_host_inputs(repo, bad_rustc, ndk, local_prebuilt, report)

            # Missing host triple in rustc.
            short_rustc = copy.deepcopy(document)
            short_rustc["configuration"]["rustc"] = f"rustc {RUST_TOOLCHAIN} (e408947bf)"
            with self.assertRaisesRegex(ContractError, "omits attested host triple"):
                verify_cross_host_inputs(repo, short_rustc, ndk, local_prebuilt, report)

            # Mismatched androidNdkHostTag.
            bad_tag = copy.deepcopy(document)
            bad_tag["configuration"]["androidNdkHostTag"] = "darwin-x86_64"
            with self.assertRaisesRegex(ContractError, "androidNdkHostTag"):
                verify_cross_host_inputs(repo, bad_tag, ndk, local_prebuilt, report)

            # Modified source file fails closed.
            (repo / "src.rs").write_text("pub fn tampered() {}\n", encoding="utf-8")
            with self.assertRaisesRegex(ContractError, "current source differs from build input src\\.rs"):
                verify_cross_host_inputs(repo, document, ndk, local_prebuilt, report)

    def test_expected_source_revision_requires_nested_env_and_is_mutually_exclusive(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory).resolve()
            with patch.dict(os.environ, {}, clear=True):
                with self.assertRaisesRegex(ContractError, "_NUXIE_POOL_NESTED=1"):
                    verify_current_inputs(
                        root, valid_inputs(), root, root, expected_source_revision="a" * 40
                    )
                with self.assertRaisesRegex(ContractError, "mutually exclusive"):
                    verify_artifact(
                        repo_root=root,
                        artifact_root=root,
                        ndk_root=root,
                        release_revision=None,
                        expected_source_revision="a" * 40,
                        cross_host_report=root / "report.json",
                    )


if __name__ == "__main__":
    unittest.main()
