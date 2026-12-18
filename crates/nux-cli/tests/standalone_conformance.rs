//! Phase 8 end-to-end conformance & key-rotation drill over the canonical
//! zero-cloud standalone reference Experience (`fixtures/standalone-reference`).
//!
//! Exercises:
//! 1. Canonical standalone fixture using `nux/app`, `nux/store`, `nux/graphics`
//!    (WGSL shader), `nux/text`, custom `resource client`, custom `send client`,
//!    and an external `.pr` package (`acme/account`).
//! 2. `nux check --standalone` (compiler gate + Primer tests).
//! 3. Deterministic signed `.nux` archive build (`nux build --standalone --archive --sign-key`)
//!    and `--web-dom` digest binding.
//! 4. Verified archive extraction, `PRMP` format-30 plan decoding (zero server steps),
//!    and verified compiled shader asset provenance.
//! 5. Full zero-downtime key-rotation drill:
//!    `key1` -> refuse colliding `--append --key-id` -> dual-sign (`key1` + `key2`) ->
//!    independent single-pin verification of `[key1]` and `[key2]` -> drop `key1` ->
//!    `[key2]` passes and `[key1]` fails closed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use nux_bundle_verify::{
    BUNDLE_MANIFEST_SCHEMA_V2, PinnedKey, PublicKey, VerifyPolicy,
    verify_and_extract_archive_bundle, verify_shader_bytes,
};
use nux_cli::{CLEAN, REFUSED, run};
use nux_render_api::shader_asset::{
    APPLE_METAL_SOURCE_TARGET, RstbIndex, VULKAN_SPIRV_SOURCE_TARGET, WEBGL2_SOURCE_TARGET,
    WGSL_SOURCE_TARGET,
};
use primer_plan::{PLAN_FORMAT_VERSION, Place, Provides, decode_plan};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::var_os("TEST_TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let path = base.join(format!(
            "nux-conformance-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn call(args: &[&str]) -> (i32, String) {
    let os: Vec<OsString> = args.iter().map(OsString::from).collect();
    let mut out = Vec::new();
    let code = run(&os, &mut out);
    (code, String::from_utf8(out).expect("CLI output must be UTF-8"))
}

const STANDALONE_REFERENCE: [(&str, &str); 5] = [
    ("nux.toml", include_str!("../fixtures/standalone-reference/nux.toml")),
    ("main.pr", include_str!("../fixtures/standalone-reference/main.pr")),
    ("main.test.pr", include_str!("../fixtures/standalone-reference/main.test.pr")),
    (
        "libs/acme/account.pr",
        include_str!("../fixtures/standalone-reference/libs/acme/account.pr"),
    ),
    (
        "shaders/aurora.wgsl",
        include_str!("../fixtures/standalone-reference/shaders/aurora.wgsl"),
    ),
];

fn write_reference_fixture(dst: &PathBuf) {
    for (rel, content) in STANDALONE_REFERENCE {
        let at = dst.join(rel);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, content).unwrap();
    }
}

#[test]
fn canonical_standalone_reference_builds_verifies_shaders_and_completes_key_rotation_drill() {
    let tmp = TempDir::new("reference-drill");
    let src = tmp.path.join("standalone-reference");
    write_reference_fixture(&src);
    let src_s = src.to_str().unwrap();

    // 1. `nux check --standalone` passes compiler gate and all Primer tests in `main.test.pr`.
    let (code, check_out) = call(&["check", src_s, "--standalone", "--json"]);
    assert_eq!(code, CLEAN, "reference fixture failed nux check --standalone:\n{check_out}");
    let check_json: serde_json::Value = serde_json::from_str(&check_out).unwrap();
    assert_eq!(check_json["refusals"].as_array().map(Vec::len), Some(0));

    // 2. Generate three independent Ed25519 keypairs (`key1`, `key2`, `untrusted`).
    let key1_path = tmp.path.join("acme-2026.pem");
    let key2_path = tmp.path.join("acme-2027.pem");
    let key3_path = tmp.path.join("untrusted-2028.pem");

    let (code, k1_out) = call(&["keygen", key1_path.to_str().unwrap(), "--key-id", "acme-2026", "--json"]);
    assert_eq!(code, CLEAN, "{k1_out}");
    let pub1 = serde_json::from_str::<serde_json::Value>(&k1_out).unwrap()["publicKey"]
        .as_str()
        .unwrap()
        .to_owned();

    let (code, k2_out) = call(&["keygen", key2_path.to_str().unwrap(), "--key-id", "acme-2027", "--json"]);
    assert_eq!(code, CLEAN, "{k2_out}");
    let pub2 = serde_json::from_str::<serde_json::Value>(&k2_out).unwrap()["publicKey"]
        .as_str()
        .unwrap()
        .to_owned();

    let (code, k3_out) = call(&["keygen", key3_path.to_str().unwrap(), "--key-id", "untrusted-2028", "--json"]);
    assert_eq!(code, CLEAN, "{k3_out}");
    let pub3 = serde_json::from_str::<serde_json::Value>(&k3_out).unwrap()["publicKey"]
        .as_str()
        .unwrap()
        .to_owned();

    // 3. Build deterministic signed `.nux` archive twice and confirm byte-for-byte identity.
    let archive_a = tmp.path.join("reference-a.nux");
    let archive_b = tmp.path.join("reference-b.nux");
    for archive_path in [&archive_a, &archive_b] {
        let (code, build_out) = call(&[
            "build",
            src_s,
            archive_path.to_str().unwrap(),
            "--standalone",
            "--archive",
            "--version",
            "1",
            "--created-at",
            "2026-12-17T00:00:00Z",
            "--expires-in",
            "30d",
            "--sign-key",
            key1_path.to_str().unwrap(),
            "--key-id",
            "acme-2026",
            "--signed-at",
            "2026-12-17T00:00:00Z",
            "--json",
        ]);
        assert_eq!(code, CLEAN, "signed standalone archive build failed:\n{build_out}");
    }
    let archive_bytes = fs::read(&archive_a).unwrap();
    assert_eq!(
        archive_bytes,
        fs::read(&archive_b).unwrap(),
        "signed standalone `.nux` archive must be reproducible"
    );

    // 4. Verify & extract archive in-memory via `nux-bundle-verify`, asserting format-30 plan,
    //    zero server bytes, `nux.bundle.v2`, and verified compiled WGSL/Metal/SPIR-V shader asset.
    let pk1 = PublicKey::parse_str(&pub1).unwrap();
    let policy = VerifyPolicy {
        expected_bundle_id: Some("com.acme.standalone.reference".to_owned()),
        minimum_version: Some(1),
        now_unix_secs: Some(1_797_500_000),
        ..VerifyPolicy::default()
    };
    let extracted = verify_and_extract_archive_bundle(
        &archive_bytes,
        &[PinnedKey::with_id("acme-2026", pk1)],
        &policy,
    )
    .expect("built reference archive must verify with pinned key1");

    assert_eq!(extracted.manifest.schema, BUNDLE_MANIFEST_SCHEMA_V2);
    assert_eq!(extracted.manifest.mode.as_deref(), Some("standalone"));
    assert_eq!(
        extracted.manifest.bundle_id.as_deref(),
        Some("com.acme.standalone.reference")
    );
    assert_eq!(extracted.manifest.version, Some(1));

    // Plan bytes carry format header PRMP v30, decode cleanly, and load into `nux-machine`.
    let plan_bytes = extracted
        .files
        .get(&extracted.manifest.program.key)
        .expect("plan.bin missing from verified archive");
    assert!(plan_bytes.len() >= 6);
    assert_eq!(&plan_bytes[..4], b"PRMP");
    assert_eq!(
        u16::from_le_bytes([plan_bytes[4], plan_bytes[5]]),
        PLAN_FORMAT_VERSION
    );
    let plan = decode_plan(plan_bytes).expect("compiled standalone plan.bin must decode");
    // Assert zero server-side dependencies directly on the decoded plan tables.
    assert!(
        plan.externs.iter().all(|row| row.place == Place::Client),
        "standalone plan.bin must contain zero server externs: {:?}",
        plan.externs
    );
    assert!(
        plan.resources.iter().all(|row| row.from == Place::Client),
        "standalone plan.bin must contain zero server resources: {:?}",
        plan.resources
    );
    assert!(
        plan.entries.iter().all(|row| row.starts == Place::Client),
        "standalone plan.bin must contain zero server entries: {:?}",
        plan.entries
    );
    assert!(
        plan.facts.iter().all(|row| row.call.is_none()),
        "standalone plan.bin must contain zero server-evaluated facts: {:?}",
        plan.facts
    );
    let client_provides = Provides::nothing().performing([
        ("product", Place::Client),
        ("purchase", Place::Client),
        ("open_link", Place::Client),
        ("analytics_ping", Place::Client),
        ("record_upgrade", Place::Client),
    ]);
    nux_machine::load_plan(plan, &client_provides)
        .expect("compiled standalone plan must pass machine loader with client-only provides");

    // Compiled shader asset (`shaders/aurora.wgsl`) is present, digest-bound, and passes shader validation.
    let shader_assets: Vec<_> = extracted
        .manifest
        .assets
        .iter()
        .filter(|asset| asset.kind == "shader")
        .collect();
    assert!(
        !shader_assets.is_empty(),
        "reference fixture must emit at least one compiled shader asset in manifest.json"
    );
    assert!(
        shader_assets
            .iter()
            .any(|asset| asset.path.contains("aurora.wgsl")),
        "expected shaders/aurora.wgsl in shader assets: {shader_assets:?}"
    );
    for shader_asset in &shader_assets {
        let shader_bytes = extracted
            .files
            .get(&shader_asset.key)
            .expect("shader asset missing from verified archive");
        verify_shader_bytes(shader_asset, shader_bytes)
            .expect("compiled shader asset must satisfy verify_shader_bytes");
        let rstb = RstbIndex::parse(shader_bytes)
            .expect("compiled shader asset must parse as a valid RSTB v4 shader table");
        assert!(
            rstb.variant(WGSL_SOURCE_TARGET).is_some(),
            "compiled shader missing WGSL variant"
        );
        assert!(
            rstb.variant(WEBGL2_SOURCE_TARGET).is_some(),
            "compiled shader missing WebGL2/GLSL variant"
        );
        assert!(
            rstb.variant(APPLE_METAL_SOURCE_TARGET).is_some(),
            "compiled shader missing Apple Metal variant"
        );
        assert!(
            rstb.variant(VULKAN_SPIRV_SOURCE_TARGET).is_some(),
            "compiled shader missing Vulkan SPIR-V variant"
        );
        let nxif = rstb
            .decode_nux_interface()
            .expect("compiled shader NXIF interface must decode cleanly")
            .expect("compiled hook shader must embed an NXIF shader interface");
        assert!(
            nxif.fields.iter().any(|field| field.name == "speed"),
            "compiled aurora shader NXIF interface must expose declared `speed` uniform: {:?}",
            nxif.fields
        );
    }

    // 5. Key-rotation drill on `archive_a`:
    let archive_s = archive_a.to_str().unwrap();

    // 5a. Initially `[key1]` passes and `[key2]` fails closed.
    let (code, v1) = call(&["verify", archive_s, "--public-key", &format!("acme-2026={pub1}"), "--json"]);
    assert_eq!(code, CLEAN, "{v1}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&v1).unwrap()["keyId"].as_str(),
        Some("acme-2026")
    );
    let (code, _) = call(&["verify", archive_s, "--public-key", &format!("acme-2027={pub2}")]);
    assert_eq!(code, REFUSED, "key2 must fail before dual-signing");

    // 5b. Colliding `--append --key-id acme-2026` is refused and leaves archive bytes untouched.
    let before_collision = fs::read(&archive_a).unwrap();
    let (code, collide_out) = call(&[
        "sign",
        archive_s,
        "--key",
        key2_path.to_str().unwrap(),
        "--key-id",
        "acme-2026",
        "--append",
    ]);
    assert_eq!(code, REFUSED, "colliding --append --key-id must be refused:\n{collide_out}");
    assert_eq!(
        fs::read(&archive_a).unwrap(),
        before_collision,
        "refused colliding append must not modify archive"
    );

    // 5c. Dual-sign (`key1` + `key2`) via `nux sign --append`.
    let (code, dual_out) = call(&[
        "sign",
        archive_s,
        "--key",
        key2_path.to_str().unwrap(),
        "--key-id",
        "acme-2027",
        "--signed-at",
        "2026-12-17T00:05:00Z",
        "--append",
        "--json",
    ]);
    assert_eq!(code, CLEAN, "dual-sign append failed:\n{dual_out}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&dual_out).unwrap()["signatures"].as_u64(),
        Some(2)
    );

    // 5d. Independent single-pin verification: `[key1]` passes, `[key2]` passes, `[key3]` fails.
    let (code, v_k1) = call(&["verify", archive_s, "--public-key", &format!("acme-2026={pub1}"), "--json"]);
    assert_eq!(code, CLEAN, "{v_k1}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&v_k1).unwrap()["keyId"].as_str(),
        Some("acme-2026")
    );
    let (code, v_k2) = call(&["verify", archive_s, "--public-key", &format!("acme-2027={pub2}"), "--json"]);
    assert_eq!(code, CLEAN, "{v_k2}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&v_k2).unwrap()["keyId"].as_str(),
        Some("acme-2027")
    );
    let (code, _) = call(&["verify", archive_s, "--public-key", &format!("untrusted-2028={pub3}")]);
    assert_eq!(code, REFUSED, "untrusted key3 must fail closed");

    // 5e. Drop `key1` by replacing signature envelope with `key2` only (no `--append`).
    let (code, drop_out) = call(&[
        "sign",
        archive_s,
        "--key",
        key2_path.to_str().unwrap(),
        "--key-id",
        "acme-2027",
        "--signed-at",
        "2026-12-17T00:10:00Z",
        "--json",
    ]);
    assert_eq!(code, CLEAN, "dropping key1 failed:\n{drop_out}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&drop_out).unwrap()["signatures"].as_u64(),
        Some(1)
    );

    // 5f. Post-rotation verification: `[key2]` passes, retired `[key1]` fails closed.
    let (code, v_after_k2) = call(&["verify", archive_s, "--public-key", &format!("acme-2027={pub2}")]);
    assert_eq!(code, CLEAN, "{v_after_k2}");
    let (code, _) = call(&["verify", archive_s, "--public-key", &format!("acme-2026={pub1}")]);
    assert_eq!(code, REFUSED, "retired key1 must fail closed after drop");

    // 6. Signed `--web-dom` archive binds `webDom.files[]`, matches the checked-in Web fixture
    //    manifest digest (`a875f6f3...`) reproducibly, and verifies cleanly.
    let web_archive = tmp.path.join("reference-web.nux");
    let (code, web_out) = call(&[
        "build",
        src_s,
        web_archive.to_str().unwrap(),
        "--standalone",
        "--archive",
        "--web-dom",
        "--version",
        "1",
        "--created-at",
        "2026-12-17T00:00:00Z",
        "--expires-in",
        "30d",
        "--sign-key",
        key2_path.to_str().unwrap(),
        "--key-id",
        "acme-2027",
        "--signed-at",
        "2026-12-17T00:15:00Z",
    ]);
    assert_eq!(code, CLEAN, "signed --web-dom reference build failed:\n{web_out}");
    let pk2 = PublicKey::parse_str(&pub2).unwrap();
    let web_extracted = verify_and_extract_archive_bundle(
        &fs::read(&web_archive).unwrap(),
        &[PinnedKey::with_id("acme-2027", pk2)],
        &VerifyPolicy {
            expected_bundle_id: Some("com.acme.standalone.reference".to_owned()),
            minimum_version: Some(1),
            now_unix_secs: Some(1_797_500_000),
            ..VerifyPolicy::default()
        },
    )
    .expect("signed --web-dom archive must verify");
    assert_eq!(
        web_extracted.signature.manifest_sha256,
        include_str!("../fixtures/standalone-reference/manifest.sha256").trim(),
        "reproducible --web-dom manifest digest drifted from fixtures/standalone-reference/manifest.sha256"
    );
    assert!(
        web_extracted
            .manifest
            .web_dom_files
            .iter()
            .any(|file| file.key == "web-dom/bundle.mjs"),
        "expected web-dom/bundle.mjs in verified webDom.files: {:?}",
        web_extracted.manifest.web_dom_files
    );

    // 7. Tampering with a compiled shader file in a signed directory bundle fails closed.
    let dir_out = tmp.path.join("reference-dir.nux");
    let (code, dir_build) = call(&[
        "build",
        src_s,
        dir_out.to_str().unwrap(),
        "--standalone",
        "--sign-key",
        key2_path.to_str().unwrap(),
        "--key-id",
        "acme-2027",
    ]);
    assert_eq!(code, CLEAN, "{dir_build}");
    let (code, _) = call(&[
        "verify",
        dir_out.to_str().unwrap(),
        "--public-key",
        &format!("acme-2027={pub2}"),
    ]);
    assert_eq!(code, CLEAN);

    let shader_disk_path = dir_out.join(&shader_assets[0].key);
    let mut tampered_shader = fs::read(&shader_disk_path).unwrap();
    tampered_shader[0] ^= 0xff;
    fs::write(&shader_disk_path, &tampered_shader).unwrap();
    let (code, tamper_out) = call(&[
        "verify",
        dir_out.to_str().unwrap(),
        "--public-key",
        &format!("acme-2027={pub2}"),
    ]);
    assert_eq!(
        code, REFUSED,
        "tampered shader asset must fail nux verify:\n{tamper_out}"
    );
}
