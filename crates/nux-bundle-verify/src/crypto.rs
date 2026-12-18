//! Strict Ed25519 signing, verification, and key encoding/decoding.
//!
//! Private keys use standard RFC 8410 PKCS#8 DER / PEM encoding so keys are
//! directly interoperable with WebCrypto (`crypto.subtle`), OpenSSL, Node.js,
//! and cloud secret managers.

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE_NO_PAD as BASE64_URL};
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::VerifyError;

/// Domain separation prefix prepended to raw `manifest.json` bytes before
/// Ed25519 signing and verification (`18` bytes, NUL-terminated).
pub const DOMAIN_TAG: &[u8] = b"nux-bundle-sig-v1\0";

/// Length in bytes of a raw Ed25519 public key.
pub const PUBLIC_KEY_BYTES: usize = 32;

/// Length in bytes of a raw Ed25519 signature.
pub const SIGNATURE_BYTES: usize = 64;

/// Length in bytes of a raw Ed25519 private seed.
pub const PRIVATE_SEED_BYTES: usize = 32;

/// Human-friendly prefix for formatted Nux Ed25519 public keys.
pub const PUBLIC_KEY_PREFIX: &str = "nuxpub1:";

/// RFC 8410 PKCS#8 v1 Ed25519 private key ASN.1 DER header (16 bytes),
/// followed directly by the 32-byte private seed (48 bytes total).
const PKCS8_V1_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06,
    0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

/// RFC 8410 PKCS#8 v2 Ed25519 private key ASN.1 DER header (16 bytes),
/// followed by the 32-byte seed, 3-byte `[1]` BIT STRING header, and 32-byte
/// public key (83 bytes total).
const PKCS8_V2_PREFIX: [u8; 16] = [
    0x30, 0x51, 0x02, 0x01, 0x01, 0x30, 0x05, 0x06,
    0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

/// Alternate RFC 8410 PKCS#8 v2 header emitted when public key BIT STRING uses
/// explicit tagging (`85` bytes total: prefix + 32 seed + 5 tag + 32 pub).
const PKCS8_V2_EXPLICIT_PREFIX: [u8; 16] = [
    0x30, 0x53, 0x02, 0x01, 0x01, 0x30, 0x05, 0x06,
    0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

/// RFC 8410 SubjectPublicKeyInfo (SPKI) Ed25519 ASN.1 DER header (12 bytes),
/// followed directly by the 32-byte raw public key (44 bytes total).
const SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65,
    0x70, 0x03, 0x21, 0x00,
];

/// Computes the 32-byte SHA-256 digest of `data`.
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Computes the lowercase 64-character hexadecimal SHA-256 digest of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    let digest = sha256_bytes(data);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Derives the default `keyId` fingerprint for a 32-byte Ed25519 public key:
/// `"nuxk1_" + hex(SHA256(public_key))[0..16]`.
pub fn default_key_id(public_key: &[u8; PUBLIC_KEY_BYTES]) -> String {
    let hex = sha256_hex(public_key);
    let prefix = hex.get(..16).unwrap_or("");
    format!("nuxk1_{prefix}")
}

/// Constructs the domain-separated signing input:
/// `b"nux-bundle-sig-v1\0" || manifest_bytes`.
pub fn build_signing_input(manifest_bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(DOMAIN_TAG.len().saturating_add(manifest_bytes.len()));
    out.extend_from_slice(DOMAIN_TAG);
    out.extend_from_slice(manifest_bytes);
    out
}

/// Ed25519 field prime `p = 2^255 - 19` in little-endian byte order.
const ED25519_P_LE: [u8; 32] = [
    0xED, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F,
];

/// Returns `true` iff the compressed Edwards25519 y-coordinate (low 255 bits)
/// is strictly less than the field prime `p = 2^255 - 19`.
fn is_canonical_ed25519_y(bytes: &[u8; PUBLIC_KEY_BYTES]) -> bool {
    let mut y = *bytes;
    y[31] &= 0x7f;
    for idx in (0..PUBLIC_KEY_BYTES).rev() {
        if y[idx] != ED25519_P_LE[idx] {
            return y[idx] < ED25519_P_LE[idx];
        }
    }
    false
}

/// A validated, non-weak 32-byte Ed25519 public key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicKey {
    bytes: [u8; PUBLIC_KEY_BYTES],
}

impl PublicKey {
    /// Validates and wraps raw 32-byte Ed25519 public key bytes.
    /// Rejects non-canonical curve encodings (`y >= p` or non-canonical zero sign)
    /// and small-order / weak public keys.
    pub fn from_bytes(bytes: &[u8; PUBLIC_KEY_BYTES]) -> Result<Self, VerifyError> {
        if !is_canonical_ed25519_y(bytes) {
            return Err(VerifyError::InvalidKey(
                "non-canonical Ed25519 public key encoding (y >= p) is rejected".to_owned(),
            ));
        }
        let vk = VerifyingKey::from_bytes(bytes)
            .map_err(|_| VerifyError::InvalidKey("bytes are not a valid Ed25519 point".to_owned()))?;
        if vk.to_bytes() != *bytes {
            return Err(VerifyError::InvalidKey(
                "non-canonical Ed25519 public key encoding is rejected".to_owned(),
            ));
        }
        if vk.is_weak() {
            return Err(VerifyError::InvalidKey(
                "small-order / weak Ed25519 public key is rejected".to_owned(),
            ));
        }
        Ok(Self { bytes: *bytes })
    }

    /// Parses an Ed25519 public key from:
    /// - `nuxpub1:<base64>`
    /// - PEM `-----BEGIN PUBLIC KEY-----` (RFC 8410 SPKI DER)
    /// - raw 32-byte standard base64 or base64url (no-pad)
    /// - 44-byte SPKI DER standard base64 (e.g. WebCrypto / OpenSSL export)
    /// - 64-character hex
    pub fn parse_str(input: &str) -> Result<Self, VerifyError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(VerifyError::InvalidKey("public key string is empty".to_owned()));
        }
        if trimmed.starts_with("-----BEGIN PUBLIC KEY-----") {
            let der = decode_pem_block(trimmed, "PUBLIC KEY")?;
            return Self::from_spki_der(&der);
        }
        if let Some(rest) = trimmed.strip_prefix(PUBLIC_KEY_PREFIX) {
            let raw = decode_base64_flexible(rest.trim())?;
            return Self::from_raw_or_spki(&raw);
        }
        if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            let decoded = decode_hex(trimmed)?;
            let arr: [u8; PUBLIC_KEY_BYTES] = decoded
                .try_into()
                .map_err(|_| VerifyError::InvalidKey("hex public key must be 32 bytes".to_owned()))?;
            return Self::from_bytes(&arr);
        }
        let raw = decode_base64_flexible(trimmed)?;
        Self::from_raw_or_spki(&raw)
    }

    /// Parses an RFC 8410 SubjectPublicKeyInfo (44-byte DER) Ed25519 public key.
    pub fn from_spki_der(der: &[u8]) -> Result<Self, VerifyError> {
        if der.len() != SPKI_PREFIX.len().saturating_add(PUBLIC_KEY_BYTES) {
            return Err(VerifyError::InvalidKey(format!(
                "SPKI Ed25519 DER must be 44 bytes, found {}",
                der.len()
            )));
        }
        if der.get(..SPKI_PREFIX.len()) != Some(&SPKI_PREFIX[..]) {
            return Err(VerifyError::InvalidKey(
                "SPKI DER header is not an Ed25519 SubjectPublicKeyInfo".to_owned(),
            ));
        }
        let key_slice = der
            .get(SPKI_PREFIX.len()..)
            .ok_or_else(|| VerifyError::InvalidKey("truncated SPKI DER".to_owned()))?;
        let arr: [u8; PUBLIC_KEY_BYTES] = key_slice
            .try_into()
            .map_err(|_| VerifyError::InvalidKey("invalid SPKI key length".to_owned()))?;
        Self::from_bytes(&arr)
    }

    fn from_raw_or_spki(bytes: &[u8]) -> Result<Self, VerifyError> {
        if bytes.len() == PUBLIC_KEY_BYTES {
            let arr: [u8; PUBLIC_KEY_BYTES] = bytes
                .try_into()
                .map_err(|_| VerifyError::InvalidKey("invalid public key length".to_owned()))?;
            Self::from_bytes(&arr)
        } else if bytes.len() == SPKI_PREFIX.len().saturating_add(PUBLIC_KEY_BYTES) {
            Self::from_spki_der(bytes)
        } else {
            Err(VerifyError::InvalidKey(format!(
                "Ed25519 public key must decode to 32 raw bytes or 44 SPKI DER bytes, found {}",
                bytes.len()
            )))
        }
    }

    /// Returns the raw 32-byte Ed25519 public key.
    pub fn as_bytes(&self) -> &[u8; PUBLIC_KEY_BYTES] {
        &self.bytes
    }

    /// Returns the default `keyId` fingerprint (`nuxk1_<16-hex>`).
    pub fn default_key_id(&self) -> String {
        default_key_id(&self.bytes)
    }

    /// Formats as `nuxpub1:<standard-base64>`.
    pub fn to_nuxpub_string(&self) -> String {
        format!("{PUBLIC_KEY_PREFIX}{}", BASE64_STD.encode(self.bytes))
    }

    /// Formats the raw 32-byte public key as standard base64.
    pub fn to_base64(&self) -> String {
        BASE64_STD.encode(self.bytes)
    }

    /// Encodes as 44-byte RFC 8410 SPKI DER.
    pub fn to_spki_der(&self) -> [u8; 44] {
        let mut out = [0u8; 44];
        if let Some(prefix) = out.get_mut(..SPKI_PREFIX.len()) {
            prefix.copy_from_slice(&SPKI_PREFIX);
        }
        if let Some(body) = out.get_mut(SPKI_PREFIX.len()..) {
            body.copy_from_slice(&self.bytes);
        }
        out
    }

    /// Formats the 44-byte RFC 8410 SPKI DER as standard base64.
    pub fn to_spki_base64(&self) -> String {
        BASE64_STD.encode(self.to_spki_der())
    }

    /// Formats as RFC 7468 PEM `PUBLIC KEY`.
    pub fn to_spki_pem(&self) -> String {
        encode_pem_block("PUBLIC KEY", &self.to_spki_der())
    }
}

/// A trusted Ed25519 public key pinned by a verifier, optionally scoped to a
/// specific `keyId`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedKey {
    /// When `Some`, only signature entries with a matching `keyId` are tested
    /// against this key. When `None`, any signature entry may match this key.
    pub key_id: Option<String>,
    pub public_key: PublicKey,
}

impl PinnedKey {
    /// Pins a public key matching any `keyId`.
    pub fn any_id(public_key: PublicKey) -> Self {
        Self { key_id: None, public_key }
    }

    /// Pins a public key scoped to a specific `keyId`.
    pub fn with_id(key_id: impl Into<String>, public_key: PublicKey) -> Self {
        Self { key_id: Some(key_id.into()), public_key }
    }
}

/// Strictly verifies a 64-byte Ed25519 signature over `message` using
/// `VerifyingKey::verify_strict` (enforcing canonical `S < L`, canonical
/// `y < p` encodings on both `A` and `R`, cofactorless `[S]B == R + [k]A`,
/// and rejecting small-order keys / malleable encodings).
pub fn verify_ed25519_strict(
    message: &[u8],
    signature: &[u8; SIGNATURE_BYTES],
    public_key: &PublicKey,
) -> Result<(), VerifyError> {
    let r_bytes: [u8; PUBLIC_KEY_BYTES] = signature
        .get(..PUBLIC_KEY_BYTES)
        .and_then(|s| s.try_into().ok())
        .ok_or(VerifyError::SignatureVerificationFailed)?;
    if !is_canonical_ed25519_y(&r_bytes) {
        return Err(VerifyError::SignatureVerificationFailed);
    }
    let vk = VerifyingKey::from_bytes(public_key.as_bytes())
        .map_err(|_| VerifyError::InvalidKey("invalid Ed25519 public key".to_owned()))?;
    if vk.is_weak() {
        return Err(VerifyError::InvalidKey(
            "small-order / weak Ed25519 public key is rejected".to_owned(),
        ));
    }
    let sig = Signature::from_bytes(signature);
    vk.verify_strict(message, &sig)
        .map_err(|_| VerifyError::SignatureVerificationFailed)
}

/// Strictly decodes a 64-byte Ed25519 signature from canonical padded standard
/// Base64 (RFC 4648 section 4): 88 ASCII characters (`[A-Za-z0-9+/]{86}==`),
/// zero whitespace, no base64url alphabet (`-`/`_`), and zero non-canonical
/// trailing pad bits.
pub fn decode_signature_base64_strict(input: &str) -> Result<[u8; SIGNATURE_BYTES], VerifyError> {
    let bytes = input.as_bytes();
    if bytes.len() != 88 {
        return Err(VerifyError::InvalidSignatureEnvelope(format!(
            "Ed25519 signature must be 88 canonical padded standard Base64 chars, found {}",
            bytes.len()
        )));
    }
    let body = bytes
        .get(..86)
        .ok_or_else(|| VerifyError::InvalidSignatureEnvelope("truncated signature base64".to_owned()))?;
    let pad = bytes
        .get(86..88)
        .ok_or_else(|| VerifyError::InvalidSignatureEnvelope("truncated signature base64".to_owned()))?;
    if pad != b"==" {
        return Err(VerifyError::InvalidSignatureEnvelope(
            "Ed25519 signature Base64 must end with canonical `==` padding".to_owned(),
        ));
    }
    if !body
        .iter()
        .all(|b| matches!(b, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/'))
    {
        return Err(VerifyError::InvalidSignatureEnvelope(
            "Ed25519 signature must use strict standard Base64 alphabet [A-Za-z0-9+/] without whitespace".to_owned(),
        ));
    }
    let decoded = BASE64_STD.decode(input).map_err(|error| {
        VerifyError::InvalidSignatureEnvelope(format!("invalid canonical Base64 signature: {error}"))
    })?;
    let arr: [u8; SIGNATURE_BYTES] = decoded.try_into().map_err(|_| {
        VerifyError::InvalidSignatureEnvelope(
            "Ed25519 signature must decode to 64 bytes".to_owned(),
        )
    })?;
    if BASE64_STD.encode(arr) != input {
        return Err(VerifyError::InvalidSignatureEnvelope(
            "Ed25519 signature Base64 contains non-canonical padding bits".to_owned(),
        ));
    }
    Ok(arr)
}

/// An Ed25519 signing keypair for generating keys and signing bundles.
/// `SigningKey` implements `ZeroizeOnDrop` via `ed25519-dalek`'s `zeroize` feature.
pub struct SigningKeyPair {
    signing: SigningKey,
    public: PublicKey,
}

impl SigningKeyPair {
    /// Generates a fresh Ed25519 signing keypair using the OS CSPRNG (`getrandom`).
    #[cfg(feature = "sign")]
    pub fn generate() -> Result<Self, VerifyError> {
        let mut seed = [0u8; PRIVATE_SEED_BYTES];
        getrandom::getrandom(&mut seed)
            .map_err(|error| VerifyError::Io(format!("CSPRNG failed: {error}")))?;
        Self::from_seed(seed)
    }

    /// Constructs a keypair deterministically from a 32-byte private seed.
    pub fn from_seed(seed: [u8; PRIVATE_SEED_BYTES]) -> Result<Self, VerifyError> {
        let signing = SigningKey::from_bytes(&seed);
        let pub_bytes = signing.verifying_key().to_bytes();
        let public = PublicKey::from_bytes(&pub_bytes)?;
        Ok(Self { signing, public })
    }

    /// Decodes an RFC 8410 PKCS#8 DER private key (v1 48-byte or v2 83/85-byte).
    pub fn from_pkcs8_der(der: &[u8]) -> Result<Self, VerifyError> {
        if der.len() == 48 && der.get(..16) == Some(&PKCS8_V1_PREFIX[..]) {
            let seed_slice = der
                .get(16..48)
                .ok_or_else(|| VerifyError::InvalidKey("truncated PKCS#8 v1 seed".to_owned()))?;
            let seed: [u8; PRIVATE_SEED_BYTES] = seed_slice
                .try_into()
                .map_err(|_| VerifyError::InvalidKey("invalid PKCS#8 v1 seed length".to_owned()))?;
            return Self::from_seed(seed);
        }
        if der.len() == 83
            && der.get(..16) == Some(&PKCS8_V2_PREFIX[..])
            && der.get(48..51) == Some(&[0x81, 0x21, 0x00])
        {
            let seed_slice = der
                .get(16..48)
                .ok_or_else(|| VerifyError::InvalidKey("truncated PKCS#8 v2 seed".to_owned()))?;
            let seed: [u8; PRIVATE_SEED_BYTES] = seed_slice
                .try_into()
                .map_err(|_| VerifyError::InvalidKey("invalid PKCS#8 v2 seed length".to_owned()))?;
            let pair = Self::from_seed(seed)?;
            if der.get(51..83) != Some(&pair.public.bytes[..]) {
                return Err(VerifyError::InvalidKey(
                    "PKCS#8 v2 embedded public key does not match private seed".to_owned(),
                ));
            }
            return Ok(pair);
        }
        if der.len() == 85
            && der.get(..16) == Some(&PKCS8_V2_EXPLICIT_PREFIX[..])
            && der.get(48..53) == Some(&[0xa1, 0x23, 0x03, 0x21, 0x00])
        {
            let seed_slice = der
                .get(16..48)
                .ok_or_else(|| VerifyError::InvalidKey("truncated PKCS#8 v2 seed".to_owned()))?;
            let seed: [u8; PRIVATE_SEED_BYTES] = seed_slice
                .try_into()
                .map_err(|_| VerifyError::InvalidKey("invalid PKCS#8 v2 seed length".to_owned()))?;
            let pair = Self::from_seed(seed)?;
            if der.get(53..85) != Some(&pair.public.bytes[..]) {
                return Err(VerifyError::InvalidKey(
                    "PKCS#8 v2 embedded public key does not match private seed".to_owned(),
                ));
            }
            return Ok(pair);
        }
        Err(VerifyError::InvalidKey(format!(
            "unsupported PKCS#8 Ed25519 DER structure ({} bytes)",
            der.len()
        )))
    }

    /// Parses a private key from PEM `-----BEGIN PRIVATE KEY-----` or base64-encoded
    /// PKCS#8 DER (compatible with `NUXIE_EXPERIENCE_SIGNING_KEY` / WebCrypto export).
    pub fn from_pkcs8_pem_or_base64(input: &str) -> Result<Self, VerifyError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(VerifyError::InvalidKey("private key input is empty".to_owned()));
        }
        if trimmed.starts_with("-----BEGIN PRIVATE KEY-----") {
            let der = decode_pem_block(trimmed, "PRIVATE KEY")?;
            return Self::from_pkcs8_der(&der);
        }
        let der = decode_base64_flexible(trimmed)?;
        Self::from_pkcs8_der(&der)
    }

    /// Returns the validated public key for this keypair.
    pub fn public_key(&self) -> PublicKey {
        self.public
    }

    /// Returns the default `keyId` fingerprint for this keypair.
    pub fn default_key_id(&self) -> String {
        self.public.default_key_id()
    }

    /// Encodes this private key as 48-byte RFC 8410 PKCS#8 v1 DER.
    pub fn to_pkcs8_der(&self) -> [u8; 48] {
        let mut out = [0u8; 48];
        if let Some(prefix) = out.get_mut(..16) {
            prefix.copy_from_slice(&PKCS8_V1_PREFIX);
        }
        if let Some(body) = out.get_mut(16..48) {
            body.copy_from_slice(self.signing.as_bytes());
        }
        out
    }

    /// Encodes this private key as standard base64 PKCS#8 v1 DER (for env vars).
    pub fn to_pkcs8_base64(&self) -> String {
        BASE64_STD.encode(self.to_pkcs8_der())
    }

    /// Encodes this private key as RFC 7468 PEM `PRIVATE KEY`.
    pub fn to_pkcs8_pem(&self) -> String {
        encode_pem_block("PRIVATE KEY", &self.to_pkcs8_der())
    }

    /// Signs a raw message directly with Ed25519.
    pub fn sign_raw(&self, message: &[u8]) -> [u8; SIGNATURE_BYTES] {
        self.signing.sign(message).to_bytes()
    }

    /// Signs raw `manifest.json` bytes with the `DOMAIN_TAG` domain separator.
    pub fn sign_manifest(&self, manifest_bytes: &[u8]) -> [u8; SIGNATURE_BYTES] {
        let input = build_signing_input(manifest_bytes);
        self.sign_raw(&input)
    }
}

/// Decodes a standard base64 or base64url (unpadded) string, stripping ASCII whitespace.
pub(crate) fn decode_base64_flexible(input: &str) -> Result<Vec<u8>, VerifyError> {
    let cleaned: String = input.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if cleaned.is_empty() {
        return Err(VerifyError::InvalidKey("empty base64 payload".to_owned()));
    }
    if cleaned.contains('-') || cleaned.contains('_') {
        BASE64_URL
            .decode(cleaned.trim_end_matches('='))
            .map_err(|error| VerifyError::InvalidKey(format!("invalid base64url: {error}")))
    } else {
        BASE64_STD
            .decode(&cleaned)
            .or_else(|_| {
                let mut padded = cleaned.clone();
                while padded.len() % 4 != 0 {
                    padded.push('=');
                }
                BASE64_STD.decode(&padded)
            })
            .map_err(|error| VerifyError::InvalidKey(format!("invalid base64: {error}")))
    }
}

fn decode_pem_block(pem: &str, label: &str) -> Result<Vec<u8>, VerifyError> {
    let header = format!("-----BEGIN {label}-----");
    let footer = format!("-----END {label}-----");
    let mut lines = pem.lines().map(str::trim).filter(|line| !line.is_empty());
    if lines.next() != Some(header.as_str()) {
        return Err(VerifyError::InvalidKey(format!("expected PEM header `{header}`")));
    }
    let mut body = String::new();
    let mut saw_footer = false;
    for line in lines {
        if line == footer {
            saw_footer = true;
            break;
        }
        body.push_str(line);
    }
    if !saw_footer {
        return Err(VerifyError::InvalidKey(format!("missing PEM footer `{footer}`")));
    }
    BASE64_STD
        .decode(&body)
        .map_err(|error| VerifyError::InvalidKey(format!("invalid PEM base64: {error}")))
}

fn encode_pem_block(label: &str, der: &[u8]) -> String {
    let b64 = BASE64_STD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    let bytes = b64.as_bytes();
    let mut offset = 0usize;
    while offset < bytes.len() {
        let end = offset.saturating_add(64).min(bytes.len());
        if let Some(chunk) = b64.get(offset..end) {
            out.push_str(chunk);
            out.push('\n');
        }
        offset = end;
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

pub(crate) fn decode_hex(hex: &str) -> Result<Vec<u8>, VerifyError> {
    if hex.len() % 2 != 0 {
        return Err(VerifyError::InvalidKey("odd hex length".to_owned()));
    }
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(&hi) = bytes.get(i) else {
            break;
        };
        let Some(&lo) = bytes.get(i.saturating_add(1)) else {
            break;
        };
        let hi_val = hex_nibble(hi)?;
        let lo_val = hex_nibble(lo)?;
        out.push((hi_val << 4) | lo_val);
        i = i.saturating_add(2);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Result<u8, VerifyError> {
    match byte {
        b'0'..=b'9' => Ok(byte.saturating_sub(b'0')),
        b'a'..=b'f' => Ok(byte.saturating_sub(b'a').saturating_add(10)),
        b'A'..=b'F' => Ok(byte.saturating_sub(b'A').saturating_add(10)),
        _ => Err(VerifyError::InvalidKey("invalid hex character".to_owned())),
    }
}

pub(crate) fn is_lowercase_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}
