//! Strict Ed25519 cryptographic signing, verification, and bounded archive
//! validation for Nux Experience bundles (both standalone BYO OTA and Nuxie
//! Delivery).
//!
//! # Security Properties
//!
//! - `#![forbid(unsafe_code)]` across the entire crate.
//! - Uses strict RFC 8032 Ed25519 verification (`verify_strict`) and rejects
//!   small-order / weak public keys and non-canonical `S >= L` signatures.
//! - Signs and verifies `"nux-bundle-sig-v1\0" || manifest_json_raw_bytes`
//!   **before** parsing `manifest.json`, eliminating JSON re-canonicalization
//!   drift across Rust, TypeScript, Swift, Kotlin, and Web.
//! - Enforces hard size, count, path-traversal, symlink, parser-differential,
//!   and compression-ratio ceilings on `.nux` ZIP archives.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

pub mod archive;
pub mod crypto;
mod json_strict;
pub mod manifest;
pub mod signature;

use std::fmt;

pub use archive::{
    ArchiveLimits, MAX_ARCHIVE_COMPRESSION_RATIO, MAX_ARCHIVE_ENTRIES, MAX_ARCHIVE_ENTRY_BYTES,
    MAX_ARCHIVE_FILE_BYTES, MAX_ARCHIVE_TOTAL_BYTES, VerifiedArchiveBundle, VerifiedBundle,
    VerifiedUnsignedArchiveBundle, read_archive, read_archive_with_limits, sign_archive_bundle,
    sign_directory_bundle, validate_directory_write_target, verify_and_extract_archive_bundle,
    verify_and_extract_unsigned_archive_bundle, verify_archive_bundle, verify_directory_bundle,
    write_archive,
};
pub use crypto::{
    DOMAIN_TAG, PRIVATE_SEED_BYTES, PUBLIC_KEY_BYTES, PUBLIC_KEY_PREFIX, PinnedKey, PublicKey,
    SIGNATURE_BYTES, SigningKeyPair, build_signing_input, decode_signature_base64_strict,
    default_key_id, sha256_bytes, sha256_hex, verify_ed25519_strict,
};
pub use json_strict::{MAX_JSON_DEPTH, MAX_SAFE_JSON_INTEGER, validate_strict_json};

#[doc(hidden)]
pub mod __wasm_json {
    pub use crate::json_strict::{JsonObject, JsonValue, json_escape_string, parse_strict_json};
}
pub use manifest::{
    BUNDLE_MANIFEST_SCHEMA_V2, DEFAULT_CLOCK_SKEW_SECS, LEGACY_PUBLICATION_SCHEMA_V1,
    MAX_CLOUD_MEDIA_BYTES, MAX_MANIFEST_BYTES, MAX_MANIFEST_OPERATION_CAPABILITIES,
    MAX_MANIFEST_OPERATION_DESC_BYTES, MAX_MANIFEST_OPERATION_NAME_BYTES,
    MAX_MANIFEST_OPERATION_SCHEMA_BYTES, MAX_MANIFEST_OPERATIONS, MAX_MANIFEST_PACKAGE_DEPS,
    MAX_MANIFEST_PACKAGE_LOCK, MAX_MANIFEST_WIDGET_BYTES, MAX_MANIFEST_WIDGETS,
    MAX_STANDALONE_FILE_BYTES, MAX_STANDALONE_TOTAL_BYTES,
    ManifestAsset, ManifestExportedOperation, ManifestFile, ManifestLockedPackage,
    ManifestSizePolicy, ParsedManifest,
    VerifiedManifest, VerifyPolicy, enforce_policy, parse_manifest,
    parse_manifest_with_size_policy, parse_rfc3339_timestamp_secs, parse_rfc3339_utc_secs,
    validate_operations_document, validate_relative_path, verify_file_bytes, verify_shader_bytes,
    verify_signed_manifest,
};
pub use signature::{
    MAX_KEY_ID_BYTES, MAX_PINNED_KEYS, MAX_SIGNATURE_BYTES, MAX_SIGNATURES, MAX_SIGNED_AT_BYTES,
    SIGNATURE_SCHEMA, SignatureEntry, SignatureEnvelope, VerifiedSignature,
    is_nux_signature_envelope_bytes, is_valid_key_id, verify_manifest_signature,
};

/// Errors raised during key parsing, signing, manifest/signature verification,
/// or archive validation. Every error fails closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    /// Input exceeded a hard byte or item count limit.
    LimitExceeded { what: &'static str, limit: u64, actual: u64 },
    /// Public key, private key, or signature bytes were malformed or weak.
    InvalidKey(String),
    /// Detached signature envelope JSON was missing, malformed, or unsupported.
    InvalidSignatureEnvelope(String),
    /// `signature.json` `manifestSha256` did not match the raw `manifest.json` bytes.
    ManifestDigestMismatch { expected: String, actual: String },
    /// No signature entry verified under any supplied pinned Ed25519 public key.
    SignatureVerificationFailed,
    /// `manifest.json` was invalid JSON or failed strict schema validation.
    InvalidManifest(String),
    /// Policy check failed (`bundleId`, `minimumVersion`, `expiresAt`, or `minRuntime`).
    PolicyRejected(String),
    /// Referenced file was missing from the bundle directory or archive.
    MissingFile(String),
    /// Referenced file failed size or SHA-256 verification.
    FileIntegrityMismatch { path: String, reason: String },
    /// Shader asset failed kind or content-type checks.
    InvalidShaderAsset { path: String, reason: String },
    /// `.nux` archive failed structural, Zip Slip, symlink, or decompression checks.
    InvalidArchive(String),
    /// Underlying filesystem read/write or CSPRNG error.
    Io(String),
}

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VerifyError::LimitExceeded { what, limit, actual } => {
                write!(f, "{what} exceeds limit ({actual} > {limit})")
            }
            VerifyError::InvalidKey(message) => write!(f, "invalid Ed25519 key: {message}"),
            VerifyError::InvalidSignatureEnvelope(message) => {
                write!(f, "invalid signature envelope: {message}")
            }
            VerifyError::ManifestDigestMismatch { expected, actual } => {
                write!(f, "manifest SHA-256 mismatch (envelope {expected}, actual {actual})")
            }
            VerifyError::SignatureVerificationFailed => {
                write!(f, "Ed25519 signature verification failed against pinned public keys")
            }
            VerifyError::InvalidManifest(message) => write!(f, "invalid manifest: {message}"),
            VerifyError::PolicyRejected(message) => write!(f, "bundle policy rejected: {message}"),
            VerifyError::MissingFile(path) => write!(f, "missing referenced file `{path}`"),
            VerifyError::FileIntegrityMismatch { path, reason } => {
                write!(f, "integrity check failed for `{path}`: {reason}")
            }
            VerifyError::InvalidShaderAsset { path, reason } => {
                write!(f, "invalid shader asset `{path}`: {reason}")
            }
            VerifyError::InvalidArchive(message) => write!(f, "invalid .nux archive: {message}"),
            VerifyError::Io(message) => write!(f, "I/O error: {message}"),
        }
    }
}

impl std::error::Error for VerifyError {}
