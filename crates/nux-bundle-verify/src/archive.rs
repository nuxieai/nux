//! Deterministic, hardened `.nux` ZIP archive writer/reader and full bundle
//! (directory or archive) signing and verification.
//!
//! Security properties of the archive reader:
//! - Rejects Zip Slip (`..`), absolute paths, backslashes, NULs, non-UTF-8
//!   names, and duplicate entries.
//! - Rejects encrypted entries, data descriptors, symlinks / special POSIX
//!   file modes, multi-disk archives, and trailing garbage past EOCD.
//! - Cross-checks Local File Header against Central Directory header (defeats
//!   ZIP parser-differential attacks).
//! - Bounds entry count, per-entry uncompressed size, total uncompressed size,
//!   and deflate compression ratio before/during streaming decompression, and
//!   verifies CRC-32.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read as _, Write as _};
use std::path::Path;

use crc32fast::Hasher as Crc32Hasher;
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;

use crate::VerifyError;
use crate::crypto::{PinnedKey, SigningKeyPair};
use crate::manifest::{
    ManifestSizePolicy, ParsedManifest, VerifyPolicy, enforce_policy,
    parse_manifest_with_size_policy, validate_relative_path, verify_file_bytes,
    verify_shader_bytes, verify_signed_manifest,
};
use crate::signature::{SignatureEnvelope, VerifiedSignature};

/// Default maximum entry count in a `.nux` archive.
pub const MAX_ARCHIVE_ENTRIES: usize = 512;

/// Default maximum uncompressed bytes per entry (`32 MiB`).
pub const MAX_ARCHIVE_ENTRY_BYTES: usize = 32 * 1024 * 1024;

/// Default maximum total uncompressed bytes across an archive (`128 MiB`).
pub const MAX_ARCHIVE_TOTAL_BYTES: usize = 128 * 1024 * 1024;

/// Default maximum deflate expansion ratio for entries larger than `64 KiB`
/// (zip-bomb guard).
pub const MAX_ARCHIVE_COMPRESSION_RATIO: u64 = 100;

/// Minimum uncompressed size before applying the compression-ratio guard.
const RATIO_GUARD_MIN_UNCOMPRESSED: u64 = 64 * 1024;

const LOCAL_FILE_HEADER_SIG: u32 = 0x0403_4b50;
const CENTRAL_DIR_HEADER_SIG: u32 = 0x0201_4b50;
const EOCD_SIG: u32 = 0x0605_4b50;

const METHOD_STORED: u16 = 0;
const METHOD_DEFLATE: u16 = 8;

/// Normalized DOS date/time for reproducible archives: 1980-01-01 00:00:00.
const FIXED_DOS_TIME: u16 = 0;
const FIXED_DOS_DATE: u16 = 0x0021;
/// Unix regular file mode `0100644` placed in the upper 16 bits of external attributes.
const UNIX_REGULAR_FILE_ATTRS: u32 = 0o100644 << 16;
/// Version made by: Unix (3) + ZIP spec 2.0 (20).
const VERSION_MADE_BY_UNIX: u16 = (3 << 8) | 20;
const VERSION_NEEDED: u16 = 20;

/// Bounds enforced when reading a `.nux` archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveLimits {
    pub max_entries: usize,
    pub max_entry_bytes: usize,
    pub max_total_bytes: usize,
    pub max_compression_ratio: u64,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            max_entries: MAX_ARCHIVE_ENTRIES,
            max_entry_bytes: MAX_ARCHIVE_ENTRY_BYTES,
            max_total_bytes: MAX_ARCHIVE_TOTAL_BYTES,
            max_compression_ratio: MAX_ARCHIVE_COMPRESSION_RATIO,
        }
    }
}

/// Complete verification outcome for a directory or `.nux` archive bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedBundle {
    pub signature: VerifiedSignature,
    pub manifest: ParsedManifest,
    pub verified_files: usize,
}

/// Complete verification outcome plus verified in-memory files extracted from
/// a signed `.nux` archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedArchiveBundle {
    pub signature: VerifiedSignature,
    pub manifest: ParsedManifest,
    pub verified_files: usize,
    pub files: BTreeMap<String, Vec<u8>>,
}

/// Complete structural and SHA-256 verification outcome plus verified in-memory
/// files extracted from an unsigned `.nux` archive (Tier a/b/c-unsigned).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedUnsignedArchiveBundle {
    pub manifest: ParsedManifest,
    pub verified_files: usize,
    pub files: BTreeMap<String, Vec<u8>>,
}

/// Writes a deterministic, reproducible `.nux` ZIP archive containing `entries`
/// sorted lexicographically by UTF-8 path.
pub fn write_archive(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, VerifyError> {
    if entries.len() > MAX_ARCHIVE_ENTRIES {
        return Err(VerifyError::LimitExceeded {
            what: "archive entries",
            limit: MAX_ARCHIVE_ENTRIES as u64,
            actual: entries.len() as u64,
        });
    }
    let mut sorted: BTreeMap<&str, &[u8]> = BTreeMap::new();
    let mut total_uncompressed: usize = 0;
    for &(path, bytes) in entries {
        validate_relative_path(path, "archive entry")
            .map_err(|_| VerifyError::InvalidArchive(format!("unsafe archive path `{path}`")))?;
        if bytes.len() > MAX_ARCHIVE_ENTRY_BYTES {
            return Err(VerifyError::LimitExceeded {
                what: "archive entry size",
                limit: MAX_ARCHIVE_ENTRY_BYTES as u64,
                actual: bytes.len() as u64,
            });
        }
        total_uncompressed = total_uncompressed.saturating_add(bytes.len());
        if total_uncompressed > MAX_ARCHIVE_TOTAL_BYTES {
            return Err(VerifyError::LimitExceeded {
                what: "archive total size",
                limit: MAX_ARCHIVE_TOTAL_BYTES as u64,
                actual: total_uncompressed as u64,
            });
        }
        if sorted.insert(path, bytes).is_some() {
            return Err(VerifyError::InvalidArchive(format!(
                "duplicate archive entry `{path}`"
            )));
        }
    }

    let mut out = Vec::new();
    let mut central_records: Vec<CentralRecord> = Vec::with_capacity(sorted.len());

    for (path, raw) in sorted {
        let name_bytes = path.as_bytes();
        let name_len = u16::try_from(name_bytes.len())
            .map_err(|_| VerifyError::InvalidArchive(format!("path too long: `{path}`")))?;
        let uncompressed_len = u32::try_from(raw.len())
            .map_err(|_| VerifyError::InvalidArchive(format!("entry too large: `{path}`")))?;
        let crc = crc32(raw);

        let (method, payload): (u16, Vec<u8>) = if should_store_uncompressed(path) || raw.is_empty() {
            (METHOD_STORED, raw.to_vec())
        } else {
            let compressed = deflate_bytes(raw)?;
            let exceeds_reader_ratio = (raw.len() as u64) > RATIO_GUARD_MIN_UNCOMPRESSED
                && (compressed.is_empty()
                    || ((raw.len() as u64) / (compressed.len() as u64))
                        > MAX_ARCHIVE_COMPRESSION_RATIO);
            if compressed.len() < raw.len() && !exceeds_reader_ratio {
                (METHOD_DEFLATE, compressed)
            } else {
                (METHOD_STORED, raw.to_vec())
            }
        };

        let compressed_len = u32::try_from(payload.len())
            .map_err(|_| VerifyError::InvalidArchive(format!("compressed entry too large: `{path}`")))?;
        let local_offset = u32::try_from(out.len())
            .map_err(|_| VerifyError::InvalidArchive("archive exceeds 32-bit ZIP offset limit".to_owned()))?;

        // Local File Header (30 bytes + filename + payload)
        push_u32(&mut out, LOCAL_FILE_HEADER_SIG);
        push_u16(&mut out, VERSION_NEEDED);
        push_u16(&mut out, 0x0800); // UTF-8 filename flag
        push_u16(&mut out, method);
        push_u16(&mut out, FIXED_DOS_TIME);
        push_u16(&mut out, FIXED_DOS_DATE);
        push_u32(&mut out, crc);
        push_u32(&mut out, compressed_len);
        push_u32(&mut out, uncompressed_len);
        push_u16(&mut out, name_len);
        push_u16(&mut out, 0); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&payload);

        central_records.push(CentralRecord {
            name: name_bytes.to_vec(),
            method,
            crc,
            compressed_len,
            uncompressed_len,
            local_offset,
        });
    }

    let cd_offset = u32::try_from(out.len())
        .map_err(|_| VerifyError::InvalidArchive("central directory offset overflow".to_owned()))?;

    for record in &central_records {
        let name_len = u16::try_from(record.name.len())
            .map_err(|_| VerifyError::InvalidArchive("entry name too long".to_owned()))?;
        push_u32(&mut out, CENTRAL_DIR_HEADER_SIG);
        push_u16(&mut out, VERSION_MADE_BY_UNIX);
        push_u16(&mut out, VERSION_NEEDED);
        push_u16(&mut out, 0x0800); // UTF-8 filename flag
        push_u16(&mut out, record.method);
        push_u16(&mut out, FIXED_DOS_TIME);
        push_u16(&mut out, FIXED_DOS_DATE);
        push_u32(&mut out, record.crc);
        push_u32(&mut out, record.compressed_len);
        push_u32(&mut out, record.uncompressed_len);
        push_u16(&mut out, name_len);
        push_u16(&mut out, 0); // extra len
        push_u16(&mut out, 0); // comment len
        push_u16(&mut out, 0); // disk number
        push_u16(&mut out, 0); // internal attrs
        push_u32(&mut out, UNIX_REGULAR_FILE_ATTRS);
        push_u32(&mut out, record.local_offset);
        out.extend_from_slice(&record.name);
    }

    let cd_end = u32::try_from(out.len())
        .map_err(|_| VerifyError::InvalidArchive("archive size overflow".to_owned()))?;
    let cd_size = cd_end.saturating_sub(cd_offset);
    let entry_count = u16::try_from(central_records.len())
        .map_err(|_| VerifyError::InvalidArchive("too many entries for ZIP EOCD".to_owned()))?;

    // End of Central Directory (22 bytes, zero comment)
    push_u32(&mut out, EOCD_SIG);
    push_u16(&mut out, 0); // disk number
    push_u16(&mut out, 0); // central directory disk
    push_u16(&mut out, entry_count);
    push_u16(&mut out, entry_count);
    push_u32(&mut out, cd_size);
    push_u32(&mut out, cd_offset);
    push_u16(&mut out, 0); // comment length

    if out.len() > MAX_ARCHIVE_FILE_BYTES {
        return Err(VerifyError::LimitExceeded {
            what: "archive file size",
            actual: out.len() as u64,
            limit: MAX_ARCHIVE_FILE_BYTES as u64,
        });
    }

    Ok(out)
}

/// Strictly parses and extracts all entries from a `.nux` ZIP archive using
/// default security limits.
pub fn read_archive(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, VerifyError> {
    read_archive_with_limits(bytes, ArchiveLimits::default())
}

/// Strictly parses and extracts all entries from a `.nux` ZIP archive using
/// caller-supplied [`ArchiveLimits`].
pub fn read_archive_with_limits(
    bytes: &[u8],
    limits: ArchiveLimits,
) -> Result<BTreeMap<String, Vec<u8>>, VerifyError> {
    let index = index_archive_with_limits(bytes, limits)?;
    let mut entries = BTreeMap::new();
    for (path, entry) in &index {
        let raw = inflate_indexed_entry(path, entry, limits.max_entry_bytes)?;
        entries.insert(path.clone(), raw);
    }
    Ok(entries)
}

struct IndexedArchiveEntry<'a> {
    method: u16,
    crc: u32,
    uncompressed_len: usize,
    compressed_slice: &'a [u8],
}

fn inflate_indexed_entry(
    path: &str,
    entry: &IndexedArchiveEntry<'_>,
    max_bytes: usize,
) -> Result<Vec<u8>, VerifyError> {
    if entry.uncompressed_len > max_bytes {
        return Err(VerifyError::LimitExceeded {
            what: "archive entry size",
            limit: max_bytes as u64,
            actual: entry.uncompressed_len as u64,
        });
    }
    let raw = if entry.method == METHOD_STORED {
        if entry.compressed_slice.len() != entry.uncompressed_len {
            return Err(VerifyError::InvalidArchive(format!(
                "stored entry `{path}` size mismatch"
            )));
        }
        entry.compressed_slice.to_vec()
    } else {
        inflate_bounded(entry.compressed_slice, entry.uncompressed_len, path)?
    };
    if crc32(&raw) != entry.crc {
        return Err(VerifyError::InvalidArchive(format!(
            "CRC-32 mismatch for archive entry `{path}`"
        )));
    }
    Ok(raw)
}

fn index_archive_with_limits(
    bytes: &[u8],
    limits: ArchiveLimits,
) -> Result<BTreeMap<String, IndexedArchiveEntry<'_>>, VerifyError> {
    if bytes.len() < 22 {
        return Err(VerifyError::InvalidArchive(
            "archive too small to contain ZIP End of Central Directory".to_owned(),
        ));
    }
    let eocd_at = bytes
        .len()
        .checked_sub(22)
        .ok_or_else(|| VerifyError::InvalidArchive("archive truncated".to_owned()))?;
    if read_u32(bytes, eocd_at)? != EOCD_SIG {
        return Err(VerifyError::InvalidArchive(
            "missing ZIP EOCD at end of archive (comments or trailing garbage are rejected)"
                .to_owned(),
        ));
    }
    let disk_num = read_u16(bytes, eocd_at.saturating_add(4))?;
    let cd_disk = read_u16(bytes, eocd_at.saturating_add(6))?;
    let entries_disk = read_u16(bytes, eocd_at.saturating_add(8))?;
    let entries_total = read_u16(bytes, eocd_at.saturating_add(10))?;
    let cd_size = read_u32(bytes, eocd_at.saturating_add(12))? as usize;
    let cd_offset = read_u32(bytes, eocd_at.saturating_add(16))? as usize;
    let comment_len = read_u16(bytes, eocd_at.saturating_add(20))?;

    if disk_num != 0 || cd_disk != 0 || entries_disk != entries_total || comment_len != 0 {
        return Err(VerifyError::InvalidArchive(
            "multi-disk archives and EOCD comments are rejected".to_owned(),
        ));
    }
    if usize::from(entries_total) > limits.max_entries {
        return Err(VerifyError::LimitExceeded {
            what: "archive entries",
            limit: limits.max_entries as u64,
            actual: u64::from(entries_total),
        });
    }
    let cd_end = cd_offset
        .checked_add(cd_size)
        .ok_or_else(|| VerifyError::InvalidArchive("central directory bounds overflow".to_owned()))?;
    if cd_end != eocd_at {
        return Err(VerifyError::InvalidArchive(
            "central directory does not end immediately before EOCD".to_owned(),
        ));
    }

    let mut entries = BTreeMap::new();
    let mut local_ranges: Vec<(usize, usize)> = Vec::with_capacity(usize::from(entries_total));
    let mut cursor = cd_offset;
    let mut total_uncompressed: usize = 0;

    for _ in 0..entries_total {
        if cursor.saturating_add(46) > cd_end {
            return Err(VerifyError::InvalidArchive(
                "truncated central directory header".to_owned(),
            ));
        }
        if read_u32(bytes, cursor)? != CENTRAL_DIR_HEADER_SIG {
            return Err(VerifyError::InvalidArchive(
                "invalid central directory entry signature".to_owned(),
            ));
        }
        let version_made_by = read_u16(bytes, cursor.saturating_add(4))?;
        let flags = read_u16(bytes, cursor.saturating_add(8))?;
        let method = read_u16(bytes, cursor.saturating_add(10))?;
        let crc = read_u32(bytes, cursor.saturating_add(16))?;
        let compressed_len = read_u32(bytes, cursor.saturating_add(20))? as usize;
        let uncompressed_len = read_u32(bytes, cursor.saturating_add(24))? as usize;
        let name_len = usize::from(read_u16(bytes, cursor.saturating_add(28))?);
        let extra_len = usize::from(read_u16(bytes, cursor.saturating_add(30))?);
        let entry_comment_len = usize::from(read_u16(bytes, cursor.saturating_add(32))?);
        let external_attrs = read_u32(bytes, cursor.saturating_add(38))?;
        let local_offset = read_u32(bytes, cursor.saturating_add(42))? as usize;

        // Reject encrypted entries (bit 0) and streaming data descriptors (bit 3).
        if flags & 0x0001 != 0 {
            return Err(VerifyError::InvalidArchive(
                "encrypted archive entries are rejected".to_owned(),
            ));
        }
        if flags & 0x0008 != 0 {
            return Err(VerifyError::InvalidArchive(
                "data-descriptor archive entries are rejected".to_owned(),
            ));
        }
        if method != METHOD_STORED && method != METHOD_DEFLATE {
            return Err(VerifyError::InvalidArchive(format!(
                "unsupported ZIP compression method {method}"
            )));
        }
        // Reject symlinks or any special POSIX file type when creator OS is Unix (3).
        if (version_made_by >> 8) == 3 {
            let file_type = (external_attrs >> 16) & 0o170000;
            if file_type != 0 && file_type != 0o100000 {
                return Err(VerifyError::InvalidArchive(format!(
                    "non-regular POSIX file mode 0o{file_type:o} is rejected"
                )));
            }
        }

        let name_start = cursor.saturating_add(46);
        let name_end = name_start
            .checked_add(name_len)
            .ok_or_else(|| VerifyError::InvalidArchive("entry name length overflow".to_owned()))?;
        let next_cursor = name_end
            .checked_add(extra_len)
            .and_then(|v| v.checked_add(entry_comment_len))
            .ok_or_else(|| VerifyError::InvalidArchive("central directory cursor overflow".to_owned()))?;
        if next_cursor > cd_end {
            return Err(VerifyError::InvalidArchive(
                "central directory entry extends past central directory".to_owned(),
            ));
        }
        let name_slice = bytes
            .get(name_start..name_end)
            .ok_or_else(|| VerifyError::InvalidArchive("entry name out of bounds".to_owned()))?;
        let path = std::str::from_utf8(name_slice)
            .map_err(|_| VerifyError::InvalidArchive("non-UTF-8 archive entry path".to_owned()))?;
        validate_relative_path(path, "archive entry")
            .map_err(|_| VerifyError::InvalidArchive(format!("unsafe archive path `{path}`")))?;

        if entries.contains_key(path) {
            return Err(VerifyError::InvalidArchive(format!(
                "duplicate archive entry `{path}`"
            )));
        }
        if uncompressed_len > limits.max_entry_bytes {
            return Err(VerifyError::LimitExceeded {
                what: "archive entry size",
                limit: limits.max_entry_bytes as u64,
                actual: uncompressed_len as u64,
            });
        }
        total_uncompressed = total_uncompressed.saturating_add(uncompressed_len);
        if total_uncompressed > limits.max_total_bytes {
            return Err(VerifyError::LimitExceeded {
                what: "archive total size",
                limit: limits.max_total_bytes as u64,
                actual: total_uncompressed as u64,
            });
        }
        if method == METHOD_DEFLATE
            && (uncompressed_len as u64) > RATIO_GUARD_MIN_UNCOMPRESSED
        {
            if compressed_len == 0 {
                return Err(VerifyError::InvalidArchive(format!(
                    "compressed entry `{path}` has zero compressed bytes"
                )));
            }
            let ratio = (uncompressed_len as u64) / (compressed_len as u64);
            if ratio > limits.max_compression_ratio {
                return Err(VerifyError::LimitExceeded {
                    what: "archive compression ratio",
                    limit: limits.max_compression_ratio,
                    actual: ratio,
                });
            }
        }

        // Cross-check Local File Header to defeat ZIP parser differentials.
        if local_offset.saturating_add(30) > cd_offset {
            return Err(VerifyError::InvalidArchive(
                "local file header out of bounds".to_owned(),
            ));
        }
        if read_u32(bytes, local_offset)? != LOCAL_FILE_HEADER_SIG {
            return Err(VerifyError::InvalidArchive(
                "invalid local file header signature".to_owned(),
            ));
        }
        let lfh_flags = read_u16(bytes, local_offset.saturating_add(6))?;
        let lfh_method = read_u16(bytes, local_offset.saturating_add(8))?;
        let lfh_crc = read_u32(bytes, local_offset.saturating_add(14))?;
        let lfh_comp_len = read_u32(bytes, local_offset.saturating_add(18))? as usize;
        let lfh_uncomp_len = read_u32(bytes, local_offset.saturating_add(22))? as usize;
        let lfh_name_len = usize::from(read_u16(bytes, local_offset.saturating_add(26))?);
        let lfh_extra_len = usize::from(read_u16(bytes, local_offset.saturating_add(28))?);

        if lfh_flags != flags
            || lfh_method != method
            || lfh_crc != crc
            || lfh_comp_len != compressed_len
            || lfh_uncomp_len != uncompressed_len
            || lfh_name_len != name_len
        {
            return Err(VerifyError::InvalidArchive(format!(
                "local file header disagrees with central directory for `{path}`"
            )));
        }
        let lfh_name_start = local_offset.saturating_add(30);
        let lfh_name_end = lfh_name_start
            .checked_add(lfh_name_len)
            .ok_or_else(|| VerifyError::InvalidArchive("local header name overflow".to_owned()))?;
        if bytes.get(lfh_name_start..lfh_name_end) != Some(name_slice) {
            return Err(VerifyError::InvalidArchive(format!(
                "local file header filename differs from central directory for `{path}`"
            )));
        }
        let data_start = lfh_name_end
            .checked_add(lfh_extra_len)
            .ok_or_else(|| VerifyError::InvalidArchive("local header data offset overflow".to_owned()))?;
        let data_end = data_start
            .checked_add(compressed_len)
            .ok_or_else(|| VerifyError::InvalidArchive("local header data end overflow".to_owned()))?;
        if data_end > cd_offset {
            return Err(VerifyError::InvalidArchive(format!(
                "compressed payload for `{path}` overlaps central directory"
            )));
        }
        local_ranges.push((local_offset, data_end));
        let compressed_slice = bytes
            .get(data_start..data_end)
            .ok_or_else(|| VerifyError::InvalidArchive("payload slice out of bounds".to_owned()))?;

        entries.insert(
            path.to_owned(),
            IndexedArchiveEntry {
                method,
                crc,
                uncompressed_len,
                compressed_slice,
            },
        );
        cursor = next_cursor;
    }

    if cursor != cd_end {
        return Err(VerifyError::InvalidArchive(
            "unexpected trailing bytes in central directory".to_owned(),
        ));
    }

    // Verify local file records are disjoint and account for the entire
    // `0..cd_offset` region so no unindexed or overlapping local records
    // can cause ZIP parser-differential attacks.
    local_ranges.sort_unstable_by_key(|&(start, _)| start);
    let mut expected_offset = 0usize;
    for (start, end) in local_ranges {
        if start < expected_offset {
            return Err(VerifyError::InvalidArchive(
                "overlapping local file records in archive".to_owned(),
            ));
        }
        if start > expected_offset {
            return Err(VerifyError::InvalidArchive(
                "unindexed bytes between local file records in archive".to_owned(),
            ));
        }
        expected_offset = end;
    }
    if expected_offset != cd_offset {
        return Err(VerifyError::InvalidArchive(
            "unindexed bytes before central directory in archive".to_owned(),
        ));
    }

    Ok(entries)
}

/// Signs an unpacked bundle directory containing `manifest.json`, writing or
/// updating `signature.json` in place.
pub fn sign_directory_bundle(
    dir: &Path,
    keypair: &SigningKeyPair,
    key_id: Option<&str>,
    signed_at: &str,
    append: bool,
) -> Result<SignatureEnvelope, VerifyError> {
    let manifest_bytes = read_bounded_under_root(dir, "manifest.json", crate::MAX_MANIFEST_BYTES)?;
    let parsed_manifest = crate::manifest::parse_manifest(&manifest_bytes)?;
    let actual_web_dom_files = collect_directory_web_dom_files(dir)?;
    ensure_all_web_dom_files_bound(&actual_web_dom_files, &parsed_manifest)?;
    let size_policy = ManifestSizePolicy::for_schema(&parsed_manifest.schema);
    let _ = verify_manifest_files(&parsed_manifest, size_policy, |key, max_bytes| {
        read_bounded_under_root(dir, key, max_bytes)
    })?;
    let sig_path = dir.join("signature.json");
    if let Ok(meta) = fs::symlink_metadata(&sig_path)
        && meta.file_type().is_symlink()
    {
        return Err(VerifyError::InvalidArchive(
            "`signature.json` targets a symlink (symlinks are rejected)".to_owned(),
        ));
    }
    let envelope = if append && sig_path.exists() {
        let existing_bytes = read_bounded_under_root(dir, "signature.json", crate::MAX_SIGNATURE_BYTES)?;
        let mut envelope = SignatureEnvelope::parse_json(&existing_bytes)?;
        envelope.append_signature(&manifest_bytes, keypair, key_id, signed_at)?;
        envelope
    } else {
        SignatureEnvelope::sign_manifest(&manifest_bytes, keypair, key_id, signed_at)?
    };
    fs::write(&sig_path, envelope.to_canonical_json().as_bytes())
        .map_err(|error| VerifyError::Io(format!("cannot write `{}`: {error}", sig_path.display())))?;
    Ok(envelope)
}

/// Signs a `.nux` archive in memory, returning the updated archive bytes and
/// signature envelope.
pub fn sign_archive_bundle(
    archive_bytes: &[u8],
    keypair: &SigningKeyPair,
    key_id: Option<&str>,
    signed_at: &str,
    append: bool,
) -> Result<(Vec<u8>, SignatureEnvelope), VerifyError> {
    let mut entries = read_archive(archive_bytes)?;
    let manifest_bytes = entries
        .get("manifest.json")
        .ok_or_else(|| VerifyError::MissingFile("manifest.json".to_owned()))?
        .clone();
    let parsed_manifest =
        crate::manifest::parse_manifest_with_size_policy(&manifest_bytes, ManifestSizePolicy::standalone())?;
    let actual_web_dom_files: Vec<String> = entries
        .keys()
        .filter(|key| key.as_str() == "web-dom" || key.starts_with("web-dom/"))
        .cloned()
        .collect();
    ensure_all_web_dom_files_bound(&actual_web_dom_files, &parsed_manifest)?;
    let _ = verify_manifest_files(&parsed_manifest, ManifestSizePolicy::standalone(), |key, _max_bytes| {
        entries
            .get(key)
            .cloned()
            .ok_or_else(|| VerifyError::MissingFile(key.to_owned()))
    })?;
    let envelope = if append && let Some(existing_bytes) = entries.get("signature.json") {
        let mut env = SignatureEnvelope::parse_json(existing_bytes)?;
        env.append_signature(&manifest_bytes, keypair, key_id, signed_at)?;
        env
    } else {
        SignatureEnvelope::sign_manifest(&manifest_bytes, keypair, key_id, signed_at)?
    };
    entries.insert("signature.json".to_owned(), envelope.to_canonical_json().into_bytes());
    let refs: Vec<(&str, &[u8])> = entries.iter().map(|(k, v)| (k.as_str(), v.as_slice())).collect();
    let signed_archive = write_archive(&refs)?;
    Ok((signed_archive, envelope))
}

/// Verifies a signed unpacked bundle directory (`manifest.json` +
/// `signature.json` + `plan.bin` + every listed asset and `webDom` file).
pub fn verify_directory_bundle(
    dir: &Path,
    pinned_keys: &[PinnedKey],
    policy: &VerifyPolicy,
) -> Result<VerifiedBundle, VerifyError> {
    let manifest_bytes = read_bounded_under_root(dir, "manifest.json", crate::MAX_MANIFEST_BYTES)?;
    let sig_bytes = read_bounded_under_root(dir, "signature.json", crate::MAX_SIGNATURE_BYTES)?;
    let verified = verify_signed_manifest(&manifest_bytes, &sig_bytes, pinned_keys, policy)?;
    let size_policy = policy.resolved_size_policy(&verified.manifest.schema);
    let (verified_files, _) =
        verify_manifest_files(&verified.manifest, size_policy, |key, max_bytes| {
            read_bounded_under_root(dir, key, max_bytes)
        })?;
    Ok(VerifiedBundle {
        signature: verified.signature,
        manifest: verified.manifest,
        verified_files,
    })
}

/// Verifies a signed `.nux` archive (structural safety + Ed25519 signature over
/// raw `manifest.json` bytes + policy + SHA-256 of every listed file).
pub fn verify_archive_bundle(
    archive_bytes: &[u8],
    pinned_keys: &[PinnedKey],
    policy: &VerifyPolicy,
) -> Result<VerifiedBundle, VerifyError> {
    let (signature, manifest, verified_files, _) =
        verify_archive_bundle_inner(archive_bytes, pinned_keys, policy, false)?;
    Ok(VerifiedBundle {
        signature,
        manifest,
        verified_files,
    })
}

/// Verifies a signed `.nux` archive and returns all verified manifest-declared
/// files (plus `manifest.json` and `signature.json`) in memory in a single pass.
pub fn verify_and_extract_archive_bundle(
    archive_bytes: &[u8],
    pinned_keys: &[PinnedKey],
    policy: &VerifyPolicy,
) -> Result<VerifiedArchiveBundle, VerifyError> {
    let (signature, manifest, verified_files, files) =
        verify_archive_bundle_inner(archive_bytes, pinned_keys, policy, true)?;
    Ok(VerifiedArchiveBundle {
        signature,
        manifest,
        verified_files,
        files,
    })
}

/// Verifies an unsigned `.nux` archive (structural safety + strict manifest
/// parsing + policy + SHA-256 of every listed file) and returns all verified
/// manifest-declared files (plus `manifest.json`) in memory.
pub fn verify_and_extract_unsigned_archive_bundle(
    archive_bytes: &[u8],
    policy: &VerifyPolicy,
) -> Result<VerifiedUnsignedArchiveBundle, VerifyError> {
    let mut archive_policy = policy.clone();
    if archive_policy.size_policy.is_none() {
        archive_policy.size_policy = Some(ManifestSizePolicy::standalone());
    }
    let default_limits = ArchiveLimits::default();
    let index = index_archive_with_limits(archive_bytes, default_limits)?;
    let manifest_entry = index
        .get("manifest.json")
        .ok_or_else(|| VerifyError::MissingFile("manifest.json".to_owned()))?;
    let manifest_bytes =
        inflate_indexed_entry("manifest.json", manifest_entry, crate::MAX_MANIFEST_BYTES)?;
    let size_policy = archive_policy.size_policy.unwrap_or_else(ManifestSizePolicy::standalone);
    let manifest = parse_manifest_with_size_policy(&manifest_bytes, size_policy)?;
    enforce_policy(&manifest, &archive_policy)?;
    let effective_size_policy = archive_policy.resolved_size_policy(&manifest.schema);
    let mut collected = BTreeMap::new();
    let (verified_files, verified_keys) = verify_manifest_files_inner(
        &manifest,
        effective_size_policy,
        |key, max_bytes| {
            let entry = index
                .get(key)
                .ok_or_else(|| VerifyError::MissingFile(key.to_owned()))?;
            let bounded = max_bytes.min(default_limits.max_entry_bytes);
            inflate_indexed_entry(key, entry, bounded)
        },
        Some(&mut collected),
    )?;
    for (key, entry) in &index {
        if key == "manifest.json" || verified_keys.contains_key(key.as_str()) {
            continue;
        }
        let _ = inflate_indexed_entry(key, entry, default_limits.max_entry_bytes)?;
    }
    collected.insert("manifest.json".to_owned(), manifest_bytes);
    Ok(VerifiedUnsignedArchiveBundle {
        manifest,
        verified_files,
        files: collected,
    })
}

fn verify_archive_bundle_inner(
    archive_bytes: &[u8],
    pinned_keys: &[PinnedKey],
    policy: &VerifyPolicy,
    collect_files: bool,
) -> Result<(VerifiedSignature, ParsedManifest, usize, BTreeMap<String, Vec<u8>>), VerifyError> {
    let mut archive_policy = policy.clone();
    if archive_policy.size_policy.is_none() {
        archive_policy.size_policy = Some(ManifestSizePolicy::standalone());
    }
    let default_limits = ArchiveLimits::default();
    let index = index_archive_with_limits(archive_bytes, default_limits)?;
    let manifest_entry = index
        .get("manifest.json")
        .ok_or_else(|| VerifyError::MissingFile("manifest.json".to_owned()))?;
    let sig_entry = index
        .get("signature.json")
        .ok_or_else(|| VerifyError::MissingFile("signature.json".to_owned()))?;
    let manifest_bytes =
        inflate_indexed_entry("manifest.json", manifest_entry, crate::MAX_MANIFEST_BYTES)?;
    let sig_bytes =
        inflate_indexed_entry("signature.json", sig_entry, crate::MAX_SIGNATURE_BYTES)?;
    let verified =
        verify_signed_manifest(&manifest_bytes, &sig_bytes, pinned_keys, &archive_policy)?;
    let size_policy = archive_policy.resolved_size_policy(&verified.manifest.schema);
    let mut collected = BTreeMap::new();
    let (verified_files, verified_keys) = verify_manifest_files_inner(
        &verified.manifest,
        size_policy,
        |key, max_bytes| {
            let entry = index
                .get(key)
                .ok_or_else(|| VerifyError::MissingFile(key.to_owned()))?;
            let bounded = max_bytes.min(default_limits.max_entry_bytes);
            inflate_indexed_entry(key, entry, bounded)
        },
        if collect_files { Some(&mut collected) } else { None },
    )?;
    // Validate any remaining unreferenced archive entries so malformed ZIP
    // payloads (bad CRC-32 or truncated deflate streams) never pass silently.
    for (key, entry) in &index {
        if key == "manifest.json"
            || key == "signature.json"
            || verified_keys.contains_key(key.as_str())
        {
            continue;
        }
        let _ = inflate_indexed_entry(key, entry, default_limits.max_entry_bytes)?;
    }
    if collect_files {
        collected.insert("manifest.json".to_owned(), manifest_bytes);
        collected.insert("signature.json".to_owned(), sig_bytes);
    }
    Ok((verified.signature, verified.manifest, verified_files, collected))
}

fn load_bounded_entry(
    key: &str,
    logical_path: &str,
    declared_size: u64,
    policy_limit: u64,
    load: &mut impl FnMut(&str, usize) -> Result<Vec<u8>, VerifyError>,
) -> Result<Vec<u8>, VerifyError> {
    let read_limit = usize::try_from(declared_size.min(policy_limit)).unwrap_or(usize::MAX);
    load(key, read_limit).map_err(|error| match error {
        VerifyError::LimitExceeded { actual, .. } if declared_size <= policy_limit => {
            VerifyError::FileIntegrityMismatch {
                path: logical_path.to_owned(),
                reason: format!(
                    "expected {declared_size} bytes, stored file exceeds declared size ({actual} bytes)"
                ),
            }
        }
        other => other,
    })
}

fn verify_manifest_files(
    manifest: &ParsedManifest,
    size_policy: ManifestSizePolicy,
    load: impl FnMut(&str, usize) -> Result<Vec<u8>, VerifyError>,
) -> Result<(usize, std::collections::HashMap<String, u32>), VerifyError> {
    verify_manifest_files_inner(manifest, size_policy, load, None)
}

fn verify_manifest_files_inner(
    manifest: &ParsedManifest,
    size_policy: ManifestSizePolicy,
    mut load: impl FnMut(&str, usize) -> Result<Vec<u8>, VerifyError>,
    mut collected: Option<&mut BTreeMap<String, Vec<u8>>>,
) -> Result<(usize, std::collections::HashMap<String, u32>), VerifyError> {
    let mut count = 0usize;
    let mut verified_keys: std::collections::HashMap<String, u32> = std::collections::HashMap::new();

    let plan_bytes = load_bounded_entry(
        &manifest.program.key,
        &manifest.program.key,
        manifest.program.size_bytes,
        size_policy.max_file_bytes,
        &mut load,
    )?;
    verify_file_bytes(
        &manifest.program.key,
        &manifest.program.sha256,
        manifest.program.size_bytes,
        &plan_bytes,
    )?;
    if let Some(files) = collected.as_deref_mut() {
        files.insert(manifest.program.key.clone(), plan_bytes);
    }
    verified_keys.insert(manifest.program.key.clone(), 0);
    count = count.saturating_add(1);

    for asset in &manifest.assets {
        if asset.kind == "shader"
            && !asset.content_type.eq_ignore_ascii_case("application/octet-stream")
        {
            return Err(VerifyError::InvalidShaderAsset {
                path: asset.path.clone(),
                reason: format!(
                    "expected `application/octet-stream`, found `{}`",
                    asset.content_type
                ),
            });
        }
        if verified_keys.insert(asset.key.clone(), 0).is_none() {
            let bytes = load_bounded_entry(
                &asset.key,
                &asset.path,
                asset.size_bytes,
                size_policy.limit_for_asset_kind(&asset.kind),
                &mut load,
            )?;
            if asset.kind == "shader" {
                verify_shader_bytes(asset, &bytes)?;
            } else {
                verify_file_bytes(&asset.path, &asset.sha256, asset.size_bytes, &bytes)?;
            }
            if let Some(files) = collected.as_deref_mut() {
                files.insert(asset.key.clone(), bytes);
            }
        }
        count = count.saturating_add(1);
    }

    for web_file in &manifest.web_dom_files {
        if verified_keys.insert(web_file.key.clone(), 0).is_none() {
            let bytes = load_bounded_entry(
                &web_file.key,
                &web_file.key,
                web_file.size_bytes,
                size_policy.max_file_bytes,
                &mut load,
            )?;
            verify_file_bytes(&web_file.key, &web_file.sha256, web_file.size_bytes, &bytes)?;
            if let Some(files) = collected.as_deref_mut() {
                files.insert(web_file.key.clone(), bytes);
            }
        }
        count = count.saturating_add(1);
    }

    if let Some(ops_file) = &manifest.operations {
        let bytes = load_bounded_entry(
            &ops_file.key,
            &ops_file.key,
            ops_file.size_bytes,
            size_policy.max_file_bytes,
            &mut load,
        )?;
        verify_file_bytes(&ops_file.key, &ops_file.sha256, ops_file.size_bytes, &bytes)?;
        crate::manifest::validate_operations_document(&bytes, &manifest.exported_operations)?;
        if verified_keys.insert(ops_file.key.clone(), 0).is_none()
            && let Some(files) = collected.as_deref_mut()
        {
            files.insert(ops_file.key.clone(), bytes);
        }
        count = count.saturating_add(1);
    }

    if let Some(skill_file) = &manifest.generated_skill_md {
        if verified_keys.insert(skill_file.key.clone(), 0).is_none() {
            let bytes = load_bounded_entry(
                &skill_file.key,
                &skill_file.key,
                skill_file.size_bytes,
                size_policy.max_file_bytes,
                &mut load,
            )?;
            verify_file_bytes(&skill_file.key, &skill_file.sha256, skill_file.size_bytes, &bytes)?;
            if let Some(files) = collected.as_deref_mut() {
                files.insert(skill_file.key.clone(), bytes);
            }
        }
        count = count.saturating_add(1);
    }

    Ok((count, verified_keys))
}

/// Maximum on-disk `.nux` archive file size accepted before reading into memory
/// (`MAX_ARCHIVE_TOTAL_BYTES` plus bounded ZIP header overhead).
pub const MAX_ARCHIVE_FILE_BYTES: usize = MAX_ARCHIVE_TOTAL_BYTES + (4 * 1024 * 1024);

/// Verifies that writing `key` under `base` will not traverse or overwrite any
/// symlink (matching [`verify_directory_bundle`]'s path-component rules so a
/// signed directory build cannot report success on a layout its verifier rejects).
pub fn validate_directory_write_target(base: &Path, key: &str) -> Result<(), VerifyError> {
    validate_relative_path(key, "bundle file")
        .map_err(|_| VerifyError::InvalidArchive(format!("unsafe bundle path `{key}`")))?;
    let mut cursor = base.to_path_buf();
    let parts: Vec<&str> = key.split('/').collect();
    for (idx, part) in parts.iter().enumerate() {
        cursor.push(part);
        let is_last = idx.saturating_add(1) == parts.len();
        let meta = match fs::symlink_metadata(&cursor) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(VerifyError::Io(format!("cannot stat `{key}`: {error}")));
            }
        };
        if meta.file_type().is_symlink() {
            return Err(VerifyError::InvalidArchive(format!(
                "`{key}` traverses or targets a symlink (symlinks are rejected)"
            )));
        }
        if !is_last && !meta.file_type().is_dir() {
            return Err(VerifyError::InvalidArchive(format!(
                "`{key}` has a non-directory parent component"
            )));
        }
        if is_last && !meta.file_type().is_file() {
            return Err(VerifyError::InvalidArchive(format!(
                "`{key}` targets a non-regular file"
            )));
        }
    }
    Ok(())
}

fn read_bounded_under_root(base: &Path, key: &str, max_bytes: usize) -> Result<Vec<u8>, VerifyError> {
    validate_relative_path(key, "bundle file")
        .map_err(|_| VerifyError::InvalidArchive(format!("unsafe bundle path `{key}`")))?;
    let mut cursor = base.to_path_buf();
    let parts: Vec<&str> = key.split('/').collect();
    for (idx, part) in parts.iter().enumerate() {
        cursor.push(part);
        let is_last = idx.saturating_add(1) == parts.len();
        let meta = fs::symlink_metadata(&cursor).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                VerifyError::MissingFile(key.to_owned())
            } else {
                VerifyError::Io(format!("cannot stat `{key}`: {error}"))
            }
        })?;
        if meta.file_type().is_symlink() {
            return Err(VerifyError::InvalidArchive(format!(
                "`{key}` traverses or targets a symlink (symlinks are rejected)"
            )));
        }
        if !is_last && !meta.file_type().is_dir() {
            return Err(VerifyError::InvalidArchive(format!(
                "`{key}` has a non-directory parent component"
            )));
        }
    }
    read_bounded_file(&cursor, key, max_bytes)
}

fn ensure_all_web_dom_files_bound(
    actual_paths: &[String],
    manifest: &crate::manifest::ParsedManifest,
) -> Result<(), VerifyError> {
    if actual_paths.is_empty() {
        return Ok(());
    }
    if manifest.web_dom_files.is_empty() {
        return Err(VerifyError::InvalidManifest(
            "cannot sign bundle containing unbound `web-dom/` artifacts until `manifest.json` binds Web DOM digests"
                .to_owned(),
        ));
    }
    let mut declared: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    for entry in &manifest.web_dom_files {
        declared.insert(entry.key.clone(), 0);
    }
    for path in actual_paths {
        if !declared.contains_key(path.as_str()) {
            return Err(VerifyError::InvalidManifest(format!(
                "cannot sign bundle containing unbound Web DOM artifact `{path}` not listed in `manifest.json`"
            )));
        }
    }
    Ok(())
}

fn collect_directory_web_dom_files(dir: &Path) -> Result<Vec<String>, VerifyError> {
    let web_dom_root = dir.join("web-dom");
    let meta = match fs::symlink_metadata(&web_dom_root) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(VerifyError::Io(format!("cannot stat `web-dom`: {error}")));
        }
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(VerifyError::InvalidManifest(
            "cannot sign bundle with non-directory or symlink `web-dom` entry".to_owned(),
        ));
    }
    let mut found = Vec::new();
    let mut stack: Vec<(std::path::PathBuf, String)> = vec![(web_dom_root, "web-dom".to_owned())];
    while let Some((current_dir, prefix)) = stack.pop() {
        let entries = fs::read_dir(&current_dir).map_err(|error| {
            VerifyError::Io(format!("cannot read directory `{prefix}`: {error}"))
        })?;
        for entry_res in entries {
            let entry = entry_res.map_err(|error| {
                VerifyError::Io(format!("cannot read entry in `{prefix}`: {error}"))
            })?;
            let file_name = entry.file_name();
            let name = file_name.to_str().ok_or_else(|| {
                VerifyError::InvalidArchive(format!(
                    "non-UTF-8 file name inside `{prefix}`"
                ))
            })?;
            let logical = format!("{prefix}/{name}");
            let child_path = entry.path();
            let child_meta = fs::symlink_metadata(&child_path).map_err(|error| {
                VerifyError::Io(format!("cannot stat `{logical}`: {error}"))
            })?;
            if child_meta.file_type().is_symlink() {
                return Err(VerifyError::InvalidArchive(format!(
                    "symlink `{logical}` is rejected"
                )));
            }
            if child_meta.file_type().is_dir() {
                stack.push((child_path, logical));
            } else if child_meta.file_type().is_file() {
                found.push(logical);
            } else {
                return Err(VerifyError::InvalidArchive(format!(
                    "special file `{logical}` is rejected"
                )));
            }
        }
    }
    found.sort();
    Ok(found)
}

fn read_bounded_file(path: &Path, logical: &str, max_bytes: usize) -> Result<Vec<u8>, VerifyError> {
    let meta = fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            VerifyError::MissingFile(logical.to_owned())
        } else {
            VerifyError::Io(format!("cannot stat `{logical}`: {error}"))
        }
    })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(VerifyError::InvalidArchive(format!(
            "`{logical}` must be a regular file (symlinks are rejected)"
        )));
    }
    if meta.len() > max_bytes as u64 {
        return Err(VerifyError::LimitExceeded {
            what: "file size",
            limit: max_bytes as u64,
            actual: meta.len(),
        });
    }
    let file = fs::File::open(path)
        .map_err(|error| VerifyError::Io(format!("cannot open `{logical}`: {error}")))?;
    let mut buf = Vec::new();
    let cap = (max_bytes as u64).saturating_add(1);
    file.take(cap)
        .read_to_end(&mut buf)
        .map_err(|error| VerifyError::Io(format!("cannot read `{logical}`: {error}")))?;
    if buf.len() > max_bytes {
        return Err(VerifyError::LimitExceeded {
            what: "file size",
            limit: max_bytes as u64,
            actual: buf.len() as u64,
        });
    }
    Ok(buf)
}

struct CentralRecord {
    name: Vec<u8>,
    method: u16,
    crc: u32,
    compressed_len: u32,
    uncompressed_len: u32,
    local_offset: u32,
}

fn should_store_uncompressed(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    matches!(
        lower.rsplit('.').next(),
        Some("png" | "jpg" | "jpeg" | "webp" | "mp4" | "mov" | "webm" | "woff2")
    )
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut hasher = Crc32Hasher::new();
    hasher.update(bytes);
    hasher.finalize()
}

fn deflate_bytes(raw: &[u8]) -> Result<Vec<u8>, VerifyError> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(raw)
        .map_err(|error| VerifyError::InvalidArchive(format!("deflate write failed: {error}")))?;
    encoder
        .finish()
        .map_err(|error| VerifyError::InvalidArchive(format!("deflate finish failed: {error}")))
}

fn inflate_bounded(compressed: &[u8], expected_len: usize, path: &str) -> Result<Vec<u8>, VerifyError> {
    let mut decoder = DeflateDecoder::new(compressed).take((expected_len as u64).saturating_add(1));
    let mut out = Vec::with_capacity(expected_len.min(64 * 1024));
    decoder
        .read_to_end(&mut out)
        .map_err(|error| VerifyError::InvalidArchive(format!("inflate `{path}` failed: {error}")))?;
    if out.len() != expected_len {
        return Err(VerifyError::InvalidArchive(format!(
            "inflated size mismatch for `{path}` (declared {expected_len}, actual {})",
            out.len()
        )));
    }
    Ok(out)
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn read_u16(bytes: &[u8], at: usize) -> Result<u16, VerifyError> {
    let end = at
        .checked_add(2)
        .ok_or_else(|| VerifyError::InvalidArchive("u16 offset overflow".to_owned()))?;
    let slice = bytes
        .get(at..end)
        .ok_or_else(|| VerifyError::InvalidArchive("unexpected EOF reading u16".to_owned()))?;
    let arr: [u8; 2] = slice
        .try_into()
        .map_err(|_| VerifyError::InvalidArchive("short u16 slice".to_owned()))?;
    Ok(u16::from_le_bytes(arr))
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, VerifyError> {
    let end = at
        .checked_add(4)
        .ok_or_else(|| VerifyError::InvalidArchive("u32 offset overflow".to_owned()))?;
    let slice = bytes
        .get(at..end)
        .ok_or_else(|| VerifyError::InvalidArchive("unexpected EOF reading u32".to_owned()))?;
    let arr: [u8; 4] = slice
        .try_into()
        .map_err(|_| VerifyError::InvalidArchive("short u32 slice".to_owned()))?;
    Ok(u32::from_le_bytes(arr))
}
