#!/usr/bin/env python3
"""File-offset-accurate binary size breakdown and pre-strip .text attribution.

Parses ELF (32/64-bit) and Mach-O (32/64-bit, universal fat, and BSD/GNU ar
static archives) directly from binary headers so every single on-disk byte is
reconciled exactly against file size:

  1. File-backed on-disk byte accounting (100% of file size):
     - text
     - rodata
     - data
     - unwind
     - dynamic_and_reloc
     - symtab_and_strtab
     - other_sections
     - headers_and_padding
     (SHT_NOBITS / S_ZEROFILL / S_THREAD_LOCAL_ZEROFILL excluded from on-disk)
  2. Memory-only section totals (.bss, __thread_bss, S_ZEROFILL, etc.)
  3. Best-effort per-crate .text attribution from unstripped nm/llvm-nm
     address deltas or ELF st_size, with an explicit `unattributed` bucket so
     `attributedBytes + unattributedBytes == onDisk["text"]`.
"""

from __future__ import annotations

import argparse
import json
import pathlib
import re
import shutil
import struct
import subprocess
import sys
from collections import defaultdict
from dataclasses import dataclass, field

ON_DISK_BUCKETS = (
    "text",
    "rodata",
    "data",
    "unwind",
    "dynamic_and_reloc",
    "symtab_and_strtab",
    "other_sections",
    "headers_and_padding",
)

# ELF constants
ELF_MAGIC = b"\x7fELF"
SHT_NOBITS = 8
SHN_XINDEX = 0xFFFF

# Mach-O constants
MH_MAGIC = 0xFEEDFACE
MH_CIGAM = 0xCEFAEDFE
MH_MAGIC_64 = 0xFEEDFACF
MH_CIGAM_64 = 0xCFFAEDFE
FAT_MAGIC = 0xCAFEBABE
FAT_CIGAM = 0xBEBAFECA
FAT_MAGIC_64 = 0xCAFEBABF
FAT_CIGAM_64 = 0xBFBAFECA

LC_SEGMENT = 0x01
LC_SYMTAB = 0x02
LC_DYSYMTAB = 0x0B
LC_SEGMENT_64 = 0x19
LC_CODE_SIGNATURE = 0x1D
LC_DYLD_INFO = 0x22
LC_DYLD_INFO_ONLY = 0x80000022
LC_FUNCTION_STARTS = 0x26
LC_DATA_IN_CODE = 0x29
LC_LINKER_OPTIMIZATION_HINT = 0x2E
LC_DYLD_EXPORTS_TRIE = 0x80000033
LC_DYLD_CHAINED_FIXUPS = 0x80000034

SECTION_TYPE_MASK = 0xFF
S_ZEROFILL = 0x01
S_GB_ZEROFILL = 0x0C
S_THREAD_LOCAL_ZEROFILL = 0x12
S_ATTR_PURE_INSTRUCTIONS = 0x80000000

AR_MAGIC = b"!<arch>\n"


@dataclass
class FileRange:
    start: int
    end: int
    bucket: str
    name: str


@dataclass
class TextSectionSpan:
    addr: int
    size: int
    name: str


@dataclass
class ParsedBinary:
    fmt: str
    file_size: int
    ranges: list[FileRange] = field(default_factory=list)
    memory_only: dict[str, int] = field(default_factory=lambda: defaultdict(int))
    # Maps member name ("" for single object / ELF / Mach-O executable) to list
    # of per-occurrence text-section lists (archives can contain duplicate names).
    text_spans_by_member: dict[str, list[list[TextSectionSpan]]] = field(
        default_factory=lambda: defaultdict(list)
    )
    archive_members: int = 0
    symdef_bytes: int = 0
    slices: list[dict[str, object]] = field(default_factory=list)


def _decode_cstr(blob: bytes, offset: int) -> str:
    if offset < 0 or offset >= len(blob):
        return ""
    end = blob.find(b"\x00", offset)
    if end == -1:
        end = len(blob)
    return blob[offset:end].decode("utf-8", errors="replace")


def _decode_fixed_str(raw: bytes) -> str:
    return raw.split(b"\x00", 1)[0].decode("utf-8", errors="replace")


def classify_elf_section(name: str) -> str:
    if name in (".text", ".init", ".fini", ".ltext") or name.startswith(
        (".text.", ".ltext.")
    ):
        return "text"
    if name in (
        ".eh_frame",
        ".eh_frame_hdr",
        ".gcc_except_table",
        ".ARM.exidx",
        ".ARM.extab",
    ) or name.startswith((".gcc_except_table.", ".ARM.exidx.", ".ARM.extab.")):
        return "unwind"
    if name in (
        ".rela.dyn",
        ".rela.plt",
        ".rel.dyn",
        ".rel.plt",
        ".relr.dyn",
        ".gnu.hash",
        ".hash",
        ".dynsym",
        ".dynstr",
        ".got",
        ".got.plt",
        ".plt",
        ".dynamic",
        ".gnu.version",
        ".gnu.version_r",
        ".gnu.version_d",
        ".interp",
    ) or name.startswith((".rela.", ".rel.", ".plt.", ".got.")):
        return "dynamic_and_reloc"
    if name in (".symtab", ".strtab", ".shstrtab", ".symtab_shndx"):
        return "symtab_and_strtab"
    if name in (".rodata", ".data.rel.ro") or name.startswith(
        (".rodata.", ".data.rel.ro.")
    ):
        return "rodata"
    if name in (
        ".data",
        ".tdata",
        ".sdata",
        ".init_array",
        ".fini_array",
        ".preinit_array",
        ".ctors",
        ".dtors",
    ) or name.startswith(
        (
            ".data.",
            ".tdata.",
            ".sdata.",
            ".init_array.",
            ".fini_array.",
            ".preinit_array.",
        )
    ):
        return "data"
    return "other_sections"


def classify_macho_section(segname: str, sectname: str, flags: int) -> str:
    key = (segname, sectname)
    if key in (
        ("__TEXT", "__text"),
        ("__TEXT", "__stubs"),
        ("__TEXT", "__stub_helper"),
        ("__TEXT", "__init_stubs"),
        ("__TEXT", "__textcoal_nt"),
    ) or (segname == "__TEXT" and (flags & S_ATTR_PURE_INSTRUCTIONS) != 0):
        return "text"
    if key in (
        ("__TEXT", "__eh_frame"),
        ("__TEXT", "__unwind_info"),
        ("__TEXT", "__gcc_except_table"),
        ("__TEXT", "__gcc_except_tab"),
        ("__LD", "__compact_unwind"),
    ):
        return "unwind"
    if key in (
        ("__DATA_CONST", "__got"),
        ("__DATA", "__got"),
        ("__DATA", "__la_symbol_ptr"),
        ("__DATA", "__nl_symbol_ptr"),
        ("__TEXT", "__auth_stubs"),
        ("__DATA_CONST", "__auth_got"),
        ("__DATA", "__auth_got"),
        ("__DATA_CONST", "__auth_ptr"),
        ("__DATA", "__auth_ptr"),
    ):
        return "dynamic_and_reloc"
    if key in (
        ("__TEXT", "__const"),
        ("__TEXT", "__cstring"),
        ("__TEXT", "__ustring"),
        ("__TEXT", "__literal4"),
        ("__TEXT", "__literal8"),
        ("__TEXT", "__literal16"),
        ("__DATA_CONST", "__const"),
        ("__DATA", "__const"),
        ("__DATA_CONST", "__cfstring"),
        ("__DATA", "__cfstring"),
    ):
        return "rodata"
    if key in (
        ("__DATA", "__data"),
        ("__DATA_CONST", "__data"),
        ("__DATA", "__thread_data"),
        ("__DATA", "__thread_vars"),
        ("__DATA", "__thread_ptrs"),
        ("__DATA", "__mod_init_func"),
        ("__DATA_CONST", "__mod_init_func"),
        ("__DATA", "__mod_term_func"),
        ("__DATA_CONST", "__mod_term_func"),
    ):
        return "data"
    return "other_sections"


def _add_range(
    ranges: list[FileRange],
    file_size: int,
    start: int,
    size: int,
    bucket: str,
    name: str,
) -> None:
    if size <= 0:
        return
    end = start + size
    if start < 0 or end > file_size:
        raise ValueError(
            f"section/table {name!r} range [{start}, {end}) exceeds file size {file_size}"
        )
    ranges.append(FileRange(start=start, end=end, bucket=bucket, name=name))


def parse_elf(data: bytes) -> ParsedBinary:
    file_size = len(data)
    if file_size < 52 or data[:4] != ELF_MAGIC:
        raise ValueError("not a valid ELF binary")
    ei_class = data[4]
    ei_data = data[5]
    if ei_data == 1:
        endian = "<"
    elif ei_data == 2:
        endian = ">"
    else:
        raise ValueError(f"unsupported ELF endianness: {ei_data}")

    if ei_class == 2:
        if file_size < 64:
            raise ValueError("truncated ELF64 header")
        fmt = "elf64"
        e_shoff = struct.unpack_from(f"{endian}Q", data, 40)[0]
        e_shentsize, e_shnum, e_shstrndx = struct.unpack_from(f"{endian}HHH", data, 58)
        sh_fmt = f"{endian}IIQQQQIIQQ"
        sh_min_size = 64
    elif ei_class == 1:
        fmt = "elf32"
        e_shoff = struct.unpack_from(f"{endian}I", data, 32)[0]
        e_shentsize, e_shnum, e_shstrndx = struct.unpack_from(f"{endian}HHH", data, 46)
        sh_fmt = f"{endian}IIIIIIIIII"
        sh_min_size = 40
    else:
        raise ValueError(f"unsupported ELF class: {ei_class}")

    parsed = ParsedBinary(fmt=fmt, file_size=file_size)
    if e_shoff == 0 or e_shentsize < sh_min_size:
        raise ValueError("sectionless ELF binary has no usable section header table")

    if e_shoff + e_shentsize > file_size:
        raise ValueError("ELF section header table starts past EOF")

    # Extended section numbering from section header 0
    sh0 = struct.unpack_from(sh_fmt, data, e_shoff)
    if e_shnum == 0:
        e_shnum = sh0[5]  # sh_size
    if e_shstrndx == SHN_XINDEX:
        e_shstrndx = sh0[6]  # sh_link

    if e_shoff + e_shnum * e_shentsize > file_size:
        raise ValueError("ELF section header table extends past EOF")

    sections = [
        struct.unpack_from(sh_fmt, data, e_shoff + i * e_shentsize)
        for i in range(e_shnum)
    ]

    shstrtab = b""
    if 0 < e_shstrndx < len(sections):
        str_sec = sections[e_shstrndx]
        str_off, str_size = str_sec[4], str_sec[5]
        if str_off + str_size > file_size:
            raise ValueError("ELF .shstrtab extends past EOF")
        shstrtab = data[str_off : str_off + str_size]

    text_spans: list[TextSectionSpan] = []
    for idx, sec in enumerate(sections):
        if idx == 0:
            continue
        sh_name, sh_type, _sh_flags, sh_addr, sh_offset, sh_size = sec[:6]
        name = _decode_cstr(shstrtab, sh_name) or f"<unnamed:{idx}>"
        if sh_type == SHT_NOBITS:
            if sh_size > 0:
                parsed.memory_only[name] += sh_size
            continue
        bucket = classify_elf_section(name)
        _add_range(parsed.ranges, file_size, sh_offset, sh_size, bucket, name)
        if bucket == "text" and sh_size > 0:
            text_spans.append(TextSectionSpan(addr=sh_addr, size=sh_size, name=name))

    parsed.text_spans_by_member[""].append(text_spans)
    return parsed


def _parse_macho_object_into(
    data: bytes,
    base_offset: int,
    obj_size: int,
    parsed: ParsedBinary,
    member_name: str,
) -> str:
    if obj_size < 28 or base_offset + obj_size > len(data):
        raise ValueError(f"truncated Mach-O object at offset {base_offset}")

    magic = struct.unpack_from(">I", data, base_offset)[0]
    if magic == MH_MAGIC_64:
        endian, is_64, header_size, fmt = ">", True, 32, "macho64"
    elif magic == MH_CIGAM_64:
        endian, is_64, header_size, fmt = "<", True, 32, "macho64"
    elif magic == MH_MAGIC:
        endian, is_64, header_size, fmt = ">", False, 28, "macho32"
    elif magic == MH_CIGAM:
        endian, is_64, header_size, fmt = "<", False, 28, "macho32"
    else:
        raise ValueError(
            f"unrecognized Mach-O magic 0x{magic:08x} at offset {base_offset}"
        )

    if obj_size < header_size:
        raise ValueError(f"truncated Mach-O header at offset {base_offset}")

    ncmds, sizeofcmds = struct.unpack_from(f"{endian}II", data, base_offset + 16)
    cmd_offset = base_offset + header_size
    cmd_end = cmd_offset + sizeofcmds
    if cmd_end > base_offset + obj_size:
        raise ValueError(f"Mach-O load commands extend past object at {base_offset}")

    text_spans: list[TextSectionSpan] = []
    obj_limit = base_offset + obj_size

    for _ in range(ncmds):
        if cmd_offset + 8 > cmd_end:
            raise ValueError("truncated Mach-O load command")
        cmd, cmdsize = struct.unpack_from(f"{endian}II", data, cmd_offset)
        if cmdsize < 8 or cmd_offset + cmdsize > cmd_end:
            raise ValueError(f"invalid Mach-O load command size {cmdsize}")

        if cmd == LC_SEGMENT_64 and is_64:
            if cmdsize < 72:
                raise ValueError("truncated LC_SEGMENT_64")
            nsects = struct.unpack_from(f"{endian}I", data, cmd_offset + 64)[0]
            sect_off = cmd_offset + 72
            for _s in range(nsects):
                if sect_off + 80 > cmd_offset + cmdsize:
                    raise ValueError("truncated section_64")
                (
                    raw_sect,
                    raw_seg,
                    addr,
                    size,
                    offset,
                    _align,
                    reloff,
                    nreloc,
                    flags,
                ) = struct.unpack_from(f"{endian}16s16sQQIIIII", data, sect_off)
                sectname = _decode_fixed_str(raw_sect)
                segname = _decode_fixed_str(raw_seg)
                full_name = f"{segname},{sectname}"
                sect_type = flags & SECTION_TYPE_MASK
                if sect_type in (S_ZEROFILL, S_GB_ZEROFILL, S_THREAD_LOCAL_ZEROFILL):
                    if size > 0:
                        parsed.memory_only[full_name] += size
                else:
                    bucket = classify_macho_section(segname, sectname, flags)
                    if size > 0:
                        _add_range(
                            parsed.ranges,
                            obj_limit,
                            base_offset + offset,
                            size,
                            bucket,
                            full_name,
                        )
                    if bucket == "text" and size > 0:
                        text_spans.append(
                            TextSectionSpan(addr=addr, size=size, name=full_name)
                        )
                if nreloc > 0:
                    _add_range(
                        parsed.ranges,
                        obj_limit,
                        base_offset + reloff,
                        nreloc * 8,
                        "dynamic_and_reloc",
                        f"{full_name}.relocs",
                    )
                sect_off += 80

        elif cmd == LC_SEGMENT and not is_64:
            if cmdsize < 56:
                raise ValueError("truncated LC_SEGMENT")
            nsects = struct.unpack_from(f"{endian}I", data, cmd_offset + 48)[0]
            sect_off = cmd_offset + 56
            for _s in range(nsects):
                if sect_off + 68 > cmd_offset + cmdsize:
                    raise ValueError("truncated section")
                (
                    raw_sect,
                    raw_seg,
                    addr,
                    size,
                    offset,
                    _align,
                    reloff,
                    nreloc,
                    flags,
                ) = struct.unpack_from(f"{endian}16s16sIIIIIII", data, sect_off)
                sectname = _decode_fixed_str(raw_sect)
                segname = _decode_fixed_str(raw_seg)
                full_name = f"{segname},{sectname}"
                sect_type = flags & SECTION_TYPE_MASK
                if sect_type in (S_ZEROFILL, S_GB_ZEROFILL, S_THREAD_LOCAL_ZEROFILL):
                    if size > 0:
                        parsed.memory_only[full_name] += size
                else:
                    bucket = classify_macho_section(segname, sectname, flags)
                    if size > 0:
                        _add_range(
                            parsed.ranges,
                            obj_limit,
                            base_offset + offset,
                            size,
                            bucket,
                            full_name,
                        )
                    if bucket == "text" and size > 0:
                        text_spans.append(
                            TextSectionSpan(addr=addr, size=size, name=full_name)
                        )
                if nreloc > 0:
                    _add_range(
                        parsed.ranges,
                        obj_limit,
                        base_offset + reloff,
                        nreloc * 8,
                        "dynamic_and_reloc",
                        f"{full_name}.relocs",
                    )
                sect_off += 68

        elif cmd == LC_SYMTAB:
            symoff, nsyms, stroff, strsize = struct.unpack_from(
                f"{endian}IIII", data, cmd_offset + 8
            )
            nlist_size = 16 if is_64 else 12
            if nsyms > 0:
                _add_range(
                    parsed.ranges,
                    obj_limit,
                    base_offset + symoff,
                    nsyms * nlist_size,
                    "symtab_and_strtab",
                    "LC_SYMTAB.symtab",
                )
            if strsize > 0:
                _add_range(
                    parsed.ranges,
                    obj_limit,
                    base_offset + stroff,
                    strsize,
                    "symtab_and_strtab",
                    "LC_SYMTAB.strtab",
                )

        elif cmd == LC_DYSYMTAB:
            (
                _ilocalsym,
                _nlocalsym,
                _iextdefsym,
                _nextdefsym,
                _iundefsym,
                _nundefsym,
                _tocoff,
                _ntoc,
                _modtaboff,
                _nmodtab,
                _extrefsymoff,
                _nextrefsyms,
                indirectsymoff,
                nindirectsyms,
                extreloff,
                nextrel,
                locreloff,
                nlocrel,
            ) = struct.unpack_from(f"{endian}18I", data, cmd_offset + 8)
            if nindirectsyms > 0:
                _add_range(
                    parsed.ranges,
                    obj_limit,
                    base_offset + indirectsymoff,
                    nindirectsyms * 4,
                    "dynamic_and_reloc",
                    "LC_DYSYMTAB.indirectsyms",
                )
            if nextrel > 0:
                _add_range(
                    parsed.ranges,
                    obj_limit,
                    base_offset + extreloff,
                    nextrel * 8,
                    "dynamic_and_reloc",
                    "LC_DYSYMTAB.extrel",
                )
            if nlocrel > 0:
                _add_range(
                    parsed.ranges,
                    obj_limit,
                    base_offset + locreloff,
                    nlocrel * 8,
                    "dynamic_and_reloc",
                    "LC_DYSYMTAB.locrel",
                )

        elif cmd in (LC_DYLD_INFO, LC_DYLD_INFO_ONLY):
            fields = struct.unpack_from(f"{endian}10I", data, cmd_offset + 8)
            names = ("rebase", "bind", "weak_bind", "lazy_bind", "export")
            for idx_name, label in enumerate(names):
                off = fields[idx_name * 2]
                sz = fields[idx_name * 2 + 1]
                if sz > 0:
                    _add_range(
                        parsed.ranges,
                        obj_limit,
                        base_offset + off,
                        sz,
                        "dynamic_and_reloc",
                        f"LC_DYLD_INFO.{label}",
                    )

        elif cmd in (LC_DYLD_EXPORTS_TRIE, LC_DYLD_CHAINED_FIXUPS):
            dataoff, datasize = struct.unpack_from(f"{endian}II", data, cmd_offset + 8)
            label = (
                "LC_DYLD_EXPORTS_TRIE"
                if cmd == LC_DYLD_EXPORTS_TRIE
                else "LC_DYLD_CHAINED_FIXUPS"
            )
            if datasize > 0:
                _add_range(
                    parsed.ranges,
                    obj_limit,
                    base_offset + dataoff,
                    datasize,
                    "dynamic_and_reloc",
                    label,
                )

        elif cmd in (
            LC_FUNCTION_STARTS,
            LC_DATA_IN_CODE,
            LC_CODE_SIGNATURE,
            LC_LINKER_OPTIMIZATION_HINT,
        ):
            dataoff, datasize = struct.unpack_from(f"{endian}II", data, cmd_offset + 8)
            label_map = {
                LC_FUNCTION_STARTS: "LC_FUNCTION_STARTS",
                LC_DATA_IN_CODE: "LC_DATA_IN_CODE",
                LC_CODE_SIGNATURE: "LC_CODE_SIGNATURE",
                LC_LINKER_OPTIMIZATION_HINT: "LC_LINKER_OPTIMIZATION_HINT",
            }
            if datasize > 0:
                _add_range(
                    parsed.ranges,
                    obj_limit,
                    base_offset + dataoff,
                    datasize,
                    "other_sections",
                    label_map[cmd],
                )

        cmd_offset += cmdsize

    parsed.text_spans_by_member[member_name].append(text_spans)
    return fmt


def parse_ar_archive(data: bytes, base_offset: int = 0, archive_size: int | None = None) -> ParsedBinary:
    if archive_size is None:
        archive_size = len(data) - base_offset
    end_offset = base_offset + archive_size
    if archive_size < len(AR_MAGIC) or data[base_offset : base_offset + len(AR_MAGIC)] != AR_MAGIC:
        raise ValueError("not a valid ar archive")

    parsed = ParsedBinary(fmt="macho-archive", file_size=archive_size)
    pos = base_offset + len(AR_MAGIC)
    gnu_strtab = b""
    saw_elf_member = False
    saw_macho_member = False

    while pos < end_offset:
        if pos + 60 > end_offset:
            raise ValueError(f"truncated ar member header at offset {pos}")
        hdr = data[pos : pos + 60]
        if hdr[58:60] != b"`\n":
            raise ValueError(f"invalid ar header terminator at offset {pos}")
        raw_name = hdr[:16].decode("utf-8", errors="replace").rstrip(" ")
        size_str = hdr[48:58].decode("ascii", errors="replace").strip()
        member_size = int(size_str)
        payload_start = pos + 60
        payload_end = payload_start + member_size
        if payload_end > end_offset:
            raise ValueError(
                f"ar member {raw_name!r} extends past archive end ({payload_end} > {end_offset})"
            )

        member_name = raw_name
        obj_start = payload_start
        obj_size = member_size

        if raw_name.startswith("#1/"):
            ext_len = int(raw_name[3:])
            if ext_len > member_size:
                raise ValueError(f"invalid BSD extended name length {ext_len}")
            member_name = _decode_fixed_str(data[payload_start : payload_start + ext_len])
            obj_start = payload_start + ext_len
            obj_size = member_size - ext_len
        elif raw_name == "//":
            gnu_strtab = data[payload_start:payload_end]
            _add_range(
                parsed.ranges,
                end_offset,
                payload_start,
                member_size,
                "symtab_and_strtab",
                "archive.gnu_strtab",
            )
            pos = payload_end + (member_size & 1)
            continue
        elif raw_name == "/" or raw_name == "/SYM64/":
            parsed.symdef_bytes += 60 + member_size
            _add_range(
                parsed.ranges,
                end_offset,
                payload_start,
                member_size,
                "symtab_and_strtab",
                "archive.gnu_symtab",
            )
            pos = payload_end + (member_size & 1)
            continue
        elif raw_name.startswith("/") and raw_name[1:].isdigit():
            str_off = int(raw_name[1:])
            end_idx = gnu_strtab.find(b"/\n", str_off)
            if end_idx == -1:
                end_idx = gnu_strtab.find(b"\n", str_off)
            if end_idx != -1:
                member_name = gnu_strtab[str_off:end_idx].decode("utf-8", errors="replace")
        elif raw_name.endswith("/"):
            member_name = raw_name[:-1]

        if member_name.startswith("__.SYMDEF"):
            parsed.symdef_bytes += 60 + member_size
            _add_range(
                parsed.ranges,
                end_offset,
                obj_start,
                obj_size,
                "symtab_and_strtab",
                f"archive.{member_name}",
            )
        elif obj_size >= 4:
            magic = struct.unpack_from(">I", data, obj_start)[0]
            if magic in (MH_MAGIC, MH_CIGAM, MH_MAGIC_64, MH_CIGAM_64):
                saw_macho_member = True
                parsed.archive_members += 1
                _parse_macho_object_into(
                    data=data,
                    base_offset=obj_start,
                    obj_size=obj_size,
                    parsed=parsed,
                    member_name=member_name,
                )
            elif data[obj_start : obj_start + 4] == ELF_MAGIC:
                saw_elf_member = True
                parsed.archive_members += 1
                sub = parse_elf(data[obj_start : obj_start + obj_size])
                for r in sub.ranges:
                    parsed.ranges.append(
                        FileRange(
                            start=obj_start + r.start,
                            end=obj_start + r.end,
                            bucket=r.bucket,
                            name=r.name,
                        )
                    )
                for k, v in sub.memory_only.items():
                    parsed.memory_only[k] += v
                for spans in sub.text_spans_by_member.get("", []):
                    parsed.text_spans_by_member[member_name].append(spans)
            else:
                # Non-Mach-O/ELF payloads (e.g. LLVM LTO bitcode) belong in other_sections,
                # never silently disguised as headers_and_padding.
                label = (
                    "archive.llvm_bitcode"
                    if data[obj_start : obj_start + 4] in (b"BC\xc0\xde", b"\xde\xc0\x17\x0b")
                    else "archive.unsupported_member"
                )
                _add_range(
                    parsed.ranges,
                    end_offset,
                    obj_start,
                    obj_size,
                    "other_sections",
                    label,
                )
        elif obj_size > 0:
            _add_range(
                parsed.ranges,
                end_offset,
                obj_start,
                obj_size,
                "other_sections",
                "archive.unsupported_member",
            )

        pos = payload_end + (member_size & 1)

    if saw_elf_member and not saw_macho_member:
        parsed.fmt = "elf-archive"
    elif not saw_elf_member and not saw_macho_member:
        parsed.fmt = "archive"

    # Shift ranges to be relative to base_offset if embedded inside a fat binary
    if base_offset != 0:
        for r in parsed.ranges:
            r.start -= base_offset
            r.end -= base_offset
    return parsed


def parse_binary(path: pathlib.Path) -> ParsedBinary:
    data = path.read_bytes()
    file_size = len(data)
    if file_size < 4:
        raise ValueError(f"file too small to identify binary format: {path}")

    if data[:4] == ELF_MAGIC:
        return parse_elf(data)
    if data[: len(AR_MAGIC)] == AR_MAGIC:
        return parse_ar_archive(data)

    magic_be = struct.unpack_from(">I", data, 0)[0]
    if magic_be in (MH_MAGIC, MH_CIGAM, MH_MAGIC_64, MH_CIGAM_64):
        parsed = ParsedBinary(fmt="macho64", file_size=file_size)
        parsed.fmt = _parse_macho_object_into(
            data=data, base_offset=0, obj_size=file_size, parsed=parsed, member_name=""
        )
        return parsed

    if magic_be in (FAT_MAGIC, FAT_CIGAM, FAT_MAGIC_64, FAT_CIGAM_64):
        endian = ">" if magic_be in (FAT_MAGIC, FAT_MAGIC_64) else "<"
        is_64 = magic_be in (FAT_MAGIC_64, FAT_CIGAM_64)
        nfat_arch = struct.unpack_from(f"{endian}I", data, 4)[0]
        parsed = ParsedBinary(fmt="macho-fat", file_size=file_size)
        entry_off = 8
        entry_fmt = f"{endian}IIQQII" if is_64 else f"{endian}IIIII"
        entry_size = struct.calcsize(entry_fmt)
        for _ in range(nfat_arch):
            if entry_off + entry_size > file_size:
                raise ValueError("truncated fat_arch table")
            fields = struct.unpack_from(entry_fmt, data, entry_off)
            cputype, cpusubtype, offset, size = fields[0], fields[1], fields[2], fields[3]
            if offset + size > file_size:
                raise ValueError(f"fat slice [{offset}, {offset + size}) exceeds file size")
            if data[offset : offset + len(AR_MAGIC)] == AR_MAGIC:
                sub = parse_ar_archive(data, base_offset=offset, archive_size=size)
            else:
                sub = ParsedBinary(fmt="macho64", file_size=size)
                sub.fmt = _parse_macho_object_into(
                    data=data,
                    base_offset=offset,
                    obj_size=size,
                    parsed=sub,
                    member_name="",
                )
                for r in sub.ranges:
                    r.start -= offset
                    r.end -= offset
            sub_on_disk, sub_sections = reconcile_on_disk(sub)
            parsed.slices.append(
                {
                    "cputype": cputype,
                    "cpusubtype": cpusubtype,
                    "offset": offset,
                    "bytes": size,
                    "format": sub.fmt,
                    "onDisk": sub_on_disk,
                    "onDiskSections": sub_sections,
                    "memoryOnly": {
                        "total": sum(sub.memory_only.values()),
                        "sections": dict(sorted(sub.memory_only.items())),
                    },
                }
            )
            for r in sub.ranges:
                parsed.ranges.append(
                    FileRange(
                        start=offset + r.start,
                        end=offset + r.end,
                        bucket=r.bucket,
                        name=r.name,
                    )
                )
            for k, v in sub.memory_only.items():
                parsed.memory_only[k] += v
            entry_off += entry_size
        return parsed

    raise ValueError(f"unsupported binary format (magic={data[:8].hex()}): {path}")


def reconcile_on_disk(parsed: ParsedBinary) -> tuple[dict[str, int], dict[str, int]]:
    """Sweep file-offset ranges so every on-disk byte is counted exactly once."""
    buckets: dict[str, int] = {b: 0 for b in ON_DISK_BUCKETS}
    section_bytes: dict[str, int] = defaultdict(int)

    ordered = sorted(parsed.ranges, key=lambda r: (r.start, -(r.end - r.start)))
    cursor = 0
    for r in ordered:
        start = max(r.start, cursor)
        if start >= r.end:
            continue
        length = r.end - start
        buckets[r.bucket] += length
        section_bytes[r.name] += length
        cursor = r.end

    assigned = sum(buckets[b] for b in ON_DISK_BUCKETS if b != "headers_and_padding")
    if assigned > parsed.file_size:
        raise AssertionError(
            f"assigned file bytes ({assigned}) exceeded file size ({parsed.file_size})"
        )
    buckets["headers_and_padding"] = parsed.file_size - assigned
    buckets["total"] = parsed.file_size

    assert (
        sum(buckets[b] for b in ON_DISK_BUCKETS) == parsed.file_size
    ), "on-disk buckets failed to reconcile 100% of file size"

    sorted_sections = dict(
        sorted(section_bytes.items(), key=lambda kv: (-kv[1], kv[0]))
    )
    return buckets, sorted_sections


# Crate attribution from demangled nm output
_RUST_HASH_SUFFIX_RE = re.compile(r"::h[0-9a-f]{16}$")
_DROP_IN_PLACE_RE = re.compile(r"^core::ptr::drop_in_place<(.+)>$")
_IDENT_PATH_RE = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)::")
_STRIPPED_LOCAL_RE = re.compile(r"^(?:l\d+|ltmp\d+|Ltmp\d+|\.L[A-Za-z0-9_.$]+|GCC_except_table\d+)$")
_RUST_LEGACY_ESCAPES = (
    ("$LT$", "<"),
    ("$GT$", ">"),
    ("$LP$", "("),
    ("$RP$", ")"),
    ("$C$", ","),
    ("$SP$", "@"),
    ("$BP$", "*"),
    ("$RF$", "&"),
    ("$u20$", " "),
    ("$u7b$", "{"),
    ("$u7d$", "}"),
    ("$u5b$", "["),
    ("$u5d$", "]"),
    ("$u3b$", ";"),
    ("$u27$", "'"),
)
_CPP_THUNK_PREFIX_RE = re.compile(
    r"^(?:(?:virtual|non-virtual)\s+thunk\s+to\s+|vtable\s+for\s+|typeinfo\s+(?:for|name\s+for)\s+|guard\s+variable\s+for\s+)"
)


def _unescape_rust_legacy(name: str) -> str:
    if "$" in name:
        for tok, rep in _RUST_LEGACY_ESCAPES:
            if tok in name:
                name = name.replace(tok, rep)
    if ".." in name:
        name = name.replace("..", "::")
    return name


def _extract_leading_crate(expr: str) -> str | None:
    expr = expr.strip()
    while expr:
        if expr.startswith("&mut "):
            expr = expr[5:].strip()
        elif expr.startswith("*const "):
            expr = expr[7:].strip()
        elif expr.startswith("*mut "):
            expr = expr[5:].strip()
        elif expr.startswith("dyn "):
            expr = expr[4:].strip()
        elif expr[0] in "<&*([ ":
            expr = expr[1:].strip()
        else:
            break
    m = _IDENT_PATH_RE.match(expr)
    if m:
        return m.group(1)
    return None


def classify_symbol_crate(symbol: str) -> str | None:
    """Return owning crate/component name, or None for anonymous/stripped locals."""
    name = symbol.strip()
    if _STRIPPED_LOCAL_RE.match(name):
        return None
    if name.startswith("_") and not name.startswith("__"):
        name = name[1:]
    name = _RUST_HASH_SUFFIX_RE.sub("", name)
    name = _unescape_rust_legacy(name)
    if name.startswith("_") and not name.startswith("__") and "::" in name:
        name = name[1:]

    # Strip C++ thunk / vtable / RTTI prefixes
    name = _CPP_THUNK_PREFIX_RE.sub("", name).strip()

    # Attribute core::ptr::drop_in_place<T> to T's owning crate when identifiable.
    drop_match = _DROP_IN_PLACE_RE.match(name)
    if drop_match:
        inner = _extract_leading_crate(drop_match.group(1))
        if inner:
            return inner
        return "core"

    # Trait impls: <Type as Trait>::method -> prefer concrete Type crate, else Trait crate.
    if name.startswith("<"):
        as_idx = name.find(" as ")
        if as_idx != -1:
            lhs = _extract_leading_crate(name[1:as_idx])
            if lhs and lhs not in ("core", "alloc", "std"):
                return lhs
            rhs = _extract_leading_crate(name[as_idx + 4 :])
            if rhs:
                return rhs
            if lhs:
                return lhs
        lead = _extract_leading_crate(name)
        if lead:
            return lead

    # C++ anonymous namespace
    if "(anonymous namespace)::" in name:
        return "[anonymous_namespace]"

    # C++ demangled functions with return types (possibly qualified, e.g.
    # "other::Type Luau::helper<int>(int)" or "void std::__ndk1::vec::push()")
    if "(" in name and "::" in name and not name.startswith("<"):
        head = name.split("(", 1)[0].strip()
        # Split top-level whitespace (outside template angle brackets) to isolate
        # the qualified function name from its return type.
        depth = 0
        last_space = -1
        for i, ch in enumerate(head):
            if ch == "<":
                depth += 1
            elif ch == ">" and depth > 0:
                depth -= 1
            elif ch == " " and depth == 0:
                last_space = i
        if last_space != -1:
            candidate = head[last_space + 1 :].lstrip("*&")
            if "::" in candidate:
                name = candidate
    elif "::" in name:
        before_scope = name.split("::", 1)[0].strip()
        if " " in before_scope and not before_scope.startswith("<"):
            candidate_prefix = before_scope.rsplit(" ", 1)[-1].lstrip("*&")
            rest = name.split("::", 1)[1]
            name = f"{candidate_prefix}::{rest}"

    # C++ STL vs Rust std
    if name.startswith(("std::__1::", "std::__ndk1::")):
        return "libc++"

    if "::" in name:
        first = name.split("::", 1)[0].strip()
        if first == "Luau":
            return "luau"
        if first == "rive":
            return "rive_cpp"
        if first.startswith(("Vma", "vma")):
            return "vk_mem"
        if first == "__cxxabiv1":
            return "libc++abi"
        if first == "__rustc":
            return "rustc_runtime"
        if first and (first[0].isalpha() or first.startswith("_")):
            return first

    # Known C / runtime prefixes
    if name.startswith("nux_machine_"):
        return "nux_machine_capi"
    if name.startswith("nux_product_"):
        return "nux_apple_product_extension"
    if name.startswith("nux_"):
        return "nux_capi"
    if name.startswith(("vma", "Vma")):
        return "vk_mem"
    if name.startswith(("lua_", "luaL_", "luaopen_", "luau_")):
        return "luau"
    if name.startswith(
        (
            "__aarch64_",
            "___chkstk",
            "__chkstk",
            "__rust_",
            "rust_eh_personality",
            "_rust_eh_personality",
            "rust_begin_unwind",
        )
    ):
        return "rustc_runtime"
    return "[c_or_unknown]"


@dataclass
class NmSymbol:
    addr: int
    size: int | None
    sym_type: str
    name: str


def _parse_nm_lines(lines: list[str], is_archive: bool) -> list[tuple[str, list[NmSymbol]]]:
    """Parse llvm-nm / nm output into ordered (member_name, symbols) groups."""
    groups: list[tuple[str, list[NmSymbol]]] = []
    current_member = ""
    current_syms: list[NmSymbol] = []

    member_paren_re = re.compile(r"^.*\(([^)]+)\):$")
    member_plain_re = re.compile(r"^([^\s].*):$")
    # Formats:
    #   ELF with -S:  0000000000123456 0000000000000040 T foo
    #   Without -S:   0000000000123456 T foo
    sym_with_size_re = re.compile(r"^([0-9a-fA-F]+)\s+([0-9a-fA-F]+)\s+([A-Za-z])\s+(.*)$")
    sym_no_size_re = re.compile(r"^([0-9a-fA-F]+)\s+([A-Za-z])\s+(.*)$")

    for raw_line in lines:
        line = raw_line.rstrip("\r\n")
        if not line:
            continue
        m_sz = sym_with_size_re.match(line)
        if m_sz:
            current_syms.append(
                NmSymbol(
                    addr=int(m_sz.group(1), 16),
                    size=int(m_sz.group(2), 16),
                    sym_type=m_sz.group(3),
                    name=m_sz.group(4),
                )
            )
            continue
        m_no = sym_no_size_re.match(line)
        if m_no:
            current_syms.append(
                NmSymbol(
                    addr=int(m_no.group(1), 16),
                    size=None,
                    sym_type=m_no.group(2),
                    name=m_no.group(3),
                )
            )
            continue
        if is_archive:
            m_hdr = member_paren_re.match(line) or member_plain_re.match(line)
            if m_hdr:
                if current_member or current_syms:
                    groups.append((current_member, current_syms))
                current_member = m_hdr.group(1)
                current_syms = []
                continue

    if current_member or current_syms:
        groups.append((current_member, current_syms))
    return groups


def attribute_text_from_nm_output(
    parsed: ParsedBinary,
    total_text_bytes: int,
    nm_output: str,
    tool_label: str,
    top_crates: int = 30,
    top_symbols: int = 20,
) -> dict[str, object]:
    is_archive = parsed.fmt in ("macho-archive", "elf-archive")
    groups = _parse_nm_lines(nm_output.splitlines(), is_archive=is_archive)

    crate_bytes: dict[str, int] = defaultdict(int)
    crate_syms: dict[str, int] = defaultdict(int)
    symbol_entries: list[tuple[int, str, str]] = []
    member_occurrence_idx: dict[str, int] = defaultdict(int)
    counted_symbols = 0

    for member_name, syms in groups:
        lookup_key = member_name if is_archive else ""
        occ_list = parsed.text_spans_by_member.get(lookup_key)
        if not occ_list:
            continue
        occ_idx = member_occurrence_idx[lookup_key]
        member_occurrence_idx[lookup_key] += 1
        if occ_idx >= len(occ_list):
            continue
        text_spans = occ_list[occ_idx]
        if not text_spans:
            continue

        # Relocatable ELF objects with -ffunction-sections have multiple .text.*
        # sections all starting at address 0; nm output lacks section indices so
        # matching by address alone would attribute the same symbol to every
        # overlapping section. Leave overlapping address spans unattributed.
        sorted_spans = sorted(text_spans, key=lambda s: (s.addr, s.size))
        non_overlapping_spans: list[TextSectionSpan] = []
        for idx_s, sp in enumerate(sorted_spans):
            overlaps = False
            if idx_s > 0:
                prev = sorted_spans[idx_s - 1]
                if sp.addr < prev.addr + prev.size:
                    overlaps = True
            if idx_s + 1 < len(sorted_spans):
                nxt = sorted_spans[idx_s + 1]
                if nxt.addr < sp.addr + sp.size:
                    overlaps = True
            if not overlaps:
                non_overlapping_spans.append(sp)
        if not non_overlapping_spans:
            continue

        # Keep only defined text-like symbols inside a known text section.
        text_syms = [s for s in syms if s.sym_type in ("T", "t", "W", "w")]
        if not text_syms:
            continue

        for span in non_overlapping_spans:
            sec_start = span.addr
            sec_end = span.addr + span.size
            by_addr: dict[int, list[NmSymbol]] = defaultdict(list)
            for s in text_syms:
                if sec_start <= s.addr < sec_end:
                    by_addr[s.addr].append(s)
            if not by_addr:
                continue

            sorted_addrs = sorted(by_addr.keys())
            covered_until = sec_start
            for idx_a, addr in enumerate(sorted_addrs):
                next_addr = sorted_addrs[idx_a + 1] if idx_a + 1 < len(sorted_addrs) else sec_end
                candidates = by_addr[addr]
                # Prefer a classifiable symbol over anonymous locals (e.g. ltmp0),
                # then largest explicit size, then deterministic name order.
                best_sym: NmSymbol | None = None
                best_crate: str | None = None
                best_key: tuple[int, int, str] | None = None
                for cand in candidates:
                    cand_crate = classify_symbol_crate(cand.name)
                    key = (
                        0 if cand_crate is not None else 1,
                        -(cand.size or 0),
                        cand.name,
                    )
                    if best_key is None or key < best_key:
                        best_key = key
                        best_sym = cand
                        best_crate = cand_crate
                assert best_sym is not None

                if best_sym.size is not None and best_sym.size > 0:
                    sym_end = min(addr + best_sym.size, sec_end)
                else:
                    sym_end = min(next_addr, sec_end)

                eff_start = max(addr, covered_until)
                if eff_start >= sym_end:
                    continue
                nbytes = sym_end - eff_start
                covered_until = sym_end

                if best_crate is None:
                    continue
                crate_bytes[best_crate] += nbytes
                crate_syms[best_crate] += 1
                counted_symbols += 1
                symbol_entries.append((nbytes, best_crate, _unescape_rust_legacy(best_sym.name)))

    attributed_bytes = sum(crate_bytes.values())
    if attributed_bytes > total_text_bytes:
        raise AssertionError(
            f"attributed .text bytes ({attributed_bytes}) exceeded total .text ({total_text_bytes})"
        )
    unattributed_bytes = total_text_bytes - attributed_bytes

    ranked_crates = [
        {"crate": crate, "bytes": nbytes, "symbols": crate_syms[crate]}
        for crate, nbytes in sorted(crate_bytes.items(), key=lambda kv: (-kv[1], kv[0]))[
            :top_crates
        ]
    ]
    all_crates_count = len(crate_bytes)
    symbol_entries.sort(key=lambda item: (-item[0], item[2]))
    ranked_symbols = [
        {"symbol": name, "crate": crate, "bytes": nbytes}
        for nbytes, crate, name in symbol_entries[:top_symbols]
    ]

    return {
        "tool": tool_label,
        "totalTextBytes": total_text_bytes,
        "attributedBytes": attributed_bytes,
        "unattributedBytes": unattributed_bytes,
        "symbolCount": counted_symbols,
        "crateCount": all_crates_count,
        "crates": ranked_crates,
        "topSymbols": ranked_symbols,
    }


def resolve_nm_tool(requested: str | None) -> str | None:
    if requested:
        return requested
    for candidate in ("llvm-nm", "nm"):
        found = shutil.which(candidate)
        if found:
            return found
    return None


def run_nm(path: pathlib.Path, fmt: str, nm_tool: str) -> str:
    cmd = [nm_tool, "--defined-only", "-n", "-C"]
    if fmt in ("elf32", "elf64", "elf-archive"):
        cmd.append("-S")
    elif fmt in ("macho32", "macho64", "macho-archive"):
        cmd.append("--no-llvm-bc")
    cmd.append(str(path))
    proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
    if proc.returncode != 0 and "--no-llvm-bc" in cmd:
        # Retry without --no-llvm-bc for non-LLVM nm binaries that lack the flag.
        fallback_cmd = [arg for arg in cmd if arg != "--no-llvm-bc"]
        proc = subprocess.run(fallback_cmd, capture_output=True, text=True, check=False)
    if proc.returncode != 0:
        raise RuntimeError(
            f"{nm_tool} failed (exit {proc.returncode}) on {path}: {proc.stderr.strip()}"
        )
    return proc.stdout


def analyze_binary(
    path: pathlib.Path,
    nm_tool: str | None = None,
    save_symbols: pathlib.Path | None = None,
    top_crates: int = 30,
    top_symbols: int = 20,
) -> dict[str, object]:
    parsed = parse_binary(path)
    on_disk, on_disk_sections = reconcile_on_disk(parsed)
    memory_only = {
        "total": sum(parsed.memory_only.values()),
        "sections": dict(
            sorted(parsed.memory_only.items(), key=lambda kv: (-kv[1], kv[0]))
        ),
    }

    report: dict[str, object] = {
        "schemaVersion": 1,
        "path": str(path),
        "format": parsed.fmt,
        "fileBytes": parsed.file_size,
        "onDisk": on_disk,
        "onDiskSections": on_disk_sections,
        "memoryOnly": memory_only,
    }
    if parsed.fmt in ("macho-archive", "elf-archive"):
        report["archive"] = {
            "objectMembers": parsed.archive_members,
            "symdefBytes": parsed.symdef_bytes,
        }
    if parsed.fmt == "macho-fat":
        report["slices"] = parsed.slices

    resolved_nm = resolve_nm_tool(nm_tool)
    if save_symbols is not None and (parsed.fmt == "macho-fat" or not resolved_nm):
        reason = (
            "universal fat Mach-O binaries require per-slice extraction"
            if parsed.fmt == "macho-fat"
            else "no nm/llvm-nm tool was found"
        )
        raise RuntimeError(f"cannot write --save-symbols {save_symbols}: {reason}")
    if parsed.fmt != "macho-fat" and resolved_nm:
        try:
            nm_output = run_nm(path, parsed.fmt, resolved_nm)
        except RuntimeError as exc:
            if nm_tool is not None or save_symbols is not None:
                raise
            report["textAttribution"] = {
                "tool": None,
                "nmError": str(exc),
                "totalTextBytes": on_disk["text"],
                "attributedBytes": 0,
                "unattributedBytes": on_disk["text"],
                "symbolCount": 0,
                "crateCount": 0,
                "crates": [],
                "topSymbols": [],
            }
        else:
            if save_symbols is not None:
                save_symbols.parent.mkdir(parents=True, exist_ok=True)
                save_symbols.write_text(nm_output, encoding="utf-8")
            report["textAttribution"] = attribute_text_from_nm_output(
                parsed=parsed,
                total_text_bytes=on_disk["text"],
                nm_output=nm_output,
                tool_label=pathlib.Path(resolved_nm).name,
                top_crates=top_crates,
                top_symbols=top_symbols,
            )
    else:
        report["textAttribution"] = {
            "tool": None,
            "totalTextBytes": on_disk["text"],
            "attributedBytes": 0,
            "unattributedBytes": on_disk["text"],
            "symbolCount": 0,
            "crateCount": 0,
            "crates": [],
            "topSymbols": [],
        }

    return report


def format_human_summary(report: dict[str, object]) -> str:
    file_bytes = int(report["fileBytes"])
    on_disk = report["onDisk"]
    mem = report["memoryOnly"]
    attr = report["textAttribution"]
    lines = [
        f"Binary: {report['path']} ({report['format']}, {file_bytes:,} bytes / {file_bytes / (1024 * 1024):.2f} MiB)",
        "On-disk breakdown (100% reconciled):",
    ]
    for bucket in ON_DISK_BUCKETS:
        val = int(on_disk[bucket])
        pct = (100.0 * val / file_bytes) if file_bytes else 0.0
        lines.append(f"  {bucket:<20} {val:>12,} B  ({pct:5.1f}%)")
    lines.append(f"Memory-only (NOBITS/ZEROFILL): {int(mem['total']):,} B")
    if attr["totalTextBytes"]:
        lines.append(
            f"Best-effort .text attribution ({attr['tool'] or 'none'}): "
            f"attributed {int(attr['attributedBytes']):,} B + "
            f"unattributed {int(attr['unattributedBytes']):,} B = "
            f"{int(attr['totalTextBytes']):,} B ({int(attr['symbolCount'])} symbols)"
        )
        for entry in attr["crates"][:15]:
            lines.append(
                f"  {entry['crate']:<32} {int(entry['bytes']):>10,} B  ({int(entry['symbols'])} syms)"
            )
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="File-offset-accurate ELF/Mach-O size breakdown and pre-strip .text attribution."
    )
    parser.add_argument("binary", type=pathlib.Path, help="Path to .so, .a, .o, or Mach-O binary")
    parser.add_argument("--nm", dest="nm_tool", default=None, help="Path to nm or llvm-nm")
    parser.add_argument(
        "--json",
        dest="json_out",
        default=None,
        help="Write JSON report to this path (or '-' for stdout)",
    )
    parser.add_argument(
        "--save-symbols",
        dest="save_symbols",
        type=pathlib.Path,
        default=None,
        help="Persist raw pre-strip nm symbol inventory to this path",
    )
    parser.add_argument("--top-crates", type=int, default=30)
    parser.add_argument("--top-symbols", type=int, default=20)
    parser.add_argument("--quiet", action="store_true")
    args = parser.parse_args(argv)

    report = analyze_binary(
        path=args.binary,
        nm_tool=args.nm_tool,
        save_symbols=args.save_symbols,
        top_crates=args.top_crates,
        top_symbols=args.top_symbols,
    )

    if args.json_out == "-":
        print(json.dumps(report, indent=2))
    else:
        if args.json_out:
            out_path = pathlib.Path(args.json_out)
            out_path.parent.mkdir(parents=True, exist_ok=True)
            out_path.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        if not args.quiet:
            print(format_human_summary(report))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
