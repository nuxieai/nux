//! Detached Ed25519 signature envelope (`signature.json`, schema
//! `nux.signature.v1`) and pre-parse verification over raw `manifest.json`
//! bytes.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;

use crate::VerifyError;
use crate::crypto::{
    PinnedKey, PublicKey, SIGNATURE_BYTES, SigningKeyPair, build_signing_input,
    decode_signature_base64_strict, is_lowercase_sha256_hex, sha256_hex, verify_ed25519_strict,
};
use crate::json_strict::{JsonValue, json_escape_string, parse_lenient_json, parse_strict_json};
use crate::manifest::MAX_MANIFEST_BYTES;

/// Schema version for detached Nux bundle signature envelopes (`signature.json`).
pub const SIGNATURE_SCHEMA: &str = "nux.signature.v1";

/// Maximum accepted byte length of a `signature.json` payload (`64 KiB`).
pub const MAX_SIGNATURE_BYTES: usize = 64 * 1024;

/// Maximum number of signature entries accepted in a single envelope.
pub const MAX_SIGNATURES: usize = 8;

/// Maximum number of pinned public keys accepted in a single verification call.
pub const MAX_PINNED_KEYS: usize = 16;

/// One Ed25519 signature entry inside `signature.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureEntry {
    pub algorithm: String,
    pub key_id: String,
    pub signed_at: String,
    pub signature: [u8; SIGNATURE_BYTES],
}

/// Detached signature envelope (`signature.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureEnvelope {
    pub schema: String,
    pub manifest_sha256: String,
    pub signatures: Vec<SignatureEntry>,
}

/// Result of a verified manifest signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSignature {
    pub key_id: String,
    pub public_key: PublicKey,
    pub manifest_sha256: String,
    pub signed_at: String,
    pub pinned_index: usize,
}

impl SignatureEnvelope {
    /// Creates a new `nux.signature.v1` envelope signing `manifest_bytes` with
    /// `keypair`.
    pub fn sign_manifest(
        manifest_bytes: &[u8],
        keypair: &SigningKeyPair,
        key_id: Option<&str>,
        signed_at: &str,
    ) -> Result<Self, VerifyError> {
        validate_manifest_size(manifest_bytes)?;
        let resolved_id = resolve_key_id(key_id, keypair)?;
        validate_signed_at(signed_at)?;
        let manifest_sha256 = sha256_hex(manifest_bytes);
        let signature = keypair.sign_manifest(manifest_bytes);
        Ok(Self {
            schema: SIGNATURE_SCHEMA.to_owned(),
            manifest_sha256,
            signatures: vec![SignatureEntry {
                algorithm: "ed25519".to_owned(),
                key_id: resolved_id,
                signed_at: signed_at.to_owned(),
                signature,
            }],
        })
    }

    /// Appends an additional Ed25519 signature for zero-downtime key rotation
    /// or co-signing. Refuses colliding `keyId` values so rotation cannot
    /// silently clobber an existing active signature.
    pub fn append_signature(
        &mut self,
        manifest_bytes: &[u8],
        keypair: &SigningKeyPair,
        key_id: Option<&str>,
        signed_at: &str,
    ) -> Result<(), VerifyError> {
        validate_manifest_size(manifest_bytes)?;
        let actual_sha = sha256_hex(manifest_bytes);
        if self.manifest_sha256 != actual_sha {
            return Err(VerifyError::ManifestDigestMismatch {
                expected: self.manifest_sha256.clone(),
                actual: actual_sha,
            });
        }
        let resolved_id = resolve_key_id(key_id, keypair)?;
        validate_signed_at(signed_at)?;
        if self.signatures.iter().any(|one| one.key_id == resolved_id) {
            return Err(VerifyError::InvalidSignatureEnvelope(format!(
                "signature envelope already contains keyId `{resolved_id}`; use a distinct keyId for rotation"
            )));
        }
        if self.signatures.len() >= MAX_SIGNATURES {
            return Err(VerifyError::LimitExceeded {
                what: "signature entries",
                limit: MAX_SIGNATURES as u64,
                actual: self.signatures.len().saturating_add(1) as u64,
            });
        }
        let entry = SignatureEntry {
            algorithm: "ed25519".to_owned(),
            key_id: resolved_id,
            signed_at: signed_at.to_owned(),
            signature: keypair.sign_manifest(manifest_bytes),
        };
        self.signatures.push(entry);
        Ok(())
    }

    /// Strictly parses a `signature.json` payload, rejecting unknown fields,
    /// wrong schema, invalid digests, and malformed signatures.
    pub fn parse_json(bytes: &[u8]) -> Result<Self, VerifyError> {
        if bytes.is_empty() {
            return Err(VerifyError::InvalidSignatureEnvelope(
                "signature envelope is empty".to_owned(),
            ));
        }
        if bytes.len() > MAX_SIGNATURE_BYTES {
            return Err(VerifyError::LimitExceeded {
                what: "signature.json",
                limit: MAX_SIGNATURE_BYTES as u64,
                actual: bytes.len() as u64,
            });
        }
        let root =
            parse_strict_json(bytes, false).map_err(VerifyError::InvalidSignatureEnvelope)?;
        let obj = root.as_object().ok_or_else(|| {
            VerifyError::InvalidSignatureEnvelope("root must be a JSON object".to_owned())
        })?;
        for key in obj.keys() {
            if !matches!(key.as_str(), "schema" | "manifestSha256" | "signatures") {
                return Err(VerifyError::InvalidSignatureEnvelope(format!(
                    "unexpected top-level field `{key}`"
                )));
            }
        }
        let schema = obj
            .get("schema")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                VerifyError::InvalidSignatureEnvelope("missing string `schema`".to_owned())
            })?;
        if schema != SIGNATURE_SCHEMA {
            return Err(VerifyError::InvalidSignatureEnvelope(format!(
                "unsupported signature schema `{schema}`; expected `{SIGNATURE_SCHEMA}`"
            )));
        }
        let manifest_sha256 = obj
            .get("manifestSha256")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                VerifyError::InvalidSignatureEnvelope("missing string `manifestSha256`".to_owned())
            })?;
        if !is_lowercase_sha256_hex(manifest_sha256) {
            return Err(VerifyError::InvalidSignatureEnvelope(
                "`manifestSha256` must be 64 lowercase hex characters".to_owned(),
            ));
        }
        let raw_entries = obj
            .get("signatures")
            .and_then(JsonValue::as_array)
            .ok_or_else(|| {
                VerifyError::InvalidSignatureEnvelope("missing array `signatures`".to_owned())
            })?;
        if raw_entries.is_empty() {
            return Err(VerifyError::InvalidSignatureEnvelope(
                "`signatures` array must contain at least one entry".to_owned(),
            ));
        }
        if raw_entries.len() > MAX_SIGNATURES {
            return Err(VerifyError::LimitExceeded {
                what: "signature entries",
                limit: MAX_SIGNATURES as u64,
                actual: raw_entries.len() as u64,
            });
        }
        let mut signatures = Vec::with_capacity(raw_entries.len());
        for raw_entry in raw_entries {
            let entry_obj = raw_entry.as_object().ok_or_else(|| {
                VerifyError::InvalidSignatureEnvelope("signature entry must be an object".to_owned())
            })?;
            for key in entry_obj.keys() {
                if !matches!(key.as_str(), "algorithm" | "keyId" | "signedAt" | "signature") {
                    return Err(VerifyError::InvalidSignatureEnvelope(format!(
                        "unexpected signature entry field `{key}`"
                    )));
                }
            }
            let algorithm = entry_obj
                .get("algorithm")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    VerifyError::InvalidSignatureEnvelope("missing string `algorithm`".to_owned())
                })?;
            if algorithm != "ed25519" {
                return Err(VerifyError::InvalidSignatureEnvelope(format!(
                    "unsupported signature algorithm `{algorithm}`; expected `ed25519`"
                )));
            }
            let key_id = entry_obj
                .get("keyId")
                .and_then(JsonValue::as_str)
                .filter(|s| is_valid_key_id(s))
                .ok_or_else(|| {
                    VerifyError::InvalidSignatureEnvelope(
                        "missing or invalid `keyId` (must be 1..=64 chars of [A-Za-z0-9_.-])".to_owned(),
                    )
                })?;
            let signed_at = entry_obj
                .get("signedAt")
                .and_then(JsonValue::as_str)
                .filter(|s| !s.trim().is_empty() && s.len() <= MAX_SIGNED_AT_BYTES)
                .ok_or_else(|| {
                    VerifyError::InvalidSignatureEnvelope("missing or invalid `signedAt`".to_owned())
                })?;
            let sig_b64 = entry_obj
                .get("signature")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    VerifyError::InvalidSignatureEnvelope("missing string `signature`".to_owned())
                })?;
            let signature = decode_signature_base64_strict(sig_b64)?;
            signatures.push(SignatureEntry {
                algorithm: algorithm.to_owned(),
                key_id: key_id.to_owned(),
                signed_at: signed_at.to_owned(),
                signature,
            });
        }
        Ok(Self {
            schema: schema.to_owned(),
            manifest_sha256: manifest_sha256.to_owned(),
            signatures,
        })
    }

    /// Serializes this envelope into deterministic, compact sorted-key UTF-8 JSON.
    pub fn to_canonical_json(&self) -> String {
        let mut entries = String::new();
        for (index, entry) in self.signatures.iter().enumerate() {
            if index > 0 {
                entries.push(',');
            }
            let sig_b64 = BASE64_STD.encode(entry.signature);
            entries.push_str(&format!(
                "{{\"algorithm\":{},\"keyId\":{},\"signature\":{},\"signedAt\":{}}}",
                json_escape(&entry.algorithm),
                json_escape(&entry.key_id),
                json_escape(&sig_b64),
                json_escape(&entry.signed_at),
            ));
        }
        format!(
            "{{\"manifestSha256\":{},\"schema\":{},\"signatures\":[{}]}}\n",
            json_escape(&self.manifest_sha256),
            json_escape(&self.schema),
            entries,
        )
    }
}

/// Verifies a detached `signature.json` envelope against verbatim
/// `manifest.json` bytes using `pinned_keys` **before** parsing `manifest.json`.
pub fn verify_manifest_signature(
    manifest_bytes: &[u8],
    signature_json_bytes: &[u8],
    pinned_keys: &[PinnedKey],
) -> Result<VerifiedSignature, VerifyError> {
    validate_manifest_size(manifest_bytes)?;
    if pinned_keys.is_empty() {
        return Err(VerifyError::InvalidKey(
            "at least one pinned Ed25519 public key is required".to_owned(),
        ));
    }
    if pinned_keys.len() > MAX_PINNED_KEYS {
        return Err(VerifyError::LimitExceeded {
            what: "pinned public keys",
            limit: MAX_PINNED_KEYS as u64,
            actual: pinned_keys.len() as u64,
        });
    }
    let envelope = SignatureEnvelope::parse_json(signature_json_bytes)?;
    let actual_sha = sha256_hex(manifest_bytes);
    if envelope.manifest_sha256 != actual_sha {
        return Err(VerifyError::ManifestDigestMismatch {
            expected: envelope.manifest_sha256,
            actual: actual_sha,
        });
    }
    let signing_input = build_signing_input(manifest_bytes);
    for entry in &envelope.signatures {
        for (pinned_index, pinned) in pinned_keys.iter().enumerate() {
            if let Some(expected_id) = &pinned.key_id
                && expected_id != &entry.key_id
            {
                continue;
            }
            if verify_ed25519_strict(&signing_input, &entry.signature, &pinned.public_key).is_ok() {
                return Ok(VerifiedSignature {
                    key_id: entry.key_id.clone(),
                    public_key: pinned.public_key,
                    manifest_sha256: actual_sha,
                    signed_at: entry.signed_at.clone(),
                    pinned_index,
                });
            }
        }
    }
    Err(VerifyError::SignatureVerificationFailed)
}

fn validate_manifest_size(manifest_bytes: &[u8]) -> Result<(), VerifyError> {
    if manifest_bytes.is_empty() {
        return Err(VerifyError::InvalidManifest("manifest.json is empty".to_owned()));
    }
    if manifest_bytes.len() > MAX_MANIFEST_BYTES {
        return Err(VerifyError::LimitExceeded {
            what: "manifest.json",
            limit: MAX_MANIFEST_BYTES as u64,
            actual: manifest_bytes.len() as u64,
        });
    }
    Ok(())
}

/// Maximum byte length for `keyId` strings in `nux.signature.v1`.
pub const MAX_KEY_ID_BYTES: usize = 64;
/// Maximum byte length for `signedAt` strings in `nux.signature.v1`.
pub const MAX_SIGNED_AT_BYTES: usize = 64;

/// Returns whether `key_id` conforms to the cross-platform `keyId` grammar
/// (`1..=64` ASCII characters in `[A-Za-z0-9_.-]`).
pub fn is_valid_key_id(key_id: &str) -> bool {
    !key_id.is_empty()
        && key_id.len() <= MAX_KEY_ID_BYTES
        && key_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn validate_signed_at(signed_at: &str) -> Result<(), VerifyError> {
    if signed_at.trim().is_empty() || signed_at.len() > MAX_SIGNED_AT_BYTES {
        return Err(VerifyError::InvalidSignatureEnvelope(format!(
            "signedAt timestamp must be 1..={MAX_SIGNED_AT_BYTES} non-empty characters"
        )));
    }
    Ok(())
}

fn resolve_key_id(key_id: Option<&str>, keypair: &SigningKeyPair) -> Result<String, VerifyError> {
    match key_id {
        Some(raw) => {
            let trimmed = raw.trim();
            if !is_valid_key_id(trimmed) {
                return Err(VerifyError::InvalidSignatureEnvelope(format!(
                    "keyId must be 1..={MAX_KEY_ID_BYTES} ASCII characters matching [A-Za-z0-9_.-]"
                )));
            }
            Ok(trimmed.to_owned())
        }
        None => Ok(keypair.default_key_id()),
    }
}

/// Returns `true` when `bytes` is a bounded JSON object declaring the Nux
/// signature envelope schema (`nux.signature.v1`), so tools such as `nux build`
/// can distinguish Nux-owned `signature.json` sidecars from unrelated files.
pub fn is_nux_signature_envelope_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_SIGNATURE_BYTES {
        return false;
    }
    let Ok(JsonValue::Object(obj)) = parse_lenient_json(bytes) else {
        return false;
    };
    obj.get("schema").and_then(JsonValue::as_str) == Some(SIGNATURE_SCHEMA)
}

pub(crate) fn json_escape(text: &str) -> String {
    json_escape_string(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ownership_check_recognizes_malformed_nux_sidecars_with_duplicate_keys() {
        assert!(is_nux_signature_envelope_bytes(
            br#"{"schema":"nux.signature.v1","extra":1,"extra":2}"#
        ));
        assert!(is_nux_signature_envelope_bytes(
            br#"{"schema":"nux.signature.v1","nested":{"a":1,"a":2}}"#
        ));
        assert!(is_nux_signature_envelope_bytes(
            br#"{"schema":"other","schema":"nux.signature.v1"}"#
        ));
        assert!(!is_nux_signature_envelope_bytes(
            br#"{"schema":"nux.signature.v1","schema":"other"}"#
        ));
        assert!(!is_nux_signature_envelope_bytes(br#"["nux.signature.v1"]"#));
        assert!(!is_nux_signature_envelope_bytes(br#"{"schema":"nux.signature.v1""#));
    }

    #[test]
    fn ownership_check_matches_serde_json_recursion_depth_boundary() {
        let make_payload = |extra_arrays: usize| {
            let mut s = String::from(r#"{"schema":"nux.signature.v1","extra":"#);
            for _ in 0..extra_arrays {
                s.push('[');
            }
            for _ in 0..extra_arrays {
                s.push(']');
            }
            s.push('}');
            s
        };
        // Root object (1) + 126 nested arrays = 127 containers (accepted by serde_json).
        let depth_127 = make_payload(126);
        assert!(serde_json::from_str::<serde_json::Value>(&depth_127).is_ok());
        assert!(is_nux_signature_envelope_bytes(depth_127.as_bytes()));

        // Root object (1) + 127 nested arrays = 128 containers (rejected by serde_json).
        let depth_128 = make_payload(127);
        assert!(serde_json::from_str::<serde_json::Value>(&depth_128).is_err());
        assert!(!is_nux_signature_envelope_bytes(depth_128.as_bytes()));
    }
}
