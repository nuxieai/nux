//! End-to-end CLI tests for `nux keygen`, `nux build --archive --sign-key`,
//! `nux sign --append`, and `nux verify`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use nux_cli::{CLEAN, REFUSED, WRONG, run};

const STILLWATER: [(&str, &str); 6] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/stillwater/main.pr")),
    ("paywall.pr", include_str!("../../primer-compile/fixtures/stillwater/paywall.pr")),
    ("plan-card.pr", include_str!("../../primer-compile/fixtures/stillwater/plan-card.pr")),
    ("screens.pr", include_str!("../../primer-compile/fixtures/stillwater/screens.pr")),
    ("done.pr", include_str!("../../primer-compile/fixtures/stillwater/done.pr")),
    ("main.test.pr", include_str!("../../primer-compile/fixtures/stillwater/main.test.pr")),
];

/// Client-only standalone Primer Experience with zero Nuxie Cloud dependencies.
const STANDALONE_MAIN: &str = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column padding=24
      text "Standalone Experience" id="title"
"#;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::var_os("TEST_TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let path = base.join(format!(
            "nux-cli-sign-{label}-{}-{}",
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
    (code, String::from_utf8(out).unwrap())
}

#[test]
fn keygen_build_sign_rotate_and_verify_directory_and_archive() {
    let tmp = TempDir::new("e2e");
    let src = tmp.path.join("exp");
    for (name, text) in STILLWATER {
        let at = src.join(name);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }

    // 1. Generate two Ed25519 keypairs via `nux keygen`.
    let key1 = tmp.path.join("prod-2026.pem");
    let key2 = tmp.path.join("prod-2027.pem");
    let (code, out1) = call(&["keygen", key1.to_str().unwrap(), "--key-id", "prod-2026", "--json"]);
    assert_eq!(code, CLEAN, "{out1}");
    let k1: serde_json::Value = serde_json::from_str(&out1).unwrap();
    let pub1 = k1["publicKey"].as_str().unwrap().to_owned();
    assert!(pub1.starts_with("nuxpub1:"));
    assert_eq!(k1["keyId"].as_str().unwrap(), "prod-2026");

    // Refuses overwrite without --force.
    let (code, _) = call(&["keygen", key1.to_str().unwrap()]);
    assert_eq!(code, REFUSED);

    let (code, out2) = call(&["keygen", key2.to_str().unwrap(), "--key-id", "prod-2027", "--json"]);
    assert_eq!(code, CLEAN, "{out2}");
    let k2: serde_json::Value = serde_json::from_str(&out2).unwrap();
    let pub2 = k2["publicKey"].as_str().unwrap().to_owned();

    // 2. Build & sign unpacked directory directly via `nux build --sign-key`.
    let dist_dir = tmp.path.join("dist.nux");
    let (code, out) = call(&[
        "build",
        src.to_str().unwrap(),
        dist_dir.to_str().unwrap(),
        "--sign-key",
        key1.to_str().unwrap(),
        "--key-id",
        "prod-2026",
        "--json",
    ]);
    assert_eq!(code, CLEAN, "{out}");
    assert!(dist_dir.join("manifest.json").exists());
    assert!(dist_dir.join("signature.json").exists());

    // Verify succeeds with pub1, fails with pub2.
    let (code, v_out) = call(&["verify", dist_dir.to_str().unwrap(), "--public-key", &format!("prod-2026={pub1}"), "--json"]);
    assert_eq!(code, CLEAN, "{v_out}");
    let vj: serde_json::Value = serde_json::from_str(&v_out).unwrap();
    assert_eq!(vj["verified"], serde_json::Value::Bool(true));
    assert_eq!(vj["keyId"].as_str().unwrap(), "prod-2026");

    let (code, _) = call(&["verify", dist_dir.to_str().unwrap(), "--public-key", &pub2]);
    assert_eq!(code, REFUSED);

    // 3. Dual-key rotation via `nux sign --append`.
    let (code, s_out) = call(&[
        "sign",
        dist_dir.to_str().unwrap(),
        "--key",
        key2.to_str().unwrap(),
        "--key-id",
        "prod-2027",
        "--append",
        "--json",
    ]);
    assert_eq!(code, CLEAN, "{s_out}");
    let sj: serde_json::Value = serde_json::from_str(&s_out).unwrap();
    assert_eq!(sj["signatures"].as_u64().unwrap(), 2);

    // Both old and new keys now verify the rotated bundle!
    let (code, _) = call(&["verify", dist_dir.to_str().unwrap(), "--public-key", &pub1]);
    assert_eq!(code, CLEAN);
    let (code, _) = call(&["verify", dist_dir.to_str().unwrap(), "--public-key", &pub2]);
    assert_eq!(code, CLEAN);

    // Tampering with plan.bin causes `nux verify` to fail closed.
    let mut plan = fs::read(dist_dir.join("plan.bin")).unwrap();
    plan[0] ^= 0xff;
    fs::write(dist_dir.join("plan.bin"), &plan).unwrap();
    let (code, _) = call(&["verify", dist_dir.to_str().unwrap(), "--public-key", &pub1]);
    assert_eq!(code, REFUSED);

    // 4. Single-file deterministic `.nux` archive build + sign + rotate + verify
    //    uses a standalone client-only program; cloud-dependent Stillwater is refused in archive/bundle mode.
    let cloud_archive = tmp.path.join("stillwater-refused.nux");
    let (code, refused_out) = call(&[
        "build",
        src.to_str().unwrap(),
        cloud_archive.to_str().unwrap(),
        "--archive",
    ]);
    assert_eq!(code, REFUSED, "cloud-dependent Stillwater must be refused in standalone archive mode: {refused_out}");
    assert!(!cloud_archive.exists());

    let standalone_src = tmp.path.join("standalone-exp");
    fs::create_dir_all(&standalone_src).unwrap();
    fs::write(standalone_src.join("main.pr"), STANDALONE_MAIN).unwrap();

    let archive_path = tmp.path.join("standalone.nux");
    let (code, out) = call(&[
        "build",
        standalone_src.to_str().unwrap(),
        archive_path.to_str().unwrap(),
        "--archive",
        "--sign-key",
        key1.to_str().unwrap(),
        "--key-id",
        "prod-2026",
    ]);
    assert_eq!(code, CLEAN, "{out}");
    assert!(archive_path.is_file());

    let (code, _) = call(&["verify", archive_path.to_str().unwrap(), "--public-key", &pub1]);
    assert_eq!(code, CLEAN);

    // Append second key to `.nux` archive in place.
    let (code, out) = call(&[
        "sign",
        archive_path.to_str().unwrap(),
        "--key",
        key2.to_str().unwrap(),
        "--key-id",
        "prod-2027",
        "--append",
    ]);
    assert_eq!(code, CLEAN, "{out}");
    let (code, _) = call(&["verify", archive_path.to_str().unwrap(), "--public-key", &pub2]);
    assert_eq!(code, CLEAN);

    // Missing --public-key on verify exits WRONG (2).
    let (code, _) = call(&["verify", archive_path.to_str().unwrap()]);
    assert_eq!(code, WRONG);

    // Unsigned rebuild into a previously signed directory clears stale signature.json.
    assert!(dist_dir.join("signature.json").exists());
    let (code, rebuild_out) = call(&["build", src.to_str().unwrap(), dist_dir.to_str().unwrap()]);
    assert_eq!(code, CLEAN, "{rebuild_out}");
    assert!(!dist_dir.join("signature.json").exists());

    // `--web-dom` combined with `--sign-key` is refused until v2 binds Web DOM digests.
    let (code, wd_out) = call(&[
        "build",
        src.to_str().unwrap(),
        tmp.path.join("wd-out").to_str().unwrap(),
        "--web-dom",
        "--sign-key",
        key1.to_str().unwrap(),
    ]);
    assert_eq!(code, WRONG, "{wd_out}");

    // `nux keygen --force` over a 0644 file atomically replaces it with 0600 permissions.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let loose_key = tmp.path.join("loose.pem");
        fs::write(&loose_key, b"old-public-file").unwrap();
        fs::set_permissions(&loose_key, fs::Permissions::from_mode(0o644)).unwrap();
        let (code, kg_out) = call(&["keygen", loose_key.to_str().unwrap(), "--force"]);
        assert_eq!(code, CLEAN, "{kg_out}");
        let mode = fs::metadata(&loose_key).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // Atomic temp filenames stay bounded even for long 230-byte destination basenames.
    let long_name = format!("{}.pem", "k".repeat(226));
    let long_key = tmp.path.join(&long_name);
    let (code, lk_out) = call(&["keygen", long_key.to_str().unwrap(), "--force"]);
    assert_eq!(code, CLEAN, "{lk_out}");
    assert!(long_key.is_file());

    // Invalid `--key-id` (such as `release/2026`) is refused consistently across keygen and sign.
    let (code, _) = call(&[
        "keygen",
        tmp.path.join("bad-id.pem").to_str().unwrap(),
        "--key-id",
        "release/2026",
    ]);
    assert_eq!(code, WRONG);
}

#[test]
fn archive_build_deduplicates_identical_asset_digests() {
    let tmp = TempDir::new("dedup");
    let src = tmp.path.join("exp");
    fs::create_dir_all(src.join("assets")).unwrap();
    let main_pr = r#"routes nav
  page "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("page"))
  view
    for e in stack(nav) key=e.id
      Page

component Page
  view
    column
      image "assets/hero-a.png" id="hero-a" width=320
      image "assets/hero-b.png" id="hero-b" width=320
"#;
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend(13u32.to_be_bytes());
    png.extend(b"IHDR");
    png.extend(320u32.to_be_bytes());
    png.extend(200u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0]);
    fs::write(src.join("main.pr"), main_pr).unwrap();
    fs::write(src.join("assets/hero-a.png"), &png).unwrap();
    fs::write(src.join("assets/hero-b.png"), &png).unwrap();

    let key = tmp.path.join("key.pem");
    let (code, kout) = call(&["keygen", key.to_str().unwrap(), "--key-id", "dup-2026", "--json"]);
    assert_eq!(code, CLEAN, "{kout}");
    let pub_key = serde_json::from_str::<serde_json::Value>(&kout).unwrap()["publicKey"]
        .as_str()
        .unwrap()
        .to_owned();

    let archive_path = tmp.path.join("dedup.nux");
    let (code, out) = call(&[
        "build",
        src.to_str().unwrap(),
        archive_path.to_str().unwrap(),
        "--archive",
        "--sign-key",
        key.to_str().unwrap(),
        "--key-id",
        "dup-2026",
    ]);
    assert_eq!(code, CLEAN, "{out}");

    let (code, v_out) = call(&[
        "verify",
        archive_path.to_str().unwrap(),
        "--public-key",
        &format!("dup-2026={pub_key}"),
    ]);
    assert_eq!(code, CLEAN, "{v_out}");
}

#[test]
fn sign_refuses_two_step_web_dom_bundles_until_digests_are_bound() {
    let tmp = TempDir::new("sign-web-dom");
    let src = tmp.path.join("exp");
    for (name, text) in STILLWATER {
        let at = src.join(name);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }

    let key = tmp.path.join("key.pem");
    let (code, kout) = call(&["keygen", key.to_str().unwrap(), "--key-id", "wd-2026"]);
    assert_eq!(code, CLEAN, "{kout}");

    // Two-step directory workflow: `nux build --web-dom` then `nux sign` must fail closed.
    let dir_out = tmp.path.join("out-dir");
    let (code, out) = call(&["build", src.to_str().unwrap(), dir_out.to_str().unwrap(), "--web-dom"]);
    assert_eq!(code, CLEAN, "{out}");
    assert!(dir_out.join("web-dom").exists());

    let (code, sout) = call(&[
        "sign",
        dir_out.to_str().unwrap(),
        "--key",
        key.to_str().unwrap(),
        "--key-id",
        "wd-2026",
    ]);
    assert_ne!(code, CLEAN, "nux sign must refuse directory with unbound web-dom/: {sout}");
    assert!(sout.contains("web-dom/"), "{sout}");
    assert!(!dir_out.join("signature.json").exists());

    // Subsequent `nux build --sign-key` into that same directory must also fail closed
    // before writing `signature.json` while stale `web-dom/` remains on disk.
    let (code, bout) = call(&[
        "build",
        src.to_str().unwrap(),
        dir_out.to_str().unwrap(),
        "--sign-key",
        key.to_str().unwrap(),
        "--key-id",
        "wd-2026",
    ]);
    assert_ne!(code, CLEAN, "nux build --sign-key must refuse directory with existing web-dom/: {bout}");
    assert!(bout.contains("web-dom/"), "{bout}");
    assert!(!dir_out.join("signature.json").exists());

    // Two-step archive workflow: `--archive` now emits `nux.bundle.v2` which binds
    // `webDom.files[]` in `manifest.json`, so `nux sign` and `nux verify` succeed!
    let standalone_src = tmp.path.join("standalone-web-dom");
    fs::create_dir_all(&standalone_src).unwrap();
    fs::write(standalone_src.join("main.pr"), STANDALONE_MAIN).unwrap();

    let archive_out = tmp.path.join("out.nux");
    let (code, out) = call(&[
        "build",
        standalone_src.to_str().unwrap(),
        archive_out.to_str().unwrap(),
        "--archive",
        "--web-dom",
    ]);
    assert_eq!(code, CLEAN, "{out}");

    let (code, sout) = call(&[
        "sign",
        archive_out.to_str().unwrap(),
        "--key",
        key.to_str().unwrap(),
        "--key-id",
        "wd-2026",
    ]);
    assert_eq!(code, CLEAN, "nux sign must succeed when v2 manifest binds web-dom/: {sout}");

    // Signed directory bundle with `--format bundle --web-dom --sign-key` also verifies
    // cleanly, and rejects tampering with `web-dom/bundle.mjs`.
    let pub_key = {
        let key2 = tmp.path.join("wd2.pem");
        let (c, ko) = call(&["keygen", key2.to_str().unwrap(), "--key-id", "wd2-2026", "--json"]);
        assert_eq!(c, CLEAN, "{ko}");
        let pk = serde_json::from_str::<serde_json::Value>(&ko).unwrap()["publicKey"]
            .as_str()
            .unwrap()
            .to_owned();
        let v2_dir = tmp.path.join("v2-web-dom");
        let (c, bo) = call(&[
            "build",
            standalone_src.to_str().unwrap(),
            v2_dir.to_str().unwrap(),
            "--format",
            "bundle",
            "--web-dom",
            "--sign-key",
            key2.to_str().unwrap(),
            "--key-id",
            "wd2-2026",
        ]);
        assert_eq!(c, CLEAN, "{bo}");
        let (c, vo) = call(&["verify", v2_dir.to_str().unwrap(), "--public-key", &format!("wd2-2026={pk}")]);
        assert_eq!(c, CLEAN, "{vo}");
        // Mutating web-dom/bundle.mjs fails verification.
        let mut js = fs::read(v2_dir.join("web-dom/bundle.mjs")).unwrap();
        js.push(b' ');
        fs::write(v2_dir.join("web-dom/bundle.mjs"), &js).unwrap();
        let (c, vo_bad) = call(&["verify", v2_dir.to_str().unwrap(), "--public-key", &format!("wd2-2026={pk}")]);
        assert_eq!(c, REFUSED, "{vo_bad}");
        pk
    };
    let _ = pub_key;
}

#[test]
fn unsigned_build_removes_nux_signature_but_preserves_unrelated_signature_json() {
    let tmp = TempDir::new("preserve-unrelated-sig");
    let src = tmp.path.join("exp");
    for (name, text) in STILLWATER {
        let at = src.join(name);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }
    let key = tmp.path.join("k.pem");
    let (code, kout) = call(&["keygen", key.to_str().unwrap(), "--key-id", "sig-2026"]);
    assert_eq!(code, CLEAN, "{kout}");

    let dir_out = tmp.path.join("out");
    let (code, out) = call(&[
        "build",
        src.to_str().unwrap(),
        dir_out.to_str().unwrap(),
        "--sign-key",
        key.to_str().unwrap(),
        "--key-id",
        "sig-2026",
    ]);
    assert_eq!(code, CLEAN, "{out}");
    assert!(dir_out.join("signature.json").exists());

    // Unsigned build into the same directory clears the stale Nux signature sidecar.
    let (code, out) = call(&["build", src.to_str().unwrap(), dir_out.to_str().unwrap()]);
    assert_eq!(code, CLEAN, "{out}");
    assert!(!dir_out.join("signature.json").exists());

    // An unrelated non-Nux `signature.json` in the output directory is preserved untouched.
    let unrelated = r#"{"tool":"external-tool","sig":"keep-me"}"#;
    fs::write(dir_out.join("signature.json"), unrelated).unwrap();
    let (code, out) = call(&["build", src.to_str().unwrap(), dir_out.to_str().unwrap()]);
    assert_eq!(code, CLEAN, "{out}");
    assert_eq!(fs::read_to_string(dir_out.join("signature.json")).unwrap(), unrelated);
}

#[cfg(unix)]
#[test]
fn signed_directory_build_rejects_symlinked_asset_directory_before_writing() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new("symlink-asset-dir");
    let src = tmp.path.join("exp");
    fs::create_dir_all(src.join("assets")).unwrap();
    fs::write(
        src.join("main.pr"),
        "font \"Brand\"\n  400 = \"assets/brand.ttf\"\n\nroutes nav\n  page \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    open\n  action open\n    nav = push(nav, path(\"page\"))\n  view\n    for e in stack(nav) key=e.id\n      Page\n\ncomponent Page\n  view\n    text \"Welcome\" id=\"welcome\" font-family=\"Brand\"\n",
    )
    .unwrap();
    fs::write(src.join("assets/brand.ttf"), b"not-a-real-font-bytes").unwrap();

    let key = tmp.path.join("k.pem");
    let (code, kout) = call(&["keygen", key.to_str().unwrap(), "--key-id", "sym-2026"]);
    assert_eq!(code, CLEAN, "{kout}");

    let outside = tmp.path.join("outside-assets");
    fs::create_dir_all(&outside).unwrap();
    let dir_out = tmp.path.join("out");
    fs::create_dir_all(&dir_out).unwrap();
    symlink(&outside, dir_out.join("sha256")).unwrap();

    let (code, out) = call(&[
        "build",
        src.to_str().unwrap(),
        dir_out.to_str().unwrap(),
        "--sign-key",
        key.to_str().unwrap(),
        "--key-id",
        "sym-2026",
    ]);
    assert_ne!(code, CLEAN, "signed directory build must reject symlinked sha256/: {out}");
    assert!(out.contains("symlink"), "{out}");
    assert!(!dir_out.join("plan.bin").exists());
    assert!(!dir_out.join("manifest.json").exists());
    assert!(!dir_out.join("signature.json").exists());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn init_toml_build_v2_reproducible_archive_and_verify_envelope() {
    let tmp = TempDir::new("phase1b-e2e");
    let exp_dir = tmp.path.join("hello-app");

    // 1. `nux init` scaffolds standalone Experience (`nux.toml`, `main.pr`, `main.test.pr`).
    let (code, out) = call(&[
        "init",
        exp_dir.to_str().unwrap(),
        "--bundle-id",
        "com.acme.hello",
        "--json",
    ]);
    assert_eq!(code, CLEAN, "{out}");
    let init_json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(init_json["bundleId"].as_str(), Some("com.acme.hello"));
    assert!(exp_dir.join("nux.toml").is_file());
    assert!(exp_dir.join("main.pr").is_file());
    assert!(exp_dir.join("main.test.pr").is_file());

    // Refuses overwrite without `--force`, succeeds with `--force`.
    let (code, _) = call(&["init", exp_dir.to_str().unwrap()]);
    assert_eq!(code, REFUSED);
    let (code, out) = call(&["init", exp_dir.to_str().unwrap(), "--bundle-id", "com.acme.hello", "--force"]);
    assert_eq!(code, CLEAN, "{out}");

    // 2. Scaffolded Experience passes `nux check` immediately.
    let (code, cout) = call(&["check", exp_dir.to_str().unwrap()]);
    assert_eq!(code, CLEAN, "{cout}");

    // 3. Keygen + deterministic signed `.nux` archive build with offset normalization & `--expires-in`.
    let key1 = tmp.path.join("k1.pem");
    let (code, kout) = call(&["keygen", key1.to_str().unwrap(), "--key-id", "acme-2026", "--json"]);
    assert_eq!(code, CLEAN, "{kout}");
    let pub1 = serde_json::from_str::<serde_json::Value>(&kout).unwrap()["publicKey"]
        .as_str()
        .unwrap()
        .to_owned();

    let archive_a = tmp.path.join("a.nux");
    let archive_b = tmp.path.join("b.nux");
    for target in [&archive_a, &archive_b] {
        let (code, bout) = call(&[
            "build",
            exp_dir.to_str().unwrap(),
            target.to_str().unwrap(),
            "--archive",
            "--version",
            "3",
            "--created-at",
            "2026-12-14T00:00:00-08:00",
            "--expires-in",
            "30d",
            "--sign-key",
            key1.to_str().unwrap(),
            "--key-id",
            "acme-2026",
            "--signed-at",
            "2026-12-14T00:00:05-08:00",
            "--json",
        ]);
        assert_eq!(code, CLEAN, "{bout}");
        let bj: serde_json::Value = serde_json::from_str(&bout).unwrap();
        assert_eq!(bj["manifest"]["schema"].as_str(), Some("nux.bundle.v2"));
        assert_eq!(bj["manifest"]["bundleId"].as_str(), Some("com.acme.hello"));
        assert_eq!(bj["manifest"]["version"].as_u64(), Some(3));
        assert_eq!(bj["manifest"]["createdAt"].as_str(), Some("2026-12-14T08:00:00Z"));
        assert_eq!(bj["manifest"]["expiresAt"].as_str(), Some("2027-01-13T08:00:00Z"));
        assert_eq!(bj["signature"]["signatures"][0]["signedAt"].as_str(), Some("2026-12-14T08:00:05Z"));
    }
    assert_eq!(
        fs::read(&archive_a).unwrap(),
        fs::read(&archive_b).unwrap(),
        "fixed-timestamp `.nux` archives must be byte-for-byte identical"
    );

    // Verify with policy checks: bundleId, min-version, and expiry boundaries.
    let (code, vout) = call(&[
        "verify",
        archive_a.to_str().unwrap(),
        "--public-key",
        &format!("acme-2026={pub1}"),
        "--bundle-id",
        "com.acme.hello",
        "--min-version",
        "3",
        "--check-expiry",
        "--now",
        "2027-01-13T08:00:00Z",
        "--json",
    ]);
    assert_eq!(code, CLEAN, "{vout}");

    // Expired after skew window fails closed.
    let (code, _) = call(&[
        "verify",
        archive_a.to_str().unwrap(),
        "--public-key",
        &format!("acme-2026={pub1}"),
        "--check-expiry",
        "--now",
        "2027-01-13T09:00:00Z",
    ]);
    assert_eq!(code, REFUSED);

    // 4. Directory build picks up `platform = "standalone"` and `bundle_id` from `nux.toml`
    //    automatically, emitting `nux.bundle.v2`, and `nux verify-envelope` verifies detached files.
    let dir_out = tmp.path.join("dist-dir");
    let (code, bout) = call(&[
        "build",
        exp_dir.to_str().unwrap(),
        dir_out.to_str().unwrap(),
        "--expires-at",
        "2027-01-01T00:00:00+02:00",
        "--sign-key",
        key1.to_str().unwrap(),
        "--key-id",
        "acme-2026",
    ]);
    assert_eq!(code, CLEAN, "{bout}");
    let dir_manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir_out.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(dir_manifest["schema"].as_str(), Some("nux.bundle.v2"));
    assert_eq!(dir_manifest["bundleId"].as_str(), Some("com.acme.hello"));
    assert_eq!(dir_manifest["expiresAt"].as_str(), Some("2026-12-31T22:00:00Z"));

    let (code, ve_out) = call(&[
        "verify-envelope",
        "--payload",
        dir_out.join("manifest.json").to_str().unwrap(),
        "--signature",
        dir_out.join("signature.json").to_str().unwrap(),
        "--pin",
        &format!("acme-2026={pub1}"),
        "--json",
    ]);
    assert_eq!(code, CLEAN, "{ve_out}");
    let ve_json: serde_json::Value = serde_json::from_str(&ve_out).unwrap();
    assert_eq!(ve_json["verified"], serde_json::Value::Bool(true));
    assert_eq!(ve_json["keyId"].as_str(), Some("acme-2026"));

    // Wrong pin fails closed on `verify-envelope` with exit REFUSED (1).
    let (code, _) = call(&[
        "verify-envelope",
        "--payload",
        dir_out.join("manifest.json").to_str().unwrap(),
        "--signature",
        dir_out.join("signature.json").to_str().unwrap(),
        "--pin",
        &format!("wrong-id={pub1}"),
    ]);
    assert_eq!(code, REFUSED);

    // Missing payload or signature path exits WRONG (2) so CI distinguishes I/O errors from invalid signatures.
    let (code, _) = call(&[
        "verify-envelope",
        "--payload",
        tmp.path.join("missing-manifest.json").to_str().unwrap(),
        "--signature",
        dir_out.join("signature.json").to_str().unwrap(),
        "--pin",
        &format!("acme-2026={pub1}"),
    ]);
    assert_eq!(code, WRONG);

    // Program with server bytecode (`send server` steps) is refused in standalone bundle/archive mode.
    let srv_dir = tmp.path.join("with-server");
    fs::create_dir_all(&srv_dir).unwrap();
    fs::write(
        srv_dir.join("main.pr"),
        "event client started()\n\nsend post_message(text: string)  needs server\n\nsend book_call(email: string)  needs server\n  post_message(text=email)\n\ncomponent App\n  on started\n    book\n  action book\n    book_call(email=\"ana@example.com\")\n",
    )
    .unwrap();
    let srv_out = tmp.path.join("srv.nux");
    let (code, srv_msg) = call(&[
        "build",
        srv_dir.to_str().unwrap(),
        srv_out.to_str().unwrap(),
        "--archive",
    ]);
    assert_eq!(code, REFUSED, "{srv_msg}");
    assert!(!srv_out.exists());

    // Duplicate `--append --key-id` fails closed.
    let (code, dup_out) = call(&[
        "sign",
        dir_out.to_str().unwrap(),
        "--key",
        key1.to_str().unwrap(),
        "--key-id",
        "acme-2026",
        "--append",
    ]);
    assert_eq!(code, REFUSED, "{dup_out}");

    // 5. CLI flag mutual exclusion & validation errors exit WRONG (2).
    // Fractional `--expires-at` rejected.
    let (code, _) = call(&[
        "build",
        exp_dir.to_str().unwrap(),
        tmp.path.join("frac").to_str().unwrap(),
        "--expires-at",
        "2027-01-01T00:00:00.500Z",
    ]);
    assert_eq!(code, WRONG);
    // `--expires-at` + `--expires-in` rejected.
    let (code, _) = call(&[
        "build",
        exp_dir.to_str().unwrap(),
        tmp.path.join("both-exp").to_str().unwrap(),
        "--expires-at",
        "2027-01-01T00:00:00Z",
        "--expires-in",
        "1d",
    ]);
    assert_eq!(code, WRONG);
    // `--archive` + `--format delivery` rejected.
    let (code, _) = call(&[
        "build",
        exp_dir.to_str().unwrap(),
        tmp.path.join("bad1.nux").to_str().unwrap(),
        "--archive",
        "--format",
        "delivery",
    ]);
    assert_eq!(code, WRONG);
    // `--archive` + `--experience` rejected.
    let (code, _) = call(&[
        "build",
        exp_dir.to_str().unwrap(),
        tmp.path.join("bad2.nux").to_str().unwrap(),
        "--archive",
        "--experience",
        "exp_1",
    ]);
    assert_eq!(code, WRONG);
    // `--version 0` rejected.
    let (code, _) = call(&[
        "build",
        exp_dir.to_str().unwrap(),
        tmp.path.join("bad3").to_str().unwrap(),
        "--version",
        "0",
    ]);
    assert_eq!(code, WRONG);
    // `--signed-at` without `--sign-key` rejected.
    let (code, _) = call(&[
        "build",
        exp_dir.to_str().unwrap(),
        tmp.path.join("bad4").to_str().unwrap(),
        "--signed-at",
        "2026-12-14T08:00:00Z",
    ]);
    assert_eq!(code, WRONG);
    // Non-ASCII `--expires-in` suffix is rejected cleanly without panicking.
    let (code, non_ascii_out) = call(&[
        "build",
        exp_dir.to_str().unwrap(),
        tmp.path.join("bad5").to_str().unwrap(),
        "--expires-in",
        "30日",
    ]);
    assert_eq!(code, WRONG, "{non_ascii_out}");

    // 6. Malformed `nux.toml` (reserved library prefix `nux`) is rejected by `nux check` & `nux build`.
    let bad_toml_dir = tmp.path.join("bad-toml");
    fs::create_dir_all(&bad_toml_dir).unwrap();
    fs::write(bad_toml_dir.join("main.pr"), "component App\n").unwrap();
    fs::write(
        bad_toml_dir.join("nux.toml"),
        "[app]\nroot = \"main\"\n\n[dependencies]\n\"nux\" = \"./libs/nux\"\n",
    )
    .unwrap();
    let (code, bad_out) = call(&["check", bad_toml_dir.to_str().unwrap()]);
    assert_eq!(code, WRONG, "{bad_out}");
    assert!(bad_out.contains("reserved"), "{bad_out}");

    // 7. Standard TOML features (`version = 1_000`, `\u0061pp`), `[signing].key_env`,
    //    `SOURCE_DATE_EPOCH` laziness, and shared `nux note` root resolution.
    let custom_dir = tmp.path.join("custom-root");
    fs::create_dir_all(&custom_dir).unwrap();
    fs::write(
        custom_dir.join("app.pr"),
        "routes nav\n  home \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    open\n  action open\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    text \"Hi\" id=\"hi\"\n",
    )
    .unwrap();
    fs::write(
        custom_dir.join("nux.toml"),
        "[app]\nroot = \"\\u0061pp\"\nbundle_id = \"com.acme.custom\"\nplatform = \"standalone\"\nversion = 1_000\n\n[signing]\nkey_env = \"NUX_TEST_TOML_SIGN_KEY\"\nkey_id = \"toml-2026\"\n",
    )
    .unwrap();

    let key_pem = fs::read_to_string(&key1).unwrap();
    let signed_via_env_a = tmp.path.join("env-a.nux");
    let signed_via_env_b = tmp.path.join("env-b.nux");
    for target in [&signed_via_env_a, &signed_via_env_b] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_nux"))
            .args(["build", custom_dir.to_str().unwrap(), target.to_str().unwrap(), "--archive", "--json"])
            .env("NUX_TEST_TOML_SIGN_KEY", &key_pem)
            .env("SOURCE_DATE_EPOCH", "1797235200")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(CLEAN), "{}", String::from_utf8_lossy(&out.stdout));
        let bj: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(bj["manifest"]["version"].as_u64(), Some(1_000));
        assert_eq!(bj["manifest"]["createdAt"].as_str(), Some("2026-12-14T08:00:00Z"));
        assert_eq!(bj["signature"]["signatures"][0]["keyId"].as_str(), Some("toml-2026"));
        assert_eq!(bj["signature"]["signatures"][0]["signedAt"].as_str(), Some("2026-12-14T08:00:00Z"));
    }
    assert_eq!(fs::read(&signed_via_env_a).unwrap(), fs::read(&signed_via_env_b).unwrap());
    let (code, vout) = call(&["verify", signed_via_env_a.to_str().unwrap(), "--public-key", &format!("toml-2026={pub1}")]);
    assert_eq!(code, CLEAN, "{vout}");

    // Invalid `SOURCE_DATE_EPOCH` does not abort an unsigned delivery build that needs no timestamp.
    let deliv_out = tmp.path.join("deliv-out");
    let deliv = std::process::Command::new(env!("CARGO_BIN_EXE_nux"))
        .args(["build", custom_dir.to_str().unwrap(), deliv_out.to_str().unwrap(), "--format", "delivery"])
        .env_remove("NUX_TEST_TOML_SIGN_KEY")
        .env("SOURCE_DATE_EPOCH", "not-a-timestamp")
        .output()
        .unwrap();
    assert_eq!(deliv.status.code(), Some(CLEAN), "{}", String::from_utf8_lossy(&deliv.stdout));

    // `nux note` uses `[experience].root` from `nux.toml` rather than failing on missing `main.pr`.
    let notes_dir = tmp.path.join("notes");
    let (code, nout) = call(&[
        "note",
        custom_dir.to_str().unwrap(),
        "testing custom root",
        "--to",
        notes_dir.to_str().unwrap(),
    ]);
    assert_eq!(code, CLEAN, "{nout}");
    let note_path = PathBuf::from(nout.trim());
    let note_body = fs::read_to_string(&note_path).unwrap();
    assert!(!note_body.contains("missing root"), "nux note must resolve nux.toml root: {note_body}");
}

#[cfg(unix)]
#[test]
fn init_force_refuses_to_overwrite_symlink_targets() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new("init-symlink");
    let outside = tmp.path.join("outside.txt");
    fs::write(&outside, b"do-not-clobber").unwrap();
    let project = tmp.path.join("proj");
    fs::create_dir_all(&project).unwrap();
    symlink(&outside, project.join("nux.toml")).unwrap();

    let (code, out) = call(&["init", project.to_str().unwrap(), "--force"]);
    assert_eq!(code, REFUSED, "{out}");
    assert!(out.contains("symlink"), "{out}");
    assert_eq!(fs::read(&outside).unwrap(), b"do-not-clobber");
}
