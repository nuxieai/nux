#!/usr/bin/env python3
"""Android API 23 ELF64 loader compatibility and compiler-free symbol checks.

Ported from nux-machine-capi's Android binary verifier so the unified Android
runtime cdylib (`libnux_capi.so`) retains full Android 6.0 (API 23) loader
qualification (no DT_RELR*/DT_TLSDESC*, no native ELF TLS, valid .note.android.ident,
valid DT_VERNEED / DT_GNU_HASH / DT_HASH, and exact API 23 strong symbol imports)
plus compiler-free verification across shipping mobile libraries.
"""

from __future__ import annotations

import functools
import json
from pathlib import Path
import struct
from typing import NamedTuple

ANDROID_API_LEVEL = 23
ALLOWED_ANDROID_NEEDED = frozenset({"libc.so", "libdl.so", "liblog.so", "libm.so"})
ALLOWED_ANDROID_API23_VERNEEDS: dict[str, frozenset[str]] = {
    "libc.so": frozenset({"LIBC"}),
    "libdl.so": frozenset({"LIBC"}),
    "libm.so": frozenset({"LIBC"}),
    "liblog.so": frozenset(),
}
ANDROID_MACHINE_TO_ABI = {183: "arm64-v8a", 62: "x86_64"}
DISALLOWED_POST_API23_DYNAMIC_TAGS: dict[int, str] = {
    17: "DT_REL",
    18: "DT_RELSZ",
    19: "DT_RELENT",
    35: "DT_RELRSZ",
    36: "DT_RELR",
    37: "DT_RELRENT",
    0x6000000F: "DT_ANDROID_REL",
    0x60000010: "DT_ANDROID_RELSZ",
    0x6FFFE000: "DT_ANDROID_RELR",
    0x6FFFE001: "DT_ANDROID_RELRSZ",
    0x6FFFE003: "DT_ANDROID_RELRENT",
    0x6FFFE005: "DT_ANDROID_RELRCOUNT",
    0x6FFFFEF6: "DT_TLSDESC_PLT",
    0x6FFFFEF7: "DT_TLSDESC_GOT",
}
NATIVE_ELF_TLS_RELOCATIONS: dict[int, dict[int, str]] = {
    183: {  # EM_AARCH64
        1028: "R_AARCH64_TLS_DTPMOD64",
        1029: "R_AARCH64_TLS_DTPREL64",
        1030: "R_AARCH64_TLS_TPREL64",
        1031: "R_AARCH64_TLSDESC",
    },
    62: {  # EM_X86_64
        16: "R_X86_64_DTPMOD64",
        17: "R_X86_64_DTPOFF64",
        18: "R_X86_64_TPOFF64",
        36: "R_X86_64_TLSDESC",
    },
}
ALLOWED_ANDROID_API23_RELOCATIONS: dict[int, frozenset[int]] = {
    183: frozenset({  # EM_AARCH64 (Android 6.0.1 API 23 shared-library linker)
        0,     # R_AARCH64_NONE
        257,   # R_AARCH64_ABS64
        1025,  # R_AARCH64_GLOB_DAT
        1026,  # R_AARCH64_JUMP_SLOT
        1027,  # R_AARCH64_RELATIVE
        1032,  # R_AARCH64_IRELATIVE
    }),
    62: frozenset({  # EM_X86_64 (Android 6.0.1 API 23 shared-library linker)
        0,   # R_X86_64_NONE
        1,   # R_X86_64_64
        2,   # R_X86_64_PC32
        6,   # R_X86_64_GLOB_DAT
        7,   # R_X86_64_JUMP_SLOT
        8,   # R_X86_64_RELATIVE
        37,  # R_X86_64_IRELATIVE
    }),
}
FORBIDDEN_COMPILER_PACKAGES: frozenset[str] = frozenset({
    "nux-luau-ast",
    "nux-luau-bytecode",
    "nux-luau-common",
    "nux-luau-compiler",
    "nux-machine-capi-compile",
    "nux-machine-harness",
    "nuxie-scene-compiler",
    "primer-compile",
    "primer-folder",
    "primer-web-dom",
    "rive-compiler-core",
    "rive-compiler-svg",
    "scripted-resource-compiler",
})
COMPILER_CRATES: tuple[str, ...] = tuple(
    sorted(pkg.replace("-", "_") for pkg in FORBIDDEN_COMPILER_PACKAGES)
)


def find_compiler_symbols(symbol_names: list[str]) -> list[str]:
    """Return any symbol names carrying a Rust mangled segment for COMPILER_CRATES."""
    found: set[str] = set()
    for name in symbol_names:
        for crate in COMPILER_CRATES:
            segment = f"{len(crate)}{crate}"
            at = name.find(segment)
            while at != -1:
                if at == 0 or not name[at - 1].isdigit():
                    found.add(name)
                    break
                at = name.find(segment, at + 1)
    return sorted(found)


@functools.lru_cache(maxsize=1)
def _load_android_api23_symbols() -> dict[str, dict[str, frozenset[str]]]:
    table_path = Path(__file__).resolve().with_name("android_api23_symbols.json")
    doc = json.loads(table_path.read_text(encoding="utf-8"))
    if doc.get("androidApiLevel") != ANDROID_API_LEVEL:
        raise ValueError(
            f"unexpected androidApiLevel {doc.get('androidApiLevel')!r} in {table_path}"
        )
    libraries = doc["libraries"]
    return {
        lib: {ver: frozenset(syms) for ver, syms in libraries.get(lib, {}).items()}
        for lib in ALLOWED_ANDROID_NEEDED
    }


def _read_c_string(table: bytes, offset: int, label: str) -> str:
    if offset < 0 or offset >= len(table):
        raise ValueError(f"{label}: ELF string table offset {offset} out of range")
    end = table.find(b"\x00", offset)
    if end == -1:
        raise ValueError(f"{label}: unterminated ELF string at offset {offset}")
    return table[offset:end].decode("utf-8", errors="replace")


class _ElfSection(NamedTuple):
    sh_type: int
    sh_flags: int
    sh_offset: int
    sh_size: int
    sh_link: int
    sh_entsize: int
    sh_name: int
    sh_addr: int
    sh_info: int
    sh_addralign: int


def _parse_elf_sections(data: bytes, label: str) -> list[_ElfSection]:
    if len(data) < 64:
        raise ValueError(f"{label}: truncated ELF header")
    sh_offset = struct.unpack_from("<Q", data, 40)[0]
    sh_entsize, sh_num = struct.unpack_from("<HH", data, 58)
    if sh_offset == 0 or sh_entsize < 64:
        raise ValueError(f"{label}: ELF object has no valid section header table")
    if sh_offset < 64 or sh_offset + sh_entsize > len(data):
        raise ValueError(f"{label}: truncated ELF section header table")
    if sh_num == 0:
        sh_num = struct.unpack_from("<Q", data, sh_offset + 32)[0]
    if sh_num == 0 or sh_offset + sh_entsize * sh_num > len(data):
        raise ValueError(f"{label}: truncated ELF section header table")
    sections: list[_ElfSection] = []
    for index in range(sh_num):
        entry = sh_offset + index * sh_entsize
        (
            sh_name,
            sh_type,
            sh_flags,
            sh_addr,
            sec_off,
            sec_size,
            sh_link,
            sh_info,
            sh_addralign,
            sec_entsize,
        ) = struct.unpack_from("<IIQQQQIIQQ", data, entry)
        if sh_type != 8 and sec_off + sec_size > len(data):  # SHT_NOBITS == 8
            raise ValueError(f"{label}: ELF section {index} exceeds file size")
        sections.append(
            _ElfSection(
                sh_type=sh_type,
                sh_flags=sh_flags,
                sh_offset=sec_off,
                sh_size=sec_size,
                sh_link=sh_link,
                sh_entsize=sec_entsize,
                sh_name=sh_name,
                sh_addr=sh_addr,
                sh_info=sh_info,
                sh_addralign=sh_addralign,
            )
        )
    return sections


def _elf_gnu_hash(name: str) -> int:
    value = 5381
    for byte in name.encode("utf-8"):
        value = ((value << 5) + value + byte) & 0xFFFFFFFF
    return value


def _elf_sysv_hash(name: str) -> int:
    value = 0
    for byte in name.encode("utf-8"):
        value = ((value << 4) + byte) & 0xFFFFFFFF
        high = value & 0xF0000000
        if high:
            value ^= high >> 24
        value &= ~high & 0xFFFFFFFF
    return value


def _elf_load_vaddr_to_offset(
    data: bytes,
    vaddr: int,
    size: int,
    label: str,
    *,
    require_flags: int = 0,
) -> int:
    ph_offset = struct.unpack_from("<Q", data, 32)[0]
    ph_size, ph_count = struct.unpack_from("<HH", data, 54)
    if ph_size < 56 or ph_count == 0 or ph_offset + ph_size * ph_count > len(data):
        raise ValueError(f"{label}: malformed ELF program-header table")
    for index in range(ph_count):
        entry = ph_offset + index * ph_size
        if struct.unpack_from("<I", data, entry)[0] != 1:  # PT_LOAD
            continue
        p_flags = struct.unpack_from("<I", data, entry + 4)[0]
        p_offset = struct.unpack_from("<Q", data, entry + 8)[0]
        p_vaddr = struct.unpack_from("<Q", data, entry + 16)[0]
        p_filesz = struct.unpack_from("<Q", data, entry + 32)[0]
        if p_vaddr <= vaddr and vaddr + size <= p_vaddr + p_filesz:
            if (p_flags & require_flags) != require_flags:
                raise ValueError(
                    f"{label}: virtual address {vaddr:#x} is mapped without required PT_LOAD flags {require_flags:#x}"
                )
            return p_offset + (vaddr - p_vaddr)
    raise ValueError(f"{label}: virtual address {vaddr:#x} (size {size}) is not mapped by any PT_LOAD segment")


def _find_pt_dynamic(data: bytes, label: str) -> tuple[int, int, int, int]:
    ph_offset = struct.unpack_from("<Q", data, 32)[0]
    ph_size, ph_count = struct.unpack_from("<HH", data, 54)
    if ph_size < 56 or ph_count == 0 or ph_offset + ph_size * ph_count > len(data):
        raise ValueError(f"{label}: malformed ELF program-header table")
    found: list[tuple[int, int, int, int]] = []
    for index in range(ph_count):
        entry = ph_offset + index * ph_size
        if struct.unpack_from("<I", data, entry)[0] == 2:  # PT_DYNAMIC
            p_offset = struct.unpack_from("<Q", data, entry + 8)[0]
            p_vaddr = struct.unpack_from("<Q", data, entry + 16)[0]
            p_filesz = struct.unpack_from("<Q", data, entry + 32)[0]
            p_memsz = struct.unpack_from("<Q", data, entry + 40)[0]
            if p_offset + p_filesz > len(data):
                raise ValueError(f"{label}: truncated PT_DYNAMIC segment")
            found.append((p_offset, p_vaddr, p_filesz, p_memsz))
    if len(found) != 1:
        raise ValueError(f"{label}: expected 1 PT_DYNAMIC segment, found {len(found)}")
    return found[0]


def _parse_android_ident_notes(data: bytes, sections: list[_ElfSection], label: str) -> list[int]:
    regions: list[tuple[int, int, int]] = []
    seen_regions: set[tuple[int, int]] = set()
    for sec in sections:
        if sec.sh_type == 7 and sec.sh_size > 0:  # SHT_NOTE
            align = 8 if sec.sh_addralign == 8 else 4
            regions.append((sec.sh_offset, sec.sh_size, align))
            seen_regions.add((sec.sh_offset, sec.sh_size))

    ph_offset = struct.unpack_from("<Q", data, 32)[0]
    ph_size, ph_count = struct.unpack_from("<HH", data, 54)
    if ph_size >= 56 and ph_count > 0 and ph_offset + ph_size * ph_count <= len(data):
        for index in range(ph_count):
            entry = ph_offset + index * ph_size
            if struct.unpack_from("<I", data, entry)[0] != 4:  # PT_NOTE
                continue
            p_offset = struct.unpack_from("<Q", data, entry + 8)[0]
            p_filesz = struct.unpack_from("<Q", data, entry + 32)[0]
            p_align = struct.unpack_from("<Q", data, entry + 48)[0]
            if p_offset + p_filesz > len(data):
                raise ValueError(f"{label}: truncated PT_NOTE segment")
            if p_filesz > 0 and (p_offset, p_filesz) not in seen_regions:
                regions.append((p_offset, p_filesz, 8 if p_align == 8 else 4))
                seen_regions.add((p_offset, p_filesz))

    api_levels: list[int] = []
    for region_off, region_size, align in regions:
        pos = region_off
        end = region_off + region_size
        while pos < end:
            if pos + 12 > end:
                raise ValueError(f"{label}: malformed ELF note header")
            n_namesz, n_descsz, n_type = struct.unpack_from("<III", data, pos)
            name_start = pos + 12
            name_end = name_start + n_namesz
            desc_start = region_off + ((name_end - region_off + align - 1) // align) * align
            desc_end = desc_start + n_descsz
            next_pos = region_off + ((desc_end - region_off + align - 1) // align) * align
            if name_end > end or desc_end > end:
                raise ValueError(f"{label}: truncated ELF note entry")
            if data[name_start:name_end] == b"Android\x00" and n_type == 1:
                if n_descsz < 4:
                    raise ValueError(f"{label}: truncated Android ident note descriptor")
                api_levels.append(struct.unpack_from("<I", data, desc_start)[0])
            pos = next_pos
    return api_levels


def _validate_elf_verneed(
    data: bytes,
    dt_verneed: int | None,
    dt_verneednum: int | None,
    dynstr: bytes,
    sections: list[_ElfSection],
    label: str,
) -> dict[int, tuple[str, str]]:
    verneed_sections = [sec for sec in sections if sec.sh_type == 0x6FFFFFFE]
    if len(verneed_sections) > 1:
        raise ValueError(f"{label}: expected at most 1 SHT_GNU_VERNEED section, found {len(verneed_sections)}")
    if (dt_verneed is None) != (dt_verneednum is None):
        raise ValueError(f"{label}: dynamic section must specify both DT_VERNEED and DT_VERNEEDNUM")
    if dt_verneed is None:
        if verneed_sections:
            raise ValueError(f"{label}: SHT_GNU_VERNEED present without DT_VERNEED")
        return {}
    if dt_verneednum is None or dt_verneednum < 1:
        raise ValueError(f"{label}: invalid DT_VERNEEDNUM {dt_verneednum!r}")
    verneed_off = _elf_load_vaddr_to_offset(data, dt_verneed, 16, label)
    if verneed_sections:
        sec = verneed_sections[0]
        if sec.sh_addr != dt_verneed or sec.sh_offset != verneed_off:
            raise ValueError(f"{label}: DT_VERNEED does not match SHT_GNU_VERNEED")
    verneed_by_ndx: dict[int, tuple[str, str]] = {}
    cur = verneed_off
    seen_entries: set[int] = set()
    for idx in range(dt_verneednum):
        if cur in seen_entries or cur + 16 > len(data):
            raise ValueError(f"{label}: malformed DT_VERNEED table")
        seen_entries.add(cur)
        vn_version, vn_cnt, vn_file, vn_aux, vn_next = struct.unpack_from("<HHIII", data, cur)
        if vn_version != 1:
            raise ValueError(f"{label}: unsupported Elf64_Verneed version {vn_version}")
        file_name = _read_c_string(dynstr, vn_file, label)
        if file_name not in ALLOWED_ANDROID_API23_VERNEEDS:
            raise ValueError(f"{label}: VERNEED references disallowed library {file_name!r}")
        allowed_versions = ALLOWED_ANDROID_API23_VERNEEDS[file_name]
        aux = cur + vn_aux
        seen_aux: set[int] = set()
        for aux_idx in range(vn_cnt):
            if aux in seen_aux or aux + 16 > len(data):
                raise ValueError(f"{label}: malformed Elf64_Vernaux chain for {file_name!r}")
            seen_aux.add(aux)
            vna_hash, _vna_flags, vna_other, vna_name, vna_next = struct.unpack_from("<IHHII", data, aux)
            ver_name = _read_c_string(dynstr, vna_name, label)
            expected_hash = _elf_sysv_hash(ver_name)
            if vna_hash != expected_hash:
                raise ValueError(
                    f"{label}: VERNEED hash mismatch for {ver_name!r} from {file_name!r} "
                    f"(got {vna_hash:#x}, expected {expected_hash:#x})"
                )
            if ver_name not in allowed_versions:
                raise ValueError(
                    f"{label}: requires post-API-{ANDROID_API_LEVEL} symbol version {ver_name!r} "
                    f"from {file_name!r} (API {ANDROID_API_LEVEL} baseline allows {sorted(allowed_versions)})"
                )
            verneed_by_ndx[vna_other & 0x7FFF] = (file_name, ver_name)
            if aux_idx + 1 < vn_cnt:
                if vna_next == 0:
                    raise ValueError(f"{label}: truncated Elf64_Vernaux chain for {file_name!r}")
                aux += vna_next
        if idx + 1 < dt_verneednum:
            if vn_next == 0:
                raise ValueError(f"{label}: truncated DT_VERNEED chain")
            cur += vn_next
    return verneed_by_ndx


def _validate_gnu_hash_lookup(
    data: bytes,
    dt_gnu_hash: int,
    dynsym_entries: list[tuple[str, bool, bool]],
    exported_names: set[str],
    sections: list[_ElfSection],
    label: str,
) -> None:
    nsyms = len(dynsym_entries)
    gnu_hash_off = _elf_load_vaddr_to_offset(data, dt_gnu_hash, 16, label)
    gnu_hash_sections = [sec for sec in sections if sec.sh_type == 0x6FFFFFF6]
    if len(gnu_hash_sections) > 1:
        raise ValueError(f"{label}: expected at most 1 SHT_GNU_HASH section, found {len(gnu_hash_sections)}")
    if gnu_hash_sections:
        sec = gnu_hash_sections[0]
        if sec.sh_addr != dt_gnu_hash or sec.sh_offset != gnu_hash_off:
            raise ValueError(f"{label}: DT_GNU_HASH does not match SHT_GNU_HASH")

    nbuckets, symoffset, bloom_size, bloom_shift = struct.unpack_from("<IIII", data, gnu_hash_off)
    if nbuckets < 1 or bloom_size < 1 or (bloom_size & (bloom_size - 1)) != 0:
        raise ValueError(
            f"{label}: invalid DT_GNU_HASH header (nbuckets={nbuckets}, bloom_size={bloom_size})"
        )
    if symoffset > nsyms:
        raise ValueError(f"{label}: DT_GNU_HASH symoffset {symoffset} exceeds dynsym count {nsyms}")
    chain_count = nsyms - symoffset
    bloom_off = gnu_hash_off + 16
    buckets_off = bloom_off + bloom_size * 8
    chains_off = buckets_off + nbuckets * 4
    total_size = 16 + bloom_size * 8 + nbuckets * 4 + chain_count * 4
    if _elf_load_vaddr_to_offset(data, dt_gnu_hash, total_size, label) != gnu_hash_off:
        raise ValueError(f"{label}: DT_GNU_HASH table does not fit in its PT_LOAD mapping")

    bloom = struct.unpack_from(f"<{bloom_size}Q", data, bloom_off)
    buckets = struct.unpack_from(f"<{nbuckets}I", data, buckets_off)
    chains = struct.unpack_from(f"<{chain_count}I", data, chains_off)

    for bucket in buckets:
        if bucket != 0 and (bucket < symoffset or bucket >= nsyms):
            raise ValueError(f"{label}: DT_GNU_HASH bucket index {bucket} out of range [{symoffset}, {nsyms})")

    for name in sorted(exported_names):
        h = _elf_gnu_hash(name)
        word = bloom[(h // 64) % bloom_size]
        mask = (1 << (h % 64)) | (1 << ((h >> bloom_shift) % 64))
        if (word & mask) != mask:
            raise ValueError(f"{label}: exported symbol {name!r} rejected by DT_GNU_HASH bloom filter")
        sym_idx = buckets[h % nbuckets]
        if sym_idx == 0:
            raise ValueError(f"{label}: exported symbol {name!r} missing from DT_GNU_HASH buckets")
        resolved = False
        while sym_idx < nsyms:
            chain_val = chains[sym_idx - symoffset]
            if (chain_val | 1) == (h | 1):
                entry_name, is_defined_nonlocal, _ = dynsym_entries[sym_idx]
                if entry_name == name and is_defined_nonlocal:
                    resolved = True
                    break
            if chain_val & 1:
                break
            sym_idx += 1
        if not resolved:
            raise ValueError(f"{label}: exported symbol {name!r} is not resolvable via DT_GNU_HASH")


def _validate_sysv_hash_lookup(
    data: bytes,
    dt_hash: int,
    dynsym_entries: list[tuple[str, bool, bool]],
    exported_names: set[str],
    sections: list[_ElfSection],
    label: str,
) -> None:
    nsyms = len(dynsym_entries)
    hash_off = _elf_load_vaddr_to_offset(data, dt_hash, 8, label)
    hash_sections = [sec for sec in sections if sec.sh_type == 5]
    if len(hash_sections) > 1:
        raise ValueError(f"{label}: expected at most 1 SHT_HASH section, found {len(hash_sections)}")
    if hash_sections:
        sec = hash_sections[0]
        if sec.sh_addr != dt_hash or sec.sh_offset != hash_off:
            raise ValueError(f"{label}: DT_HASH does not match SHT_HASH")

    nbucket, nchain = struct.unpack_from("<II", data, hash_off)
    if nbucket < 1 or nchain < 1 or nchain > nsyms:
        raise ValueError(f"{label}: invalid DT_HASH header (nbucket={nbucket}, nchain={nchain}, nsyms={nsyms})")
    total_size = 8 + nbucket * 4 + nchain * 4
    if _elf_load_vaddr_to_offset(data, dt_hash, total_size, label) != hash_off:
        raise ValueError(f"{label}: DT_HASH table does not fit in its PT_LOAD mapping")

    buckets = struct.unpack_from(f"<{nbucket}I", data, hash_off + 8)
    chains = struct.unpack_from(f"<{nchain}I", data, hash_off + 8 + nbucket * 4)

    for name in sorted(exported_names):
        h = _elf_sysv_hash(name)
        sym_idx = buckets[h % nbucket]
        seen = 0
        resolved = False
        while sym_idx != 0:
            if sym_idx >= nchain or sym_idx >= nsyms or seen >= nchain:
                raise ValueError(f"{label}: corrupted DT_HASH chain while looking up {name!r}")
            entry_name, is_defined_nonlocal, _ = dynsym_entries[sym_idx]
            if entry_name == name and is_defined_nonlocal:
                resolved = True
                break
            sym_idx = chains[sym_idx]
            seen += 1
        if not resolved:
            raise ValueError(f"{label}: exported symbol {name!r} is not resolvable via DT_HASH")


def _decode_sleb128(buf: bytes, pos: int, label: str) -> tuple[int, int]:
    result = 0
    shift = 0
    while True:
        if pos >= len(buf):
            raise ValueError(f"{label}: truncated SLEB128 in Android packed relocation table")
        if shift >= 70:
            raise ValueError(f"{label}: oversized SLEB128 in Android packed relocation table")
        byte = buf[pos]
        pos += 1
        result |= (byte & 0x7F) << shift
        shift += 7
        if (byte & 0x80) == 0:
            if shift < 64 and (byte & 0x40) != 0:
                result |= -(1 << shift)
            elif shift >= 64 and (byte & 0x40) != 0:
                result -= 1 << shift
            if result < -(1 << 63) or result >= (1 << 63):
                raise ValueError(
                    f"{label}: out-of-range 64-bit SLEB128 value in Android packed relocation table"
                )
            return result, pos


def _decode_android_packed_rela_types(packed: bytes, label: str) -> set[int]:
    """Decode Android API 23+ APS2 SLEB128-packed Elf64_Rela table and return unique r_type values."""
    if len(packed) < 4 or packed[:4] != b"APS2":
        raise ValueError(
            f"{label}: Android packed relocation table must start with APS2 magic"
        )
    pos = 4
    num_relocs, pos = _decode_sleb128(packed, pos, label)
    if num_relocs < 0:
        raise ValueError(
            f"{label}: invalid negative relocation count {num_relocs} in APS2 table"
        )
    _reloc_offset, pos = _decode_sleb128(packed, pos, label)

    reloc_types: set[int] = set()
    decoded = 0
    while decoded < num_relocs:
        group_size, pos = _decode_sleb128(packed, pos, label)
        if group_size <= 0 or decoded + group_size > num_relocs:
            raise ValueError(
                f"{label}: invalid APS2 relocation group size {group_size} "
                f"(decoded={decoded}, total={num_relocs})"
            )
        group_flags, pos = _decode_sleb128(packed, pos, label)
        if group_flags < 0 or (group_flags & ~0x0F) != 0:
            raise ValueError(
                f"{label}: unsupported APS2 relocation group flags {group_flags:#x}"
            )
        grouped_by_info = (group_flags & 1) != 0
        grouped_by_offset_delta = (group_flags & 2) != 0
        grouped_by_addend = (group_flags & 4) != 0
        group_has_addend = (group_flags & 8) != 0

        if grouped_by_offset_delta:
            _offset_delta, pos = _decode_sleb128(packed, pos, label)
        group_info = 0
        if grouped_by_info:
            group_info, pos = _decode_sleb128(packed, pos, label)
        if grouped_by_addend and group_has_addend:
            _addend_delta, pos = _decode_sleb128(packed, pos, label)

        has_per_entry_fields = (
            not grouped_by_offset_delta
            or not grouped_by_info
            or (group_has_addend and not grouped_by_addend)
        )
        if not has_per_entry_fields:
            reloc_types.add(group_info & 0xFFFFFFFF)
        else:
            for _ in range(group_size):
                if not grouped_by_offset_delta:
                    _offset_delta, pos = _decode_sleb128(packed, pos, label)
                if grouped_by_info:
                    r_info = group_info
                else:
                    r_info, pos = _decode_sleb128(packed, pos, label)
                if group_has_addend and not grouped_by_addend:
                    _addend_delta, pos = _decode_sleb128(packed, pos, label)
                reloc_types.add(r_info & 0xFFFFFFFF)
        decoded += group_size

    # LLD appends zero padding when an APS2 section shrinks during layout convergence.
    if pos != len(packed) and any(byte != 0 for byte in packed[pos:]):
        raise ValueError(
            f"{label}: unexpected non-zero trailing bytes in APS2 relocation table ({len(packed) - pos} unread)"
        )
    return reloc_types


def _validate_no_native_elf_tls(
    data: bytes,
    e_machine: int,
    sections: list[_ElfSection],
    *,
    dt_rela: int | None,
    dt_relasz: int | None,
    dt_relaent: int | None,
    dt_android_rela: int | None = None,
    dt_android_relasz: int | None = None,
    dt_rel: int | None,
    dt_relsz: int | None,
    dt_relent: int | None,
    dt_jmprel: int | None,
    dt_pltrelsz: int | None,
    dt_pltrel: int | None,
    label: str,
) -> None:
    ph_offset = struct.unpack_from("<Q", data, 32)[0]
    ph_size, ph_count = struct.unpack_from("<HH", data, 54)
    if ph_size >= 56 and ph_count > 0 and ph_offset + ph_size * ph_count <= len(data):
        for index in range(ph_count):
            entry = ph_offset + index * ph_size
            if struct.unpack_from("<I", data, entry)[0] == 7:  # PT_TLS
                raise ValueError(
                    f"{label}: native ELF TLS segment (PT_TLS) requires Android API 29+, "
                    f"exceeding baseline API {ANDROID_API_LEVEL}"
                )

    for sec in sections:
        if (sec.sh_flags & 0x400) != 0:  # SHF_TLS
            raise ValueError(
                f"{label}: native ELF TLS section (SHF_TLS) requires Android API 29+, "
                f"exceeding baseline API {ANDROID_API_LEVEL}"
            )

    if dt_relaent is not None and dt_relaent != 24:
        raise ValueError(f"{label}: invalid DT_RELAENT {dt_relaent} (expected 24 for ELF64)")
    if dt_rel is not None or dt_relsz is not None or dt_relent is not None:
        raise ValueError(f"{label}: DT_REL relocations are unsupported by Android API {ANDROID_API_LEVEL} 64-bit linker")
    if dt_pltrel is not None and dt_pltrel != 7:
        raise ValueError(
            f"{label}: invalid DT_PLTREL {dt_pltrel} (Android API {ANDROID_API_LEVEL} 64-bit linker requires DT_RELA=7)"
        )

    disallowed_relocs = NATIVE_ELF_TLS_RELOCATIONS.get(e_machine, {})
    reloc_ranges: list[tuple[int, int, int]] = []
    seen_ranges: set[tuple[int, int]] = set()

    def _add_dyn_reloc_range(
        vaddr: int | None,
        size: int | None,
        entsize: int | None,
        expected_ent: int,
        tag_name: str,
    ) -> None:
        if vaddr is None and size is None:
            return
        if vaddr is None or size is None:
            raise ValueError(f"{label}: dynamic section specifies incomplete {tag_name} relocation table")
        if entsize is not None and entsize != expected_ent:
            raise ValueError(
                f"{label}: invalid {tag_name} entry size {entsize} (expected {expected_ent} for ELF64)"
            )
        if size == 0:
            return
        if size % expected_ent != 0:
            raise ValueError(
                f"{label}: malformed {tag_name} relocation table size {size} (entsize {expected_ent})"
            )
        off = _elf_load_vaddr_to_offset(data, vaddr, size, label)
        if (off, size) not in seen_ranges:
            reloc_ranges.append((off, size, expected_ent))
            seen_ranges.add((off, size))

    if (dt_android_rela is None) != (dt_android_relasz is None):
        raise ValueError(
            f"{label}: dynamic section specifies incomplete DT_ANDROID_RELA relocation table"
        )

    _add_dyn_reloc_range(dt_rela, dt_relasz, dt_relaent, 24, "DT_RELA")
    _add_dyn_reloc_range(dt_rel, dt_relsz, dt_relent, 16, "DT_REL")
    if dt_jmprel is not None or dt_pltrelsz is not None:
        if dt_pltrel == 17:
            _add_dyn_reloc_range(dt_jmprel, dt_pltrelsz, 16, 16, "DT_JMPREL")
        else:
            _add_dyn_reloc_range(dt_jmprel, dt_pltrelsz, 24, 24, "DT_JMPREL")

    packed_rela_ranges: list[tuple[int, int]] = []
    seen_packed_ranges: set[tuple[int, int]] = set()
    if dt_android_rela is not None and dt_android_relasz is not None:
        if dt_android_relasz == 0:
            raise ValueError(f"{label}: empty DT_ANDROID_RELA relocation table")
        off = _elf_load_vaddr_to_offset(data, dt_android_rela, dt_android_relasz, label)
        packed_rela_ranges.append((off, dt_android_relasz))
        seen_packed_ranges.add((off, dt_android_relasz))

    for sec in sections:
        if sec.sh_type == 9 and (sec.sh_flags & 0x2) != 0 and sec.sh_size > 0:
            raise ValueError(
                f"{label}: allocated SHT_REL section is unsupported by Android API {ANDROID_API_LEVEL} 64-bit linker"
            )
        if sec.sh_type in (0x60000001, 19, 0x6FFFFF00) and (sec.sh_flags & 0x2) != 0 and sec.sh_size > 0:
            raise ValueError(
                f"{label}: allocated section type {sec.sh_type:#x} is unsupported by Android API {ANDROID_API_LEVEL} 64-bit linker"
            )
        if sec.sh_type == 0x60000002 and (sec.sh_flags & 0x2) != 0 and sec.sh_size > 0:
            if (sec.sh_offset, sec.sh_size) not in seen_packed_ranges:
                packed_rela_ranges.append((sec.sh_offset, sec.sh_size))
                seen_packed_ranges.add((sec.sh_offset, sec.sh_size))
        if sec.sh_type == 4 and (sec.sh_flags & 0x2) != 0 and sec.sh_size > 0:
            expected_ent = 24
            if sec.sh_entsize != expected_ent or sec.sh_size % expected_ent != 0:
                raise ValueError(
                    f"{label}: malformed allocated relocation section (entsize={sec.sh_entsize}, "
                    f"expected={expected_ent}, size={sec.sh_size})"
                )
            if (sec.sh_offset, sec.sh_size) not in seen_ranges:
                reloc_ranges.append((sec.sh_offset, sec.sh_size, expected_ent))
                seen_ranges.add((sec.sh_offset, sec.sh_size))

    allowed_relocs = ALLOWED_ANDROID_API23_RELOCATIONS.get(e_machine, frozenset())

    def _check_reloc_type(r_type: int) -> None:
        if r_type in disallowed_relocs:
            raise ValueError(
                f"{label}: native ELF TLS relocation {disallowed_relocs[r_type]} ({r_type}) "
                f"requires Android API 29+, exceeding baseline API {ANDROID_API_LEVEL}"
            )
        if r_type not in allowed_relocs:
            raise ValueError(
                f"{label}: unsupported Android API {ANDROID_API_LEVEL} dynamic relocation type {r_type}"
            )

    for off, size, step in reloc_ranges:
        for pos in range(off, off + size, step):
            r_info = struct.unpack_from("<Q", data, pos + 8)[0]
            _check_reloc_type(r_info & 0xFFFFFFFF)

    for off, size in packed_rela_ranges:
        if off < 0 or off + size > len(data):
            raise ValueError(
                f"{label}: Android packed relocation range ({off:#x}, size {size}) exceeds ELF file size ({len(data)})"
            )
        for r_type in _decode_android_packed_rela_types(data[off : off + size], label):
            _check_reloc_type(r_type)


def inspect_elf_dynamic_binary(
    data: bytes,
    label: str,
) -> tuple[list[str], set[str], set[str], set[str], list[str]]:
    """Inspect ELF64 loader-facing dynamic tables, dynamic exports, and Android API 23 imports.

    Returns (sonames, needed, exported_dynamic_symbols, non_callable_exported_symbols, all_symbol_names).
    """
    sections = _parse_elf_sections(data, label)
    e_machine = struct.unpack_from("<H", data, 18)[0]
    abi = ANDROID_MACHINE_TO_ABI.get(e_machine)
    if abi is None:
        raise ValueError(f"{label}: unsupported ELF e_machine {e_machine}")
    api23_runtime = _load_android_api23_symbols()

    dynamic_sections = [sec for sec in sections if sec.sh_type == 6]
    if len(dynamic_sections) != 1:
        raise ValueError(f"{label}: expected 1 SHT_DYNAMIC section, found {len(dynamic_sections)}")
    dyn_sec = dynamic_sections[0]
    dyn_off, dyn_size, dyn_link, dyn_entsize = (
        dyn_sec.sh_offset,
        dyn_sec.sh_size,
        dyn_sec.sh_link,
        dyn_sec.sh_entsize,
    )
    pt_dyn_off, pt_dyn_vaddr, pt_dyn_filesz, pt_dyn_memsz = _find_pt_dynamic(data, label)
    if (pt_dyn_off, pt_dyn_vaddr, pt_dyn_filesz, pt_dyn_memsz) != (
        dyn_off,
        dyn_sec.sh_addr,
        dyn_size,
        dyn_size,
    ):
        raise ValueError(f"{label}: PT_DYNAMIC does not match SHT_DYNAMIC")
    if _elf_load_vaddr_to_offset(data, pt_dyn_vaddr, pt_dyn_filesz, label) != pt_dyn_off:
        raise ValueError(f"{label}: PT_DYNAMIC virtual range does not map through PT_LOAD to SHT_DYNAMIC")
    if dyn_link >= len(sections) or sections[dyn_link].sh_type != 3:
        raise ValueError(f"{label}: SHT_DYNAMIC does not link to a valid SHT_STRTAB")
    dynstr_sec = sections[dyn_link]
    dynstr_off, dynstr_size, dynstr_addr = dynstr_sec.sh_offset, dynstr_sec.sh_size, dynstr_sec.sh_addr
    dynstr = data[dynstr_off : dynstr_off + dynstr_size]

    step = dyn_entsize if dyn_entsize >= 16 else 16
    if dyn_size < 16 or dyn_size % step != 0:
        raise ValueError(f"{label}: malformed SHT_DYNAMIC section size")
    sonames: list[str] = []
    needed: set[str] = set()
    dt_strtab = dt_strsz = dt_symtab = dt_syment = None
    dt_hash_addr = dt_gnu_hash_addr = None
    dt_verneed = dt_verneednum = dt_versym = None
    dt_rela = dt_relasz = dt_relaent = None
    dt_android_rela = dt_android_relasz = None
    dt_rel = dt_relsz = dt_relent = None
    dt_jmprel = dt_pltrelsz = dt_pltrel = None

    for pos in range(dyn_off, dyn_off + dyn_size, step):
        d_tag, d_val = struct.unpack_from("<qQ", data, pos)
        if d_tag == 0:
            break
        if d_tag in DISALLOWED_POST_API23_DYNAMIC_TAGS:
            raise ValueError(
                f"{label}: uses post-API-{ANDROID_API_LEVEL} dynamic tag "
                f"{DISALLOWED_POST_API23_DYNAMIC_TAGS[d_tag]} ({d_tag:#x})"
            )
        if d_tag == 22 or (d_tag == 30 and (d_val & 0x4) != 0):
            raise ValueError(f"{label}: text relocations are forbidden on Android API {ANDROID_API_LEVEL}+")
        if d_tag == 30 and (d_val & 0x10) != 0:
            raise ValueError(
                f"{label}: native ELF TLS flag DF_STATIC_TLS requires Android API 29+, "
                f"exceeding baseline API {ANDROID_API_LEVEL}"
            )
        if d_tag == 14:
            sonames.append(_read_c_string(dynstr, d_val, label))
        elif d_tag == 1:
            needed.add(_read_c_string(dynstr, d_val, label))
        elif d_tag == 5:
            dt_strtab = d_val
        elif d_tag == 10:
            dt_strsz = d_val
        elif d_tag == 6:
            dt_symtab = d_val
        elif d_tag == 11:
            dt_syment = d_val
        elif d_tag == 4:
            dt_hash_addr = d_val
        elif d_tag == 0x6FFFFEF5:
            dt_gnu_hash_addr = d_val
        elif d_tag == 0x6FFFFFFE:
            dt_verneed = d_val
        elif d_tag == 0x6FFFFFFF:
            dt_verneednum = d_val
        elif d_tag == 0x6FFFFFF0:
            dt_versym = d_val
        elif d_tag == 7:
            dt_rela = d_val
        elif d_tag == 8:
            dt_relasz = d_val
        elif d_tag == 9:
            dt_relaent = d_val
        elif d_tag == 0x60000011:
            dt_android_rela = d_val
        elif d_tag == 0x60000012:
            dt_android_relasz = d_val
        elif d_tag == 17:
            dt_rel = d_val
        elif d_tag == 18:
            dt_relsz = d_val
        elif d_tag == 19:
            dt_relent = d_val
        elif d_tag == 23:
            dt_jmprel = d_val
        elif d_tag == 2:
            dt_pltrelsz = d_val
        elif d_tag == 20:
            dt_pltrel = d_val

    if dt_strtab is None or dt_strsz is None:
        raise ValueError(f"{label}: dynamic section is missing DT_STRTAB or DT_STRSZ")
    if dt_symtab is None or dt_syment is None:
        raise ValueError(f"{label}: dynamic section is missing DT_SYMTAB or DT_SYMENT")
    if dt_hash_addr is None and dt_gnu_hash_addr is None:
        raise ValueError(f"{label}: dynamic section is missing DT_HASH / DT_GNU_HASH")

    _validate_no_native_elf_tls(
        data,
        e_machine,
        sections,
        dt_rela=dt_rela,
        dt_relasz=dt_relasz,
        dt_relaent=dt_relaent,
        dt_android_rela=dt_android_rela,
        dt_android_relasz=dt_android_relasz,
        dt_rel=dt_rel,
        dt_relsz=dt_relsz,
        dt_relent=dt_relent,
        dt_jmprel=dt_jmprel,
        dt_pltrelsz=dt_pltrelsz,
        dt_pltrel=dt_pltrel,
        label=label,
    )

    android_ident_apis = _parse_android_ident_notes(data, sections, label)
    if not android_ident_apis:
        raise ValueError(
            f"{label}: missing .note.android.ident (NT_ANDROID_TYPE_IDENT) proving API <= {ANDROID_API_LEVEL}"
        )
    for note_api in android_ident_apis:
        if note_api < 1 or note_api > ANDROID_API_LEVEL:
            raise ValueError(
                f"{label}: Android ident note targets API {note_api}, exceeding baseline API {ANDROID_API_LEVEL}"
            )

    verneed_by_ndx = _validate_elf_verneed(data, dt_verneed, dt_verneednum, dynstr, sections, label)

    dynsym_sections = [sec for sec in sections if sec.sh_type == 11]
    if len(dynsym_sections) != 1:
        raise ValueError(f"{label}: expected 1 SHT_DYNSYM section, found {len(dynsym_sections)}")
    dsym_sec = dynsym_sections[0]
    dsym_off, dsym_size, dsym_link, dsym_entsize, dsym_addr = (
        dsym_sec.sh_offset,
        dsym_sec.sh_size,
        dsym_sec.sh_link,
        dsym_sec.sh_entsize,
        dsym_sec.sh_addr,
    )
    if dsym_link >= len(sections) or sections[dsym_link].sh_type != 3:
        raise ValueError(f"{label}: SHT_DYNSYM does not link to a valid SHT_STRTAB")
    dsym_str_sec = sections[dsym_link]
    if (dsym_str_sec.sh_offset, dsym_str_sec.sh_size, dsym_str_sec.sh_addr) != (
        dynstr_off,
        dynstr_size,
        dynstr_addr,
    ):
        raise ValueError(f"{label}: SHT_DYNSYM string table does not match SHT_DYNAMIC string table")

    if dt_strtab != dynstr_addr or dt_strsz != dynstr_size:
        raise ValueError(f"{label}: DT_STRTAB/DT_STRSZ do not match .dynstr section")
    if _elf_load_vaddr_to_offset(data, dt_strtab, dt_strsz, label) != dynstr_off:
        raise ValueError(f"{label}: DT_STRTAB PT_LOAD mapping does not match .dynstr offset")
    if dt_syment != 24 or dt_symtab != dsym_addr or dt_syment != dsym_entsize:
        raise ValueError(f"{label}: DT_SYMTAB/DT_SYMENT do not match ELF64 .dynsym section")
    if _elf_load_vaddr_to_offset(data, dt_symtab, dsym_size, label) != dsym_off:
        raise ValueError(f"{label}: DT_SYMTAB PT_LOAD mapping does not match .dynsym offset")

    dsym_str = data[dsym_str_sec.sh_offset : dsym_str_sec.sh_offset + dsym_str_sec.sh_size]
    if dsym_entsize < 24 or dsym_size % dsym_entsize != 0:
        raise ValueError(f"{label}: malformed SHT_DYNSYM section")
    nsyms = dsym_size // dsym_entsize
    versyms: tuple[int, ...] | None = None
    versym_sections = [sec for sec in sections if sec.sh_type == 0x6FFFFFFF]
    if len(versym_sections) > 1:
        raise ValueError(f"{label}: expected at most 1 SHT_GNU_VERSYM section, found {len(versym_sections)}")
    if dt_versym is not None:
        versym_off = _elf_load_vaddr_to_offset(data, dt_versym, nsyms * 2, label)
        if versym_sections:
            vsec = versym_sections[0]
            if vsec.sh_addr != dt_versym or vsec.sh_offset != versym_off or vsec.sh_size != nsyms * 2:
                raise ValueError(f"{label}: DT_VERSYM does not match SHT_GNU_VERSYM")
        versyms = struct.unpack_from(f"<{nsyms}H", data, versym_off)

    exported: set[str] = set()
    non_callable_exported: set[str] = set()
    all_names: list[str] = []
    dynsym_entries: list[tuple[str, bool, bool]] = []
    for sym_idx in range(nsyms):
        pos = dsym_off + sym_idx * dsym_entsize
        st_name, st_info, st_other, st_shndx, st_value, st_size = struct.unpack_from("<IBBHQQ", data, pos)
        if st_name == 0:
            dynsym_entries.append(("", False, False))
            continue
        name = _read_c_string(dsym_str, st_name, label)
        all_names.append(name)
        bind = st_info >> 4
        sym_type = st_info & 0x0F
        visibility = st_other & 0x03
        if sym_type == 6:  # STT_TLS
            raise ValueError(
                f"{label}: native ELF TLS symbol {name!r} (STT_TLS) requires Android API 29+, "
                f"exceeding baseline API {ANDROID_API_LEVEL}"
            )
        if st_shndx == 0:
            dynsym_entries.append((name, False, False))
            if bind != 2:  # strong import must resolve on Android API 23
                ver_ndx = (versyms[sym_idx] & 0x7FFF) if versyms is not None else 0
                if ver_ndx >= 2:
                    if ver_ndx not in verneed_by_ndx:
                        raise ValueError(
                            f"{label}: strong import {name!r} references unknown GNU version index {ver_ndx}"
                        )
                    ver_file, ver_name = verneed_by_ndx[ver_ndx]
                    if ver_file not in needed or name not in api23_runtime.get(ver_file, {}).get(ver_name, ()):
                        raise ValueError(
                            f"{label}: strong import {name!r}@{ver_name} from {ver_file!r} is not "
                            f"provided by Android API {ANDROID_API_LEVEL} runtime ({abi})"
                        )
                elif not any(
                    name in syms
                    for lib in needed
                    for syms in api23_runtime.get(lib, {}).values()
                ):
                    raise ValueError(
                        f"{label}: strong import {name!r} is not provided by {sorted(needed)} "
                        f"on Android API {ANDROID_API_LEVEL} runtime ({abi})"
                    )
            continue
        if bind != 0:
            exported.add(name)
            if versyms is not None:
                ver_ndx = versyms[sym_idx]
                if ver_ndx == 0 or (ver_ndx & 0x8000) != 0:
                    raise ValueError(
                        f"{label}: exported symbol {name!r} has non-default/hidden GNU version index {ver_ndx:#x}"
                    )
            is_callable_type = sym_type in (2, 10)
            is_callable_bind = bind in (1, 2)
            is_callable_vis = visibility in (0, 3)
            span = max(1, st_size)
            in_exec_section = (
                0 < st_shndx < len(sections)
                and sections[st_shndx].sh_type != 8
                and (sections[st_shndx].sh_flags & 0x4) != 0
                and sections[st_shndx].sh_addr <= st_value
                and st_value + span <= sections[st_shndx].sh_addr + sections[st_shndx].sh_size
            )
            in_exec_segment = False
            if in_exec_section:
                try:
                    _elf_load_vaddr_to_offset(data, st_value, span, label, require_flags=1)
                    in_exec_segment = True
                except ValueError:
                    in_exec_segment = False
            is_callable = (
                is_callable_type
                and is_callable_bind
                and is_callable_vis
                and in_exec_section
                and in_exec_segment
            )
            if not is_callable:
                non_callable_exported.add(name)
            dynsym_entries.append((name, True, is_callable))
        else:
            dynsym_entries.append((name, False, False))

    if dt_gnu_hash_addr is not None:
        _validate_gnu_hash_lookup(data, dt_gnu_hash_addr, dynsym_entries, exported, sections, label)
    if dt_hash_addr is not None:
        _validate_sysv_hash_lookup(data, dt_hash_addr, dynsym_entries, exported, sections, label)

    # Also collect any retained SHT_SYMTAB names for compiler-free checking.
    for sec in sections:
        if sec.sh_type == 2 and sec.sh_entsize >= 24 and sec.sh_link < len(sections):
            str_sec = sections[sec.sh_link]
            if str_sec.sh_type == 3:
                str_data = data[str_sec.sh_offset : str_sec.sh_offset + str_sec.sh_size]
                for pos in range(sec.sh_offset, sec.sh_offset + sec.sh_size, sec.sh_entsize):
                    st_name = struct.unpack_from("<I", data, pos)[0]
                    if st_name != 0:
                        all_names.append(_read_c_string(str_data, st_name, label))

    return sonames, needed, exported, non_callable_exported, all_names
