#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use primer_compile::{Asset, AssetKind, CheckOptions, ExternalPackages, Header, ResolvedMedia};
use primer_folder::{
    CompileOptions, Compiled, CompiledShaderCache, Folder, ShaderCompileSpec, ShaderGeometryKind,
    ShaderHookKind, compile_preview, compile_preview_with_media_and_packages,
    compile_with_media_and_packages, compile_with_options_and_shader_cache, shader_compiles_run,
    shader_source_sha256,
};

const HEADER: Header<'static> = Header {
    app: "test-app",
    experience: "preview-folder",
    version: 1,
};

const AURORA_WGSL: &str = r#"
struct Inputs {
    /// default=0.6 range=0..3
    speed: f32,
};

@group(1) @binding(0) var<uniform> input: Inputs;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let band = 0.5 + 0.5 * sin(in.uv.x * 6.0 + nux.time * input.speed);
    return vec4<f32>(band, 0.4, 0.8, 1.0);
}
"#;

const AURORA_WGSL_V2: &str = r#"
struct Inputs {
    /// default=0.6 range=0..3
    speed: f32,
};

@group(1) @binding(0) var<uniform> input: Inputs;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let band = 0.5 + 0.5 * cos(in.uv.y * 8.0 + nux.time * input.speed);
    return vec4<f32>(0.2, band, 0.9, 1.0);
}
"#;

fn shader_program(label: &str, geometry_attr: &str) -> String {
    format!(
        r#"use shader from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    column width=320 height=640
      shader "shaders/aurora.wgsl" width=320 height=180 {geometry_attr} speed=1.0
      text "{label}"
"#
    )
}

#[test]
fn compiled_shader_cache_skips_recompilation_across_full_and_preview_and_invalidates_on_spec_or_bytes() {
    let mut cache = CompiledShaderCache::new();

    let main_v1 = shader_program("Hello v1", "");
    let files_v1 = [
        ("main.pr", main_v1.as_str()),
        ("shaders/aurora.wgsl", AURORA_WGSL),
    ];
    let folder_v1 = Folder {
        root: "main",
        header: HEADER,
        files: &files_v1,
        assets: &[],
        drawings: &[],
    };

    // 1. Cold full compile validates shader once and populates `cache`.
    let c0 = shader_compiles_run();
    let built_v1 = match compile_with_options_and_shader_cache(
        &folder_v1,
        CompileOptions::default(),
        &mut cache,
    ) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("expected clean build: {:?}", refused.refusals),
    };
    assert_eq!(shader_compiles_run() - c0, 1);
    let quad_key = (
        shader_source_sha256(AURORA_WGSL),
        ShaderCompileSpec::Hook {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
        },
    );
    assert!(cache.contains_key(&quad_key));

    // 2. Preview compile on the same folder hits the cache (0 shader compiles)
    //    and produces identical plan bytes & map.components.
    let c1 = shader_compiles_run();
    let preview_v1 = compile_preview(&folder_v1, CheckOptions::default(), &mut cache)
        .expect("preview compile should succeed");
    assert_eq!(shader_compiles_run() - c1, 0);
    assert_eq!(preview_v1.plan, built_v1.plan);
    assert_eq!(preview_v1.scene_assets, built_v1.scene_assets);
    assert_eq!(preview_v1.map.components, built_v1.map.components);

    // 3. Text-only `.pr` edit triggers 0 shader compiles on both preview and full compile.
    let main_v2 = shader_program("Hello v2", "");
    let files_v2 = [
        ("main.pr", main_v2.as_str()),
        ("shaders/aurora.wgsl", AURORA_WGSL),
    ];
    let folder_v2 = Folder {
        root: "main",
        header: HEADER,
        files: &files_v2,
        assets: &[],
        drawings: &[],
    };
    let c2 = shader_compiles_run();
    let _preview_v2 = compile_preview(&folder_v2, CheckOptions::default(), &mut cache)
        .expect("preview compile after text edit should succeed");
    let _full_v2 = match compile_with_options_and_shader_cache(
        &folder_v2,
        CompileOptions::default(),
        &mut cache,
    ) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("expected clean build: {:?}", refused.refusals),
    };
    assert_eq!(
        shader_compiles_run() - c2,
        0,
        "text-only edit must reuse CompiledShaderCache on both preview and full compile"
    );

    // 4. Changing ShaderCompileSpec (quad -> grid) on the same WGSL bytes misses cache
    //    and triggers exactly 1 recompile.
    let main_grid = shader_program("Hello grid", r#"geometry="grid(16, 16)""#);
    let files_grid = [
        ("main.pr", main_grid.as_str()),
        ("shaders/aurora.wgsl", AURORA_WGSL),
    ];
    let folder_grid = Folder {
        root: "main",
        header: HEADER,
        files: &files_grid,
        assets: &[],
        drawings: &[],
    };
    let c3 = shader_compiles_run();
    let _preview_grid = compile_preview(&folder_grid, CheckOptions::default(), &mut cache)
        .expect("grid shader preview should succeed");
    assert_eq!(
        shader_compiles_run() - c3,
        1,
        "changing ShaderCompileSpec must revalidate shader"
    );

    // 5. Changing WGSL source bytes misses cache and triggers exactly 1 recompile.
    let files_wgsl_v2 = [
        ("main.pr", main_grid.as_str()),
        ("shaders/aurora.wgsl", AURORA_WGSL_V2),
    ];
    let folder_wgsl_v2 = Folder {
        root: "main",
        header: HEADER,
        files: &files_wgsl_v2,
        assets: &[],
        drawings: &[],
    };
    let c4 = shader_compiles_run();
    let _preview_wgsl_v2 = compile_preview(&folder_wgsl_v2, CheckOptions::default(), &mut cache)
        .expect("updated WGSL preview should succeed");
    assert_eq!(
        shader_compiles_run() - c4,
        1,
        "changing WGSL bytes must revalidate shader"
    );
}

#[test]
fn compile_preview_with_media_and_packages_matches_full_compile_and_supports_empty_root() {
    let ext_mod = r#"resource account_tier: string  needs client
"#;
    let packages = ExternalPackages {
        prefixes: &["acme"],
        modules: &[("acme/account", ext_mod)],
        ..Default::default()
    };
    let main = r#"use account_tier from "acme/account"

routes nav
  home "/"

component App
  view
    for e in stack(nav) key=e.id
      Home(tier=account_tier)

component Home
  props
    tier: string
  view
    column gap=8
      image "assets/hero.png" width=120 height=80
      text tier
"#;
    let files = [("main.pr", main)];
    let assets = [Asset {
        path: "assets/hero.png",
        kind: AssetKind::Picture {
            width: 120,
            height: 80,
        },
        bytes: 512,
    }];
    let folder = Folder {
        root: "main",
        header: HEADER,
        files: &files,
        assets: &assets,
        drawings: &[],
    };
    let media: &[ResolvedMedia<'_>] = &[];

    let full = match compile_with_media_and_packages(&folder, media, packages) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("expected full build to succeed: {:?}", refused.refusals),
    };

    let mut cache = CompiledShaderCache::new();
    let preview = compile_preview_with_media_and_packages(
        &folder,
        media,
        packages,
        CheckOptions::default(),
        &mut cache,
    )
    .expect("compile_preview_with_media_and_packages must succeed");

    assert_eq!(preview.plan, full.plan);
    assert_eq!(preview.scene_assets, full.scene_assets);
    assert_eq!(preview.map.components, full.map.components);

    // Empty starter root + sibling component under `preview_empty_root: true`.
    let starter_files = [
        ("main.pr", ""),
        (
            "welcome.pr",
            "component Welcome\n  view\n    text \"Hello\"\n",
        ),
    ];
    let starter_folder = Folder {
        root: "main",
        header: HEADER,
        files: &starter_files,
        assets: &[],
        drawings: &[],
    };
    let starter_preview = compile_preview(
        &starter_folder,
        CheckOptions {
            preview_empty_root: true,
            ..CheckOptions::default()
        },
        &mut cache,
    )
    .expect("starter folder preview must succeed with preview_empty_root");
    assert!(
        starter_preview
            .map
            .components
            .iter()
            .any(|c| c.name == "Welcome")
    );
}
