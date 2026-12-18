//! Canonical RSTB v4 / `ShaderAsset` container encoding.
//!
//! The wire layout follows `ShaderAsset::decode` in the pinned Rive runtime:
//!
//! ```text
//! magic   u32 = 0x52535442 ("RSTB")
//! version u16 = 4
//! variant_count u8
//! section_count u8
//! variant_count × { target u8, blob_offset u32, blob_size u32 }
//! section_count × { tag u8, length u16, payload[length] }
//! ... blob data ...
//! ```
//!
//! `blob_offset` is relative to the blob-data region after the section table.
//! The WebGPU source variant uses Rive's whole-module entry container from
//! `ore_rstb_entry_container.hpp`:
//!
//! ```text
//! count u8
//! count × { stage u8, logical string, physical string }
//! source_length u32
//! source[source_length]
//! ```
//!
//! Strings are a little-endian `u16` byte length followed by UTF-8 bytes.

pub(crate) const RSTB_MAGIC: u32 = 0x5253_5442;
pub(crate) const RSTB_VERSION: u16 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RstbVariant {
    pub target: u8,
    pub blob: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RstbSection {
    pub tag: u8,
    pub payload: Vec<u8>,
}

fn put_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

/// Encode one complete RSTB v4 container.
pub(crate) fn encode_rstb_container(variants: &[RstbVariant], sections: &[RstbSection]) -> Vec<u8> {
    assert!(
        variants.len() <= u8::MAX as usize,
        "RSTB variant count is u8"
    );
    assert!(
        sections.len() <= u8::MAX as usize,
        "RSTB section count is u8"
    );
    assert!(
        variants
            .iter()
            .all(|variant| variant.blob.len() <= u32::MAX as usize),
        "RSTB variant size is u32"
    );
    assert!(
        sections
            .iter()
            .all(|section| section.payload.len() <= u16::MAX as usize),
        "RSTB section size is u16"
    );

    let mut bytes = Vec::new();
    put_u32(&mut bytes, RSTB_MAGIC);
    put_u16(&mut bytes, RSTB_VERSION);
    bytes.push(variants.len() as u8);
    bytes.push(sections.len() as u8);

    let mut running_offset = 0u32;
    for variant in variants {
        bytes.push(variant.target);
        put_u32(&mut bytes, running_offset);
        put_u32(&mut bytes, variant.blob.len() as u32);
        running_offset = running_offset
            .checked_add(variant.blob.len() as u32)
            .expect("RSTB blob-data size is u32");
    }

    for section in sections {
        bytes.push(section.tag);
        put_u16(&mut bytes, section.payload.len() as u16);
        bytes.extend_from_slice(&section.payload);
    }

    for variant in variants {
        bytes.extend_from_slice(&variant.blob);
    }
    bytes
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WholeModuleEntry {
    pub stage: u8,
    pub logical: String,
    pub physical: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WholeModuleSource {
    pub entries: Vec<WholeModuleEntry>,
    pub source: Vec<u8>,
}

/// One entry in an RSTB per-entry source container (GLSL/HLSL targets).
///
/// Unlike whole-module targets, each record owns the source compiled for its
/// exact stage and logical entry point. GLSL's physical entry point is always
/// `main`, while `logical` keeps the authored WGSL name used by script lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PerEntrySource {
    pub stage: u8,
    pub logical: String,
    pub physical: String,
    pub source: Vec<u8>,
}

fn put_string(bytes: &mut Vec<u8>, value: &str) {
    put_u16(bytes, value.len() as u16);
    bytes.extend_from_slice(value.as_bytes());
}

/// Build Rive's whole-module source container. Returns `None` when a valid
/// WGSL module cannot fit the frozen integer widths of the RSTB v4 format.
pub(crate) fn encode_whole_module_source_container(
    entries: &[WholeModuleEntry],
    source: &[u8],
) -> Option<Vec<u8>> {
    if entries.len() > u8::MAX as usize
        || source.len() > u32::MAX as usize
        || entries.iter().any(|entry| {
            entry.stage > 2
                || entry.logical.len() > u16::MAX as usize
                || entry.physical.len() > u16::MAX as usize
        })
    {
        return None;
    }

    let mut bytes = Vec::new();
    bytes.push(entries.len() as u8);
    for entry in entries {
        bytes.push(entry.stage);
        put_string(&mut bytes, &entry.logical);
        put_string(&mut bytes, &entry.physical);
    }
    put_u32(&mut bytes, source.len() as u32);
    bytes.extend_from_slice(source);
    Some(bytes)
}

/// Build Rive's per-entry source container used by GLSL and HLSL targets.
pub(crate) fn encode_per_entry_source_container(entries: &[PerEntrySource]) -> Option<Vec<u8>> {
    if entries.len() > u8::MAX as usize
        || entries.iter().any(|entry| {
            entry.stage > 2
                || entry.logical.len() > u16::MAX as usize
                || entry.physical.len() > u16::MAX as usize
                || entry.source.len() > u32::MAX as usize
        })
    {
        return None;
    }

    let mut bytes = Vec::new();
    bytes.push(entries.len() as u8);
    for entry in entries {
        bytes.push(entry.stage);
        put_string(&mut bytes, &entry.logical);
        put_string(&mut bytes, &entry.physical);
        put_u32(&mut bytes, entry.source.len() as u32);
        bytes.extend_from_slice(&entry.source);
    }
    Some(bytes)
}

fn read_u16(bytes: &[u8], cursor: &mut usize) -> Option<u16> {
    let end = cursor.checked_add(2).filter(|end| *end <= bytes.len())?;
    let value = u16::from_le_bytes(bytes[*cursor..end].try_into().ok()?);
    *cursor = end;
    Some(value)
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Option<u32> {
    let end = cursor.checked_add(4).filter(|end| *end <= bytes.len())?;
    let value = u32::from_le_bytes(bytes[*cursor..end].try_into().ok()?);
    *cursor = end;
    Some(value)
}

fn read_string(bytes: &[u8], cursor: &mut usize) -> Option<String> {
    let length = read_u16(bytes, cursor)? as usize;
    let end = cursor
        .checked_add(length)
        .filter(|end| *end <= bytes.len())?;
    let value = std::str::from_utf8(&bytes[*cursor..end]).ok()?.to_owned();
    *cursor = end;
    Some(value)
}

/// Decode a canonical whole-module source container.
///
/// Unlike the runtime's bounded reader, this compiler-side validator also
/// rejects trailing bytes so a successfully decoded value has one encoding.
pub(crate) fn decode_whole_module_source_container(bytes: &[u8]) -> Option<WholeModuleSource> {
    let (&entry_count, _) = bytes.split_first()?;
    let mut cursor = 1usize;
    let mut entries = Vec::with_capacity(entry_count as usize);
    for _ in 0..entry_count {
        let stage = *bytes.get(cursor)?;
        cursor += 1;
        if stage > 2 {
            return None;
        }
        entries.push(WholeModuleEntry {
            stage,
            logical: read_string(bytes, &mut cursor)?,
            physical: read_string(bytes, &mut cursor)?,
        });
    }

    let source_length = read_u32(bytes, &mut cursor)? as usize;
    let source_end = cursor
        .checked_add(source_length)
        .filter(|end| *end == bytes.len())?;
    Some(WholeModuleSource {
        entries,
        source: bytes[cursor..source_end].to_vec(),
    })
}

/// Decode one canonical per-entry source container.
pub(crate) fn decode_per_entry_source_container(bytes: &[u8]) -> Option<Vec<PerEntrySource>> {
    let (&entry_count, _) = bytes.split_first()?;
    let mut cursor = 1usize;
    let mut entries = Vec::with_capacity(entry_count as usize);
    for _ in 0..entry_count {
        let stage = *bytes.get(cursor)?;
        cursor += 1;
        if stage > 2 {
            return None;
        }
        let logical = read_string(bytes, &mut cursor)?;
        let physical = read_string(bytes, &mut cursor)?;
        let source_length = read_u32(bytes, &mut cursor)? as usize;
        let source_end = cursor
            .checked_add(source_length)
            .filter(|end| *end <= bytes.len())?;
        entries.push(PerEntrySource {
            stage,
            logical,
            physical,
            source: bytes[cursor..source_end].to_vec(),
        });
        cursor = source_end;
    }
    (cursor == bytes.len()).then_some(entries)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DecodedRstb {
    pub version: u16,
    pub variants: Vec<RstbVariant>,
    pub sections: Vec<RstbSection>,
}

/// Parse one complete canonical RSTB v4 container.
///
/// Variant blobs must be tightly packed in descriptor order. The Rive runtime
/// accepts non-canonical aliases and unused trailing bytes, but compiler output
/// deliberately has one deterministic encoding.
pub(crate) fn decode_rstb_container(bytes: &[u8]) -> Option<DecodedRstb> {
    if bytes.len() < 8 {
        return None;
    }
    let mut cursor = 0usize;
    if read_u32(bytes, &mut cursor)? != RSTB_MAGIC {
        return None;
    }
    let version = read_u16(bytes, &mut cursor)?;
    if version != RSTB_VERSION {
        return None;
    }
    let variant_count = *bytes.get(cursor)? as usize;
    cursor += 1;
    let section_count = *bytes.get(cursor)? as usize;
    cursor += 1;

    let mut descriptors = Vec::with_capacity(variant_count);
    for _ in 0..variant_count {
        let target = *bytes.get(cursor)?;
        cursor += 1;
        let offset = read_u32(bytes, &mut cursor)? as usize;
        let size = read_u32(bytes, &mut cursor)? as usize;
        descriptors.push((target, offset, size));
    }

    let mut sections = Vec::with_capacity(section_count);
    for _ in 0..section_count {
        let tag = *bytes.get(cursor)?;
        cursor += 1;
        let length = read_u16(bytes, &mut cursor)? as usize;
        let end = cursor
            .checked_add(length)
            .filter(|end| *end <= bytes.len())?;
        sections.push(RstbSection {
            tag,
            payload: bytes[cursor..end].to_vec(),
        });
        cursor = end;
    }

    let blob_data_start = cursor;
    let blob_data_length = bytes.len().checked_sub(blob_data_start)?;
    let mut canonical_offset = 0usize;
    let mut variants = Vec::with_capacity(variant_count);
    for (target, offset, size) in descriptors {
        if offset != canonical_offset {
            return None;
        }
        canonical_offset = canonical_offset.checked_add(size)?;
        if canonical_offset > blob_data_length {
            return None;
        }
        let start = blob_data_start.checked_add(offset)?;
        let end = start.checked_add(size)?;
        variants.push(RstbVariant {
            target,
            blob: bytes[start..end].to_vec(),
        });
    }
    if canonical_offset != blob_data_length {
        return None;
    }

    Some(DecodedRstb {
        version,
        variants,
        sections,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_round_trips_canonical_variants_and_sections() {
        let variants = vec![
            RstbVariant {
                target: 0,
                blob: b"whole WGSL module".to_vec(),
            },
            RstbVariant {
                target: 16,
                blob: vec![1, 2, 3, 4, 5],
            },
        ];
        let sections = vec![RstbSection {
            tag: 9,
            payload: vec![6, 7, 8],
        }];

        let encoded = encode_rstb_container(&variants, &sections);
        assert_eq!(&encoded[..4], &[0x42, 0x54, 0x53, 0x52]);
        let decoded = decode_rstb_container(&encoded).expect("canonical RSTB decodes");
        assert_eq!(decoded.version, 4);
        assert_eq!(decoded.variants, variants);
        assert_eq!(decoded.sections, sections);
    }

    #[test]
    fn container_rejects_bad_magic_version_overlap_and_trailing_bytes() {
        assert!(decode_rstb_container(&[0, 0, 0, 0, 4, 0, 0, 0]).is_none());

        let mut bad_version = encode_rstb_container(&[], &[]);
        bad_version[4] = 5;
        assert!(decode_rstb_container(&bad_version).is_none());

        let mut overlapping = encode_rstb_container(
            &[
                RstbVariant {
                    target: 0,
                    blob: vec![1, 2, 3],
                },
                RstbVariant {
                    target: 16,
                    blob: vec![4, 5, 6],
                },
            ],
            &[],
        );
        overlapping[18..22].copy_from_slice(&0u32.to_le_bytes());
        assert!(decode_rstb_container(&overlapping).is_none());

        let mut trailing = encode_rstb_container(&[], &[]);
        trailing.push(0);
        assert!(decode_rstb_container(&trailing).is_none());
    }

    #[test]
    fn whole_module_container_matches_the_pinned_cpp_shape() {
        let entries = vec![
            WholeModuleEntry {
                stage: 0,
                logical: "vertex".into(),
                physical: "vertex".into(),
            },
            WholeModuleEntry {
                stage: 1,
                logical: "fragment".into(),
                physical: "fragment".into(),
            },
        ];
        let source = b"// exact authored WGSL\n";
        let encoded =
            encode_whole_module_source_container(&entries, source).expect("wire widths fit");
        let decoded = decode_whole_module_source_container(&encoded).expect("whole module decodes");
        assert_eq!(decoded.entries, entries);
        assert_eq!(decoded.source, source);
    }

    #[test]
    fn per_entry_container_matches_the_pinned_cpp_shape() {
        let entries = vec![
            PerEntrySource {
                stage: 0,
                logical: "authored_vertex".into(),
                physical: "main".into(),
                source: b"#version 300 es\nvoid main() {}\n".to_vec(),
            },
            PerEntrySource {
                stage: 1,
                logical: "authored_fragment".into(),
                physical: "main".into(),
                source: b"#version 300 es\nout vec4 color; void main() { color=vec4(1); }\n"
                    .to_vec(),
            },
        ];

        let encoded = encode_per_entry_source_container(&entries).expect("entries fit RSTB v4");
        assert_eq!(decode_per_entry_source_container(&encoded), Some(entries),);
    }

    #[test]
    fn per_entry_container_rejects_trailing_bytes_and_invalid_stages() {
        let mut encoded = encode_per_entry_source_container(&[PerEntrySource {
            stage: 0,
            logical: "vertex".into(),
            physical: "main".into(),
            source: b"void main() {}".to_vec(),
        }])
        .expect("entry fits RSTB v4");
        encoded.push(0);
        assert!(decode_per_entry_source_container(&encoded).is_none());

        encoded = vec![1, 3, 0, 0, 0, 0, 0, 0, 0];
        assert!(decode_per_entry_source_container(&encoded).is_none());
    }

    #[test]
    fn whole_module_container_rejects_every_truncated_prefix_and_trailing_byte() {
        let entries = vec![WholeModuleEntry {
            stage: 0,
            logical: "vs_main".into(),
            physical: "vs_main".into(),
        }];
        let encoded =
            encode_whole_module_source_container(&entries, b"source bytes").expect("encodes");
        for length in 0..encoded.len() {
            assert!(
                decode_whole_module_source_container(&encoded[..length]).is_none(),
                "truncated length {length} must fail",
            );
        }

        let mut trailing = encoded;
        trailing.push(0);
        assert!(decode_whole_module_source_container(&trailing).is_none());
    }
}
