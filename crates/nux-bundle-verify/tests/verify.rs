//! Exhaustive cryptographic, policy, archive, and cross-language golden-vector
//! tests for `nux-bundle-verify`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use nux_bundle_verify::{
    ArchiveLimits, BUNDLE_MANIFEST_SCHEMA_V2, DOMAIN_TAG, LEGACY_PUBLICATION_SCHEMA_V1,
    MAX_CLOUD_MEDIA_BYTES, MAX_SAFE_JSON_INTEGER, MAX_STANDALONE_FILE_BYTES, ManifestSizePolicy,
    PinnedKey, PublicKey, SIGNATURE_SCHEMA, SignatureEnvelope, SigningKeyPair, VerifyError,
    VerifyPolicy, build_signing_input, decode_signature_base64_strict, default_key_id,
    parse_manifest, parse_manifest_with_size_policy, parse_rfc3339_timestamp_secs,
    parse_rfc3339_utc_secs, read_archive,
    read_archive_with_limits, sha256_hex, sign_archive_bundle, sign_directory_bundle,
    verify_and_extract_archive_bundle, verify_and_extract_unsigned_archive_bundle,
    verify_archive_bundle, verify_directory_bundle, verify_ed25519_strict,
    verify_manifest_signature, verify_shader_bytes, verify_signed_manifest, write_archive,
};

fn hex_to_bytes(hex: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(hex.len() / 2);
    let bytes = hex.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let s = std::str::from_utf8(&bytes[i..i + 2]).unwrap();
        out.push(u8::from_str_radix(s, 16).unwrap());
    }
    out
}

fn temp_dir(label: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let base = std::env::var_os("TEST_TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let dir = base.join(format!("nux-bv-{label}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Official RFC 8032 Section 7.1 test vectors 1, 2, and 3.
#[test]
fn rfc8032_official_vectors_verify_and_sign_identically() {
    let vectors: [(&str, &str, &str, &str); 3] = [
        (
            "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
            "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
            "",
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
        ),
        (
            "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
            "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
            "72",
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
        ),
        (
            "c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
            "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025",
            "af82",
            "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a",
        ),
    ];

    for (seed_hex, pub_hex, msg_hex, sig_hex) in vectors {
        let seed: [u8; 32] = hex_to_bytes(seed_hex).try_into().unwrap();
        let expected_pub: [u8; 32] = hex_to_bytes(pub_hex).try_into().unwrap();
        let msg = hex_to_bytes(msg_hex);
        let expected_sig: [u8; 64] = hex_to_bytes(sig_hex).try_into().unwrap();

        let kp = SigningKeyPair::from_seed(seed).unwrap();
        assert_eq!(kp.public_key().as_bytes(), &expected_pub);
        assert_eq!(kp.sign_raw(&msg), expected_sig);
        verify_ed25519_strict(&msg, &expected_sig, &kp.public_key()).unwrap();

        // Every single bit flip across all 64 signature bytes must fail.
        for idx in 0..64 {
            let mut mutated = expected_sig;
            mutated[idx] ^= 0x01;
            assert_eq!(
                verify_ed25519_strict(&msg, &mutated, &kp.public_key()),
                Err(VerifyError::SignatureVerificationFailed)
            );
        }
    }
}

/// Rejects small-order / weak Ed25519 public keys and malleable S >= L signatures.
#[test]
fn rejects_weak_public_keys_and_malleable_signatures() {
    // Known torsion / small-order Ed25519 points (order 1, 2, 4, 8).
    let weak_points: [[u8; 32]; 4] = [
        // Identity (0, 1)
        [
            1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ],
        // Order-2 point (0, -1)
        [
            0xec, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f,
        ],
        // Order-8 point
        [
            0xc7, 0x17, 0x6a, 0x70, 0x3d, 0x4d, 0xd8, 0x4f,
            0xba, 0x3c, 0x0b, 0x76, 0x0d, 0x10, 0x67, 0x0f,
            0x2a, 0x20, 0x53, 0xfa, 0x2c, 0x39, 0xcc, 0xc6,
            0x4e, 0xc7, 0xfd, 0x77, 0x92, 0xac, 0x03, 0x7a,
        ],
        // All-zero invalid / small-order point
        [0u8; 32],
    ];

    for point in weak_points {
        assert!(
            matches!(PublicKey::from_bytes(&point), Err(VerifyError::InvalidKey(_))),
            "expected weak key {point:?} to be rejected"
        );
    }

    // Malleable signature check: add Ed25519 subgroup order L to scalar S (last 32 bytes).
    let kp = SigningKeyPair::from_seed([0x42; 32]).unwrap();
    let msg = build_signing_input(b"{\"schema\":\"nux.bundle.v2\"}");
    let valid_sig = kp.sign_raw(&msg);
    verify_ed25519_strict(&msg, &valid_sig, &kp.public_key()).unwrap();

    // L = 2^252 + 27742317777372353535851937790883648493 (little-endian)
    const ORDER_L: [u8; 32] = [
        0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58,
        0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
    ];
    let mut malleable = valid_sig;
    let mut carry: u16 = 0;
    for i in 0..32 {
        let sum = u16::from(malleable[32 + i]) + u16::from(ORDER_L[i]) + carry;
        malleable[32 + i] = (sum & 0xff) as u8;
        carry = sum >> 8;
    }
    assert_eq!(
        verify_ed25519_strict(&msg, &malleable, &kp.public_key()),
        Err(VerifyError::SignatureVerificationFailed),
        "non-canonical S >= L signature must be rejected"
    );
}

/// PKCS#8 v1, PKCS#8 v2, PEM, raw base64, SPKI PEM, `nuxpub1:`, and hex round-trips.
#[test]
fn key_encoding_round_trips_and_validates_pkcs8_v2() {
    let kp = SigningKeyPair::from_seed([0x42; 32]).unwrap();
    let pkcs8_pem = kp.to_pkcs8_pem();
    let pkcs8_b64 = kp.to_pkcs8_base64();

    let from_pem = SigningKeyPair::from_pkcs8_pem_or_base64(&pkcs8_pem).unwrap();
    let from_b64 = SigningKeyPair::from_pkcs8_pem_or_base64(&pkcs8_b64).unwrap();
    assert_eq!(from_pem.public_key(), kp.public_key());
    assert_eq!(from_b64.public_key(), kp.public_key());

    // PKCS#8 v2 (83-byte DER with embedded public key).
    let mut v2 = Vec::with_capacity(83);
    v2.extend_from_slice(&[
        0x30, 0x51, 0x02, 0x01, 0x01, 0x30, 0x05, 0x06,
        0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
    ]);
    v2.extend_from_slice(&[0x42; 32]);
    v2.extend_from_slice(&[0x81, 0x21, 0x00]);
    v2.extend_from_slice(kp.public_key().as_bytes());
    assert_eq!(SigningKeyPair::from_pkcs8_der(&v2).unwrap().public_key(), kp.public_key());

    // Corrupted embedded public key in PKCS#8 v2 must be rejected.
    let mut bad_v2 = v2.clone();
    bad_v2[82] ^= 0xff;
    assert!(matches!(SigningKeyPair::from_pkcs8_der(&bad_v2), Err(VerifyError::InvalidKey(_))));

    // Public key formats: nuxpub1:, raw base64, SPKI PEM, SPKI base64, hex.
    let pk = kp.public_key();
    assert_eq!(PublicKey::parse_str(&pk.to_nuxpub_string()).unwrap(), pk);
    assert_eq!(PublicKey::parse_str(&pk.to_base64()).unwrap(), pk);
    assert_eq!(PublicKey::parse_str(&pk.to_spki_pem()).unwrap(), pk);
    assert_eq!(PublicKey::parse_str(&BASE64_STD.encode(pk.to_spki_der())).unwrap(), pk);
    let hex_pk: String = pk.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(PublicKey::parse_str(&hex_pk).unwrap(), pk);
    assert_eq!(pk.default_key_id(), default_key_id(pk.as_bytes()));
    assert!(pk.default_key_id().starts_with("nuxk1_"));
    assert_eq!(pk.default_key_id().len(), 22);
}

#[cfg(feature = "sign")]
#[test]
fn generate_produces_valid_distinct_keypairs() {
    let a = SigningKeyPair::generate().unwrap();
    let b = SigningKeyPair::generate().unwrap();
    assert_ne!(a.public_key(), b.public_key());
}

/// Pre-parse Ed25519 verification, domain separation, and dual-key rotation.
#[test]
fn manifest_signature_enforces_domain_separation_pre_parse_and_rotation() {
    let key_old = SigningKeyPair::from_seed([0x11; 32]).unwrap();
    let key_new = SigningKeyPair::from_seed([0x22; 32]).unwrap();
    let key_other = SigningKeyPair::from_seed([0x33; 32]).unwrap();

    // Deliberately invalid JSON to prove verification runs BEFORE JSON parsing.
    let garbage_manifest = b"NOT EVEN JSON { broken";
    let env = SignatureEnvelope::sign_manifest(
        garbage_manifest,
        &key_old,
        Some("prod-2026"),
        "2026-12-14T08:00:00Z",
    )
    .unwrap();
    let sig_json = env.to_canonical_json();

    // Wrong key fails with SignatureVerificationFailed BEFORE JSON parse.
    let err_wrong_key = verify_signed_manifest(
        garbage_manifest,
        sig_json.as_bytes(),
        &[PinnedKey::any_id(key_other.public_key())],
        &VerifyPolicy::default(),
    )
    .unwrap_err();
    assert_eq!(err_wrong_key, VerifyError::SignatureVerificationFailed);

    // Valid key passes signature verification and THEN fails JSON parsing.
    let err_parse = verify_signed_manifest(
        garbage_manifest,
        sig_json.as_bytes(),
        &[PinnedKey::with_id("prod-2026", key_old.public_key())],
        &VerifyPolicy::default(),
    )
    .unwrap_err();
    assert!(matches!(err_parse, VerifyError::InvalidManifest(_)));

    // Domain separation: raw Ed25519 signature without DOMAIN_TAG must fail.
    let raw_sig_b64 = BASE64_STD.encode(key_old.sign_raw(garbage_manifest));
    let forged_without_domain = format!(
        "{{\"schema\":\"{SIGNATURE_SCHEMA}\",\"manifestSha256\":\"{}\",\"signatures\":[{{\"algorithm\":\"ed25519\",\"keyId\":\"prod-2026\",\"signedAt\":\"2026-12-14T08:00:00Z\",\"signature\":\"{raw_sig_b64}\"}}]}}",
        sha256_hex(garbage_manifest)
    );
    assert_eq!(
        verify_manifest_signature(
            garbage_manifest,
            forged_without_domain.as_bytes(),
            &[PinnedKey::any_id(key_old.public_key())],
        ),
        Err(VerifyError::SignatureVerificationFailed)
    );

    // Dual-key rotation: append new key, verify old SDK, new SDK, and both-key SDK.
    let mut rotated = env;
    rotated
        .append_signature(garbage_manifest, &key_new, Some("prod-2027"), "2026-12-14T09:00:00Z")
        .unwrap();
    let rotated_json = rotated.to_canonical_json();
    let matched_old = verify_manifest_signature(
        garbage_manifest,
        rotated_json.as_bytes(),
        &[PinnedKey::with_id("prod-2026", key_old.public_key())],
    )
    .unwrap();
    assert_eq!(matched_old.key_id, "prod-2026");

    let matched_new = verify_manifest_signature(
        garbage_manifest,
        rotated_json.as_bytes(),
        &[PinnedKey::with_id("prod-2027", key_new.public_key())],
    )
    .unwrap();
    assert_eq!(matched_new.key_id, "prod-2027");

    // 1-byte whitespace mutation to manifest fails manifestSha256 check immediately.
    let mut mutated_manifest = garbage_manifest.to_vec();
    mutated_manifest.push(b' ');
    assert!(matches!(
        verify_manifest_signature(
            &mutated_manifest,
            rotated_json.as_bytes(),
            &[PinnedKey::any_id(key_old.public_key())],
        ),
        Err(VerifyError::ManifestDigestMismatch { .. })
    ));
}

/// Manifest v1 & v2 policy checks (`bundleId`, `version`, `expiresAt`, `minRuntime`, shaders).
#[test]
fn manifest_v1_v2_and_policy_enforcement() {
    let kp = SigningKeyPair::from_seed([0x55; 32]).unwrap();
    let plan = b"PRMP-plan-bytes";
    let shader = b"\x00RSTB-shader-bytes";
    let v2_manifest = format!(
        "{{\"assets\":[{{\"contentType\":\"application/octet-stream\",\"key\":\"sha256/{}\",\"kind\":\"shader\",\"path\":\"shaders/glow.wgsl\",\"sha256\":\"{}\",\"sizeBytes\":{}}}],\"bundleId\":\"com.acme.paywall\",\"expiresAt\":\"2026-12-20T00:00:00Z\",\"minRuntime\":{{\"engineApi\":4,\"planFormat\":29}},\"mode\":\"standalone\",\"program\":{{\"contentType\":\"application/octet-stream\",\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{}}},\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"version\":5}}",
        sha256_hex(shader),
        sha256_hex(shader),
        shader.len(),
        sha256_hex(plan),
        plan.len(),
    );
    let sig = SignatureEnvelope::sign_manifest(
        v2_manifest.as_bytes(),
        &kp,
        Some("acme-1"),
        "2026-12-14T08:00:00Z",
    )
    .unwrap()
    .to_canonical_json();
    let keys = [PinnedKey::with_id("acme-1", kp.public_key())];

    let ok_policy = VerifyPolicy {
        expected_bundle_id: Some("com.acme.paywall".to_owned()),
        expected_host: None,
        minimum_version: Some(5),
        now_unix_secs: parse_rfc3339_utc_secs("2026-12-19T23:59:59Z"),
        enforce_expiration: true,
        clock_skew_secs: 300,
        supported_plan_format: Some(29),
        supported_engine_api: Some(4),
        size_policy: None,
        allowed_capabilities: None,
        allowed_widgets: None,
    };
    let verified = verify_signed_manifest(v2_manifest.as_bytes(), sig.as_bytes(), &keys, &ok_policy).unwrap();
    assert_eq!(verified.manifest.assets.len(), 1);
    verify_shader_bytes(&verified.manifest.assets[0], shader).unwrap();

    // Wrong bundleId rejected.
    let mut wrong_id = ok_policy.clone();
    wrong_id.expected_bundle_id = Some("com.other.app".to_owned());
    assert!(matches!(
        verify_signed_manifest(v2_manifest.as_bytes(), sig.as_bytes(), &keys, &wrong_id),
        Err(VerifyError::PolicyRejected(_))
    ));

    // Rollback (version 5 < min 6) rejected.
    let mut rollback = ok_policy.clone();
    rollback.minimum_version = Some(6);
    assert!(matches!(
        verify_signed_manifest(v2_manifest.as_bytes(), sig.as_bytes(), &keys, &rollback),
        Err(VerifyError::PolicyRejected(_))
    ));

    // Within 5-min clock skew accepted, past skew rejected.
    let mut within_skew = ok_policy.clone();
    within_skew.now_unix_secs = parse_rfc3339_utc_secs("2026-12-20T00:04:59Z");
    verify_signed_manifest(v2_manifest.as_bytes(), sig.as_bytes(), &keys, &within_skew).unwrap();

    let mut expired = ok_policy.clone();
    expired.now_unix_secs = parse_rfc3339_utc_secs("2026-12-20T00:05:01Z");
    assert!(matches!(
        verify_signed_manifest(v2_manifest.as_bytes(), sig.as_bytes(), &keys, &expired),
        Err(VerifyError::PolicyRejected(_))
    ));

    // Shader with non-octet-stream contentType rejected at manifest parse.
    let bad_shader_manifest = v2_manifest.replace("application/octet-stream\",\"key\":\"sha256", "text/plain\",\"key\":\"sha256");
    assert!(matches!(
        parse_manifest(bad_shader_manifest.as_bytes()),
        Err(VerifyError::InvalidShaderAsset { .. })
    ));

    // v1 publication manifest parses cleanly without `views` and rejects legacy `views`.
    let v1_manifest = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"plan\":{{\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{}}},\"assets\":[]}}",
        sha256_hex(plan),
        plan.len(),
    );
    let parsed_v1 = parse_manifest(v1_manifest.as_bytes()).unwrap();
    assert_eq!(parsed_v1.schema, LEGACY_PUBLICATION_SCHEMA_V1);

    let v1_with_views = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"plan\":{{\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{}}},\"views\":{{\"key\":\"views.bin\",\"sha256\":\"{}\",\"sizeBytes\":{}}},\"assets\":[]}}",
        sha256_hex(plan),
        plan.len(),
        sha256_hex(plan),
        plan.len(),
    );
    assert!(matches!(
        parse_manifest(v1_with_views.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));

    let v2_with_views = v2_manifest.replace(
        "\"version\":5}",
        &format!(
            "\"version\":5,\"views\":{{\"key\":\"views.bin\",\"sha256\":\"{}\",\"sizeBytes\":{}}}}}",
            sha256_hex(plan),
            plan.len(),
        ),
    );
    assert!(matches!(
        parse_manifest(v2_with_views.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
}

/// Archive determinism, round-trip, Zip Slip, parser-differential, symlink, and zip-bomb defense.
#[test]
fn archive_round_trip_and_adversarial_rejections() {
    let a = write_archive(&[("b.txt", b"hello"), ("a/one.bin", &[1, 2, 3, 4])]).unwrap();
    let b = write_archive(&[("a/one.bin", &[1, 2, 3, 4]), ("b.txt", b"hello")]).unwrap();
    assert_eq!(a, b, "archive bytes must be deterministic regardless of entry order");

    let read = read_archive(&a).unwrap();
    assert_eq!(read.get("b.txt").unwrap(), b"hello");
    assert_eq!(read.get("a/one.bin").unwrap(), &[1, 2, 3, 4]);

    // Unsafe paths rejected on write.
    assert!(matches!(write_archive(&[("../evil", b"x")]), Err(VerifyError::InvalidArchive(_))));
    assert!(matches!(write_archive(&[("/abs", b"x")]), Err(VerifyError::InvalidArchive(_))));
    assert!(matches!(write_archive(&[("a\\b", b"x")]), Err(VerifyError::InvalidArchive(_))));
    assert!(matches!(write_archive(&[("dup", b"x"), ("dup", b"y")]), Err(VerifyError::InvalidArchive(_))));

    // Trailing garbage past EOCD rejected.
    let mut with_garbage = a.clone();
    with_garbage.push(0x00);
    assert!(matches!(read_archive(&with_garbage), Err(VerifyError::InvalidArchive(_))));

    // Parser-differential attack: mutate Local File Header filename without changing CD.
    let mut diff_attack = a.clone();
    let pos = diff_attack.windows(9).position(|w| w == b"a/one.bin").unwrap();
    diff_attack[pos] = b'z';
    assert!(matches!(read_archive(&diff_attack), Err(VerifyError::InvalidArchive(_))));

    // Symlink external file attribute in Central Directory rejected.
    let mut symlink_zip = a.clone();
    // Locate first Central Directory header (0x02014b50) and overwrite external attrs (offset +38..+42) with 0o120777 << 16.
    let cd_pos = symlink_zip.windows(4).position(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap();
    let symlink_attr: u32 = 0o120777 << 16;
    symlink_zip[cd_pos + 38..cd_pos + 42].copy_from_slice(&symlink_attr.to_le_bytes());
    assert!(matches!(read_archive(&symlink_zip), Err(VerifyError::InvalidArchive(_))));

    // Zip-bomb ratio guard: craft an adversarial DEFLATE entry (1 MiB zeros -> ~1 KiB, ratio ~1000x > 100x)
    // and verify `read_archive` rejects it even though `write_archive` refuses to emit one.
    let zeros = vec![0u8; 1024 * 1024];
    let bomb = build_raw_deflate_archive("zeros.bin", &zeros);
    assert!(matches!(read_archive(&bomb), Err(VerifyError::LimitExceeded { what: "archive compression ratio", .. })));

    // Custom entry limit enforcement.
    assert!(matches!(
        read_archive_with_limits(&a, ArchiveLimits { max_entries: 1, ..ArchiveLimits::default() }),
        Err(VerifyError::LimitExceeded { what: "archive entries", .. })
    ));
}

/// Full directory & archive bundle signing, verification, and tamper detection.
#[test]
fn directory_and_archive_bundle_sign_verify_and_tamper_detection() {
    let kp = SigningKeyPair::from_seed([0x42; 32]).unwrap();
    let dir = temp_dir("bundle");
    let plan = b"PRMP\x1c\x00hello-plan";
    let shader = b"\x00RSTB-shader-payload";
    let shader_sha = sha256_hex(shader);
    let manifest = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"plan\":{{\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{}}},\"assets\":[{{\"path\":\"shaders/fx.wgsl\",\"kind\":\"shader\",\"key\":\"sha256/{shader_sha}\",\"sha256\":\"{shader_sha}\",\"sizeBytes\":{},\"contentType\":\"application/octet-stream\"}}]}}\n",
        sha256_hex(plan),
        plan.len(),
        shader.len(),
    );

    fs::write(dir.join("plan.bin"), plan).unwrap();
    fs::create_dir_all(dir.join("sha256")).unwrap();
    fs::write(dir.join("sha256").join(&shader_sha), shader).unwrap();
    fs::write(dir.join("manifest.json"), manifest.as_bytes()).unwrap();

    let env = sign_directory_bundle(&dir, &kp, Some("prod-1"), "2026-12-14T08:00:00Z", false).unwrap();
    assert_eq!(env.signatures.len(), 1);
    let keys = [PinnedKey::with_id("prod-1", kp.public_key())];

    let verified_dir = verify_directory_bundle(&dir, &keys, &VerifyPolicy::default()).unwrap();
    assert_eq!(verified_dir.verified_files, 2);
    assert_eq!(verified_dir.signature.key_id, "prod-1");

    // Archive round-trip: unsigned archive -> sign_archive_bundle -> verify_archive_bundle.
    let asset_key = format!("sha256/{shader_sha}");
    let unsigned_archive = write_archive(&[
        ("manifest.json", manifest.as_bytes()),
        ("plan.bin", plan),
        (asset_key.as_str(), shader),
    ])
    .unwrap();
    let (signed_archive, _) = sign_archive_bundle(&unsigned_archive, &kp, Some("prod-1"), "2026-12-14T08:00:00Z", false).unwrap();
    let verified_archive = verify_archive_bundle(&signed_archive, &keys, &VerifyPolicy::default()).unwrap();
    assert_eq!(verified_archive.verified_files, 2);

    // Tampering with the shader blob on disk must fail integrity verification.
    let mut bad_shader = shader.to_vec();
    bad_shader[0] ^= 0xff;
    fs::write(dir.join("sha256").join(&shader_sha), &bad_shader).unwrap();
    assert!(matches!(
        verify_directory_bundle(&dir, &keys, &VerifyPolicy::default()),
        Err(VerifyError::FileIntegrityMismatch { .. })
    ));

    let _ = fs::remove_dir_all(&dir);
}

/// Cross-language golden vector oracle: deterministic seed `[0x42; 32]`,
/// canonical `nux.bundle.v2` manifest, and `nux.signature.v1` envelope computed
/// independently by Node.js OpenSSL `crypto.sign("Ed25519")` and pinned in
/// `tests/vectors/ed25519-bundle-v1.json` for Rust, TypeScript, Swift, and JNI.
#[test]
fn golden_cross_language_vector_matches_pinned_values() {
    let raw_vector = include_str!("vectors/ed25519-bundle-v1.json");
    let v: serde_json::Value = serde_json::from_str(raw_vector).unwrap();

    assert_eq!(DOMAIN_TAG, hex_to_bytes(v["domainTagHex"].as_str().unwrap()).as_slice());

    let seed: [u8; 32] = hex_to_bytes(v["seedHex"].as_str().unwrap()).try_into().unwrap();
    let kp = SigningKeyPair::from_seed(seed).unwrap();
    assert_eq!(kp.to_pkcs8_base64(), v["pkcs8DerBase64"].as_str().unwrap());
    assert_eq!(kp.public_key().to_base64(), v["publicKeyBase64"].as_str().unwrap());
    assert_eq!(kp.public_key().to_nuxpub_string(), v["publicKeyNuxpub"].as_str().unwrap());
    assert_eq!(BASE64_STD.encode(kp.public_key().to_spki_der()), v["spkiDerBase64"].as_str().unwrap());
    assert_eq!(kp.default_key_id(), v["defaultKeyId"].as_str().unwrap());

    let kp_from_pkcs8 = SigningKeyPair::from_pkcs8_pem_or_base64(v["pkcs8DerBase64"].as_str().unwrap()).unwrap();
    assert_eq!(kp_from_pkcs8.public_key(), kp.public_key());

    let manifest = v["manifestUtf8"].as_str().unwrap().as_bytes();
    assert_eq!(sha256_hex(manifest), v["manifestSha256"].as_str().unwrap());

    let sig = kp.sign_manifest(manifest);
    assert_eq!(BASE64_STD.encode(sig), v["signatureBase64"].as_str().unwrap());

    let env = SignatureEnvelope::sign_manifest(
        manifest,
        &kp,
        Some(v["keyId"].as_str().unwrap()),
        v["signedAt"].as_str().unwrap(),
    )
    .unwrap();
    let sig_json = env.to_canonical_json();
    assert_eq!(sig_json, v["signatureEnvelopeJson"].as_str().unwrap());

    let verified = verify_signed_manifest(
        manifest,
        sig_json.as_bytes(),
        &[PinnedKey::with_id("golden-1", PublicKey::parse_str(v["publicKeyNuxpub"].as_str().unwrap()).unwrap())],
        &VerifyPolicy {
            expected_bundle_id: Some("com.nuxie.golden".to_owned()),
            minimum_version: Some(1),
            ..VerifyPolicy::default()
        },
    )
    .unwrap();
    assert_eq!(verified.signature.key_id, "golden-1");
}

#[test]
fn write_archive_stores_highly_compressible_entries_so_read_archive_accepts_them() {
    let zeros = vec![0u8; 256 * 1024];
    let archive = write_archive(&[("plan.bin", zeros.as_slice())]).unwrap();
    let entries = read_archive(&archive).unwrap();
    assert_eq!(entries.get("plan.bin").map(Vec::as_slice), Some(zeros.as_slice()));
}

#[test]
fn read_archive_rejects_unindexed_bytes_and_overlapping_local_records() {
    let base = write_archive(&[("a.txt", b"hello"), ("b.txt", b"world")]).unwrap();
    // Prepend 4 unindexed garbage bytes and shift CD/EOCD offsets by 4.
    let mut shifted = Vec::with_capacity(base.len() + 4);
    shifted.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
    shifted.extend_from_slice(&base);
    // Patch EOCD cd_offset (last 6..last 2 bytes) and each CD local_offset (+4).
    let eocd_at = shifted.len() - 22;
    let cd_offset = u32::from_le_bytes(shifted[eocd_at + 16..eocd_at + 20].try_into().unwrap());
    let new_cd_offset = cd_offset + 4;
    shifted[eocd_at + 16..eocd_at + 20].copy_from_slice(&new_cd_offset.to_le_bytes());
    let mut cursor = new_cd_offset as usize;
    while cursor < eocd_at {
        let name_len = u16::from_le_bytes(shifted[cursor + 28..cursor + 30].try_into().unwrap()) as usize;
        let extra_len = u16::from_le_bytes(shifted[cursor + 30..cursor + 32].try_into().unwrap()) as usize;
        let comment_len = u16::from_le_bytes(shifted[cursor + 32..cursor + 34].try_into().unwrap()) as usize;
        let local_off = u32::from_le_bytes(shifted[cursor + 42..cursor + 46].try_into().unwrap());
        shifted[cursor + 42..cursor + 46].copy_from_slice(&(local_off + 4).to_le_bytes());
        cursor += 46 + name_len + extra_len + comment_len;
    }
    assert!(matches!(read_archive(&shifted), Err(VerifyError::InvalidArchive(_))));
}

#[test]
fn parse_manifest_rejects_malformed_min_runtime_fields() {
    let plan = b"plan";
    let bad = format!(
        "{{\"schema\":\"nux.bundle.v2\",\"minRuntime\":{{\"planFormat\":\"29\"}},\"program\":{{\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{},\"contentType\":\"application/octet-stream\"}},\"assets\":[]}}",
        sha256_hex(plan),
        plan.len()
    );
    assert!(matches!(parse_manifest(bad.as_bytes()), Err(VerifyError::InvalidManifest(_))));
}

#[test]
fn sign_manifest_rejects_overlong_timestamp_and_invalid_key_id() {
    let kp = SigningKeyPair::from_seed([0x22; 32]).unwrap();
    let manifest = b"{}";
    let long_ts = format!("2026-12-14T00:00:00.{}Z", "0".repeat(50));
    assert!(matches!(
        SignatureEnvelope::sign_manifest(manifest, &kp, Some("ok-1"), &long_ts),
        Err(VerifyError::InvalidSignatureEnvelope(_))
    ));
    assert!(matches!(
        SignatureEnvelope::sign_manifest(manifest, &kp, Some("release/2026"), "2026-12-14T00:00:00Z"),
        Err(VerifyError::InvalidSignatureEnvelope(_))
    ));
}

#[cfg(unix)]
#[test]
fn verify_directory_bundle_rejects_symlinked_parent_directory() {
    use std::os::unix::fs::symlink;
    let kp = SigningKeyPair::from_seed([0x33; 32]).unwrap();
    let plan = b"plan-data";
    let asset = b"asset-data";
    let asset_sha = sha256_hex(asset);
    let manifest = format!(
        "{{\"schema\":\"nux.bundle.v2\",\"program\":{{\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{},\"contentType\":\"application/octet-stream\"}},\"assets\":[{{\"path\":\"a.png\",\"kind\":\"picture\",\"key\":\"sha256/{asset_sha}\",\"sha256\":\"{asset_sha}\",\"sizeBytes\":{},\"contentType\":\"image/png\"}}]}}",
        sha256_hex(plan),
        plan.len(),
        asset.len(),
    );
    let unique = format!("nux-symlink-parent-{}", std::process::id());
    let root = std::env::temp_dir().join(&unique);
    let outside = std::env::temp_dir().join(format!("{unique}-outside"));
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&outside);
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join(&asset_sha), asset).unwrap();
    fs::write(root.join("plan.bin"), plan).unwrap();
    fs::write(root.join("manifest.json"), manifest.as_bytes()).unwrap();
    symlink(&outside, root.join("sha256")).unwrap();
    let sign_res = sign_directory_bundle(&root, &kp, Some("k1"), "2026-12-14T00:00:00Z", false);
    assert!(matches!(sign_res, Err(VerifyError::InvalidArchive(_))));
    assert!(
        !root.join("signature.json").exists(),
        "refused signing must not write signature.json"
    );

    // Even if a signature.json is written manually, verify_directory_bundle still rejects the symlinked parent.
    let manual_env =
        SignatureEnvelope::sign_manifest(manifest.as_bytes(), &kp, Some("k1"), "2026-12-14T00:00:00Z")
            .unwrap();
    fs::write(root.join("signature.json"), manual_env.to_canonical_json().as_bytes()).unwrap();
    let res = verify_directory_bundle(&root, &[PinnedKey::with_id("k1", kp.public_key())], &VerifyPolicy::default());
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&outside);
    assert!(matches!(res, Err(VerifyError::InvalidArchive(_))));
}

fn build_raw_deflate_archive(name: &str, raw: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(raw).unwrap();
    let compressed = encoder.finish().unwrap();
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(raw);
    let crc = hasher.finalize();
    let name_bytes = name.as_bytes();
    let mut out = Vec::new();
    // Local file header
    out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes()); // DEFLATE
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0x0021u16.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(name_bytes);
    out.extend_from_slice(&compressed);

    let cd_offset = out.len() as u32;
    // Central directory header
    out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    out.extend_from_slice(&0x0314u16.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes()); // DEFLATE
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0x0021u16.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(0o100644u32 << 16).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(name_bytes);

    let cd_size = (out.len() as u32) - cd_offset;
    // EOCD
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn rejects_non_canonical_public_key_y_ge_p_matching_ts_swift_kotlin() {
    let mut non_weak_accepted_by_dalek = 0usize;
    for k in 0u8..19 {
        for sign_bit in [0x00u8, 0x80u8] {
            let mut non_canonical = [0xffu8; 32];
            non_canonical[0] = 0xed + k;
            non_canonical[31] = 0x7f | sign_bit;
            if let Ok(vk) = ed25519_dalek::VerifyingKey::from_bytes(&non_canonical) {
                if !vk.is_weak() {
                    non_weak_accepted_by_dalek += 1;
                }
            }
            assert!(
                matches!(PublicKey::from_bytes(&non_canonical), Err(VerifyError::InvalidKey(_))),
                "must reject non-canonical y = p + {k} (sign=0x{sign_bit:02x})"
            );
        }
    }
    assert!(
        non_weak_accepted_by_dalek > 0,
        "test must exercise at least one non-weak point with y >= p that raw dalek accepts"
    );
}

#[test]
fn sign_rejects_partial_web_dom_manifest_coverage_for_directory_and_archive() {
    let kp = SigningKeyPair::from_seed([0x44; 32]).unwrap();
    let plan = b"PRMP\x1c\x00hello-plan";
    let listed_js = b"export const ok = true;\n";
    let extra_js = b"export const unbound = true;\n";
    let manifest = format!(
        "{{\"schema\":\"nux.bundle.v2\",\"program\":{{\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{},\"contentType\":\"application/octet-stream\"}},\"assets\":[],\"webDom\":{{\"files\":[{{\"key\":\"web-dom/bundle.mjs\",\"sha256\":\"{}\",\"sizeBytes\":{},\"contentType\":\"application/javascript\"}}]}}}}",
        sha256_hex(plan),
        plan.len(),
        sha256_hex(listed_js),
        listed_js.len(),
    );

    // 1. Directory with nonempty webDom.files missing `web-dom/extra.mjs` must be rejected.
    let dir = temp_dir("partial-web-dom");
    fs::write(dir.join("manifest.json"), manifest.as_bytes()).unwrap();
    fs::write(dir.join("plan.bin"), plan).unwrap();
    fs::create_dir_all(dir.join("web-dom")).unwrap();
    fs::write(dir.join("web-dom").join("bundle.mjs"), listed_js).unwrap();
    fs::write(dir.join("web-dom").join("extra.mjs"), extra_js).unwrap();
    assert!(matches!(
        sign_directory_bundle(&dir, &kp, Some("k1"), "2026-12-14T00:00:00Z", false),
        Err(VerifyError::InvalidManifest(msg)) if msg.contains("web-dom/extra.mjs")
    ));

    // Removing the unlisted file allows signing and full verification to succeed.
    fs::remove_file(dir.join("web-dom").join("extra.mjs")).unwrap();
    sign_directory_bundle(&dir, &kp, Some("k1"), "2026-12-14T00:00:00Z", false).unwrap();
    let verified = verify_directory_bundle(
        &dir,
        &[PinnedKey::with_id("k1", kp.public_key())],
        &VerifyPolicy::default(),
    )
    .unwrap();
    assert_eq!(verified.verified_files, 2);
    let _ = fs::remove_dir_all(&dir);

    // 2. Archive with nonempty webDom.files missing `web-dom/extra.mjs` must be rejected.
    let partial_archive = write_archive(&[
        ("manifest.json", manifest.as_bytes()),
        ("plan.bin", plan),
        ("web-dom/bundle.mjs", listed_js),
        ("web-dom/extra.mjs", extra_js),
    ])
    .unwrap();
    assert!(matches!(
        sign_archive_bundle(&partial_archive, &kp, Some("k1"), "2026-12-14T00:00:00Z", false),
        Err(VerifyError::InvalidManifest(msg)) if msg.contains("web-dom/extra.mjs")
    ));

    // Complete archive passes both signing and verification.
    let full_archive = write_archive(&[
        ("manifest.json", manifest.as_bytes()),
        ("plan.bin", plan),
        ("web-dom/bundle.mjs", listed_js),
    ])
    .unwrap();
    let (signed_archive, _) =
        sign_archive_bundle(&full_archive, &kp, Some("k1"), "2026-12-14T00:00:00Z", false).unwrap();
    let verified_archive = verify_archive_bundle(
        &signed_archive,
        &[PinnedKey::with_id("k1", kp.public_key())],
        &VerifyPolicy::default(),
    )
    .unwrap();
    assert_eq!(verified_archive.verified_files, 2);
}

#[test]
fn conformance_vectors_enforce_cofactorless_canonical_base64_timestamps_version_and_duplicates() {
    let raw = include_str!("vectors/conformance-v1.json");
    let v: serde_json::Value = serde_json::from_str(raw).unwrap();

    let pub_key = PublicKey::parse_str(v["publicKeyNuxpub"].as_str().unwrap()).unwrap();
    let manifest = v["manifestUtf8"].as_str().unwrap().as_bytes();
    let manifest_sha = v["manifestSha256"].as_str().unwrap();
    let signing_input = build_signing_input(manifest);

    // 1. Valid signature verifies; canonical base64 decodes strictly.
    let valid_b64 = v["validSignatureBase64"].as_str().unwrap();
    let valid_sig = decode_signature_base64_strict(valid_b64).unwrap();
    verify_ed25519_strict(&signing_input, &valid_sig, &pub_key).unwrap();

    // 2. All 8 small-order torsion points rejected as public keys.
    for hex in v["smallOrderPointsHex"].as_array().unwrap() {
        let bytes: [u8; 32] = hex_to_bytes(hex.as_str().unwrap()).try_into().unwrap();
        assert!(matches!(PublicKey::from_bytes(&bytes), Err(VerifyError::InvalidKey(_))));
    }

    // 3. Non-canonical y >= p rejected on both public key A and signature R.
    let noncanon_y: [u8; 32] = hex_to_bytes(v["nonCanonicalYGePHex"].as_str().unwrap()).try_into().unwrap();
    assert!(matches!(PublicKey::from_bytes(&noncanon_y), Err(VerifyError::InvalidKey(_))));
    let noncanon_r_sig = decode_signature_base64_strict(v["nonCanonicalRSignatureBase64"].as_str().unwrap()).unwrap();
    assert_eq!(
        verify_ed25519_strict(&signing_input, &noncanon_r_sig, &pub_key),
        Err(VerifyError::SignatureVerificationFailed)
    );

    // 4. Malleable S >= L rejected.
    let malleable_sig = decode_signature_base64_strict(v["malleableSGeLSignatureBase64"].as_str().unwrap()).unwrap();
    assert_eq!(
        verify_ed25519_strict(&signing_input, &malleable_sig, &pub_key),
        Err(VerifyError::SignatureVerificationFailed)
    );

    // 5. Cofactorless verification rejects cofactored-only mixed-order R+T and A+T signatures.
    let mixed_r_sig = decode_signature_base64_strict(
        v["cofactoredOnlyMixedOrderRSignatureBase64"].as_str().unwrap(),
    )
    .unwrap();
    assert_eq!(
        verify_ed25519_strict(&signing_input, &mixed_r_sig, &pub_key),
        Err(VerifyError::SignatureVerificationFailed)
    );
    let mixed_pub_bytes: [u8; 32] = hex_to_bytes(v["mixedOrderPublicKeyHex"].as_str().unwrap()).try_into().unwrap();
    let mixed_pub = PublicKey::from_bytes(&mixed_pub_bytes).unwrap();
    let mixed_pub_sig = decode_signature_base64_strict(
        v["cofactoredOnlyMixedOrderPublicKeySignatureBase64"].as_str().unwrap(),
    )
    .unwrap();
    assert_eq!(
        verify_ed25519_strict(&signing_input, &mixed_pub_sig, &mixed_pub),
        Err(VerifyError::SignatureVerificationFailed)
    );

    // 6. Non-canonical Base64 variants rejected at envelope parse time.
    for case in v["nonCanonicalBase64Signatures"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let bad_b64 = case["value"].as_str().unwrap();
        assert!(
            matches!(decode_signature_base64_strict(bad_b64), Err(VerifyError::InvalidSignatureEnvelope(_))),
            "expected strict Base64 rejection for `{name}`"
        );
        let env_json = serde_json::json!({
            "schema": SIGNATURE_SCHEMA,
            "manifestSha256": manifest_sha,
            "signatures": [{
                "algorithm": "ed25519",
                "keyId": "golden-1",
                "signedAt": "2026-12-14T00:00:00Z",
                "signature": bad_b64,
            }],
        })
        .to_string();
        assert!(
            matches!(SignatureEnvelope::parse_json(env_json.as_bytes()), Err(VerifyError::InvalidSignatureEnvelope(_))),
            "expected envelope rejection for `{name}`"
        );
    }

    // 7. Canonical 20-byte UTC timestamp grammar.
    for ok_ts in v["timestampCases"]["validCanonicalUtc"].as_array().unwrap() {
        assert_eq!(
            parse_rfc3339_utc_secs(ok_ts["value"].as_str().unwrap()),
            Some(ok_ts["expectedUnixSecs"].as_i64().unwrap())
        );
    }
    for bad_ts in v["timestampCases"]["rejectedNonCanonical"].as_array().unwrap() {
        let raw_ts = bad_ts.as_str().unwrap();
        assert_eq!(
            parse_rfc3339_utc_secs(raw_ts),
            None,
            "expected non-canonical timestamp `{raw_ts}` to be rejected"
        );
    }

    // 8. Expiration boundary: now == expiresAt + skew accepted; now == expiresAt + skew + 1 rejected.
    let kp = SigningKeyPair::from_seed([0x42; 32]).unwrap();
    let plan = b"plan-expiry";
    let exp_manifest = format!(
        "{{\"assets\":[],\"bundleId\":\"com.nuxie.exp\",\"expiresAt\":\"2026-12-20T00:00:00Z\",\"mode\":\"standalone\",\"program\":{{\"contentType\":\"application/octet-stream\",\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{}}},\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"version\":1}}",
        sha256_hex(plan),
        plan.len(),
    );
    let exp_sig = SignatureEnvelope::sign_manifest(
        exp_manifest.as_bytes(),
        &kp,
        Some("k1"),
        "2026-12-14T00:00:00Z",
    )
    .unwrap()
    .to_canonical_json();
    let exp_secs = parse_rfc3339_utc_secs("2026-12-20T00:00:00Z").unwrap();
    let pinned = [PinnedKey::with_id("k1", kp.public_key())];
    verify_signed_manifest(
        exp_manifest.as_bytes(),
        exp_sig.as_bytes(),
        &pinned,
        &VerifyPolicy {
            now_unix_secs: Some(exp_secs + 300),
            clock_skew_secs: 300,
            enforce_expiration: true,
            ..VerifyPolicy::default()
        },
    )
    .unwrap();
    assert!(matches!(
        verify_signed_manifest(
            exp_manifest.as_bytes(),
            exp_sig.as_bytes(),
            &pinned,
            &VerifyPolicy {
                now_unix_secs: Some(exp_secs + 301),
                clock_skew_secs: 300,
                enforce_expiration: true,
                ..VerifyPolicy::default()
            },
        ),
        Err(VerifyError::PolicyRejected(_))
    ));

    // 9. Raw JSON integer `version` grammar (1..=2^53-1; rejects 0, 1.0, 1e2, 2^53).
    for accepted in v["versionTokenCases"]["accepted"].as_array().unwrap() {
        let token = accepted.as_str().unwrap();
        let m = format!(
            "{{\"assets\":[],\"compiler\":{{\"version\":\"1.0.0\"}},\"mode\":\"standalone\",\"program\":{{\"contentType\":\"application/octet-stream\",\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{}}},\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"version\":{token}}}",
            sha256_hex(plan),
            plan.len(),
        );
        let parsed = parse_manifest(m.as_bytes()).unwrap();
        assert_eq!(parsed.version, Some(token.parse::<u64>().unwrap()));
        assert!(parsed.version.unwrap() <= MAX_SAFE_JSON_INTEGER);
    }
    for rejected in v["versionTokenCases"]["rejected"].as_array().unwrap() {
        let token = rejected.as_str().unwrap();
        let m = format!(
            "{{\"assets\":[],\"mode\":\"standalone\",\"program\":{{\"contentType\":\"application/octet-stream\",\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{}}},\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"version\":{token}}}",
            sha256_hex(plan),
            plan.len(),
        );
        assert!(
            matches!(parse_manifest(m.as_bytes()), Err(VerifyError::InvalidManifest(_))),
            "expected version token `{token}` to be rejected"
        );
    }

    // 10. Duplicate JSON keys (including Unicode-escaped keys) rejected in signature.json and manifest.json.
    let dup_sig_json = format!(
        "{{\"schema\":\"{SIGNATURE_SCHEMA}\",\"\\u0073chema\":\"{SIGNATURE_SCHEMA}\",\"manifestSha256\":\"{manifest_sha}\",\"signatures\":[{{\"algorithm\":\"ed25519\",\"keyId\":\"golden-1\",\"signedAt\":\"2026-12-14T00:00:00Z\",\"signature\":\"{valid_b64}\"}}]}}"
    );
    assert!(matches!(
        SignatureEnvelope::parse_json(dup_sig_json.as_bytes()),
        Err(VerifyError::InvalidSignatureEnvelope(_))
    ));
    let dup_manifest = format!(
        "{{\"assets\":[],\"bundleId\":\"com.a\",\"\\u0062undleId\":\"com.b\",\"program\":{{\"contentType\":\"application/octet-stream\",\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{}}},\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\"}}",
        sha256_hex(plan),
        plan.len(),
    );
    assert!(matches!(
        parse_manifest(dup_manifest.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));

    // 11. Colliding keyId refused during `append_signature`.
    let mut env = SignatureEnvelope::sign_manifest(manifest, &kp, Some("prod-2026"), "2026-12-14T00:00:00Z").unwrap();
    let kp2 = SigningKeyPair::from_seed([0x99; 32]).unwrap();
    assert!(matches!(
        env.append_signature(manifest, &kp2, Some("prod-2026"), "2026-12-14T01:00:00Z"),
        Err(VerifyError::InvalidSignatureEnvelope(_))
    ));
    env.append_signature(manifest, &kp2, Some("prod-2027"), "2026-12-14T01:00:00Z").unwrap();
    assert_eq!(env.signatures.len(), 2);
}

#[test]
fn manifest_size_policy_distinguishes_standalone_and_cloud_delivery_media_limits() {
    let plan = b"plan";
    let video_sha = "a".repeat(64);
    let big_media_bytes = MAX_STANDALONE_FILE_BYTES + 1; // > 32 MiB, <= 100 MiB

    // Cloud Delivery (v1 default) allows 100 MiB media blobs, rejects > 100 MiB, and keeps non-media <= 32 MiB.
    let v1_big_video = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"plan\":{{\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{}}},\"assets\":[{{\"path\":\"hero.mp4\",\"kind\":\"video\",\"key\":\"sha256/{video_sha}\",\"sha256\":\"{video_sha}\",\"sizeBytes\":{big_media_bytes},\"contentType\":\"video/mp4\"}}]}}",
        sha256_hex(plan),
        plan.len(),
    );
    assert!(parse_manifest(v1_big_video.as_bytes()).is_ok());

    let v1_over_100mb = v1_big_video.replace(
        &big_media_bytes.to_string(),
        &(MAX_CLOUD_MEDIA_BYTES + 1).to_string(),
    );
    assert!(matches!(
        parse_manifest(v1_over_100mb.as_bytes()),
        Err(VerifyError::LimitExceeded { what: "asset sizeBytes", .. })
    ));

    let v1_big_shader = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"plan\":{{\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{}}},\"assets\":[{{\"path\":\"fx.wgsl\",\"kind\":\"shader\",\"key\":\"sha256/{video_sha}\",\"sha256\":\"{video_sha}\",\"sizeBytes\":{big_media_bytes},\"contentType\":\"application/octet-stream\"}}]}}",
        sha256_hex(plan),
        plan.len(),
    );
    assert!(matches!(
        parse_manifest(v1_big_shader.as_bytes()),
        Err(VerifyError::LimitExceeded { what: "asset sizeBytes", .. })
    ));

    // Standalone (v2 default) caps every file at 32 MiB and total bundle size at 128 MiB.
    let v2_big_video = format!(
        "{{\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"mode\":\"standalone\",\"program\":{{\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{},\"contentType\":\"application/octet-stream\"}},\"assets\":[{{\"path\":\"hero.mp4\",\"kind\":\"video\",\"key\":\"sha256/{video_sha}\",\"sha256\":\"{video_sha}\",\"sizeBytes\":{big_media_bytes},\"contentType\":\"video/mp4\"}}]}}",
        sha256_hex(plan),
        plan.len(),
    );
    assert!(matches!(
        parse_manifest(v2_big_video.as_bytes()),
        Err(VerifyError::LimitExceeded { what: "asset sizeBytes", .. })
    ));
    // Explicit Cloud Delivery size policy override accepts > 32 MiB media even on v2.
    assert!(parse_manifest_with_size_policy(v2_big_video.as_bytes(), ManifestSizePolicy::cloud_delivery()).is_ok());

    // Five asset paths sharing ONE deduplicated 30 MiB storage key = 30 MiB <= 128 MiB (accepted).
    let thirty_mb: u64 = 30 * 1024 * 1024;
    let dedup_assets_json: Vec<String> = (0..5)
        .map(|i| {
            format!(
                "{{\"path\":\"a{i}.bin\",\"kind\":\"picture\",\"key\":\"sha256/{video_sha}\",\"sha256\":\"{video_sha}\",\"sizeBytes\":{thirty_mb},\"contentType\":\"image/png\"}}"
            )
        })
        .collect();
    let v2_dedup_ok = format!(
        "{{\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"mode\":\"standalone\",\"program\":{{\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{},\"contentType\":\"application/octet-stream\"}},\"assets\":[{}]}}",
        sha256_hex(plan),
        plan.len(),
        dedup_assets_json.join(","),
    );
    assert!(parse_manifest(v2_dedup_ok.as_bytes()).is_ok());

    // Conflicting declarations for the same storage key must be rejected.
    let other_sha = "b".repeat(64);
    let v2_conflicting_key = format!(
        "{{\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"mode\":\"standalone\",\"program\":{{\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{},\"contentType\":\"application/octet-stream\"}},\"assets\":[{{\"path\":\"a0.bin\",\"kind\":\"picture\",\"key\":\"sha256/{video_sha}\",\"sha256\":\"{video_sha}\",\"sizeBytes\":10,\"contentType\":\"image/png\"}},{{\"path\":\"a1.bin\",\"kind\":\"picture\",\"key\":\"sha256/{video_sha}\",\"sha256\":\"{other_sha}\",\"sizeBytes\":10,\"contentType\":\"image/png\"}}]}}",
        sha256_hex(plan),
        plan.len(),
    );
    assert!(matches!(
        parse_manifest(v2_conflicting_key.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));

    // Five DISTINCT 30 MiB storage keys = 150 MiB > 128 MiB standalone total cap (rejected).
    let distinct_assets_json: Vec<String> = (0..5)
        .map(|i| {
            let distinct_sha = format!("{i}{}", "c".repeat(63));
            format!(
                "{{\"path\":\"a{i}.bin\",\"kind\":\"picture\",\"key\":\"sha256/{distinct_sha}\",\"sha256\":\"{distinct_sha}\",\"sizeBytes\":{thirty_mb},\"contentType\":\"image/png\"}}"
            )
        })
        .collect();
    let v2_over_total = format!(
        "{{\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"mode\":\"standalone\",\"program\":{{\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{},\"contentType\":\"application/octet-stream\"}},\"assets\":[{}]}}",
        sha256_hex(plan),
        plan.len(),
        distinct_assets_json.join(","),
    );
    assert!(matches!(
        parse_manifest(v2_over_total.as_bytes()),
        Err(VerifyError::LimitExceeded { what: "manifest total declared sizeBytes", .. })
    ));

    // Directory verification bounds reads by `min(declared_size, policy_limit)` and rejects oversized disk files cleanly.
    let kp = SigningKeyPair::from_seed([0x77; 32]).unwrap();
    let dir = temp_dir("bounded-dir-read");
    let small_asset = b"tiny";
    let small_sha = sha256_hex(small_asset);
    let m_dir = format!(
        "{{\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"mode\":\"standalone\",\"program\":{{\"key\":\"plan.bin\",\"sha256\":\"{}\",\"sizeBytes\":{},\"contentType\":\"application/octet-stream\"}},\"assets\":[{{\"path\":\"a.png\",\"kind\":\"picture\",\"key\":\"sha256/{small_sha}\",\"sha256\":\"{small_sha}\",\"sizeBytes\":{},\"contentType\":\"image/png\"}}]}}",
        sha256_hex(plan),
        plan.len(),
        small_asset.len(),
    );
    fs::write(dir.join("plan.bin"), plan).unwrap();
    fs::create_dir_all(dir.join("sha256")).unwrap();
    fs::write(dir.join("sha256").join(&small_sha), small_asset).unwrap();
    fs::write(dir.join("manifest.json"), m_dir.as_bytes()).unwrap();
    sign_directory_bundle(&dir, &kp, Some("k1"), "2026-12-14T00:00:00Z", false).unwrap();
    // Overwrite on-disk asset with larger bytes than declared `sizeBytes` (4 bytes).
    fs::write(dir.join("sha256").join(&small_sha), vec![b'X'; 1024]).unwrap();
    assert!(matches!(
        verify_directory_bundle(&dir, &[PinnedKey::with_id("k1", kp.public_key())], &VerifyPolicy::default()),
        Err(VerifyError::FileIntegrityMismatch { .. })
    ));
    let _ = fs::remove_dir_all(&dir);

    // Archive verification also enforces declared `sizeBytes` before inflating entries
    // AND respects tighter caller `VerifyPolicy::size_policy`.
    let sig_for_dir = SignatureEnvelope::sign_manifest(
        m_dir.as_bytes(),
        &kp,
        Some("k1"),
        "2026-12-14T00:00:00Z",
    )
    .unwrap()
    .to_canonical_json();
    let oversized_archive = write_archive(&[
        ("manifest.json", m_dir.as_bytes()),
        ("signature.json", sig_for_dir.as_bytes()),
        ("plan.bin", plan),
        (&format!("sha256/{small_sha}"), &vec![b'X'; 1024]),
    ])
    .unwrap();
    assert!(matches!(
        verify_archive_bundle(
            &oversized_archive,
            &[PinnedKey::with_id("k1", kp.public_key())],
            &VerifyPolicy::default(),
        ),
        Err(VerifyError::FileIntegrityMismatch { .. })
    ));

    // Corrupted unreferenced archive entry (bad CRC-32) must still fail archive verification.
    let mut bad_extra_archive = write_archive(&[
        ("extra.txt", b"extra-payload"),
        ("manifest.json", m_dir.as_bytes()),
        ("plan.bin", plan),
        (&format!("sha256/{small_sha}"), small_asset),
        ("signature.json", sig_for_dir.as_bytes()),
    ])
    .unwrap();
    let payload_pos = bad_extra_archive
        .windows(13)
        .position(|w| w == b"extra-payload")
        .unwrap();
    bad_extra_archive[payload_pos] ^= 0xFF;
    assert!(matches!(
        verify_archive_bundle(
            &bad_extra_archive,
            &[PinnedKey::with_id("k1", kp.public_key())],
            &VerifyPolicy::default(),
        ),
        Err(VerifyError::InvalidArchive(_))
    ));

    // CLI timestamp helper accepts fractional seconds (floored) and numeric offsets,
    // while `parse_rfc3339_utc_secs` remains strict 20-byte canonical UTC.
    assert_eq!(parse_rfc3339_timestamp_secs("2026-12-14T00:00:00.999Z"), Some(1_797_206_400));
    assert_eq!(parse_rfc3339_timestamp_secs("2026-12-14T02:00:00+02:00"), Some(1_797_206_400));
    assert_eq!(parse_rfc3339_timestamp_secs("2026-12-13T16:00:00-08:00"), Some(1_797_206_400));
    assert_eq!(parse_rfc3339_timestamp_secs("2026-12-14T00:00:00.Z"), None);
    assert_eq!(parse_rfc3339_utc_secs("2026-12-14T00:00:00.000Z"), None);
}

#[test]
fn verify_and_extract_archive_returns_only_verified_manifest_files() {
    let kp = SigningKeyPair::from_seed([0x55; 32]).unwrap();
    let plan = b"PRMP-extract-plan";
    let img = b"fake-png-payload";
    let web_js = b"export default () => ({});";
    let plan_sha = sha256_hex(plan);
    let img_sha = sha256_hex(img);
    let web_sha = sha256_hex(web_js);

    let manifest = format!(
        "{{\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"bundleId\":\"com.acme.extract\",\"version\":3,\"mode\":\"standalone\",\"program\":{{\"key\":\"plan.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":{},\"contentType\":\"application/octet-stream\"}},\"assets\":[{{\"path\":\"hero.png\",\"kind\":\"image\",\"key\":\"sha256/{img_sha}\",\"sha256\":\"{img_sha}\",\"sizeBytes\":{},\"contentType\":\"image/png\"}}],\"webDom\":{{\"files\":[{{\"key\":\"web-dom/bundle.mjs\",\"sha256\":\"{web_sha}\",\"sizeBytes\":{},\"contentType\":\"text/javascript; charset=utf-8\"}}]}}}}",
        plan.len(),
        img.len(),
        web_js.len(),
    );

    let unsigned_archive = write_archive(&[
        ("extra.txt", b"unlisted"),
        ("manifest.json", manifest.as_bytes()),
        ("plan.bin", plan),
        (&format!("sha256/{img_sha}"), img),
        ("web-dom/bundle.mjs", web_js),
    ])
    .unwrap();

    let extracted_unsigned =
        verify_and_extract_unsigned_archive_bundle(&unsigned_archive, &VerifyPolicy::default())
            .unwrap();
    assert_eq!(extracted_unsigned.verified_files, 3);
    assert_eq!(extracted_unsigned.files.get("plan.bin").map(Vec::as_slice), Some(plan.as_slice()));
    assert_eq!(
        extracted_unsigned.files.get(&format!("sha256/{img_sha}")).map(Vec::as_slice),
        Some(img.as_slice())
    );
    assert_eq!(
        extracted_unsigned.files.get("web-dom/bundle.mjs").map(Vec::as_slice),
        Some(web_js.as_slice())
    );
    // Unreferenced entries are CRC-checked but never exposed in the verified file map.
    assert!(!extracted_unsigned.files.contains_key("extra.txt"));

    let (signed_archive, _) = sign_archive_bundle(
        &unsigned_archive,
        &kp,
        Some("acme-1"),
        "2026-12-14T00:00:00Z",
        false,
    )
    .unwrap();
    let policy = VerifyPolicy {
        expected_bundle_id: Some("com.acme.extract".to_owned()),
        minimum_version: Some(3),
        ..VerifyPolicy::default()
    };
    let extracted_signed = verify_and_extract_archive_bundle(
        &signed_archive,
        &[PinnedKey::with_id("acme-1", kp.public_key())],
        &policy,
    )
    .unwrap();
    assert_eq!(extracted_signed.signature.key_id, "acme-1");
    assert_eq!(extracted_signed.verified_files, 3);
    assert_eq!(extracted_signed.files.get("plan.bin").map(Vec::as_slice), Some(plan.as_slice()));
    assert!(extracted_signed.files.contains_key("signature.json"));
    assert!(!extracted_signed.files.contains_key("extra.txt"));
}

#[test]
fn parses_and_verifies_identity_bound_cloud_delivery_v1_manifests() {
    let kp = SigningKeyPair::from_seed([0x66; 32]).unwrap();
    let plan_sha = sha256_hex(b"PRMP-cloud");
    let js_sha = sha256_hex(b"export default () => ({});");
    let css_sha = sha256_hex(b".root{}");
    let man_sha = sha256_hex(b"{}");

    let manifest = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"experienceId\":\"exp_1\",\"experienceVersionId\":\"ver_2\",\"appPlatformId\":\"plat_web\",\"environment\":\"live\",\"buildId\":\"bld_3\",\"versionNumber\":4,\"plan\":{{\"key\":\"nux/p/{plan_sha}.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":10}},\"assets\":[],\"webBundle\":{{\"schema\":\"nuxie.nux-web-bundle.v1\",\"moduleJs\":{{\"key\":\"nux/w/{js_sha}.mjs\",\"sha256\":\"{js_sha}\",\"sizeBytes\":26}},\"stylesCss\":{{\"key\":\"nux/w/{css_sha}.css\",\"sha256\":\"{css_sha}\",\"sizeBytes\":7}},\"manifestJson\":{{\"key\":\"nux/w/{man_sha}.json\",\"sha256\":\"{man_sha}\",\"sizeBytes\":2}},\"needsWasmIslands\":false}}}}"
    );
    let sig = SignatureEnvelope::sign_manifest(
        manifest.as_bytes(),
        &kp,
        Some("nuxie-prod"),
        "2026-12-17T00:00:00Z",
    )
    .unwrap()
    .to_canonical_json();
    let verified = verify_signed_manifest(
        manifest.as_bytes(),
        sig.as_bytes(),
        &[PinnedKey::with_id("nuxie-prod", kp.public_key())],
        &VerifyPolicy {
            size_policy: Some(ManifestSizePolicy::cloud_delivery()),
            ..VerifyPolicy::default()
        },
    )
    .unwrap();
    assert_eq!(verified.manifest.experience_id.as_deref(), Some("exp_1"));
    assert_eq!(verified.manifest.experience_version_id.as_deref(), Some("ver_2"));
    assert_eq!(verified.manifest.app_id, None);
    assert_eq!(verified.manifest.app_platform_id.as_deref(), Some("plat_web"));
    assert_eq!(verified.manifest.environment.as_deref(), Some("live"));
    assert_eq!(verified.manifest.build_id.as_deref(), Some("bld_3"));
    assert_eq!(verified.manifest.version_number, Some(4));
    assert_eq!(verified.manifest.web_dom_files.len(), 3);

    // App-scoped hosted web v1 manifests bind `appId` without requiring `appPlatformId`.
    let app_scoped_manifest = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"experienceId\":\"exp_1\",\"experienceVersionId\":\"ver_2\",\"appId\":\"app_hosted_1\",\"environment\":\"live\",\"buildId\":\"bld_3\",\"plan\":{{\"key\":\"nux/p/{plan_sha}.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":10}},\"assets\":[],\"webBundle\":{{\"schema\":\"nuxie.nux-web-bundle.v1\",\"moduleJs\":{{\"key\":\"nux/w/{js_sha}.mjs\",\"sha256\":\"{js_sha}\",\"sizeBytes\":26}},\"stylesCss\":{{\"key\":\"nux/w/{css_sha}.css\",\"sha256\":\"{css_sha}\",\"sizeBytes\":7}},\"manifestJson\":{{\"key\":\"nux/w/{man_sha}.json\",\"sha256\":\"{man_sha}\",\"sizeBytes\":2}},\"needsWasmIslands\":false}}}}"
    );
    let app_scoped_sig = SignatureEnvelope::sign_manifest(
        app_scoped_manifest.as_bytes(),
        &kp,
        Some("nuxie-prod"),
        "2026-12-17T00:00:00Z",
    )
    .unwrap()
    .to_canonical_json();
    let app_scoped_verified = verify_signed_manifest(
        app_scoped_manifest.as_bytes(),
        app_scoped_sig.as_bytes(),
        &[PinnedKey::with_id("nuxie-prod", kp.public_key())],
        &VerifyPolicy {
            size_policy: Some(ManifestSizePolicy::cloud_delivery()),
            ..VerifyPolicy::default()
        },
    )
    .unwrap();
    assert_eq!(app_scoped_verified.manifest.app_id.as_deref(), Some("app_hosted_1"));
    assert_eq!(app_scoped_verified.manifest.app_platform_id, None);

    // Dual `appId` + `appPlatformId` manifests parse both scope identifiers.
    let dual_scoped_manifest = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"experienceId\":\"exp_1\",\"experienceVersionId\":\"ver_2\",\"appId\":\"app_hosted_1\",\"appPlatformId\":\"plat_web\",\"environment\":\"live\",\"buildId\":\"bld_3\",\"plan\":{{\"key\":\"nux/p/{plan_sha}.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":10}},\"assets\":[]}}"
    );
    let dual_parsed = parse_manifest(dual_scoped_manifest.as_bytes()).unwrap();
    assert_eq!(dual_parsed.app_id.as_deref(), Some("app_hosted_1"));
    assert_eq!(dual_parsed.app_platform_id.as_deref(), Some("plat_web"));

    // Missing both `appId` and `appPlatformId` (or empty `appId`) fails closed.
    let missing_scope = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"experienceId\":\"exp_1\",\"experienceVersionId\":\"ver_2\",\"environment\":\"live\",\"buildId\":\"bld_3\",\"plan\":{{\"key\":\"nux/p/{plan_sha}.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":10}},\"assets\":[]}}"
    );
    assert!(matches!(
        parse_manifest(missing_scope.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
    let empty_app_id = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"experienceId\":\"exp_1\",\"experienceVersionId\":\"ver_2\",\"appId\":\"   \",\"environment\":\"live\",\"buildId\":\"bld_3\",\"plan\":{{\"key\":\"nux/p/{plan_sha}.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":10}},\"assets\":[]}}"
    );
    assert!(matches!(
        parse_manifest(empty_app_id.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));

    // Slim WASM fallback matches top-level plan & assets, and rejects mismatches.
    let wasm_manifest = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"experienceId\":\"exp_1\",\"experienceVersionId\":\"ver_2\",\"appPlatformId\":\"plat_web\",\"environment\":\"live\",\"buildId\":\"bld_3\",\"plan\":{{\"key\":\"nux/p/{plan_sha}.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":10}},\"assets\":[],\"webBundle\":{{\"schema\":\"nuxie.nux-web-wasm.v1\",\"plan\":{{\"key\":\"nux/p/{plan_sha}.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":10}},\"assets\":[],\"reason\":\"uses unsupported animation\"}}}}"
    );
    assert!(parse_manifest(wasm_manifest.as_bytes()).is_ok());

    let other_sha = sha256_hex(b"PRMP-other");
    let mismatched_wasm = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"experienceId\":\"exp_1\",\"experienceVersionId\":\"ver_2\",\"appPlatformId\":\"plat_web\",\"environment\":\"live\",\"buildId\":\"bld_3\",\"plan\":{{\"key\":\"nux/p/{plan_sha}.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":10}},\"assets\":[],\"webBundle\":{{\"schema\":\"nuxie.nux-web-wasm.v1\",\"plan\":{{\"key\":\"nux/p/{other_sha}.bin\",\"sha256\":\"{other_sha}\",\"sizeBytes\":10}},\"assets\":[],\"reason\":\"uses unsupported animation\"}}}}"
    );
    assert!(matches!(
        parse_manifest(mismatched_wasm.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));

    // Partial identity set and explicit null identity fields fail closed.
    let partial = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"experienceId\":\"exp_1\",\"plan\":{{\"key\":\"plan.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":10}},\"assets\":[]}}"
    );
    assert!(matches!(parse_manifest(partial.as_bytes()), Err(VerifyError::InvalidManifest(_))));

    let null_identity = format!(
        "{{\"schema\":\"{LEGACY_PUBLICATION_SCHEMA_V1}\",\"experienceId\":null,\"plan\":{{\"key\":\"plan.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":10}},\"assets\":[]}}"
    );
    assert!(matches!(
        parse_manifest(null_identity.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
}

#[test]
fn v2_manifest_parses_capabilities_and_enforces_allowed_capabilities_policy() {
    let kp = SigningKeyPair::from_seed([0x77; 32]).unwrap();
    let plan = b"PRMP-caps";
    let plan_sha = sha256_hex(plan);
    let v2 = format!(
        "{{\"assets\":[],\"bundleId\":\"com.acme.tool\",\"capabilities\":{{\"clientExterns\":[],\"entryEvents\":[],\"hasModel3d\":false,\"hasNativeShaders\":false,\"hasScripts\":false,\"libraries\":[\"workspace/drafts\"],\"requiredCapabilities\":[\"drafts.read\",\"experiments.read\"],\"requiredClientResources\":[]}},\"compiler\":{{\"name\":\"nux\",\"shaderTargets\":[\"all\"],\"version\":\"0.16.0\"}},\"createdAt\":\"2026-12-22T00:00:00Z\",\"expiresAt\":null,\"minRuntime\":{{\"engineApi\":4,\"planFormat\":36}},\"mode\":\"standalone\",\"program\":{{\"contentType\":\"application/octet-stream\",\"key\":\"plan.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":{}}},\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"version\":1}}",
        plan.len()
    );
    let sig = SignatureEnvelope::sign_manifest(v2.as_bytes(), &kp, Some("k1"), "2026-12-22T00:00:00Z")
        .unwrap()
        .to_canonical_json();
    let keys = [PinnedKey::with_id("k1", kp.public_key())];

    let allowed = VerifyPolicy {
        allowed_capabilities: Some(vec![
            "drafts.read".to_owned(),
            "experiments.read".to_owned(),
            "experiences.read".to_owned(),
        ]),
        ..VerifyPolicy::default()
    };
    let verified = verify_signed_manifest(v2.as_bytes(), sig.as_bytes(), &keys, &allowed).unwrap();
    assert_eq!(
        verified.manifest.required_capabilities,
        vec!["drafts.read", "experiments.read"]
    );
    assert_eq!(verified.manifest.libraries, vec!["workspace/drafts"]);

    // Missing required capability from host allowlist fails closed.
    let read_only = VerifyPolicy {
        allowed_capabilities: Some(vec!["drafts.read".to_owned()]),
        ..VerifyPolicy::default()
    };
    assert!(matches!(
        verify_signed_manifest(v2.as_bytes(), sig.as_bytes(), &keys, &read_only),
        Err(VerifyError::PolicyRejected(_))
    ));

    // Malformed or duplicate capability entries fail manifest validation.
    let bad_cap = v2.replace("\"experiments.read\"", "\"Bad.Cap\"");
    assert!(matches!(
        parse_manifest(bad_cap.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
    let dup_cap = v2.replace("\"experiments.read\"", "\"drafts.read\"");
    assert!(matches!(
        parse_manifest(dup_cap.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));

    // External library paths up to MAX_PATH_BYTES (1024) are accepted (>128 bytes),
    // while paths exceeding 1024 bytes are rejected.
    let long_lib = format!("workspace/{}", "a".repeat(200));
    let long_lib_v2 = v2.replace("\"workspace/drafts\"", &format!("\"{long_lib}\""));
    let parsed_long = parse_manifest(long_lib_v2.as_bytes()).expect("200-byte library path must verify");
    assert_eq!(parsed_long.libraries, vec![long_lib]);

    let too_long_lib = format!("workspace/{}", "a".repeat(1025));
    let too_long_v2 = v2.replace("\"workspace/drafts\"", &format!("\"{too_long_lib}\""));
    assert!(matches!(
        parse_manifest(too_long_v2.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
}

#[test]
fn v2_manifest_parses_host_and_package_lock_and_enforces_expected_host_policy() {
    let plan = b"PRMP-lock";
    let plan_sha = sha256_hex(plan);
    let pkg_sha = "a".repeat(64);
    let v2 = format!(
        "{{\"assets\":[],\"bundleId\":\"com.acme.tool\",\"capabilities\":{{\"clientExterns\":[],\"entryEvents\":[],\"hasModel3d\":false,\"hasNativeShaders\":false,\"hasScripts\":false,\"libraries\":[\"workspace/drafts\"],\"requiredClientResources\":[]}},\"compiler\":{{\"name\":\"nux\",\"shaderTargets\":[\"all\"],\"version\":\"0.16.0\"}},\"createdAt\":\"2026-12-22T00:00:00Z\",\"expiresAt\":null,\"host\":\"nuxie/workspace@1\",\"minRuntime\":{{\"engineApi\":4,\"planFormat\":36}},\"mode\":\"standalone\",\"packageLock\":[{{\"dependencies\":[],\"host\":\"nuxie/workspace@1\",\"name\":\"workspace/drafts\",\"sha256\":\"{pkg_sha}\",\"version\":\"1.0.0\"}}],\"program\":{{\"contentType\":\"application/octet-stream\",\"key\":\"plan.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":{}}},\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"version\":1}}",
        plan.len()
    );
    let parsed = parse_manifest(v2.as_bytes()).expect("valid packageLock manifest");
    assert_eq!(parsed.host.as_deref(), Some("nuxie/workspace@1"));
    assert_eq!(parsed.package_lock.len(), 1);
    assert_eq!(parsed.package_lock[0].name, "workspace/drafts");
    assert_eq!(parsed.package_lock[0].version, "1.0.0");
    assert_eq!(parsed.package_lock[0].host.as_deref(), Some("nuxie/workspace@1"));
    assert_eq!(parsed.package_lock[0].sha256, pkg_sha);

    assert!(nux_bundle_verify::enforce_policy(
        &parsed,
        &VerifyPolicy {
            expected_host: Some("nuxie/workspace@1".to_owned()),
            ..VerifyPolicy::default()
        }
    )
    .is_ok());
    assert!(matches!(
        nux_bundle_verify::enforce_policy(
            &parsed,
            &VerifyPolicy {
                expected_host: Some("nux/device@1".to_owned()),
                ..VerifyPolicy::default()
            }
        ),
        Err(VerifyError::PolicyRejected(_))
    ));

    // Invalid host contract, invalid packageLock sha256, or reserved package name fail closed.
    let bad_host = v2.replace("\"host\":\"nuxie/workspace@1\"", "\"host\":\"bad-host\"");
    assert!(matches!(
        parse_manifest(bad_host.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
    let bad_pkg_sha = v2.replace(&pkg_sha, "not-hex");
    assert!(matches!(
        parse_manifest(bad_pkg_sha.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
    let reserved_pkg = v2.replace("\"name\":\"workspace/drafts\"", "\"name\":\"nux/store\"");
    assert!(matches!(
        parse_manifest(reserved_pkg.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));

    // Locked package host mismatch against bundle host (or host-bound package in hostless bundle) fails closed.
    let mismatched_pkg_host = v2.replace(
        "\"packageLock\":[{\"dependencies\":[],\"host\":\"nuxie/workspace@1\"",
        "\"packageLock\":[{\"dependencies\":[],\"host\":\"nuxie/workspace@2\"",
    );
    assert!(matches!(
        parse_manifest(mismatched_pkg_host.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
    let hostless_bundle_with_host_pkg = v2.replace("\"host\":\"nuxie/workspace@1\",\"minRuntime\"", "\"minRuntime\"");
    assert!(matches!(
        parse_manifest(hostless_bundle_with_host_pkg.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));

    // Non-strict SemVer version strings in `packageLock` fail closed.
    for bad_ver in ["latest", "^1.0.0", "01.2.3", "1.0"] {
        let bad = v2.replace("\"version\":\"1.0.0\"", &format!("\"version\":\"{bad_ver}\""));
        assert!(
            matches!(parse_manifest(bad.as_bytes()), Err(VerifyError::InvalidManifest(_))),
            "expected bad SemVer `{bad_ver}` in packageLock to be rejected"
        );
    }

    // Incomplete or cyclic `packageLock` dependency graphs fail closed.
    let missing_dep = v2.replace("\"dependencies\":[]", "\"dependencies\":[\"acme/missing\"]");
    assert!(matches!(
        parse_manifest(missing_dep.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
    let self_dep = v2.replace("\"dependencies\":[]", "\"dependencies\":[\"workspace/drafts\"]");
    assert!(matches!(
        parse_manifest(self_dep.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
    let cycle_lock = v2.replace(
        &format!("\"packageLock\":[{{\"dependencies\":[],\"host\":\"nuxie/workspace@1\",\"name\":\"workspace/drafts\",\"sha256\":\"{pkg_sha}\",\"version\":\"1.0.0\"}}]"),
        &format!("\"packageLock\":[{{\"dependencies\":[\"workspace/tools\"],\"host\":\"nuxie/workspace@1\",\"name\":\"workspace/drafts\",\"sha256\":\"{pkg_sha}\",\"version\":\"1.0.0\"}},{{\"dependencies\":[\"workspace/drafts\"],\"host\":\"nuxie/workspace@1\",\"name\":\"workspace/tools\",\"sha256\":\"{pkg_sha}\",\"version\":\"1.0.0\"}}]"),
    );
    assert!(matches!(
        parse_manifest(cycle_lock.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
}

#[test]
fn v2_manifest_parses_required_widgets_and_enforces_allowed_widgets_policy() {
    let kp = SigningKeyPair::from_seed([0x77; 32]).unwrap();
    let plan = b"PRMP-widgets";
    let plan_sha = sha256_hex(plan);
    let v2 = format!(
        "{{\"assets\":[],\"bundleId\":\"com.acme.tool\",\"capabilities\":{{\"clientExterns\":[],\"entryEvents\":[],\"hasModel3d\":false,\"hasNativeShaders\":false,\"hasScripts\":false,\"libraries\":[\"workspace/ui\"],\"requiredClientResources\":[],\"requiredWidgets\":[\"ui-chart\",\"ui-data-grid\"]}},\"compiler\":{{\"name\":\"nux\",\"shaderTargets\":[\"all\"],\"version\":\"0.16.0\"}},\"createdAt\":\"2026-12-22T00:00:00Z\",\"expiresAt\":null,\"host\":\"nuxie/workspace@1\",\"minRuntime\":{{\"engineApi\":4,\"planFormat\":36}},\"mode\":\"standalone\",\"program\":{{\"contentType\":\"application/octet-stream\",\"key\":\"plan.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":{}}},\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"version\":1}}",
        plan.len()
    );
    let sig = SignatureEnvelope::sign_manifest(v2.as_bytes(), &kp, Some("k1"), "2026-12-22T00:00:00Z")
        .unwrap()
        .to_canonical_json();
    let keys = [PinnedKey::with_id("k1", kp.public_key())];

    let allowed = VerifyPolicy {
        allowed_widgets: Some(vec![
            "ui-chart".to_owned(),
            "ui-data-grid".to_owned(),
            "ui-diff-viewer".to_owned(),
        ]),
        ..VerifyPolicy::default()
    };
    let verified = verify_signed_manifest(v2.as_bytes(), sig.as_bytes(), &keys, &allowed).unwrap();
    assert_eq!(
        verified.manifest.required_widgets,
        vec!["ui-chart", "ui-data-grid"]
    );

    // Missing widget from host allowlist fails closed.
    let subset = VerifyPolicy {
        allowed_widgets: Some(vec!["ui-data-grid".to_owned()]),
        ..VerifyPolicy::default()
    };
    assert!(matches!(
        verify_signed_manifest(v2.as_bytes(), sig.as_bytes(), &keys, &subset),
        Err(VerifyError::PolicyRejected(_))
    ));

    // Malformed (unhyphenated or uppercase) or duplicate widget tags fail manifest validation.
    let bad_widget = v2.replace("\"ui-chart\"", "\"BadWidget\"");
    assert!(matches!(
        parse_manifest(bad_widget.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
    let unhyphenated = v2.replace("\"ui-chart\"", "\"chart\"");
    assert!(matches!(
        parse_manifest(unhyphenated.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
    let dup_widget = v2.replace("\"ui-chart\"", "\"ui-data-grid\"");
    assert!(matches!(
        parse_manifest(dup_widget.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
}

#[test]
fn v2_manifest_parses_and_verifies_exported_operations_and_skill_md() {
    let kp = SigningKeyPair::from_seed([0x88; 32]).unwrap();
    let plan = b"PRMP-ops";
    let ops_bytes = br#"{"descriptors":[{"description":"Summarize splits.","entrypoint":"ops/summarize","inputSchema":{"additionalProperties":false,"properties":{"id":{"type":"string"}},"required":["id"],"type":"object"},"mode":"read","name":"summarize","outputSchema":{"additionalProperties":false,"properties":{"found":{"type":"boolean"}},"required":["found"],"type":"object"},"requiredCapabilities":["drafts.read","experiments.read"]}],"format":"nux.operations.v1","programs":{"ops/summarize":{"entrypoint":"ops/summarize","steps":[{"kind":"return","value":{"fields":{"found":true},"op":"object"}}],"version":1}}}"#;
    let skill_bytes = b"# offer-review\n\n## Exported Operations\n";
    let plan_sha = sha256_hex(plan);
    let ops_sha = sha256_hex(ops_bytes);
    let skill_sha = sha256_hex(skill_bytes);
    let v2 = format!(
        "{{\"assets\":[],\"bundleId\":\"com.acme.tool\",\"capabilities\":{{\"clientExterns\":[],\"entryEvents\":[],\"hasModel3d\":false,\"hasNativeShaders\":false,\"hasScripts\":false,\"libraries\":[\"acme/experiments\"],\"requiredCapabilities\":[\"drafts.read\",\"experiments.read\"],\"requiredClientResources\":[]}},\"compiler\":{{\"name\":\"nux\",\"shaderTargets\":[\"all\"],\"version\":\"0.16.0\"}},\"createdAt\":\"2026-12-22T00:00:00Z\",\"expiresAt\":null,\"exportedOperations\":[{{\"description\":\"Summarize splits.\",\"entrypoint\":\"ops/summarize\",\"inputSchema\":{{\"additionalProperties\":false,\"properties\":{{\"id\":{{\"type\":\"string\"}}}},\"required\":[\"id\"],\"type\":\"object\"}},\"mode\":\"read\",\"name\":\"summarize\",\"outputSchema\":{{\"additionalProperties\":false,\"properties\":{{\"found\":{{\"type\":\"boolean\"}}}},\"required\":[\"found\"],\"type\":\"object\"}},\"requiredCapabilities\":[\"drafts.read\",\"experiments.read\"]}}],\"generatedSkillMd\":{{\"contentType\":\"text/markdown; charset=utf-8\",\"key\":\"SKILL.md\",\"sha256\":\"{skill_sha}\",\"sizeBytes\":{}}},\"host\":\"acme/workspace@1\",\"minRuntime\":{{\"engineApi\":4,\"planFormat\":36}},\"mode\":\"standalone\",\"operations\":{{\"contentType\":\"application/json\",\"key\":\"operations.json\",\"sha256\":\"{ops_sha}\",\"sizeBytes\":{}}},\"program\":{{\"contentType\":\"application/octet-stream\",\"key\":\"plan.bin\",\"sha256\":\"{plan_sha}\",\"sizeBytes\":{}}},\"schema\":\"{BUNDLE_MANIFEST_SCHEMA_V2}\",\"version\":1}}",
        skill_bytes.len(),
        ops_bytes.len(),
        plan.len(),
    );
    let sig = SignatureEnvelope::sign_manifest(v2.as_bytes(), &kp, Some("k1"), "2026-12-22T00:00:00Z")
        .unwrap()
        .to_canonical_json();
    let keys = [PinnedKey::with_id("k1", kp.public_key())];

    let archive = write_archive(&[
        ("manifest.json", v2.as_bytes()),
        ("signature.json", sig.as_bytes()),
        ("plan.bin", plan),
        ("operations.json", ops_bytes),
        ("SKILL.md", skill_bytes),
    ])
    .unwrap();
    let extracted = verify_and_extract_archive_bundle(&archive, &keys, &VerifyPolicy::default())
        .expect("signed bundle with matching operations.json and SKILL.md should verify");
    assert_eq!(extracted.manifest.exported_operations.len(), 1);
    assert_eq!(extracted.manifest.exported_operations[0].name, "summarize");
    assert_eq!(extracted.manifest.exported_operations[0].mode, "read");
    assert_eq!(
        extracted.manifest.exported_operations[0].required_capabilities,
        vec!["drafts.read", "experiments.read"]
    );
    assert_eq!(extracted.files.get("operations.json").map(Vec::as_slice), Some(ops_bytes.as_slice()));
    assert_eq!(extracted.files.get("SKILL.md").map(Vec::as_slice), Some(skill_bytes.as_slice()));

    // Signed archive whose `operations.json` disagrees with manifest `exportedOperations` must fail closed.
    let mismatched_ops = b"{\"descriptors\":[],\"format\":\"nux.operations.v1\",\"programs\":{}}";
    let mismatched_sha = sha256_hex(mismatched_ops);
    let v2_mismatched = v2.replace(
        &format!("\"operations\":{{\"contentType\":\"application/json\",\"key\":\"operations.json\",\"sha256\":\"{ops_sha}\",\"sizeBytes\":{}}}", ops_bytes.len()),
        &format!("\"operations\":{{\"contentType\":\"application/json\",\"key\":\"operations.json\",\"sha256\":\"{mismatched_sha}\",\"sizeBytes\":{}}}", mismatched_ops.len()),
    );
    let sig_mismatched = SignatureEnvelope::sign_manifest(
        v2_mismatched.as_bytes(),
        &kp,
        Some("k1"),
        "2026-12-22T00:00:00Z",
    )
    .unwrap()
    .to_canonical_json();
    let mismatched_archive = write_archive(&[
        ("manifest.json", v2_mismatched.as_bytes()),
        ("signature.json", sig_mismatched.as_bytes()),
        ("plan.bin", plan),
        ("operations.json", mismatched_ops),
        ("SKILL.md", skill_bytes),
    ])
    .unwrap();
    assert!(matches!(
        verify_and_extract_archive_bundle(&mismatched_archive, &keys, &VerifyPolicy::default()),
        Err(VerifyError::InvalidManifest(_))
    ));

    // Tampered `operations.json` inside archive must fail integrity verification.
    let tampered = write_archive(&[
        ("manifest.json", v2.as_bytes()),
        ("signature.json", sig.as_bytes()),
        ("plan.bin", plan),
        ("operations.json", b"{\"tampered\":true}"),
        ("SKILL.md", skill_bytes),
    ])
    .unwrap();
    assert!(matches!(
        verify_archive_bundle(&tampered, &keys, &VerifyPolicy::default()),
        Err(VerifyError::FileIntegrityMismatch { .. })
    ));

    // Malformed nested schema (non-object properties, forbidden key, or non-array required) must fail closed.
    let bad_schema = v2.replace(
        "\"properties\":{\"id\":{\"type\":\"string\"}},\"required\":[\"id\"]",
        "\"properties\":42,\"required\":false",
    );
    assert!(matches!(
        parse_manifest(bad_schema.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
    let forbidden_prop_schema = v2.replace(
        "\"properties\":{\"id\":{\"type\":\"string\"}},\"required\":[\"id\"]",
        "\"properties\":{\"__proto__\":{\"type\":\"string\"}},\"required\":[]",
    );
    assert!(matches!(
        parse_manifest(forbidden_prop_schema.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));

    // Operation capability missing from manifest `capabilities.requiredCapabilities` must fail closed.
    let undeclared_cap = v2.replace(
        "\"requiredCapabilities\":[\"drafts.read\",\"experiments.read\"]}]",
        "\"requiredCapabilities\":[\"drafts.read\",\"experiments.stage\"]}]",
    );
    assert!(matches!(
        parse_manifest(undeclared_cap.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));

    // Declaring `exportedOperations` without a bound `operations` file entry must fail closed.
    let no_ops_file = v2.replace(
        &format!("\"operations\":{{\"contentType\":\"application/json\",\"key\":\"operations.json\",\"sha256\":\"{ops_sha}\",\"sizeBytes\":{}}},", ops_bytes.len()),
        "",
    );
    assert!(matches!(
        parse_manifest(no_ops_file.as_bytes()),
        Err(VerifyError::InvalidManifest(_))
    ));
}
