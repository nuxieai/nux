//! What a host stores of a built folder ([`primer_folder::publication`]): the
//! plan, the views and each file the views draw, named by the SHA-256 of
//! its bytes, and the manifest a phone reads.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::fs;
use std::path::PathBuf;

use primer_compile::{Asset, AssetKind, Header, TestKind};
use primer_folder::{Built, Compiled, DrawnKind, Folder, MANIFEST_SCHEMA, ROOT, Role, Stored, Unread, compile, publication};
use primer_plan::{Plan, Provides, SceneAsset, Tables, decode_plan};
use sha2::{Digest, Sha256};

const HEADER: Header<'static> = Header { app: "app", experience: "publication", version: 1 };

/// A root that shows a page with a picture and a text in a font of the
/// folder, and a text in the platform's face.
const MAIN: &str = "font \"Brand\"
  400 = \"assets/brand.ttf\"

routes nav
  page \"/\"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path(\"page\"))
  view
    for e in stack(nav) key=e.id
      Page

component Page
  view
    column
      image \"assets/hero.png\" id=\"hero\" width=320
      text \"Welcome\" id=\"welcome\" font-family=\"Brand\"
      text \"Hello\" id=\"plain\"
";

/// The folder's other files, as the compiler takes them.
const ASSETS: [Asset<'static>; 2] = [
    Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 0 },
    Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 640, height: 320 }, bytes: 3 },
];

/// SHA-256 of `abc` and of no bytes: the test vectors of FIPS 180-2.
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const NOTHING: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn built() -> Built {
    let files = [("main.pr", MAIN)];
    match compile(&Folder { root: "main", header: HEADER, files: &files, assets: &ASSETS, drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    }
}

/// The picture's bytes are `abc`, the font's are none.
fn read(path: &str) -> Result<Vec<u8>, String> {
    match path {
        "assets/hero.png" => Ok(b"abc".to_vec()),
        "assets/brand.ttf" => Ok(Vec::new()),
        other => Err(format!("{other} is not in the folder")),
    }
}

/// Each file the views draw is stored once, by its path in the folder, in
/// the order the views number them, named by the SHA-256 of its bytes; the
/// face the platform fills is no file. The plan and the views are the
/// bytes the build wrote. Oracle: the FIPS 180-2 vectors, and the views'
/// own list of what they draw ([`Built::scene_assets`]).
#[test]
fn each_file_the_views_draw_is_stored_by_its_hash() {
    let built = built();
    let stored = publication(&built, read).unwrap();
    assert_eq!(stored.plan.bytes, built.plan);
    assert_eq!(stored.server, None);
    let drawn_by_views: Vec<&str> = built
        .scene_assets
        .iter()
        .filter_map(|asset| match asset {
            SceneAsset::Picture { path, .. }
            | SceneAsset::Font { path }
            | SceneAsset::Video { path, .. }
            | SceneAsset::Script { path }
            | SceneAsset::Shader { path }
            | SceneAsset::Model3d { path }
            | SceneAsset::Audio { path } => Some(path.as_str()),
            SceneAsset::PlatformFont { .. } => None,
        })
        .collect();
    assert!(built.scene_assets.iter().any(|asset| matches!(asset, SceneAsset::PlatformFont { .. })), "{:?}", built.scene_assets);
    assert_eq!(stored.drawn.iter().map(|drawn| drawn.path.as_str()).collect::<Vec<_>>(), drawn_by_views);
    let picture = stored.drawn.iter().find(|drawn| drawn.path == "assets/hero.png").unwrap();
    assert_eq!((picture.kind, picture.content_type, picture.file.sha256.as_str(), picture.file.bytes.as_slice()), (DrawnKind::Picture, "image/png", ABC, b"abc".as_slice()));
    let font = stored.drawn.iter().find(|drawn| drawn.path == "assets/brand.ttf").unwrap();
    assert_eq!((font.kind, font.content_type, font.file.sha256.as_str(), font.file.bytes.len()), (DrawnKind::Font, "font/ttf", NOTHING, 0));
    assert_eq!(Stored::of(b"abc".to_vec()).sha256, ABC);
}

/// The first file the host cannot read stops it, named with what the host
/// said.
#[test]
fn a_file_the_host_cannot_read_is_named() {
    let unread = publication(&built(), |path| if path == "assets/hero.png" { Err("gone".to_owned()) } else { read(path) }).unwrap_err();
    assert_eq!(unread, Unread { path: "assets/hero.png".to_owned(), error: "gone".to_owned() });
}

/// The manifest names the schema, the plan, the views and each drawn
/// file, each where the host keeps it, by its hash and size. Oracle: the
/// shape `nuxie.nux-publication.v1` a phone reads, written out by hand.
#[test]
fn the_manifest_names_every_file_where_the_host_keeps_it() {
    let stored = publication(&built(), read).unwrap();
    let key = |role: Role, file: &Stored| match role {
        Role::Plan => "plan.bin".to_owned(),
        Role::Drawn => format!("sha256/{}", file.sha256),
    };
    let entry = |name: &str, file: &Stored| format!("{{\"key\":\"{name}\",\"sha256\":\"{}\",\"sizeBytes\":{}}}", file.sha256, file.bytes.len());
    let asset = |path: &str| match path {
        "assets/hero.png" => format!("{{\"path\":\"assets/hero.png\",\"kind\":\"picture\",\"key\":\"sha256/{ABC}\",\"sha256\":\"{ABC}\",\"sizeBytes\":3,\"contentType\":\"image/png\"}}"),
        _ => format!("{{\"path\":\"assets/brand.ttf\",\"kind\":\"font\",\"key\":\"sha256/{NOTHING}\",\"sha256\":\"{NOTHING}\",\"sizeBytes\":0,\"contentType\":\"font/ttf\"}}"),
    };
    let assets: Vec<String> = stored.drawn.iter().map(|drawn| asset(&drawn.path)).collect();
    let expected = format!(
        "{{\"schema\":\"{MANIFEST_SCHEMA}\",\"plan\":{},\"assets\":[{}]}}\n",
        entry("plan.bin", &stored.plan),
        assets.join(",")
    );
    assert_eq!(MANIFEST_SCHEMA, "nuxie.nux-publication.v1");
    assert_eq!(stored.manifest(key), expected);
}

/// A video file and its poster picture are stored with their content types
/// (`video/mp4`, `video/quicktime`, `video/webm` and `image/png`) and named
/// in the manifest with `kind` `"video"` and `"picture"`.
#[test]
fn video_files_are_stored_with_their_content_types() {
    let source = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page

component Page
  view
    column
      video \"assets/intro.mp4\" poster=\"assets/hero.png\" autoplay=true muted=true loop=true width=320 height=180
      video \"assets/alt.mov\" width=160 height=90
      video \"assets/alt.webm\" width=160 height=90
";
    let assets = [
        Asset { path: "assets/alt.mov", kind: AssetKind::Video { width: 640, height: 360 }, bytes: 3 },
        Asset { path: "assets/alt.webm", kind: AssetKind::Video { width: 800, height: 450 }, bytes: 3 },
        Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 640, height: 320 }, bytes: 3 },
        Asset { path: "assets/intro.mp4", kind: AssetKind::Video { width: 1280, height: 720 }, bytes: 3 },
    ];
    let files = [("main.pr", source)];
    let built = match compile(&Folder { root: "main", header: HEADER, files: &files, assets: &assets, drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    let stored = publication(&built, |_| Ok(b"abc".to_vec())).unwrap();
    let summary: Vec<(&str, DrawnKind, &str, &str)> = stored
        .drawn
        .iter()
        .map(|d| (d.path.as_str(), d.kind, d.kind.name(), d.content_type))
        .collect();
    assert_eq!(
        summary,
        [
            ("assets/hero.png", DrawnKind::Picture, "picture", "image/png"),
            ("assets/intro.mp4", DrawnKind::Video, "video", "video/mp4"),
            ("assets/alt.mov", DrawnKind::Video, "video", "video/quicktime"),
            ("assets/alt.webm", DrawnKind::Video, "video", "video/webm"),
        ]
    );
}

/// The compiler's fixtures, beside this crate.
fn fixtures() -> PathBuf {
    let crate_dir = PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")));
    crate_dir.parent().expect("the folder of the crates").join("primer-compile/fixtures")
}

/// Every `.pr` file of the fixture folder `name`, by its path in the
/// folder, in the order of the paths.
fn fixture(name: &str) -> Vec<(String, String)> {
    let at = fixtures().join(name);
    let mut files: Vec<(String, String)> = fs::read_dir(&at)
        .unwrap_or_else(|error| panic!("{}: {error}", at.display()))
        .map(|entry| entry.expect("an entry").file_name().into_string().expect("a UTF-8 name"))
        .filter(|path| path.ends_with(".pr"))
        .map(|path| {
            let text = fs::read_to_string(at.join(&path)).unwrap_or_else(|error| panic!("{path}: {error}"));
            (path, text)
        })
        .collect();
    files.sort();
    files
}

fn built_fixture(name: &str, files: &[(&str, &str)]) -> Built {
    match compile(&Folder { root: ROOT, header: HEADER, files, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{name}: {}", refused.text(files)),
    }
}

/// A plan loaded from its bytes by a host that performs every extern it
/// names: the server program as the server loads it, the plan with its
/// features as a phone does.
fn loaded(bytes: &[u8], server: bool) -> Plan {
    let tables = decode_plan(bytes).unwrap();
    let externs = |t: &Tables| t.externs.iter().map(|row| (t.string(row.name).unwrap_or_default().to_owned(), row.place)).collect::<Vec<_>>();
    let provides = if server {
        Provides::nothing().performing(externs(&tables)).on_server()
    } else {
        Provides::new(tables.features.iter().map(|row| tables.string(row.name).unwrap_or_default().to_owned())).performing(externs(&tables))
    };
    Plan::load(tables, &provides).unwrap()
}

/// The server program's entry names where the host keeps it, the SHA-256
/// of its bytes and their size, in the shape the manifest gives the plan;
/// a program with no server program has none. Its bytes, loaded as the
/// server loads a plan, run the connector's `call` tests, and they pass.
/// Oracle: the SHA-256 of the bytes worked out here with `sha2`, and the
/// connector's own `call` tests, which `nux check` passes.
#[test]
fn the_server_program_is_named_where_the_host_keeps_it() {
    let owned = fixture("connector");
    let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let built = built_fixture("connector", &files);
    let bytes = built.server.clone().expect("the connector's sends have steps");
    let stored = publication(&built, read).unwrap();
    let sha256: String = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    let entry = stored.server_file(|file| format!("server/{}.bin", file.sha256));
    assert_eq!(entry, Some(format!("{{\"key\":\"server/{sha256}.bin\",\"sha256\":\"{sha256}\",\"sizeBytes\":{}}}", bytes.len())));
    assert_eq!(stored.server.as_ref().map(|server| &server.bytes), Some(&bytes));

    let (plan, server) = (loaded(&stored.plan.bytes, false), loaded(&bytes, true));
    assert_eq!(plan.tables().header.kind, primer_plan::PlanKind::Experience);
    assert_eq!(server.tables().header.kind, primer_plan::PlanKind::Server);
    let calls: Vec<_> = built.tests.iter().filter(|test| matches!(test.kind, TestKind::Call { .. })).collect();
    assert_eq!(calls.len(), 2, "the connector has two `call` tests");

    let owned = fixture("stillwater");
    let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let stillwater = publication(&built_fixture("stillwater", &files), read).unwrap();
    assert_eq!(stillwater.server_file(|file| file.sha256.clone()), None);
}

/// The events a program starts on, on the phone, are the events its root
/// names on its `on` lines. Oracle: each fixture's source, copied here.
#[test]
fn a_program_starts_on_the_events_its_root_names() {
    for (name, events) in [("stillwater", ["onboarding_completed"]), ("phone-starts", ["tapped"]), ("connector", ["offer_requested"])] {
        let owned = fixture(name);
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        assert_eq!(built_fixture(name, &files).starts(), events, "{name}");
    }
    assert_eq!(built().starts(), ["opened"]);
}

/// The files the views draw, in the order a publication stores them.
/// Oracle: the views' own list of what they draw ([`Built::scene_assets`]).
#[test]
fn the_files_the_views_draw_are_listed_in_order() {
    let built = built();
    let stored = publication(&built, read).unwrap();
    assert_eq!(built.drawn_files(), stored.drawn.iter().map(|drawn| drawn.path.as_str()).collect::<Vec<_>>());
    let mut paths = built.drawn_files();
    paths.sort_unstable();
    assert_eq!(paths, ["assets/brand.ttf", "assets/hero.png"]);
}

/// The header every host compiles with names the Experience and nothing
/// else. Oracle: the Experience's id handed in.
#[test]
fn the_header_names_the_experience_alone() {
    let header = primer_folder::header("exp_x");
    assert_eq!((header.app, header.experience, header.version), ("", "exp_x", 0));
}

/// Canvas `.luau` scripts and `.wgsl` shaders are compiled into enveloped
/// runtime payloads (`[0]` + Luau bytecode, `[0]` + multi-target RSTB v4)
/// with `application/octet-stream`, and invalid Luau or WGSL fails cleanly.
#[test]
fn canvas_scripts_and_shaders_compile_to_enveloped_runtime_payloads() {
    let main = "\
use canvas from \"nux/graphics\"

routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page

component Page
  view
    column
      canvas \"scripts/aurora.luau\" width=200 height=120 speed=1.5
";
    let script = "\
type Inputs = {
  speed: Input<number>,
}
return function(): Node<Inputs>
  return {
    speed = 1,
    init = function(self, context)
      local _s = context:shader(\"shaders/tint.wgsl\")
      return true
    end,
    draw = function(self, renderer) end,
  }
end
";
    let shader = "\
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(index) - 1);
    let y = f32(i32(index & 1u) * 2 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(0.2, 0.4, 0.8, 1.0);
}
";
    let files = [("main.pr", main), ("scripts/aurora.luau", script)];
    let assets = [Asset { path: "shaders/tint.wgsl", kind: AssetKind::Shader, bytes: shader.len() as u64 }];
    let built = match compile(&Folder { root: "main", header: HEADER, files: &files, assets: &assets, drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    let stored = publication(&built, |path| match path {
        "scripts/aurora.luau" => Ok(script.as_bytes().to_vec()),
        "shaders/tint.wgsl" => Ok(shader.as_bytes().to_vec()),
        other => Err(format!("missing {other}")),
    })
    .unwrap();

    let shader_drawn = stored.drawn.iter().find(|d| d.path == "shaders/tint.wgsl").expect("shader drawn");
    assert_eq!(shader_drawn.kind, DrawnKind::Shader);
    assert_eq!(shader_drawn.content_type, "application/octet-stream");
    assert_eq!(shader_drawn.file.bytes.first(), Some(&0u8), "unsigned SignedContentHeader prefix");
    assert_eq!(&shader_drawn.file.bytes[1..5], &0x5253_5442u32.to_le_bytes(), "RSTB magic");
    assert_eq!(&shader_drawn.file.bytes[5..7], &4u16.to_le_bytes(), "RSTB v4");
    assert_ne!(shader_drawn.file.bytes, shader.as_bytes(), "must not publish raw WGSL text");

    let script_drawn = stored.drawn.iter().find(|d| d.path == "scripts/aurora.luau").expect("script drawn");
    assert_eq!(script_drawn.kind, DrawnKind::Script);
    assert_eq!(script_drawn.content_type, "application/octet-stream");
    assert_eq!(script_drawn.file.bytes.first(), Some(&0u8), "unsigned SignedContentHeader prefix");
    assert!(script_drawn.file.bytes.len() > 2);
    assert_ne!(script_drawn.file.bytes, script.as_bytes(), "must not publish raw Luau text");

    // Invalid WGSL fails publication cleanly with the shader path.
    let bad_shader = publication(&built, |path| match path {
        "scripts/aurora.luau" => Ok(script.as_bytes().to_vec()),
        "shaders/tint.wgsl" => Ok(b"this is not valid wgsl".to_vec()),
        other => Err(format!("missing {other}")),
    })
    .unwrap_err();
    assert_eq!(bad_shader.path, "shaders/tint.wgsl");

    // Invalid Luau syntax fails publication cleanly with the script path.
    let bad_script = publication(&built, |path| match path {
        "scripts/aurora.luau" => Ok(b"return function((".to_vec()),
        "shaders/tint.wgsl" => Ok(shader.as_bytes().to_vec()),
        other => Err(format!("missing {other}")),
    })
    .unwrap_err();
    assert_eq!(bad_script.path, "scripts/aurora.luau");
}

#[test]
fn built_counts_lists_every_count_event_and_sorted_deduped_windows() {
    let with_counts = "\
use app_opened from \"nux/app\"
use count from \"nuxie/person\"

component App
  resource shown = count(\"offer_shown\")
  resource closed_week = count(\"offer_closed\", within=7d)
  resource closed_day = count(\"offer_closed\", within=1d)
  resource closed_week_again = count(\"offer_closed\", within=7d)
  on app_opened
    begin
  action begin
    if shown < 3 and closed_week == 0 and closed_day == 0 and closed_week_again == 0
      exit
";
    let files = [("main.pr", with_counts)];
    let built = match compile(&Folder { root: "main", header: HEADER, files: &files, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    assert_eq!(
        built.counts(),
        std::collections::BTreeMap::from([
            ("offer_closed".to_owned(), vec![86_400_000_i64, 604_800_000_i64]),
            ("offer_shown".to_owned(), vec![]),
        ])
    );

    let without_counts = "\
use app_opened from \"nux/app\"

component App
  on app_opened
    begin
  action begin
    exit
";
    let files = [("main.pr", without_counts)];
    let built = match compile(&Folder { root: "main", header: HEADER, files: &files, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    assert_eq!(built.counts(), std::collections::BTreeMap::new());
}

#[test]
fn publication_validates_glb_container_and_rejects_corrupt_models() {
    let source = "\
use model3d from \"nux/graphics\"

routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page

component Page
  view
    column
      model3d \"assets/trophy.glb\" width=200 height=200
";
    let mut bin = Vec::new();
    for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bin.extend_from_slice(&f.to_le_bytes());
    }
    let gltf_json = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
        bin.len()
    );
    let mut json = gltf_json.into_bytes();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut valid_glb = Vec::with_capacity(total);
    valid_glb.extend_from_slice(b"glTF");
    valid_glb.extend_from_slice(&2u32.to_le_bytes());
    valid_glb.extend_from_slice(&(total as u32).to_le_bytes());
    valid_glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    valid_glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    valid_glb.extend_from_slice(&json);
    valid_glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    valid_glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    valid_glb.extend_from_slice(&bin);

    let assets = [Asset { path: "assets/trophy.glb", kind: AssetKind::Model3d, bytes: valid_glb.len() as u64 }];
    let files = [("main.pr", source)];
    let built = match compile(&Folder { root: "main", header: HEADER, files: &files, assets: &assets, drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };

    // Valid GLB publishes cleanly with `model/gltf-binary`.
    let stored = publication(&built, |_| Ok(valid_glb.clone())).expect("valid GLB must publish");
    let model = stored.drawn.iter().find(|d| d.path == "assets/trophy.glb").expect("model drawn");
    assert_eq!(model.kind, DrawnKind::Model3d);
    assert_eq!(model.content_type, "model/gltf-binary");

    // Corrupt non-GLB bytes are rejected.
    let err_magic = publication(&built, |_| Ok(b"not a glb container at all".to_vec())).unwrap_err();
    assert_eq!(err_magic.path, "assets/trophy.glb");

    // Truncated trailing BIN chunk is rejected.
    let mut truncated_bin = Vec::new();
    let total_with_bad_bin = 12 + 8 + json.len() + 8 + 16;
    truncated_bin.extend_from_slice(b"glTF");
    truncated_bin.extend_from_slice(&2u32.to_le_bytes());
    truncated_bin.extend_from_slice(&(total_with_bad_bin as u32).to_le_bytes());
    truncated_bin.extend_from_slice(&(json.len() as u32).to_le_bytes());
    truncated_bin.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    truncated_bin.extend_from_slice(&json);
    truncated_bin.extend_from_slice(&100u32.to_le_bytes()); // claims 100 bytes, only 16 remain
    truncated_bin.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    truncated_bin.extend_from_slice(&[0u8; 16]);
    let err_chunk = publication(&built, |_| Ok(truncated_bin.clone())).unwrap_err();
    assert_eq!(err_chunk.path, "assets/trophy.glb");

    // Structurally valid GLB container with invalid glTF 2.0 JSON (version 1.0)
    // is rejected identically in publication and `primer check`.
    let bad_gltf_json = b"{\"asset\":{\"version\":\"1.0\"}}";
    let bad_gltf_total = 12 + 8 + bad_gltf_json.len();
    let mut bad_gltf = Vec::with_capacity(bad_gltf_total);
    bad_gltf.extend_from_slice(b"glTF");
    bad_gltf.extend_from_slice(&2u32.to_le_bytes());
    bad_gltf.extend_from_slice(&(bad_gltf_total as u32).to_le_bytes());
    bad_gltf.extend_from_slice(&(bad_gltf_json.len() as u32).to_le_bytes());
    bad_gltf.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    bad_gltf.extend_from_slice(bad_gltf_json);
    let err_gltf = publication(&built, |_| Ok(bad_gltf.clone())).unwrap_err();
    assert_eq!(err_gltf.path, "assets/trophy.glb");

    // Valid GLB with `EXT_texture_webp` in `extensionsRequired` (and omitted `texture.source`)
    // publishes cleanly; a malformed WebP payload inside the GLB is rejected.
    const VALID_2X1_WEBP: &[u8] = &[
        0x52, 0x49, 0x46, 0x46, 0x22, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38,
        0x4c, 0x15, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x00, 0x00, 0x10, 0x0f, 0x70, 0x04, 0xbc, 0x43,
        0xc2, 0x9f, 0x67, 0xb8, 0x80, 0x31, 0xa2, 0x02, 0x11, 0xfd, 0x0f, 0x00,
    ];
    let build_webp_glb = |webp_bytes: &[u8]| -> Vec<u8> {
        let mut wbin = bin.clone();
        let img_offset = wbin.len();
        wbin.extend_from_slice(webp_bytes);
        while wbin.len() % 4 != 0 {
            wbin.push(0);
        }
        let wjson_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"extensionsUsed":["EXT_texture_webp"],"extensionsRequired":["EXT_texture_webp"],"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":{img_offset},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],"images":[{{"bufferView":1,"mimeType":"image/webp"}}],"textures":[{{"extensions":{{"EXT_texture_webp":{{"source":0}}}}}}],"materials":[{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}}}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            wbin.len(),
            webp_bytes.len()
        );
        let mut wjson = wjson_str.into_bytes();
        while wjson.len() % 4 != 0 {
            wjson.push(b' ');
        }
        let wtotal = 12 + 8 + wjson.len() + 8 + wbin.len();
        let mut out = Vec::with_capacity(wtotal);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(wtotal as u32).to_le_bytes());
        out.extend_from_slice(&(wjson.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        out.extend_from_slice(&wjson);
        out.extend_from_slice(&(wbin.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        out.extend_from_slice(&wbin);
        out
    };
    let valid_webp_glb = build_webp_glb(VALID_2X1_WEBP);
    let stored_webp = publication(&built, |_| Ok(valid_webp_glb.clone()))
        .expect("valid EXT_texture_webp GLB must publish");
    let model_webp = stored_webp.drawn.iter().find(|d| d.path == "assets/trophy.glb").expect("webp model drawn");
    assert_eq!(model_webp.content_type, "model/gltf-binary");

    let bad_webp_glb = build_webp_glb(b"RIFF\x04\x00\x00\x00WEBP");
    let err_webp = publication(&built, |_| Ok(bad_webp_glb.clone())).unwrap_err();
    assert_eq!(err_webp.path, "assets/trophy.glb");
}

#[test]
fn publication_bundles_scene3d_audio_with_mime_type_and_rejects_corrupt_headers() {
    let source = "\
use scene3d from \"nux/graphics\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    scene3d \"scripts/arena.luau\" width=320 height=200
";
    let script = "\
return function(scene: Scene3D<{}>)
  local hit = scene:audio(\"sfx/hit.wav\")
  hit:play({ volume = 0.8 })
  return {}
end
";
    let valid_wav = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x44\xac\x00\x00\x88\x58\x01\x00\x02\x00\x10\x00data\x00\x00\x00\x00";
    let assets = [Asset { path: "sfx/hit.wav", kind: AssetKind::Audio, bytes: valid_wav.len() as u64 }];
    let files = [("main.pr", source), ("scripts/arena.luau", script)];
    let built = match compile(&Folder { root: "main", header: HEADER, files: &files, assets: &assets, drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };

    let stored = publication(&built, |path| match path {
        "scripts/arena.luau" => Ok(script.as_bytes().to_vec()),
        "sfx/hit.wav" => Ok(valid_wav.to_vec()),
        other => Err(format!("unexpected path {other}")),
    })
    .expect("valid audio asset must publish");
    let audio = stored.drawn.iter().find(|d| d.path == "sfx/hit.wav").expect("audio drawn");
    assert_eq!(audio.kind, DrawnKind::Audio);
    assert_eq!(audio.content_type, "audio/wav");

    let err_bad = publication(&built, |path| match path {
        "scripts/arena.luau" => Ok(script.as_bytes().to_vec()),
        "sfx/hit.wav" => Ok(b"not a wav".to_vec()),
        other => Err(format!("unexpected path {other}")),
    })
    .unwrap_err();
    assert_eq!(err_bad.path, "sfx/hit.wav");
}

#[test]
fn bundle_manifest_v2_emits_canonical_sorted_schema_with_capabilities_and_shader_spec() {
    let source = "\
use shader from \"nux/graphics\"
use device from \"nux/app\"

routes nav
  home \"/\"

shape UserProfile
  name: string

resource client user_profile: UserProfile
event client onboarding_started(source: string, campaign: string)
send client save_onboarding(name: string)

component App
  on onboarding_started
    open

  action open(origin: string)
    save_onboarding(name=origin)
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home name=user_profile.name online=device.onLine

component Home
  props
    name: string
    online: boolean
  view
    column
      shader \"shaders/aurora.wgsl\" width=320 height=200
      text name id=\"greeting\"
";
    let wgsl = "@fragment\nfn fs_main(in: NuxVert) -> @location(0) vec4<f32> {\n  return vec4<f32>(in.uv.x, in.uv.y, 0.5, 1.0);\n}\n";
    let files = [("main.pr", source), ("shaders/aurora.wgsl", wgsl)];
    let assets = [Asset { path: "shaders/aurora.wgsl", kind: AssetKind::Shader, bytes: wgsl.len() as u64 }];
    let built = match compile(&Folder { root: "main", header: HEADER, files: &files, assets: &assets, drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    let stored = publication(&built, |path| match path {
        "shaders/aurora.wgsl" => Ok(wgsl.as_bytes().to_vec()),
        other => Err(format!("missing {other}")),
    })
    .unwrap();
    let web_dom = [primer_folder::WebDomFile {
        key: "web-dom/bundle.mjs".to_owned(),
        content_type: "text/javascript; charset=utf-8",
        file: Stored::of(b"export const x = 1;".to_vec()),
    }];
    let manifest = stored.bundle_manifest_v2(
        &built,
        |role, file| match role {
            Role::Plan => "plan.bin".to_owned(),
            Role::Drawn => format!("sha256/{}", file.sha256),
        },
        &primer_folder::BundleManifestOptions {
            bundle_id: Some("com.acme.onboarding"),
            version: Some(7),
            mode: "standalone",
            created_at: "2026-12-14T08:00:00Z",
            expires_at: Some("2027-01-13T08:00:00Z"),
            compiler_version: "0.10.0",
            compiler_commit: None,
            web_dom: &web_dom,
            ..Default::default()
        },
    );

    assert!(!manifest.ends_with('\n'), "nux.bundle.v2 must have no trailing newline");
    assert!(manifest.contains("\"schema\":\"nux.bundle.v2\""), "{manifest}");
    assert!(manifest.contains("\"bundleId\":\"com.acme.onboarding\""), "{manifest}");
    assert!(manifest.contains("\"version\":7"), "{manifest}");
    assert!(manifest.contains("\"mode\":\"standalone\""), "{manifest}");
    assert!(manifest.contains("\"createdAt\":\"2026-12-14T08:00:00Z\""), "{manifest}");
    assert!(manifest.contains("\"expiresAt\":\"2027-01-13T08:00:00Z\""), "{manifest}");
    assert!(
        manifest.contains(&format!(
            "\"minRuntime\":{{\"engineApi\":{},\"planFormat\":{}}}",
            primer_folder::ENGINE_API_VERSION,
            primer_plan::PLAN_FORMAT_VERSION
        )),
        "{manifest}"
    );
    assert!(
        manifest.contains("\"shaderSpec\":{\"geometry\":\"quad\",\"hookKind\":\"surface\",\"mode\":\"hook\"}"),
        "{manifest}"
    );
    assert!(manifest.contains("\"hasNativeShaders\":true"), "{manifest}");
    assert!(manifest.contains("\"hasScripts\":false"), "{manifest}");
    assert!(manifest.contains("\"hasModel3d\":false"), "{manifest}");
    assert!(manifest.contains("{\"kind\":\"send\",\"library\":null,\"name\":\"save_onboarding\"}"), "{manifest}");
    assert!(manifest.contains("{\"name\":\"onboarding_started\",\"params\":[\"source\",\"campaign\"]}"), "{manifest}");
    assert!(manifest.contains("{\"name\":\"user_profile\",\"type\":\"shape\"}"), "{manifest}");
    assert!(!manifest.contains("{\"name\":\"device\""), "built-in device must not appear in requiredClientResources: {manifest}");
    assert!(manifest.contains("\"webDom\":{\"files\":[{\"contentType\":\"text/javascript; charset=utf-8\",\"key\":\"web-dom/bundle.mjs\""), "{manifest}");

    assert!(manifest.contains("\"libraries\":[\"nux/app\",\"nux/graphics\"]"), "{manifest}");
    assert!(!manifest.contains("built_in"), "internal compiler prelude must not leak into libraries: {manifest}");

    // Verify EVERY JSON object (top-level and nested, including shader assets)
    // has strictly ascending ASCII keys.
    assert_all_json_object_keys_sorted(&manifest);

    // Omitting version omits `"version"` entirely (never emits `"version":null`).
    let no_ver = stored.bundle_manifest_v2(
        &built,
        |role, file| match role {
            Role::Plan => "plan.bin".to_owned(),
            Role::Drawn => format!("sha256/{}", file.sha256),
        },
        &primer_folder::BundleManifestOptions {
            bundle_id: None,
            version: None,
            mode: "standalone",
            created_at: "2026-12-14T08:00:00Z",
            expires_at: None,
            compiler_version: "0.10.0",
            compiler_commit: None,
            web_dom: &[],
            ..Default::default()
        },
    );
    assert!(no_ver.contains("\"expiresAt\":null"), "{no_ver}");
    assert!(!no_ver.contains("\"schema\":\"nux.bundle.v2\",\"version\":"), "{no_ver}");
    assert!(!no_ver.contains("\"version\":null"), "{no_ver}");
    assert!(!no_ver.contains("\"bundleId\":"), "{no_ver}");
    assert!(!no_ver.contains("\"webDom\":"), "{no_ver}");
    assert_all_json_object_keys_sorted(&no_ver);

    // An app-defined `resource client` (not from `nux/app`)
    // MUST remain listed in `requiredClientResources`.
    let custom_resource_src = "\
routes nav
  home \"/\"

shape Region
  code: string

resource client region: Region
event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home code=region.code

component Home
  props
    code: string
  view
    text code id=\"code\"
";
    let custom_files = [("main.pr", custom_resource_src)];
    let custom_built = match compile(&Folder { root: "main", header: HEADER, files: &custom_files, assets: &[], drawings: &[] }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("{}", r.text(&custom_files)),
    };
    let custom_pub = publication(&custom_built, |_| Err("none".to_owned())).unwrap();
    let custom_manifest = custom_pub.bundle_manifest_v2(
        &custom_built,
        |role, file| match role {
            Role::Plan => "plan.bin".to_owned(),
            Role::Drawn => format!("sha256/{}", file.sha256),
        },
        &primer_folder::BundleManifestOptions {
            bundle_id: None,
            version: None,
            mode: "standalone",
            created_at: "2026-12-14T08:00:00Z",
            expires_at: None,
            compiler_version: "0.10.0",
            compiler_commit: None,
            web_dom: &[],
            ..Default::default()
        },
    );
    assert!(
        custom_manifest.contains("\"requiredClientResources\":[{\"name\":\"region\",\"type\":\"shape\"}]"),
        "app-defined `resource client region` must be preserved in requiredClientResources: {custom_manifest}"
    );
    assert_all_json_object_keys_sorted(&custom_manifest);
}

/// Recursively walks compact JSON and asserts every object's keys are in strict
/// ascending ASCII order with no duplicates.
fn assert_all_json_object_keys_sorted(json: &str) {
    fn parse_str(b: &[u8], i: &mut usize) -> String {
        assert_eq!(b[*i], b'"');
        *i += 1;
        let mut s = String::new();
        while *i < b.len() {
            let c = b[*i];
            *i += 1;
            if c == b'"' {
                return s;
            }
            if c == b'\\' {
                let esc = b[*i];
                *i += 1;
                s.push(esc as char);
            } else {
                s.push(c as char);
            }
        }
        panic!("unterminated string");
    }
    fn parse_val(b: &[u8], i: &mut usize) {
        match b[*i] {
            b'{' => {
                *i += 1;
                let mut prev: Option<String> = None;
                if b[*i] == b'}' {
                    *i += 1;
                    return;
                }
                loop {
                    let k = parse_str(b, i);
                    if let Some(p) = &prev {
                        assert!(
                            p.as_bytes() < k.as_bytes(),
                            "JSON object keys out of canonical ASCII order: `{p}` before `{k}` in {}",
                            std::str::from_utf8(b).unwrap()
                        );
                    }
                    prev = Some(k);
                    assert_eq!(b[*i], b':');
                    *i += 1;
                    parse_val(b, i);
                    match b[*i] {
                        b',' => *i += 1,
                        b'}' => {
                            *i += 1;
                            return;
                        }
                        other => panic!("unexpected byte {} in object", other as char),
                    }
                }
            }
            b'[' => {
                *i += 1;
                if b[*i] == b']' {
                    *i += 1;
                    return;
                }
                loop {
                    parse_val(b, i);
                    match b[*i] {
                        b',' => *i += 1,
                        b']' => {
                            *i += 1;
                            return;
                        }
                        other => panic!("unexpected byte {} in array", other as char),
                    }
                }
            }
            b'"' => {
                let _ = parse_str(b, i);
            }
            _ => {
                while *i < b.len() && !matches!(b[*i], b',' | b'}' | b']') {
                    *i += 1;
                }
            }
        }
    }
    let bytes = json.as_bytes();
    let mut i = 0usize;
    parse_val(bytes, &mut i);
    assert_eq!(i, bytes.len(), "trailing bytes in JSON: {json}");
}

#[test]
fn media_video_poster_publishes_sniffed_raster_mime_and_rejects_corrupt_bytes() {
    let media_pr = "\
use picture, video, Video from \"nuxie/media\"

shape VidRef
  image_url: string

source server coast(): Video
  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"windy cliff\")
  let clip = video(model=\"alibaba/happy-horse/v1.1/image-to-video\", prompt=\"gale\", references=VidRef(image_url=still.address))
  clip
";
    let main_pr = "\
use coast from \"media\"

routes nav
  home \"/\"

event client opened()

component App
  resource film = coast()
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home(clip=film.address, poster=film.poster)

component Home
  props
    clip: string
    poster: string
  view
    video clip poster=poster width=\"100%\" height=\"100%\"
";
    let files = [("media.pr", media_pr), ("main.pr", main_pr)];
    let folder = Folder { root: "main", header: HEADER, files: &files, assets: &[], drawings: &[] };
    let first = match compile(&folder) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    let still_step = first.media_steps.iter().find(|s| s.key == "film/still").unwrap();
    let still_hash = "a".repeat(64);
    let still_path = primer_folder::media_asset_path(&still_hash, "image/png");
    let still_chosen = format!("sha256:{still_hash}");
    let resolved_still = [primer_compile::ResolvedMedia {
        recipe: &still_step.recipe,
        chosen: &still_chosen,
        path: &still_path,
        width: 720,
        height: 1280,
        bytes: 128,
        duration_ms: 0,
        poster: None,
    }];
    let second = match primer_folder::compile_with_media(&folder, &resolved_still) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    let clip_step = second.media_steps.iter().find(|s| s.key == "film/clip").unwrap();
    let clip_hash = "b".repeat(64);
    let clip_path = primer_folder::media_asset_path(&clip_hash, "video/mp4");
    let poster_path = format!("{clip_path}.poster.jpg");
    let clip_chosen = format!("sha256:{clip_hash}");
    let resolved_all = [
        resolved_still[0],
        primer_compile::ResolvedMedia {
            recipe: &clip_step.recipe,
            chosen: &clip_chosen,
            path: &clip_path,
            width: 720,
            height: 1280,
            bytes: 256,
            duration_ms: 0,
            poster: Some(primer_compile::ResolvedPoster {
                path: &poster_path,
                width: 1,
                height: 1,
                bytes: 33,
            }),
        },
    ];
    let built = match primer_folder::compile_with_media(&folder, &resolved_all) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89".to_vec();
    let mp4_bytes = b"\x00\x00\x00\x14ftypisom\x00\x00\x02\x00isom".to_vec();

    // PNG bytes stored under the canonical `.poster.jpg` virtual path publish as `image/png`.
    let pub_ok = publication(&built, |path| {
        if path == clip_path {
            Ok(mp4_bytes.clone())
        } else if path == poster_path {
            Ok(png_bytes.clone())
        } else {
            Err(format!("unexpected {path}"))
        }
    })
    .unwrap();
    let poster_drawn = pub_ok.drawn.iter().find(|d| d.path == poster_path).unwrap();
    assert_eq!(poster_drawn.kind, DrawnKind::Picture);
    assert_eq!(poster_drawn.content_type, "image/png");

    // Non-raster garbage bytes under `.poster.jpg` are refused instead of published as JPEG.
    let err = publication(&built, |path| {
        if path == clip_path {
            Ok(mp4_bytes.clone())
        } else if path == poster_path {
            Ok(b"not-a-raster-image".to_vec())
        } else {
            Err(format!("unexpected {path}"))
        }
    })
    .unwrap_err();
    assert_eq!(err.path, poster_path);
    assert!(err.error.contains("not a valid PNG, JPEG, or WebP"), "{}", err.error);
}

#[test]
fn publication_for_target_slices_shaders_and_records_manifest_shader_targets() {
    use primer_folder::{RstbTargetProfile, publication_for_target};

    let source = "\
use shader from \"nux/graphics\"

routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      shader \"shaders/aurora.wgsl\" width=320 height=200
";
    let wgsl = r#"
struct Inputs {
    /// default=1.0
    speed: f32,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let t = nux.time * input.speed;
    let v = 0.5 + 0.5 * sin(in.uv.x * 6.28 + t + nux_noise2d(in.uv * 4.0));
    return vec4<f32>(v, in.uv.y, 1.0 - v, 1.0);
}
"#;
    let files = [("main.pr", source), ("shaders/aurora.wgsl", wgsl)];
    let assets = [Asset { path: "shaders/aurora.wgsl", kind: AssetKind::Shader, bytes: wgsl.len() as u64 }];
    let built = match compile(&Folder { root: "main", header: HEADER, files: &files, assets: &assets, drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    let read = |path: &str| match path {
        "shaders/aurora.wgsl" => Ok(wgsl.as_bytes().to_vec()),
        other => Err(format!("missing {other}")),
    };

    let default_pub = publication(&built, read).unwrap();
    let all_pub = publication_for_target(&built, RstbTargetProfile::All, read).unwrap();
    assert_eq!(all_pub, default_pub, "publication() must match publication_for_target(All)");

    let apple_pub = publication_for_target(&built, RstbTargetProfile::AppleMetal, read).unwrap();
    let android_pub = publication_for_target(&built, RstbTargetProfile::AndroidVulkan, read).unwrap();
    let web_pub = publication_for_target(&built, RstbTargetProfile::Web, read).unwrap();

    // Plan bytes stay identical across target profiles.
    assert_eq!(apple_pub.plan, all_pub.plan);
    assert_eq!(android_pub.plan, all_pub.plan);
    assert_eq!(web_pub.plan, all_pub.plan);

    let all_shader = &all_pub.drawn[0].file;
    let apple_shader = &apple_pub.drawn[0].file;
    let android_shader = &android_pub.drawn[0].file;
    let web_shader = &web_pub.drawn[0].file;

    // Sliced outputs match direct slice_enveloped_rstb byte-for-byte.
    assert_eq!(
        apple_shader.bytes,
        scripted_resource_compiler::slice_enveloped_rstb(&all_shader.bytes, RstbTargetProfile::AppleMetal).unwrap()
    );
    assert_eq!(
        android_shader.bytes,
        scripted_resource_compiler::slice_enveloped_rstb(&all_shader.bytes, RstbTargetProfile::AndroidVulkan).unwrap()
    );
    assert_eq!(
        web_shader.bytes,
        scripted_resource_compiler::slice_enveloped_rstb(&all_shader.bytes, RstbTargetProfile::Web).unwrap()
    );

    // Distinct digests & substantial size reduction for native slices.
    assert_ne!(apple_shader.sha256, all_shader.sha256);
    assert_ne!(android_shader.sha256, all_shader.sha256);
    assert_ne!(web_shader.sha256, all_shader.sha256);
    assert!(apple_shader.bytes.len() * 2 < all_shader.bytes.len());
    assert!(android_shader.bytes.len() * 2 < all_shader.bytes.len());
    assert!(web_shader.bytes.len() < all_shader.bytes.len());

    // `bundle_manifest_v2` automatically derives `compiler.shaderTargets` and
    // `capabilities.hasNativeShaders` from the publication's retained target profile.
    assert_eq!(default_pub.shader_target(), RstbTargetProfile::All);
    assert_eq!(apple_pub.shader_target(), RstbTargetProfile::AppleMetal);
    assert_eq!(android_pub.shader_target(), RstbTargetProfile::AndroidVulkan);
    assert_eq!(web_pub.shader_target(), RstbTargetProfile::Web);

    let opts = primer_folder::BundleManifestOptions {
        bundle_id: Some("com.acme.sliced"),
        version: Some(1),
        mode: "standalone",
        created_at: "2026-12-18T00:00:00Z",
        expires_at: None,
        compiler_version: "0.12.0",
        compiler_commit: None,
        web_dom: &[],
        ..Default::default()
    };
    let key = |role: Role, file: &Stored| match role {
        Role::Plan => "plan.bin".to_owned(),
        Role::Drawn => format!("sha256/{}", file.sha256),
    };
    let m_all = all_pub.bundle_manifest_v2(&built, key, &opts);
    let m_default = default_pub.bundle_manifest_v2(&built, key, &opts);
    assert_eq!(m_all, m_default);
    assert!(m_all.contains("\"shaderTargets\":[\"wgsl\",\"glsl\",\"metal\",\"spirv\"]"), "{m_all}");
    assert!(m_all.contains("\"hasNativeShaders\":true"), "{m_all}");

    let m_apple = apple_pub.bundle_manifest_v2(&built, key, &opts);
    assert!(m_apple.contains("\"shaderTargets\":[\"metal\"]"), "{m_apple}");
    assert!(m_apple.contains("\"hasNativeShaders\":true"), "{m_apple}");
    assert!(m_apple.contains(&apple_shader.sha256), "{m_apple}");

    let m_android = android_pub.bundle_manifest_v2(&built, key, &opts);
    assert!(m_android.contains("\"shaderTargets\":[\"spirv\"]"), "{m_android}");
    assert!(m_android.contains("\"hasNativeShaders\":true"), "{m_android}");
    assert!(m_android.contains(&android_shader.sha256), "{m_android}");

    let m_web = web_pub.bundle_manifest_v2(&built, key, &opts);
    assert!(m_web.contains("\"shaderTargets\":[\"wgsl\",\"glsl\"]"), "{m_web}");
    assert!(m_web.contains("\"hasNativeShaders\":false"), "{m_web}");
    assert!(m_web.contains(&web_shader.sha256), "{m_web}");

    // Invalid WGSL is still refused regardless of target profile.
    assert!(publication_for_target(&built, RstbTargetProfile::AppleMetal, |_| Ok(b"broken wgsl".to_vec())).is_err());
}

#[test]
fn built_has_haptics_covers_device_supports_haptics_only_plans() {
    let supports_only = r#"
use device from "nux/app"

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(ready=device.supportsHaptics, close=close)

component Home
  props
    ready: boolean
    close: action
  view
    column
      text (ready ? "Haptics ready" : "No haptics")
      button press=close
        text "Close"
"#;

    let legacy_online_only = r#"
use device from "nux/app"

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(online=device.onLine, close=close)

component Home
  props
    online: boolean
    close: action
  view
    column
      text (online ? "Online" : "Offline")
      button press=close
        text "Close"
"#;

    let header = primer_compile::Header {
        app: "com.acme.haptics",
        experience: "capability-check",
        version: 1,
    };
    let opts = primer_folder::BundleManifestOptions {
        bundle_id: Some("com.acme.haptics"),
        version: Some(1),
        mode: "standalone",
        created_at: "2026-12-18T00:00:00Z",
        expires_at: None,
        compiler_version: "0.14.0",
        compiler_commit: None,
        web_dom: &[],
        ..Default::default()
    };
    let key = |role: Role, file: &Stored| match role {
        Role::Plan => "plan.bin".to_owned(),
        Role::Drawn => format!("sha256/{}", file.sha256),
    };

    // 1. Experience reading only `device.supportsHaptics` sets `has_haptics = true`
    //    and emits `"hasHaptics":true` in manifest capabilities.
    let built_haptics = match primer_folder::compile(&primer_folder::Folder {
        root: "main",
        header,
        files: &[("main.pr", supports_only)],
        assets: &[],
        drawings: &[],
    }) {
        primer_folder::Compiled::Built(b) => b,
        primer_folder::Compiled::Refused(r) => panic!("supportsHaptics failed: {}", r.text(&[("main.pr", supports_only)])),
    };
    assert!(
        built_haptics.has_haptics,
        "device.supportsHaptics-only Experience must set Built.has_haptics = true"
    );
    let pub_haptics = primer_folder::publication(&built_haptics, |_| Ok(Vec::new())).expect("pub haptics");
    let manifest_haptics = pub_haptics.bundle_manifest_v2(&built_haptics, key, &opts);
    assert!(manifest_haptics.contains("\"hasHaptics\":true"), "{manifest_haptics}");
    assert_all_json_object_keys_sorted(&manifest_haptics);

    // 2. Legacy 3-field `device.onLine` Experience sets `has_haptics = false`
    //    and omits `"hasHaptics"` in manifest capabilities.
    let built_legacy = match primer_folder::compile(&primer_folder::Folder {
        root: "main",
        header,
        files: &[("main.pr", legacy_online_only)],
        assets: &[],
        drawings: &[],
    }) {
        primer_folder::Compiled::Built(b) => b,
        primer_folder::Compiled::Refused(r) => panic!("legacy onLine failed: {}", r.text(&[("main.pr", legacy_online_only)])),
    };
    assert!(
        !built_legacy.has_haptics,
        "legacy 3-field device.onLine Experience must keep Built.has_haptics = false"
    );
    let pub_legacy = primer_folder::publication(&built_legacy, |_| Ok(Vec::new())).expect("pub legacy");
    let manifest_legacy = pub_legacy.bundle_manifest_v2(&built_legacy, key, &opts);
    assert!(!manifest_legacy.contains("\"hasHaptics\""), "{manifest_legacy}");
    assert_all_json_object_keys_sorted(&manifest_legacy);
}

#[test]
fn built_has_haptics_true_for_brand_haptic_tokens_and_false_when_unused() {
    let brand = r#"
haptic confirm = "success" intensity=0.8

haptic coin_burst
  0ms duration=20ms intensity=0.4
  80ms duration=35ms intensity=0.9
"#;

    let uses_alias = r#"
routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action confirm_tap
    haptic "confirm"
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(confirm_tap=confirm_tap, close=close)

component Home
  props
    confirm_tap: action
    close: action
  view
    column
      button press=confirm_tap
        text "Confirm"
      button press=close
        text "Close"
"#;

    let uses_pattern = r#"
keyframes celebrate
  0ms opacity=0
  300ms opacity=1
  haptic "coin_burst"

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Home
  props
    close: action
  view
    column
      text "Done" animation="celebrate"
      button press=close
        text "Close"
"#;

    let unused_tokens = r#"
routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Home
  props
    close: action
  view
    column
      button press=close
        text "Close"
"#;

    let header = primer_compile::Header {
        app: "com.acme.haptics",
        experience: "brand-tokens",
        version: 1,
    };
    let opts = primer_folder::BundleManifestOptions {
        bundle_id: Some("com.acme.haptics"),
        version: Some(1),
        mode: "standalone",
        created_at: "2026-12-20T00:00:00Z",
        expires_at: None,
        compiler_version: "0.15.0",
        compiler_commit: None,
        web_dom: &[],
        ..Default::default()
    };
    let key = |role: Role, file: &Stored| match role {
        Role::Plan => "plan.bin".to_owned(),
        Role::Drawn => format!("sha256/{}", file.sha256),
    };

    for (label, main_src, expect_haptics) in [
        ("brand alias in action", uses_alias, true),
        ("brand pattern in keyframes", uses_pattern, true),
        ("unused brand tokens", unused_tokens, false),
    ] {
        let files = [("brand.pr", brand), ("main.pr", main_src)];
        let built = match primer_folder::compile(&primer_folder::Folder {
            root: "main",
            header,
            files: &files,
            assets: &[],
            drawings: &[],
        }) {
            primer_folder::Compiled::Built(b) => b,
            primer_folder::Compiled::Refused(r) => panic!("{label} failed:\n{}", r.text(&files)),
        };
        assert_eq!(built.has_haptics, expect_haptics, "{label}: Built.has_haptics mismatch");
        let publication = primer_folder::publication(&built, |_| Ok(Vec::new())).expect("publication");
        let manifest = publication.bundle_manifest_v2(&built, key, &opts);
        assert_eq!(
            manifest.contains("\"hasHaptics\":true"),
            expect_haptics,
            "{label}: manifest hasHaptics mismatch: {manifest}"
        );
        assert_all_json_object_keys_sorted(&manifest);
    }
}

#[test]
fn bundle_manifest_v2_publishes_required_capabilities_and_omits_unused_ones() {
    let source = r#"use PermissionStatus, LocationPermissionStatus, AppSettingsOutcome from "nux/app"
use notificationStatus, requestNotificationPermission, locationStatus, requestLocationPermission, openAppSettings from "nux/app"
use ReviewOutcome, requestReview from "nux/store"

event client opened()

component App
  resource notif = notificationStatus()
  resource loc = locationStatus()
  mutation m_notif: PermissionStatus
  mutation m_loc: LocationPermissionStatus
  mutation m_settings: AppSettingsOutcome
  mutation m_review: ReviewOutcome

  on opened
    ask_all

  action ask_all
    send m_notif = requestNotificationPermission()
    send m_loc = requestLocationPermission(accuracy="precise")
    send m_settings = openAppSettings(section="notifications")
    send m_review = requestReview()
"#;
    let files = [("main.pr", source)];
    let built = match compile(&Folder {
        root: "main",
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("{}", r.text(&files)),
    };
    let stored = publication(&built, |_| Ok(Vec::new())).expect("publication");
    let manifest = stored.bundle_manifest_v2(
        &built,
        |role, file| match role {
            Role::Plan => "plan.bin".to_owned(),
            Role::Drawn => format!("sha256/{}", file.sha256),
        },
        &primer_folder::BundleManifestOptions {
            bundle_id: Some("com.acme.perms"),
            version: Some(1),
            mode: "standalone",
            created_at: "2026-12-20T00:00:00Z",
            expires_at: None,
            compiler_version: "0.14.0",
            compiler_commit: None,
            web_dom: &[],
            ..Default::default()
        },
    );
    assert!(
        manifest.contains(
            "\"requiredCapabilities\":[\"nux/app.location\",\"nux/app.notifications\",\"nux/app.settings\",\"nux/store.review\"]"
        ),
        "expected exact requiredCapabilities in manifest: {manifest}"
    );
    assert!(!manifest.contains("nux/app.camera"), "{manifest}");
    assert!(!manifest.contains("nux/app.bluetooth"), "{manifest}");
    assert!(!manifest.contains("nux/store.purchase"), "{manifest}");
    assert_all_json_object_keys_sorted(&manifest);
}

#[test]
fn bundle_manifest_v2_publishes_health_auth_and_system_required_capabilities() {
    let source = r#"use HealthAvailability, HealthAccessResult, healthAvailability, requestHealthAccess from "nux/health"
use WebAuthResult, authenticateWeb from "nux/auth"
use ShareResult, share from "nux/system"

event client opened()

component App
  resource health = healthAvailability()
  mutation m_health: HealthAccessResult
  mutation m_web: WebAuthResult
  mutation m_share: ShareResult

  on opened
    ask_all

  action ask_all
    send m_health = requestHealthAccess(read=["steps", "sleep"])
    send m_web = authenticateWeb(url="https://example.com/oauth", callback_scheme="example")
    send m_share = share(text="Hi")
"#;
    let files = [("main.pr", source)];
    let built = match compile(&Folder {
        root: "main",
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("{}", r.text(&files)),
    };
    let stored = publication(&built, |_| Ok(Vec::new())).expect("publication");
    let manifest = stored.bundle_manifest_v2(
        &built,
        |role, file| match role {
            Role::Plan => "plan.bin".to_owned(),
            Role::Drawn => format!("sha256/{}", file.sha256),
        },
        &primer_folder::BundleManifestOptions {
            bundle_id: Some("com.acme.phase3"),
            version: Some(1),
            mode: "standalone",
            created_at: "2026-12-20T00:00:00Z",
            expires_at: None,
            compiler_version: "0.14.0",
            compiler_commit: None,
            web_dom: &[],
            ..Default::default()
        },
    );
    assert!(
        manifest.contains(
            "\"requiredCapabilities\":[\"nux/auth.web\",\"nux/health.health\",\"nux/system.share\"]"
        ),
        "expected exact requiredCapabilities in manifest: {manifest}"
    );
    assert!(!manifest.contains("nux/auth.apple"), "{manifest}");
    assert!(!manifest.contains("nux/system.pick_media"), "{manifest}");
    assert_all_json_object_keys_sorted(&manifest);
}

#[test]
fn bundle_manifest_v2_publishes_external_metadata_and_template_capabilities() {
    use primer_compile::{CatalogSpec, ExternalPackages, ShippedAdmission};
    use primer_folder::{CompileOptions, compile_with_options};

    const CLOSED_HOST: CatalogSpec<'static> = CatalogSpec {
        name: "acme/workspace@1",
        standalone: true,
        allow_host_features: false,
        allow_library_widgets: true,
        require_declared_capabilities: true,
        shipped: ShippedAdmission::Allowlist {
            libraries: &[],
            items: &[],
        },
        allowed_external_prefixes: Some(&["workspace"]),
    };
    let drafts_lib = r#"shape Scope
  head: number

// @capability drafts.read effect=read draft_required=false
resource client scope: Scope

// @capability sibling.<alias>.<op> effect=read draft_required=false
source client query_sibling(head: number, alias: string, op: string): string
"#;
    let main = r#"use scope, query_sibling from "workspace/drafts"

event client opened()

component App
  resource answer = query_sibling(head=scope.head, alias="offer_review", op="summary")
  on opened
    done
  action done
    exit
"#;
    let files = [("main.pr", main)];
    let built = match compile_with_options(
        &Folder {
            root: "main",
            header: HEADER,
            files: &files,
            assets: &[],
            drawings: &[],
        },
        CompileOptions {
            packages: ExternalPackages {
                prefixes: &["workspace"],
                modules: &[("workspace/drafts", drafts_lib)],
                ..Default::default()
            },
            catalog: CLOSED_HOST,
            declared_capabilities: Some(&["drafts.read", "sibling.offer_review.summary"]),
            ..CompileOptions::default()
        },
    ) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("{}", r.text(&files)),
    };
    assert_eq!(
        built.required_capabilities,
        vec!["drafts.read", "sibling.offer_review.summary"]
    );
    let stored = publication(&built, |_| Ok(Vec::new())).expect("publication");
    let manifest = stored.bundle_manifest_v2(
        &built,
        |role, file| match role {
            Role::Plan => "plan.bin".to_owned(),
            Role::Drawn => format!("sha256/{}", file.sha256),
        },
        &primer_folder::BundleManifestOptions {
            bundle_id: Some("com.acme.tool"),
            version: Some(1),
            mode: "standalone",
            created_at: "2026-12-22T00:00:00Z",
            expires_at: None,
            compiler_version: "0.16.0",
            compiler_commit: None,
            web_dom: &[],
            ..Default::default()
        },
    );
    assert!(
        manifest.contains(
            "\"requiredCapabilities\":[\"drafts.read\",\"sibling.offer_review.summary\"]"
        ),
        "expected external capabilities in manifest: {manifest}"
    );
    assert_all_json_object_keys_sorted(&manifest);
}

#[test]
fn built_has_haptics_covers_luau_only_canvas_and_scene3d_haptic_experiences() {
    let opts = primer_folder::BundleManifestOptions {
        bundle_id: Some("com.acme.luau-haptics"),
        version: Some(1),
        mode: "standalone",
        created_at: "2026-12-20T00:00:00Z",
        expires_at: None,
        compiler_version: "0.14.0",
        compiler_commit: None,
        web_dom: &[],
        ..Default::default()
    };
    let key = |role: Role, file: &Stored| match role {
        Role::Plan => "plan.bin".to_owned(),
        Role::Drawn => format!("sha256/{}", file.sha256),
    };

    // 1. Luau-only <canvas> haptic Experience sets Built.has_haptics = true and "hasHaptics":true.
    let canvas_main = r#"
use canvas from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component Page
  view
    column
      canvas "scripts/pulse.luau" width=200 height=120
"#;
    let canvas_haptic_script = r#"
type Inputs = {}
return function(): Node<Inputs>
  return {
    init = function(self, context)
      context:haptic("selection")
      return true
    end,
    draw = function(self, renderer) end,
  }
end
"#;
    let canvas_files = [("main.pr", canvas_main), ("scripts/pulse.luau", canvas_haptic_script)];
    let built_canvas = match compile(&Folder {
        root: "main",
        header: HEADER,
        files: &canvas_files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("{}", r.text(&canvas_files)),
    };
    assert!(
        built_canvas.has_haptics,
        "Luau-only <canvas> haptic Experience must set Built.has_haptics = true"
    );
    let pub_canvas = publication(&built_canvas, |path| match path {
        "scripts/pulse.luau" => Ok(canvas_haptic_script.as_bytes().to_vec()),
        other => Err(format!("missing {other}")),
    })
    .expect("pub canvas");
    let manifest_canvas = pub_canvas.bundle_manifest_v2(&built_canvas, key, &opts);
    assert!(manifest_canvas.contains("\"hasHaptics\":true"), "{manifest_canvas}");
    assert_all_json_object_keys_sorted(&manifest_canvas);

    // 2. Luau-only <scene3d> haptic Experience sets Built.has_haptics = true and "hasHaptics":true.
    let s3d_main = r#"
use scene3d from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component Page
  view
    column
      scene3d "scripts/arena.luau" width=200 height=120
"#;
    let s3d_haptic_script = r#"
type Inputs = {}
return function(scene: Scene3D<Inputs>)
  return {
    init = function(self)
      scene:haptic({ at = 0, duration = 25, intensity = 0.8 })
    end,
  }
end
"#;
    let s3d_files = [("main.pr", s3d_main), ("scripts/arena.luau", s3d_haptic_script)];
    let built_s3d = match compile(&Folder {
        root: "main",
        header: HEADER,
        files: &s3d_files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("{}", r.text(&s3d_files)),
    };
    assert!(
        built_s3d.has_haptics,
        "Luau-only <scene3d> haptic Experience must set Built.has_haptics = true"
    );
    let pub_s3d = publication(&built_s3d, |path| match path {
        "scripts/arena.luau" => Ok(s3d_haptic_script.as_bytes().to_vec()),
        other => Err(format!("missing {other}")),
    })
    .expect("pub scene3d");
    let manifest_s3d = pub_s3d.bundle_manifest_v2(&built_s3d, key, &opts);
    assert!(manifest_s3d.contains("\"hasHaptics\":true"), "{manifest_s3d}");
    assert_all_json_object_keys_sorted(&manifest_s3d);

    // 3. Negative control: <canvas> script without context:haptic keeps Built.has_haptics = false.
    let canvas_plain_script = r#"
type Inputs = {}
return function(): Node<Inputs>
  return {
    init = function(self, context)
      context:stopHaptics()
      return true
    end,
    draw = function(self, renderer) end,
  }
end
"#;
    let plain_files = [("main.pr", canvas_main), ("scripts/pulse.luau", canvas_plain_script)];
    let built_plain = match compile(&Folder {
        root: "main",
        header: HEADER,
        files: &plain_files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("{}", r.text(&plain_files)),
    };
    assert!(
        !built_plain.has_haptics,
        "non-haptic <canvas> Experience must keep Built.has_haptics = false"
    );
    let pub_plain = publication(&built_plain, |path| match path {
        "scripts/pulse.luau" => Ok(canvas_plain_script.as_bytes().to_vec()),
        other => Err(format!("missing {other}")),
    })
    .expect("pub plain");
    let manifest_plain = pub_plain.bundle_manifest_v2(&built_plain, key, &opts);
    assert!(!manifest_plain.contains("\"hasHaptics\""), "{manifest_plain}");
    assert_all_json_object_keys_sorted(&manifest_plain);

    // 4. Stored `self.ctx = context` in init + `self.ctx:haptic("medium")` in advance sets Built.has_haptics = true,
    //    AND an unrelated helper class `function Pool:update(n) self.ctx:emit(n) end` compiles cleanly with zero false refusal.
    let canvas_stored_ctx_script = r#"
type Inputs = {}
local Pool = {}
function Pool:update(n)
  self.ctx:emit(n)
end
return function(): Node<Inputs>
  return {
    init = function(self, context)
      self.ctx = context
      return true
    end,
    advance = function(self, dt)
      if self.ctx ~= nil then
        self.ctx:haptic("medium")
      end
      return true
    end,
    draw = function(self, renderer) end,
  }
end
"#;
    let stored_files = [
        ("main.pr", canvas_main),
        ("scripts/pulse.luau", canvas_stored_ctx_script),
    ];
    let built_stored = match compile(&Folder {
        root: "main",
        header: HEADER,
        files: &stored_files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("{}", r.text(&stored_files)),
    };
    assert!(
        built_stored.has_haptics,
        "stored self.ctx = context + self.ctx:haptic must set Built.has_haptics"
    );
    let pub_stored = publication(&built_stored, |path| match path {
        "scripts/pulse.luau" => Ok(canvas_stored_ctx_script.as_bytes().to_vec()),
        other => Err(format!("missing {other}")),
    })
    .expect("pub stored");
    let manifest_stored = pub_stored.bundle_manifest_v2(&built_stored, key, &opts);
    assert!(manifest_stored.contains("\"hasHaptics\":true"), "{manifest_stored}");
    assert_all_json_object_keys_sorted(&manifest_stored);
}

#[test]
fn publication_bundles_generated_media_audio_played_via_nux_audio() {
    let media_pr = r#"use audio, Audio from "nuxie/media"

shape SfxSettings
  duration_seconds: number
  loop: boolean

source server sfx(prompt: string, seconds: number, loop: boolean): Audio
  let clip = audio(
    model="elevenlabs/sound-effects/v3",
    prompt=prompt,
    settings=SfxSettings(duration_seconds=seconds, loop=loop)
  )
  clip
"#;
    let main_pr = r#"use sfx from "media"
use play_audio, stop_audio from "nux/audio"

routes nav
  home "/"

event client started()

component App
  resource crack = sfx(prompt="crisp wax seal crack", seconds=0.8, loop=false)

  on started
    open

  action open
    nav = push(nav, path("home"))

  action trigger_crack
    play_audio(src=crack.address, volume=0.9, pitch=1.0)

  action hush
    stop_audio()

  view
    for e in stack(nav) key=e.id
      Home(crack=trigger_crack, hush=hush)

component Home
  props
    crack: action
    hush: action

  view
    column
      button id="crack" press=crack
        text "Crack"
      button id="hush" press=hush
        text "Mute"
"#;
    let files = [("main.pr", main_pr), ("media.pr", media_pr)];
    let folder = Folder {
        root: "main",
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    };
    let first = match primer_folder::compile_with_media(&folder, &[]) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    assert_eq!(first.media_steps.len(), 1);
    let step = &first.media_steps[0];
    assert_eq!(step.kind, primer_compile::MediaKind::Audio);

    let raw_sync_mp3 = vec![0xFFu8, 0xFB, 0x90, 0x00, 0x00, 0x00, 0x00, 0x00];
    let hash = "c".repeat(64);
    let audio_path = primer_folder::media_asset_path(&hash, "audio/mpeg");
    assert_eq!(audio_path, format!(".nuxie/media/{hash}.mp3"));
    let chosen = format!("sha256:{hash}");
    let resolved = [primer_compile::ResolvedMedia {
        recipe: &step.recipe,
        chosen: &chosen,
        path: &audio_path,
        width: 0,
        height: 0,
        bytes: raw_sync_mp3.len() as u64,
        duration_ms: 820,
        poster: None,
    }];
    let built = match primer_folder::compile_with_media(&folder, &resolved) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    assert!(built.unused_media_resources.is_empty(), "play_audio must mark audio step used: {:?}", built.unused_media_resources);
    assert_eq!(built.media_steps[0].seconds, 0.82);

    let pub_ok = publication(&built, |path| {
        if path == audio_path {
            Ok(raw_sync_mp3.clone())
        } else {
            Err(format!("unexpected {path}"))
        }
    })
    .expect("raw-sync MP3 media audio must publish cleanly");
    let drawn = pub_ok.drawn.iter().find(|d| d.path == audio_path).expect("audio drawn entry");
    assert_eq!(drawn.kind, DrawnKind::Audio);
    assert_eq!(drawn.content_type, "audio/mpeg");
    let manifest = pub_ok.manifest(|_, stored| format!("blobs/{}", stored.sha256));
    assert!(manifest.contains("\"kind\":\"audio\""), "{manifest}");
    assert!(manifest.contains("\"contentType\":\"audio/mpeg\""), "{manifest}");
}
