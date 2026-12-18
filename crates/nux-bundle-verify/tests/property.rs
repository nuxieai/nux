//! Deterministic property and adversarial mutation tests for `nux-bundle-verify`.
//!
//! Uses a fixed-seed PRNG so every failure is 100% reproducible without external
//! crate dependencies, covering:
//! - Strict RFC 8259 JSON validation (`validate_strict_json`)
//! - Manifest parsing (`parse_manifest`, `parse_manifest_with_size_policy`)
//! - Detached Ed25519 signature envelopes (`SignatureEnvelope`, `verify_manifest_signature`)
//! - Hardened `.nux` ZIP archive round-trips and parser-differential mutations
//! - Strict RFC 3339 timestamp parsing (`parse_rfc3339_utc_secs`, `parse_rfc3339_timestamp_secs`)
//! - Ed25519 key parsing and encoding equivalence (`PublicKey`, `SigningKeyPair`)
#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use nux_bundle_verify::{
    ArchiveLimits, BUNDLE_MANIFEST_SCHEMA_V2, MAX_JSON_DEPTH, MAX_SAFE_JSON_INTEGER,
    MAX_SIGNATURES, ManifestSizePolicy, PinnedKey, PublicKey, SignatureEnvelope,
    SigningKeyPair, VerifyError, VerifyPolicy, parse_manifest, parse_manifest_with_size_policy,
    parse_rfc3339_timestamp_secs, parse_rfc3339_utc_secs, read_archive, read_archive_with_limits,
    sha256_hex, validate_relative_path, validate_strict_json, verify_manifest_signature,
    verify_signed_manifest, write_archive,
};

/// Deterministic SplitMix64 PRNG so every property test run is repeatable.
struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        (self.next_u64() as usize) % bound
    }

    fn next_bool(&mut self) -> bool {
        (self.next_u64() & 1) != 0
    }

    fn fill_bytes(&mut self, len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push((self.next_u64() & 0xff) as u8);
        }
        out
    }

    fn fill_array<const N: usize>(&mut self) -> [u8; N] {
        let mut out = [0u8; N];
        for slot in &mut out {
            *slot = (self.next_u64() & 0xff) as u8;
        }
        out
    }

    fn ascii_token(&mut self, alphabet: &[u8], min_len: usize, max_len: usize) -> String {
        let span = max_len.saturating_sub(min_len).saturating_add(1);
        let len = min_len + self.next_usize(span);
        let mut out = String::with_capacity(len);
        for _ in 0..len {
            let idx = self.next_usize(alphabet.len());
            out.push(alphabet[idx] as char);
        }
        out
    }
}

fn valid_v2_manifest(bundle_id: &str, version: u64, plan_bytes: &[u8]) -> Vec<u8> {
    let plan_sha = sha256_hex(plan_bytes);
    format!(
        r#"{{"schema":"{BUNDLE_MANIFEST_SCHEMA_V2}","bundleId":"{bundle_id}","version":{version},"mode":"standalone","createdAt":"2026-12-17T00:00:00Z","expiresAt":"2027-01-16T00:00:00Z","minRuntime":{{"planFormat":30,"engineApi":1}},"program":{{"key":"plan.bin","sha256":"{plan_sha}","sizeBytes":{},"contentType":"application/octet-stream"}},"assets":[]}}"#,
        plan_bytes.len()
    )
    .into_bytes()
}

#[test]
fn strict_json_validator_never_panics_and_enforces_depth_duplicate_and_version_invariants() {
    let mut rng = Rng::new(0x51a7_0001_c0de_f00d);

    // 1. Arbitrary raw byte streams never panic, and whenever `validate_strict_json`
    //    accepts input, `serde_json` must also parse it as valid JSON.
    for _ in 0..2_000 {
        let len = rng.next_usize(192);
        let bytes = rng.fill_bytes(len);
        let check_ver = rng.next_bool();
        if validate_strict_json(&bytes, check_ver).is_ok() {
            assert!(
                serde_json::from_slice::<serde_json::Value>(&bytes).is_ok(),
                "strict JSON accepted bytes serde_json rejected: {bytes:?}"
            );
            assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
            assert!(!bytes.contains(&0x00));
        }
    }

    // 2. Grammar-adjacent JSON fuzzing (mixed tokens, escapes, braces, digits).
    let tokens: &[&[u8]] = &[
        b"{", b"}", b"[", b"]", b":", b",", b"\"", b"\\u0061", b"\\uD83D\\uDE00",
        b"\\uD800", b"\\n", b"true", b"false", b"null", b"0", b"-0", b"1", b"1e5",
        b"01", b"\"version\"", b"\"a\"", b"\"b\"", b" ", b"\t", b"\n", b"\x00",
        b"\xef\xbb\xbf",
    ];
    for _ in 0..2_000 {
        let count = 1 + rng.next_usize(32);
        let mut buf = Vec::new();
        for _ in 0..count {
            let tok = tokens[rng.next_usize(tokens.len())];
            buf.extend_from_slice(tok);
        }
        if validate_strict_json(&buf, true).is_ok() {
            assert!(
                serde_json::from_slice::<serde_json::Value>(&buf).is_ok(),
                "strict JSON accepted token soup serde_json rejected: {:?}",
                String::from_utf8_lossy(&buf)
            );
        }
    }

    // 3. Strict nesting depth boundary: MAX_JSON_DEPTH succeeds, MAX_JSON_DEPTH + 1 fails.
    let ok_arrays = format!("{}{}", "[".repeat(MAX_JSON_DEPTH), "]".repeat(MAX_JSON_DEPTH));
    assert!(validate_strict_json(ok_arrays.as_bytes(), false).is_ok());
    let deep_arrays = format!(
        "{}{}",
        "[".repeat(MAX_JSON_DEPTH + 1),
        "]".repeat(MAX_JSON_DEPTH + 1)
    );
    assert!(validate_strict_json(deep_arrays.as_bytes(), false).is_err());

    // 4. Unicode-escaped duplicate keys are rejected across randomized ASCII letters.
    for byte in b'a'..=b'z' {
        let payload = format!(r#"{{"{}":1,"\u{:04x}":2}}"#, byte as char, byte);
        assert!(
            validate_strict_json(payload.as_bytes(), false).is_err(),
            "expected escaped duplicate key rejection for `{payload}`"
        );
    }

    // 5. Top-level `version` token grammar: strictly ^[1-9][0-9]*$ within 1..=2^53-1.
    let valid_versions = [
        "1".to_owned(),
        "42".to_owned(),
        MAX_SAFE_JSON_INTEGER.to_string(),
    ];
    for v in &valid_versions {
        let payload = format!(r#"{{"version":{v}}}"#);
        assert!(validate_strict_json(payload.as_bytes(), true).is_ok(), "{payload}");
    }
    let invalid_versions = [
        "0".to_owned(),
        "-1".to_owned(),
        "01".to_owned(),
        "1.0".to_owned(),
        "1e2".to_owned(),
        "\"1\"".to_owned(),
        "null".to_owned(),
        (MAX_SAFE_JSON_INTEGER + 1).to_string(),
    ];
    for v in &invalid_versions {
        let payload = format!(r#"{{"version":{v}}}"#);
        assert!(
            validate_strict_json(payload.as_bytes(), true).is_err(),
            "expected version rejection for `{payload}`"
        );
    }
}

#[test]
fn archive_roundtrip_is_deterministic_and_mutated_archives_fail_closed() {
    let mut rng = Rng::new(0x51a7_0002_a4c1_7e00);
    let path_alpha = b"abcdefghijklmnopqrstuvwxyz0123456789-_";

    // 1. Randomized valid archive round-trips + order independence.
    for case in 0..80 {
        let entry_count = 1 + rng.next_usize(12);
        let mut expected: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for idx in 0..entry_count {
            let depth = rng.next_usize(3);
            let mut parts = Vec::with_capacity(depth + 1);
            for _ in 0..depth {
                parts.push(rng.ascii_token(path_alpha, 1, 8));
            }
            let ext = match rng.next_usize(5) {
                0 => ".bin",
                1 => ".json",
                2 => ".png",
                3 => ".wgsl",
                _ => ".txt",
            };
            parts.push(format!("f{idx}_{}{ext}", rng.ascii_token(path_alpha, 1, 6)));
            let rel = parts.join("/");
            let content = match rng.next_usize(4) {
                0 => Vec::new(),
                1 => vec![b'A'; 1 + rng.next_usize(4_096)],
                2 => {
                    let len = 1 + rng.next_usize(2_048);
                    rng.fill_bytes(len)
                }
                _ => format!("case={case};idx={idx};payload={}", rng.next_u64()).into_bytes(),
            };
            expected.insert(rel, content);
        }

        let forward_refs: Vec<(&str, &[u8])> = expected
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect();
        let mut reversed_refs = forward_refs.clone();
        reversed_refs.reverse();

        let bytes_fwd = write_archive(&forward_refs).unwrap();
        let bytes_rev = write_archive(&reversed_refs).unwrap();
        assert_eq!(
            bytes_fwd, bytes_rev,
            "write_archive must be byte-deterministic regardless of input order"
        );

        let decoded = read_archive(&bytes_fwd).unwrap();
        assert_eq!(decoded, expected);
    }

    // 2. Adversarial random byte streams and truncated / bit-flipped archives never panic
    //    and fail closed on corruption.
    let base_entries = [
        ("manifest.json", b"{\"schema\":\"nux.bundle.v2\"}".as_slice()),
        ("plan.bin", b"PRMP\x1e\x00standalone-plan-payload".as_slice()),
        ("sha256/abcdef01", b"compiled-shader-bytes-0123456789".as_slice()),
    ];
    let valid_zip = write_archive(&base_entries).unwrap();
    assert_eq!(read_archive(&valid_zip).unwrap().len(), 3);

    // Every strict prefix truncation must fail cleanly.
    for cut in 0..valid_zip.len() {
        assert!(
            read_archive(&valid_zip[..cut]).is_err(),
            "truncated archive at {cut}/{} must fail closed",
            valid_zip.len()
        );
    }

    // Appending even 1 trailing byte past EOCD must fail closed.
    let mut with_trailer = valid_zip.clone();
    with_trailer.push(0x00);
    assert!(read_archive(&with_trailer).is_err());

    // Random single-byte and multi-byte mutations against a valid archive must fail closed
    // (or, in the negligible chance a non-verified header field was preserved identically,
    // never panic and never silently return corrupted payload bytes).
    for _ in 0..1_000 {
        let mut mutated = valid_zip.clone();
        let flips = 1 + rng.next_usize(4);
        for _ in 0..flips {
            let pos = rng.next_usize(mutated.len());
            let mask = 1u8 << (rng.next_usize(8) as u8);
            mutated[pos] ^= mask;
        }
        if let Ok(decoded) = read_archive(&mutated) {
            // If a mutation ever passed (e.g. DOS timestamp bits if unchecked), payload bytes
            // must still match CRC-checked original payloads verbatim.
            for (k, v) in &base_entries {
                assert_eq!(decoded.get(*k).map(Vec::as_slice), Some(*v));
            }
        }
    }

    // Structurally invalid random byte blobs never panic and fail closed.
    let tight_limits = ArchiveLimits {
        max_entries: 16,
        max_entry_bytes: 64 * 1024,
        max_total_bytes: 128 * 1024,
        max_compression_ratio: 20,
    };
    for _ in 0..1_500 {
        let len = rng.next_usize(512);
        let mut blob = rng.fill_bytes(len);
        // Ensure no accidental ZIP EOCD signature (`PK\x05\x06`) appears in random bytes.
        for window_start in 0..blob.len().saturating_sub(3) {
            if blob[window_start..window_start + 4] == [0x50, 0x4b, 0x05, 0x06] {
                blob[window_start] ^= 0xff;
            }
        }
        assert!(
            read_archive_with_limits(&blob, tight_limits).is_err(),
            "malformed random archive blob without EOCD must fail closed"
        );
    }

    // Unsafe paths are always rejected by both `validate_relative_path` and `write_archive`.
    let bad_paths = [
        "",
        "/",
        "/etc/passwd",
        "../escape.bin",
        "a/../../escape.bin",
        "a/./b",
        "a//b",
        "a\\b.bin",
        "dir/",
        "file\0name",
        "..",
        ".",
    ];
    for bad in bad_paths {
        assert!(validate_relative_path(bad, "test").is_err(), "path `{bad}` must fail");
        assert!(write_archive(&[(bad, b"x")]).is_err(), "archive path `{bad}` must fail");
    }
}

#[test]
fn ed25519_key_and_signature_rotation_properties_hold_across_random_seeds() {
    let mut rng = Rng::new(0x51a7_0003_ed25_5190);
    let id_alpha = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_.-";

    for round in 0..120 {
        let seed1: [u8; 32] = rng.fill_array();
        let seed2: [u8; 32] = rng.fill_array();
        if seed1 == seed2 {
            continue;
        }
        let kp1 = SigningKeyPair::from_seed(seed1).unwrap();
        let kp2 = SigningKeyPair::from_seed(seed2).unwrap();

        // Key encoding equivalence across all 5 accepted public-key representations.
        let pk1 = kp1.public_key();
        let hex_pk: String = pk1.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(PublicKey::parse_str(&pk1.to_nuxpub_string()).unwrap(), pk1);
        assert_eq!(PublicKey::parse_str(&pk1.to_base64()).unwrap(), pk1);
        assert_eq!(PublicKey::parse_str(&pk1.to_spki_pem()).unwrap(), pk1);
        assert_eq!(
            PublicKey::parse_str(&BASE64_STD.encode(pk1.to_spki_der())).unwrap(),
            pk1
        );
        assert_eq!(PublicKey::parse_str(&hex_pk).unwrap(), pk1);

        // Build valid manifest + dual-key rotation envelope.
        let plan_len = 16 + rng.next_usize(256);
        let plan_bytes = rng.fill_bytes(plan_len);
        let manifest = valid_v2_manifest("com.acme.prop", (round as u64) + 1, &plan_bytes);
        let id1 = format!("k1-{}", rng.ascii_token(id_alpha, 1, 12));
        let id2 = format!("k2-{}", rng.ascii_token(id_alpha, 1, 12));

        let mut env = SignatureEnvelope::sign_manifest(
            &manifest,
            &kp1,
            Some(&id1),
            "2026-12-17T00:00:00Z",
        )
        .unwrap();

        // Colliding keyId append is always refused.
        assert!(
            env.append_signature(&manifest, &kp2, Some(&id1), "2026-12-17T00:01:00Z")
                .is_err()
        );

        // Distinct keyId append succeeds and both single-key pins verify independently.
        env.append_signature(&manifest, &kp2, Some(&id2), "2026-12-17T00:02:00Z")
            .unwrap();
        let sig_json = env.to_canonical_json();
        let reparsed = SignatureEnvelope::parse_json(sig_json.as_bytes()).unwrap();
        assert_eq!(reparsed, env);

        let v1 = verify_signed_manifest(
            &manifest,
            sig_json.as_bytes(),
            &[PinnedKey::with_id(&id1, kp1.public_key())],
            &VerifyPolicy {
                expected_bundle_id: Some("com.acme.prop".to_owned()),
                minimum_version: Some((round as u64) + 1),
                now_unix_secs: Some(1_797_500_000),
                ..VerifyPolicy::default()
            },
        )
        .unwrap();
        assert_eq!(v1.signature.key_id, id1);

        let v2 = verify_manifest_signature(
            &manifest,
            sig_json.as_bytes(),
            &[PinnedKey::with_id(&id2, kp2.public_key())],
        )
        .unwrap();
        assert_eq!(v2.key_id, id2);

        // Single-bit flip in manifest bytes fails before JSON parsing.
        let mut flipped_manifest = manifest.clone();
        let bit_idx = rng.next_usize(flipped_manifest.len());
        flipped_manifest[bit_idx] ^= 1u8 << (rng.next_usize(8) as u8);
        let err = verify_manifest_signature(
            &flipped_manifest,
            sig_json.as_bytes(),
            &[PinnedKey::any_id(kp1.public_key()), PinnedKey::any_id(kp2.public_key())],
        )
        .unwrap_err();
        assert!(matches!(err, VerifyError::ManifestDigestMismatch { .. }));

        // Wrong keyId pin with matching key material fails closed.
        let wrong_id = verify_manifest_signature(
            &manifest,
            sig_json.as_bytes(),
            &[PinnedKey::with_id(&id2, kp1.public_key())],
        );
        assert_eq!(wrong_id, Err(VerifyError::SignatureVerificationFailed));
    }

    // Envelope cap at MAX_SIGNATURES is strictly enforced.
    let manifest = valid_v2_manifest("com.acme.cap", 1, b"PRMP\x1e\x00cap");
    let kp0 = SigningKeyPair::from_seed([1u8; 32]).unwrap();
    let mut env =
        SignatureEnvelope::sign_manifest(&manifest, &kp0, Some("k0"), "2026-12-17T00:00:00Z")
            .unwrap();
    for i in 1..MAX_SIGNATURES {
        let kp = SigningKeyPair::from_seed([(i as u8) + 1; 32]).unwrap();
        env.append_signature(&manifest, &kp, Some(&format!("k{i}")), "2026-12-17T00:00:00Z")
            .unwrap();
    }
    let extra_kp = SigningKeyPair::from_seed([0x99; 32]).unwrap();
    assert!(matches!(
        env.append_signature(&manifest, &extra_kp, Some("k-overflow"), "2026-12-17T00:00:00Z"),
        Err(VerifyError::LimitExceeded { .. })
    ));

    // Random garbage strings into PublicKey::parse_str and SignatureEnvelope::parse_json never panic.
    for _ in 0..1_500 {
        let len = rng.next_usize(256);
        let bytes = rng.fill_bytes(len);
        let _ = SignatureEnvelope::parse_json(&bytes);
        if let Ok(s) = std::str::from_utf8(&bytes) {
            let _ = PublicKey::parse_str(s);
        }
    }
}

#[test]
fn manifest_parser_mutations_and_rfc3339_properties_never_panic() {
    let mut rng = Rng::new(0x51a7_0004_71a3_57a9);

    // 1. Mutate valid standalone v2 manifests and feed random bytes into `parse_manifest`.
    let base = valid_v2_manifest("com.acme.mut", 7, b"PRMP\x1e\x00plan-data");
    assert!(parse_manifest(&base).is_ok());

    for cut in 0..base.len() {
        assert!(parse_manifest(&base[..cut]).is_err());
    }
    for _ in 0..1_000 {
        let mut mutated = base.clone();
        let edits = 1 + rng.next_usize(3);
        for _ in 0..edits {
            let idx = rng.next_usize(mutated.len());
            mutated[idx] = (rng.next_u64() & 0xff) as u8;
        }
        let _ = parse_manifest(&mutated);
        let _ = parse_manifest_with_size_policy(&mutated, ManifestSizePolicy::cloud_delivery());
    }
    for _ in 0..1_000 {
        let len = rng.next_usize(384);
        let bytes = rng.fill_bytes(len);
        let _ = parse_manifest(&bytes);
    }

    // 2. RFC 3339 calendar monotonicity, leap years, and timezone offset equivalence.
    let mut prev = i64::MIN;
    let dates = [
        "1970-01-01T00:00:00Z",
        "1970-01-01T00:00:01Z",
        "1999-12-31T23:59:59Z",
        "2000-02-28T23:59:59Z",
        "2000-02-29T00:00:00Z",
        "2000-03-01T00:00:00Z",
        "2024-02-29T12:34:56Z",
        "2026-12-17T00:00:00Z",
        "2099-12-31T23:59:59Z",
    ];
    for date in dates {
        let ts = parse_rfc3339_utc_secs(date).unwrap();
        assert!(ts > prev, "expected {date} ({ts}) > {prev}");
        assert_eq!(parse_rfc3339_timestamp_secs(date).unwrap(), ts);
        prev = ts;
    }

    // Non-leap century years reject Feb 29.
    for invalid in [
        "1900-02-29T00:00:00Z",
        "2100-02-29T00:00:00Z",
        "2026-02-29T00:00:00Z",
        "2026-04-31T00:00:00Z",
        "2026-12-17T24:00:00Z",
        "2026-12-17T00:60:00Z",
        "2026-12-17T00:00:60Z",
    ] {
        assert!(parse_rfc3339_utc_secs(invalid).is_none(), "expected rejection for {invalid}");
        assert!(
            parse_rfc3339_timestamp_secs(invalid).is_none(),
            "expected rejection for {invalid}"
        );
    }
    // Strict canonical UTC rejects fractional seconds, while general RFC 3339 accepts them.
    assert!(parse_rfc3339_utc_secs("2026-12-17T00:00:00.000Z").is_none());
    assert_eq!(
        parse_rfc3339_timestamp_secs("2026-12-17T00:00:00.000Z"),
        parse_rfc3339_utc_secs("2026-12-17T00:00:00Z")
    );

    // Randomized timezone offsets match UTC arithmetic directly.
    let utc_base = parse_rfc3339_utc_secs("2026-12-17T12:00:00Z").unwrap();
    for _ in 0..200 {
        let sign = if rng.next_bool() { '+' } else { '-' };
        let hh = rng.next_usize(12);
        let mm = rng.next_usize(60);
        let offset_secs = ((hh as i64) * 3600) + ((mm as i64) * 60);
        let signed_offset = if sign == '+' { offset_secs } else { -offset_secs };
        let stamp = format!("2026-12-17T12:00:00{sign}{hh:02}:{mm:02}");
        let parsed = parse_rfc3339_timestamp_secs(&stamp).unwrap();
        assert_eq!(parsed, utc_base - signed_offset, "offset mismatch for {stamp}");
        // Strict UTC parser refuses non-Z offsets.
        assert!(parse_rfc3339_utc_secs(&stamp).is_none());
    }

    // Random ASCII/UTF-8 strings into RFC 3339 parsers never panic.
    let ts_alpha = b"0123456789-T:Z+-.abc ";
    for _ in 0..1_500 {
        let s = rng.ascii_token(ts_alpha, 0, 32);
        let _ = parse_rfc3339_utc_secs(&s);
        let _ = parse_rfc3339_timestamp_secs(&s);
    }
}
