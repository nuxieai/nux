#!/usr/bin/env python3
"""Unit tests for tools/size-breakdown.py and builder NUX_SIZE_PROFILE hooks."""

from __future__ import annotations

import importlib.util
import pathlib
import struct
import tempfile
import unittest

TOOLS_DIR = pathlib.Path(__file__).resolve().parent


def _load_size_breakdown():
    spec = importlib.util.spec_from_file_location(
        "size_breakdown", TOOLS_DIR / "size-breakdown.py"
    )
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    import sys

    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


sb = _load_size_breakdown()


def _build_synthetic_elf64(
    sections: list[tuple[str, int, int, bytes | int]],
    trailing_pad: int = 16,
) -> bytes:
    """Build a minimal valid little-endian ELF64 binary.

    Each entry in `sections` is `(name, sh_type, sh_addr, payload_or_nobits_size)`.
    """
    # Build .shstrtab
    shstrtab = bytearray(b"\x00")
    name_offsets: list[int] = [0]  # null section
    all_specs = list(sections) + [(".shstrtab", 3, 0, b"")]
    for name, _stype, _addr, _payload in all_specs:
        name_offsets.append(len(shstrtab))
        shstrtab.extend(name.encode("utf-8") + b"\x00")

    body = bytearray(b"\x00" * 64)  # ELF64 header placeholder
    sh_entries: list[tuple[int, int, int, int, int, int, int, int, int, int]] = [
        (0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
    ]

    for idx, (name, stype, addr, payload) in enumerate(all_specs, start=1):
        if name == ".shstrtab":
            payload_bytes = bytes(shstrtab)
        elif stype == sb.SHT_NOBITS:
            assert isinstance(payload, int)
            sh_entries.append((name_offsets[idx], stype, 0, addr, len(body), payload, 0, 0, 1, 0))
            continue
        else:
            assert isinstance(payload, bytes)
            payload_bytes = payload

        # Add small alignment gap to exercise headers_and_padding accounting
        while len(body) % 8 != 0:
            body.append(0)
        offset = len(body)
        body.extend(payload_bytes)
        sh_entries.append(
            (name_offsets[idx], stype, 0, addr, offset, len(payload_bytes), 0, 0, 1, 0)
        )

    body.extend(b"\x00" * trailing_pad)
    shoff = len(body)
    for entry in sh_entries:
        body.extend(struct.pack("<IIQQQQIIQQ", *entry))

    shstrndx = len(sh_entries) - 1
    e_ident = b"\x7fELF\x02\x01\x01" + b"\x00" * 9
    header = struct.pack(
        "<16sHHIQQQIHHHHHH",
        e_ident,
        3,  # ET_DYN
        183,  # EM_AARCH64
        1,
        0,
        0,
        shoff,
        0,
        64,
        0,
        0,
        64,
        len(sh_entries),
        shstrndx,
    )
    body[:64] = header
    return bytes(body)


def _build_synthetic_macho64(
    text_bytes: bytes = b"\x00" * 64,
    const_bytes: bytes = b"\x01" * 32,
    eh_bytes: bytes = b"\x02" * 24,
    bss_size: int = 4096,
    thread_bss_size: int = 128,
    nreloc: int = 3,
    nsyms: int = 2,
    strtab_bytes: bytes = b"\x00_foo\x00_bar\x00",
    text_addr: int = 0x0,
) -> bytes:
    """Build a minimal valid little-endian Mach-O 64-bit relocatable object."""
    nsects = 5
    seg_cmd_size = 72 + nsects * 80
    sym_cmd_size = 24
    sizeofcmds = seg_cmd_size + sym_cmd_size
    payload_cursor = 32 + sizeofcmds

    text_off = payload_cursor
    payload_cursor += len(text_bytes)
    const_off = payload_cursor
    payload_cursor += len(const_bytes)
    eh_off = payload_cursor
    payload_cursor += len(eh_bytes)
    reloff = payload_cursor
    reloc_bytes = b"\x00" * (nreloc * 8)
    payload_cursor += len(reloc_bytes)
    symoff = payload_cursor
    sym_bytes = b"\x00" * (nsyms * 16)
    payload_cursor += len(sym_bytes)
    stroff = payload_cursor
    payload_cursor += len(strtab_bytes)

    def _pad16(s: str) -> bytes:
        b = s.encode("ascii")
        return b + b"\x00" * (16 - len(b))

    header = struct.pack(
        "<IIIIIIII",
        sb.MH_MAGIC_64,
        0x0100000C,  # CPU_TYPE_ARM64
        0,
        1,  # MH_OBJECT
        2,  # ncmds
        sizeofcmds,
        0,
        0,
    )
    seg_hdr = struct.pack(
        "<II16sQQQQIIII",
        sb.LC_SEGMENT_64,
        seg_cmd_size,
        _pad16(""),
        0,
        payload_cursor,
        32 + sizeofcmds,
        payload_cursor - (32 + sizeofcmds),
        7,
        7,
        nsects,
        0,
    )
    sects = b"".join(
        [
            struct.pack(
                "<16s16sQQIIIIIIII",
                _pad16("__text"),
                _pad16("__TEXT"),
                text_addr,
                len(text_bytes),
                text_off,
                2,
                reloff,
                nreloc,
                sb.S_ATTR_PURE_INSTRUCTIONS,
                0,
                0,
                0,
            ),
            struct.pack(
                "<16s16sQQIIIIIIII",
                _pad16("__const"),
                _pad16("__TEXT"),
                text_addr + len(text_bytes),
                len(const_bytes),
                const_off,
                2,
                0,
                0,
                0,
                0,
                0,
                0,
            ),
            struct.pack(
                "<16s16sQQIIIIIIII",
                _pad16("__eh_frame"),
                _pad16("__TEXT"),
                text_addr + len(text_bytes) + len(const_bytes),
                len(eh_bytes),
                eh_off,
                3,
                0,
                0,
                0,
                0,
                0,
                0,
            ),
            struct.pack(
                "<16s16sQQIIIIIIII",
                _pad16("__bss"),
                _pad16("__DATA"),
                0x1000,
                bss_size,
                0,
                3,
                0,
                0,
                sb.S_ZEROFILL,
                0,
                0,
                0,
            ),
            struct.pack(
                "<16s16sQQIIIIIIII",
                _pad16("__thread_bss"),
                _pad16("__DATA"),
                0x2000,
                thread_bss_size,
                0,
                3,
                0,
                0,
                sb.S_THREAD_LOCAL_ZEROFILL,
                0,
                0,
                0,
            ),
        ]
    )
    sym_cmd = struct.pack(
        "<IIIIII", sb.LC_SYMTAB, sym_cmd_size, symoff, nsyms, stroff, len(strtab_bytes)
    )
    return (
        header
        + seg_hdr
        + sects
        + sym_cmd
        + text_bytes
        + const_bytes
        + eh_bytes
        + reloc_bytes
        + sym_bytes
        + strtab_bytes
    )


def _ar_member(name: str, payload: bytes, use_bsd_ext: bool = False) -> bytes:
    if use_bsd_ext or len(name) > 16 or " " in name:
        name_bytes = name.encode("utf-8")
        # Pad extended name to 4 bytes with NULs
        pad_len = (-len(name_bytes)) % 4
        ext = name_bytes + b"\x00" * pad_len
        hdr_name = f"#1/{len(ext)}".ljust(16)
        full_payload = ext + payload
    else:
        hdr_name = name.ljust(16)
        full_payload = payload
    hdr = (
        f"{hdr_name}"
        f"{'0':<12}"
        f"{'0':<6}"
        f"{'0':<6}"
        f"{'100644':<8}"
        f"{len(full_payload):<10}"
        "`\n"
    ).encode("ascii")
    assert len(hdr) == 60
    out = hdr + full_payload
    if len(full_payload) % 2 == 1:
        out += b"\n"
    return out


class SizeBreakdownTests(unittest.TestCase):
    def test_elf64_reconciles_100_percent_and_excludes_nobits(self) -> None:
        elf = _build_synthetic_elf64(
            [
                (".text", 1, 0x1000, b"\x90" * 120),
                (".rodata", 1, 0x2000, b"abc\x00" * 10),
                (".data", 1, 0x3000, b"\x01" * 16),
                (".eh_frame", 1, 0x4000, b"\x02" * 48),
                (".rela.dyn", 4, 0x5000, b"\x03" * 24),
                (".symtab", 2, 0, b"\x04" * 48),
                (".strtab", 3, 0, b"\x00foo\x00"),
                (".comment", 1, 0, b"rustc\x00"),
                (".bss", sb.SHT_NOBITS, 0x6000, 16384),
            ]
        )
        parsed = sb.parse_elf(elf)
        on_disk, sections = sb.reconcile_on_disk(parsed)

        self.assertEqual(parsed.fmt, "elf64")
        self.assertEqual(on_disk["total"], len(elf))
        self.assertEqual(
            sum(on_disk[b] for b in sb.ON_DISK_BUCKETS), len(elf)
        )
        self.assertEqual(on_disk["text"], 120)
        self.assertEqual(on_disk["rodata"], 40)
        self.assertEqual(on_disk["data"], 16)
        self.assertEqual(on_disk["unwind"], 48)
        self.assertEqual(on_disk["dynamic_and_reloc"], 24)
        self.assertEqual(on_disk["other_sections"], 6)
        self.assertGreater(on_disk["headers_and_padding"], 0)
        # SHT_NOBITS excluded from on-disk and reported in memory_only
        self.assertNotIn(".bss", sections)
        self.assertEqual(parsed.memory_only[".bss"], 16384)

    def test_macho64_reconciles_relocs_symtab_and_zerofill(self) -> None:
        obj = _build_synthetic_macho64(
            text_bytes=b"\x00" * 80,
            const_bytes=b"\x01" * 32,
            eh_bytes=b"\x02" * 24,
            bss_size=8192,
            thread_bss_size=256,
            nreloc=4,
            nsyms=3,
            strtab_bytes=b"\x00_alpha\x00_beta\x00",
        )
        with tempfile.TemporaryDirectory() as td:
            p = pathlib.Path(td) / "test.o"
            p.write_bytes(obj)
            parsed = sb.parse_binary(p)
        on_disk, sections = sb.reconcile_on_disk(parsed)

        self.assertEqual(parsed.fmt, "macho64")
        self.assertEqual(on_disk["total"], len(obj))
        self.assertEqual(sum(on_disk[b] for b in sb.ON_DISK_BUCKETS), len(obj))
        self.assertEqual(on_disk["text"], 80)
        self.assertEqual(on_disk["rodata"], 32)
        self.assertEqual(on_disk["unwind"], 24)
        self.assertEqual(on_disk["dynamic_and_reloc"], 4 * 8)
        self.assertEqual(on_disk["symtab_and_strtab"], 3 * 16 + len(b"\x00_alpha\x00_beta\x00"))
        self.assertEqual(on_disk["headers_and_padding"], 32 + (72 + 5 * 80) + 24)
        self.assertNotIn("__DATA,__bss", sections)
        self.assertEqual(parsed.memory_only["__DATA,__bss"], 8192)
        self.assertEqual(parsed.memory_only["__DATA,__thread_bss"], 256)

    def test_macho_ar_archive_handles_bsd_extended_names_and_symdef(self) -> None:
        obj1 = _build_synthetic_macho64(text_bytes=b"\x00" * 64, strtab_bytes=b"\x00_a\x00")
        obj2 = _build_synthetic_macho64(text_bytes=b"\x00" * 48, strtab_bytes=b"\x00_bc\x00")
        archive = (
            sb.AR_MAGIC
            + _ar_member("__.SYMDEF SORTED", b"\x00" * 16, use_bsd_ext=True)
            + _ar_member("very_long_rust_cgu_object_name.rcgu.o", obj1, use_bsd_ext=True)
            + _ar_member("second.o", obj2, use_bsd_ext=False)
        )
        with tempfile.TemporaryDirectory() as td:
            p = pathlib.Path(td) / "libtest.a"
            p.write_bytes(archive)
            parsed = sb.parse_binary(p)
        on_disk, _ = sb.reconcile_on_disk(parsed)

        self.assertEqual(parsed.fmt, "macho-archive")
        self.assertEqual(parsed.archive_members, 2)
        self.assertGreater(parsed.symdef_bytes, 0)
        self.assertEqual(on_disk["total"], len(archive))
        self.assertEqual(sum(on_disk[b] for b in sb.ON_DISK_BUCKETS), len(archive))
        self.assertEqual(on_disk["text"], 64 + 48)
        self.assertIn("very_long_rust_cgu_object_name.rcgu.o", parsed.text_spans_by_member)
        self.assertIn("second.o", parsed.text_spans_by_member)

    def test_macho_fat_binary_reconciles_top_level_and_slices(self) -> None:
        s1 = _build_synthetic_macho64(text_bytes=b"\x00" * 64)
        s2 = _build_synthetic_macho64(text_bytes=b"\x00" * 96)
        off1 = 64
        off2 = off1 + len(s1) + 16
        fat = bytearray(b"\x00" * (off2 + len(s2)))
        struct.pack_into(">II", fat, 0, sb.FAT_MAGIC, 2)
        struct.pack_into(">IIIII", fat, 8, 0x0100000C, 0, off1, len(s1), 3)
        struct.pack_into(">IIIII", fat, 28, 0x01000007, 3, off2, len(s2), 3)
        fat[off1 : off1 + len(s1)] = s1
        fat[off2 : off2 + len(s2)] = s2

        with tempfile.TemporaryDirectory() as td:
            p = pathlib.Path(td) / "universal.o"
            p.write_bytes(bytes(fat))
            parsed = sb.parse_binary(p)
        on_disk, _ = sb.reconcile_on_disk(parsed)

        self.assertEqual(parsed.fmt, "macho-fat")
        self.assertEqual(len(parsed.slices), 2)
        self.assertEqual(on_disk["total"], len(fat))
        self.assertEqual(sum(on_disk[b] for b in sb.ON_DISK_BUCKETS), len(fat))
        self.assertEqual(on_disk["text"], 64 + 96)

    def test_text_attribution_elf_dedupes_aliases_and_reconciles(self) -> None:
        elf = _build_synthetic_elf64([(".text", 1, 0x1000, b"\x00" * 100)])
        parsed = sb.parse_elf(elf)
        nm_out = "\n".join(
            [
                "0000000000001000 0000000000000030 T nux_engine::scene::step::h0123456789abcdef",
                "0000000000001000 0000000000000030 W nux_engine::scene::step_alias::h0123456789abcdef",
                "0000000000001030 0000000000000020 t core::ptr::drop_in_place$LT$harfrust..Buffer$GT$::h1111111111111111",
                "0000000000001050 0000000000000008 t l001",
            ]
        )
        attr = sb.attribute_text_from_nm_output(parsed, 100, nm_out, "llvm-nm")
        self.assertEqual(attr["attributedBytes"] + attr["unattributedBytes"], 100)
        crates = {c["crate"]: c["bytes"] for c in attr["crates"]}
        self.assertEqual(crates["nux_engine"], 0x30)
        self.assertEqual(crates["harfrust"], 0x20)
        # Remaining 100 - 48 - 32 = 20 bytes (including stripped local l001) are unattributed
        self.assertEqual(attr["unattributedBytes"], 20)

    def test_text_attribution_macho_archive_per_member_deltas(self) -> None:
        obj1 = _build_synthetic_macho64(text_bytes=b"\x00" * 64)
        obj2 = _build_synthetic_macho64(text_bytes=b"\x00" * 32)
        archive = (
            sb.AR_MAGIC
            + _ar_member("a.o", obj1)
            + _ar_member("b.o", obj2)
        )
        with tempfile.TemporaryDirectory() as td:
            p = pathlib.Path(td) / "libm.a"
            p.write_bytes(archive)
            parsed = sb.parse_binary(p)
        nm_out = "\n".join(
            [
                "",
                "a.o:",
                "0000000000000000 t nux_machine::eval::run::h0123456789abcdef",
                "0000000000000020 t <skrifa::FontRef as core::fmt::Debug>::fmt::h1234567890abcdef",
                "",
                "b.o:",
                "0000000000000000 T _nux_machine_session_open",
                "0000000000000010 t l007",
            ]
        )
        attr = sb.attribute_text_from_nm_output(parsed, 96, nm_out, "llvm-nm")
        self.assertEqual(attr["attributedBytes"] + attr["unattributedBytes"], 96)
        crates = {c["crate"]: c["bytes"] for c in attr["crates"]}
        self.assertEqual(crates["nux_machine"], 32)
        self.assertEqual(crates["skrifa"], 32)
        self.assertEqual(crates["nux_machine_capi"], 16)
        self.assertEqual(attr["unattributedBytes"], 16)

    def test_classify_symbol_crate_handles_cpp_and_rust_forms(self) -> None:
        self.assertEqual(
            sb.classify_symbol_crate("void std::__ndk1::vector<int>::push_back(int const&)"),
            "libc++",
        )
        self.assertEqual(
            sb.classify_symbol_crate("virtual thunk to std::__1::basic_ios<char>::~basic_ios()"),
            "libc++",
        )
        self.assertEqual(
            sb.classify_symbol_crate("(anonymous namespace)::helper()"),
            "[anonymous_namespace]",
        )
        self.assertEqual(
            sb.classify_symbol_crate("core::ptr::drop_in_place$LT$nux_engine..scene..Scene$GT$::h0123456789abcdef"),
            "nux_engine",
        )
        self.assertEqual(sb.classify_symbol_crate("_nux_product_file_import_configured"), "nux_apple_product_extension")
        self.assertEqual(sb.classify_symbol_crate("__cxxabiv1::__class_type_info::~__class_type_info()"), "libc++abi")
        self.assertEqual(sb.classify_symbol_crate("__rustc::__rust_alloc"), "rustc_runtime")
        self.assertIsNone(sb.classify_symbol_crate("l042"))

    def test_prefers_named_function_over_ltmp_at_same_address(self) -> None:
        obj = _build_synthetic_macho64(text_bytes=b"\x00" * 32)
        with tempfile.TemporaryDirectory() as td:
            p = pathlib.Path(td) / "single.o"
            p.write_bytes(obj)
            parsed = sb.parse_binary(p)
        nm_out = "\n".join(
            [
                "0000000000000000 t ltmp0",
                "0000000000000000 T nux_engine::play::h0123456789abcdef",
            ]
        )
        attr = sb.attribute_text_from_nm_output(parsed, 32, nm_out, "llvm-nm")
        crates = {c["crate"]: c["bytes"] for c in attr["crates"]}
        self.assertEqual(crates["nux_engine"], 32)
        self.assertEqual(attr["unattributedBytes"], 0)

    def test_macho_gcc_except_tab_classified_as_unwind(self) -> None:
        self.assertEqual(sb.classify_macho_section("__TEXT", "__gcc_except_tab", 0), "unwind")

    def test_relocatable_elf_overlapping_text_sections_left_unattributed(self) -> None:
        elf = _build_synthetic_elf64(
            [
                (".text.foo", 1, 0x0, b"\x00" * 16),
                (".text.bar", 1, 0x0, b"\x00" * 16),
            ]
        )
        parsed = sb.parse_elf(elf)
        nm_out = "0000000000000000 0000000000000010 T nux_engine::foo\n"
        attr = sb.attribute_text_from_nm_output(parsed, 32, nm_out, "llvm-nm")
        self.assertEqual(attr["attributedBytes"], 0)
        self.assertEqual(attr["unattributedBytes"], 32)

    def test_elf_archive_detected_as_elf_archive(self) -> None:
        elf = _build_synthetic_elf64([(".text", 1, 0x1000, b"\x00" * 44)])
        archive = sb.AR_MAGIC + _ar_member("obj.o", elf)
        with tempfile.TemporaryDirectory() as td:
            p = pathlib.Path(td) / "libelf.a"
            p.write_bytes(archive)
            parsed = sb.parse_binary(p)
        self.assertEqual(parsed.fmt, "elf-archive")

    def test_save_symbols_errors_on_fat_binary(self) -> None:
        s1 = _build_synthetic_macho64(text_bytes=b"\x00" * 32)
        off1 = 48
        fat = bytearray(b"\x00" * (off1 + len(s1)))
        struct.pack_into(">II", fat, 0, sb.FAT_MAGIC, 1)
        struct.pack_into(">IIIII", fat, 8, 0x0100000C, 0, off1, len(s1), 3)
        fat[off1 : off1 + len(s1)] = s1
        with tempfile.TemporaryDirectory() as td:
            p = pathlib.Path(td) / "fat.o"
            p.write_bytes(bytes(fat))
            with self.assertRaises(RuntimeError):
                sb.analyze_binary(p, save_symbols=pathlib.Path(td) / "syms.txt")

    def test_builder_scripts_wire_size_profile_before_stripping(self) -> None:
        android_script = (TOOLS_DIR / "build-nux-capi-android.sh").read_text(encoding="utf-8")
        self.assertIn("NUX_SIZE_PROFILE:-0", android_script)
        pre_strip_idx = android_script.index("pre-strip.json")
        strip_idx = android_script.index("--strip-unneeded")
        self.assertLess(pre_strip_idx, strip_idx)

        # Whole-distribution shortcut bypassed in bazel_runtime_build.py AFTER overlaps_homelab_receipts
        runtime_build = (TOOLS_DIR / "bazel_runtime_build.py").read_text(encoding="utf-8")
        overlap_idx = runtime_build.index("overlaps_homelab_receipts(output_root")
        profile_idx = runtime_build.index('os.environ.get("NUX_SIZE_PROFILE") == "1"')
        self.assertLess(overlap_idx, profile_idx)

        apple_script = (TOOLS_DIR / "build-nux-capi-xcframeworks.sh").read_text(encoding="utf-8")
        self.assertIn("NUX_SIZE_PROFILE:-0", apple_script)
        objcopy_idx = apple_script.index("--remove-section=__LLVM,__bitcode")
        apple_pre_strip_idx = apple_script.index("pre-strip.json")
        apple_strip_idx = apple_script.index('strip_path}" -S -x')
        self.assertLess(objcopy_idx, apple_pre_strip_idx)
        self.assertLess(apple_pre_strip_idx, apple_strip_idx)

    def test_sectionless_elf_is_rejected(self) -> None:
        # Valid ELF64 magic/header with e_shoff=0
        e_ident = b"\x7fELF\x02\x01\x01" + b"\x00" * 9
        header = struct.pack(
            "<16sHHIQQQIHHHHHH",
            e_ident, 3, 183, 1, 0, 0, 0, 0, 64, 0, 0, 64, 0, 0
        )
        with self.assertRaises(ValueError):
            sb.parse_elf(header)

    def test_archive_symdef_in_symtab_and_bitcode_in_other_sections(self) -> None:
        bc_payload = b"BC\xc0\xde" + b"\x00" * 60
        archive = (
            sb.AR_MAGIC
            + _ar_member("__.SYMDEF SORTED", b"\x00" * 24, use_bsd_ext=True)
            + _ar_member("lto.o", bc_payload)
        )
        with tempfile.TemporaryDirectory() as td:
            p = pathlib.Path(td) / "liblto.a"
            p.write_bytes(archive)
            parsed = sb.parse_binary(p)
        on_disk, sections = sb.reconcile_on_disk(parsed)
        self.assertEqual(parsed.fmt, "archive")
        self.assertEqual(on_disk["symtab_and_strtab"], 24)
        self.assertEqual(on_disk["other_sections"], 64)
        self.assertEqual(sections["archive.llvm_bitcode"], 64)
        self.assertEqual(sum(on_disk[b] for b in sb.ON_DISK_BUCKETS), len(archive))

    def test_classify_dyn_and_qualified_cpp_return_types(self) -> None:
        self.assertEqual(
            sb.classify_symbol_crate("core::ptr::drop_in_place<dyn nux_engine::Foo>"),
            "nux_engine",
        )
        self.assertEqual(
            sb.classify_symbol_crate("<dyn nux_engine::Foo as core::fmt::Debug>::fmt"),
            "nux_engine",
        )
        self.assertEqual(
            sb.classify_symbol_crate("other::Type Luau::helper<int>(int)"),
            "luau",
        )
        self.assertEqual(
            sb.classify_symbol_crate("VmaAllocator_T::PrintDetailedMap()"),
            "vk_mem",
        )
        self.assertEqual(sb.classify_elf_section(".ARM.exidx.text.nux_first"), "unwind")


if __name__ == "__main__":
    unittest.main()
