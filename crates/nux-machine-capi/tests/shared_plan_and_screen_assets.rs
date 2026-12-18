//! Integration tests for shared `NuxMachinePlan` handles and per-screen asset
//! discovery (`nux_machine_scene_screen_assets`, `nux_machine_plan_*`,
//! `nux_machine_session_open_plan*`).
#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use core::ptr;
use std::collections::BTreeSet;

use nux_machine_capi::*;
use primer_compile::{Asset, AssetKind, Header};
use primer_folder::{Compiled, Folder};

fn str_view(s: &str) -> NuxMachineStr {
    NuxMachineStr {
        ptr: s.as_ptr(),
        len: s.len(),
    }
}

fn read_str(s: NuxMachineStr) -> String {
    if s.ptr.is_null() || s.len == 0 {
        return String::new();
    }
    // SAFETY: borrowed from live plan or session during the test.
    let bytes = unsafe { core::slice::from_raw_parts(s.ptr, s.len) };
    core::str::from_utf8(bytes).unwrap().to_owned()
}

fn compile_multi_screen_experience() -> Vec<u8> {
    let script = r#"
type Inputs = {}
local function init(self: Inputs, context: Context): boolean
  local _s = context:shader("shaders/glow.wgsl")
  return true
end
local function draw(self: Inputs, renderer: Renderer)
end
return function(): Node<Inputs>
  return { init = init, draw = draw }
end
"#;
    let main = r#"
use canvas from "nux/graphics"

font "Brand"
  400 = "fonts/screen1.ttf"

routes nav
  welcome "/"
  details "/details"
  canvas_fx "/fx"

event client app_opened()
event client deep_linked()

component App
  on app_opened
    open_welcome
  on deep_linked
    open_welcome
  action open_welcome
    nav = push(nav, path("welcome"))
  view
    for e in stack(nav) key=e.id
      if e.name == "welcome"
        ScreenOne
      if e.name == "details"
        ScreenTwo
      if e.name == "canvas_fx"
        ScreenThree

component CardFrame
  slot
  view
    column
      children

component HeroBadge
  view
    image "assets/badge1.png" width=40 height=40

component ScreenOne
  view
    column
      text "System" font-family="Brand"
      image "assets/hero1.png" width=320 height=180
      HeroBadge
      CardFrame
        image "assets/slot1.png" width=64 height=64

component ScreenTwo
  view
    column
      text "Details screen"
      image "assets/hero2.png" width=400 height=200
      video "assets/intro2.mp4" autoplay=true muted=true width=320

component ScreenThree
  view
    column
      canvas "scripts/fx.luau" width=100 height=100
"#;
    let files = [("main.pr", main), ("scripts/fx.luau", script)];
    let assets = [
        Asset {
            path: "fonts/screen1.ttf",
            kind: AssetKind::Font,
            bytes: 1024,
        },
        Asset {
            path: "assets/hero1.png",
            kind: AssetKind::Picture {
                width: 320,
                height: 180,
            },
            bytes: 2048,
        },
        Asset {
            path: "assets/badge1.png",
            kind: AssetKind::Picture {
                width: 40,
                height: 40,
            },
            bytes: 512,
        },
        Asset {
            path: "assets/slot1.png",
            kind: AssetKind::Picture {
                width: 64,
                height: 64,
            },
            bytes: 512,
        },
        Asset {
            path: "assets/hero2.png",
            kind: AssetKind::Picture {
                width: 400,
                height: 200,
            },
            bytes: 2048,
        },
        Asset {
            path: "assets/intro2.mp4",
            kind: AssetKind::Video {
                width: 320,
                height: 180,
            },
            bytes: 4096,
        },
        Asset {
            path: "shaders/glow.wgsl",
            kind: AssetKind::Shader,
            bytes: 256,
        },
    ];
    let header = Header {
        app: "app",
        experience: "multi-screen-assets",
        version: 1,
    };
    match primer_folder::compile(&Folder {
        root: "main",
        header,
        files: &files,
        assets: &assets,
        drawings: &[],
    }) {
        Compiled::Built(built) => built.plan,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    }
}

fn asset_names_for_ordinals(session: *const NuxMachineSession, ordinals: &[u32]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for &ord in ordinals {
        let (mut kind, mut path) = (0u32, NuxMachineStr { ptr: ptr::null(), len: 0 });
        assert_eq!(
            unsafe { nux_machine_scene_asset(session, ord as usize, &mut kind, &mut path) },
            NUX_MACHINE_OK
        );
        let label = match kind {
            NUX_MACHINE_ASSET_PLATFORM_FONT => "System".to_owned(),
            NUX_MACHINE_ASSET_PLATFORM_FONT_ITALIC => "System Italic".to_owned(),
            _ => read_str(path),
        };
        names.insert(label);
    }
    names
}

fn query_session_screen_assets(session: *const NuxMachineSession, screen: &str) -> Vec<u32> {
    let mut count = 0usize;
    assert_eq!(
        unsafe {
            nux_machine_scene_screen_assets(session, str_view(screen), ptr::null_mut(), 0, &mut count)
        },
        NUX_MACHINE_OK
    );
    let mut ordinals = vec![u32::MAX; count];
    let mut second_count = 0usize;
    assert_eq!(
        unsafe {
            nux_machine_scene_screen_assets(
                session,
                str_view(screen),
                ordinals.as_mut_ptr(),
                ordinals.len(),
                &mut second_count,
            )
        },
        NUX_MACHINE_OK
    );
    assert_eq!(second_count, count);
    // Strictly ascending and deduplicated.
    for pair in ordinals.windows(2) {
        assert!(pair[0] < pair[1], "ordinals must be strictly ascending: {ordinals:?}");
    }
    ordinals
}

#[test]
fn shared_plan_handle_decodes_once_and_discovers_per_screen_assets() {
    let plan_bytes = compile_multi_screen_experience();

    // Error checks on plan open / free.
    assert_eq!(unsafe { nux_machine_plan_free(ptr::null_mut()) }, NUX_MACHINE_OK);
    let mut plan_ptr = ptr::null_mut();
    let mut plan_name = 0u64;
    let mut refusal_buf = [0u8; 256];
    let mut refusal_len = 0usize;
    assert_eq!(
        unsafe {
            nux_machine_plan_open(
                b"not a plan".as_ptr(),
                10,
                &mut plan_ptr,
                &mut plan_name,
                refusal_buf.as_mut_ptr(),
                refusal_buf.len(),
                &mut refusal_len,
            )
        },
        NUX_MACHINE_REFUSED
    );
    assert!(plan_ptr.is_null());
    assert!(refusal_len > 0);

    // Open shared immutable NuxMachinePlan once.
    let status = unsafe {
        nux_machine_plan_open(
            plan_bytes.as_ptr(),
            plan_bytes.len(),
            &mut plan_ptr,
            &mut plan_name,
            refusal_buf.as_mut_ptr(),
            refusal_buf.len(),
            &mut refusal_len,
        )
    };
    assert_eq!(status, NUX_MACHINE_OK);
    assert!(!plan_ptr.is_null());
    assert_ne!(plan_name, 0);
    assert_eq!(refusal_len, 0);

    // Inspect starts directly on NuxMachinePlan without opening a session.
    let mut starts_count = 0usize;
    assert_eq!(
        unsafe { nux_machine_plan_starts_count(plan_ptr, &mut starts_count) },
        NUX_MACHINE_OK
    );
    assert_eq!(starts_count, 2);
    let mut ev = NuxMachineStr { ptr: ptr::null(), len: 0 };
    let mut place = u32::MAX;
    assert_eq!(
        unsafe { nux_machine_plan_start(plan_ptr, 0, &mut ev, &mut place) },
        NUX_MACHINE_OK
    );
    assert_eq!(read_str(ev), "app_opened");
    assert_eq!(place, NUX_MACHINE_PLACE_CLIENT);
    assert_eq!(
        unsafe { nux_machine_plan_start(plan_ptr, 1, &mut ev, &mut place) },
        NUX_MACHINE_OK
    );
    assert_eq!(read_str(ev), "deep_linked");
    assert_eq!(place, NUX_MACHINE_PLACE_CLIENT);
    assert_eq!(
        unsafe { nux_machine_plan_start(plan_ptr, 2, &mut ev, &mut place) },
        NUX_MACHINE_OUT_OF_RANGE
    );

    // Query screen assets directly on NuxMachinePlan (including two-pass & truncation).
    let mut plan_welcome_count = 0usize;
    assert_eq!(
        unsafe {
            nux_machine_plan_scene_screen_assets(
                plan_ptr,
                str_view("welcome"),
                ptr::null_mut(),
                0,
                &mut plan_welcome_count,
            )
        },
        NUX_MACHINE_OK
    );
    assert_eq!(plan_welcome_count, 4);
    let mut truncated = [u32::MAX; 2];
    let mut full_count = 0usize;
    assert_eq!(
        unsafe {
            nux_machine_plan_scene_screen_assets(
                plan_ptr,
                str_view("welcome"),
                truncated.as_mut_ptr(),
                truncated.len(),
                &mut full_count,
            )
        },
        NUX_MACHINE_OK
    );
    assert_eq!(full_count, 4);
    assert!(truncated[0] < truncated[1]);
    let mut plan_welcome_ordinals = vec![u32::MAX; plan_welcome_count];
    assert_eq!(
        unsafe {
            nux_machine_plan_scene_screen_assets(
                plan_ptr,
                str_view("welcome"),
                plan_welcome_ordinals.as_mut_ptr(),
                plan_welcome_ordinals.len(),
                &mut full_count,
            )
        },
        NUX_MACHINE_OK
    );
    assert_eq!(&plan_welcome_ordinals[..2], &truncated);

    // Unknown screen and NULL argument validation on plan handle.
    assert_eq!(
        unsafe {
            nux_machine_plan_scene_screen_assets(
                plan_ptr,
                str_view("no_such_screen"),
                ptr::null_mut(),
                0,
                &mut full_count,
            )
        },
        NUX_MACHINE_UNKNOWN_SCREEN
    );
    assert_eq!(
        unsafe {
            nux_machine_plan_scene_screen_assets(
                plan_ptr,
                str_view("welcome"),
                ptr::null_mut(),
                1,
                &mut full_count,
            )
        },
        NUX_MACHINE_NULL_ARGUMENT
    );

    // Open both a normal session and a standalone session from the same NuxMachinePlan.
    let (mut session_a, mut name_a) = (ptr::null_mut(), 0u64);
    let (mut session_b, mut name_b) = (ptr::null_mut(), 0u64);
    assert_eq!(
        unsafe {
            nux_machine_session_open_plan(
                plan_ptr,
                &mut session_a,
                &mut name_a,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
            )
        },
        NUX_MACHINE_OK
    );
    assert_eq!(
        unsafe {
            nux_machine_session_open_plan_standalone(
                plan_ptr,
                &mut session_b,
                &mut name_b,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
            )
        },
        NUX_MACHINE_OK
    );
    assert_eq!(name_a, plan_name);
    assert_eq!(name_b, plan_name);

    // Free NuxMachinePlan while both sessions remain live!
    assert_eq!(unsafe { nux_machine_plan_free(plan_ptr) }, NUX_MACHINE_OK);
    // Double free reports NUX_MACHINE_NOT_A_PLAN.
    assert_eq!(unsafe { nux_machine_plan_free(plan_ptr) }, NUX_MACHINE_NOT_A_PLAN);

    // Reopening immediately after free must yield a distinct non-recycled handle
    // so freeing the stale handle can never drop the replacement plan.
    let mut replacement_plan = ptr::null_mut();
    let mut replacement_name = 0u64;
    assert_eq!(
        unsafe {
            nux_machine_plan_open(
                plan_bytes.as_ptr(),
                plan_bytes.len(),
                &mut replacement_plan,
                &mut replacement_name,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
            )
        },
        NUX_MACHINE_OK
    );
    assert_ne!(replacement_plan, plan_ptr, "plan handle must not be recycled");
    assert_eq!(
        unsafe { nux_machine_plan_free(plan_ptr) },
        NUX_MACHINE_NOT_A_PLAN,
        "freeing a stale handle must not free a newly opened replacement plan"
    );
    let mut replacement_starts = 0usize;
    assert_eq!(
        unsafe { nux_machine_plan_starts_count(replacement_plan, &mut replacement_starts) },
        NUX_MACHINE_OK
    );
    assert_eq!(replacement_starts, 2);
    assert_eq!(unsafe { nux_machine_plan_free(replacement_plan) }, NUX_MACHINE_OK);

    // Both sessions continue to work and report identical per-screen assets.
    let welcome_ordinals = query_session_screen_assets(session_a, "welcome");
    assert_eq!(welcome_ordinals, plan_welcome_ordinals);
    assert_eq!(
        query_session_screen_assets(session_b, "ScreenOne"),
        welcome_ordinals,
        "component name lookup matches route lookup for ScreenOne"
    );
    let welcome_names = asset_names_for_ordinals(session_a, &welcome_ordinals);
    assert_eq!(
        welcome_names,
        BTreeSet::from([
            "fonts/screen1.ttf".to_owned(),
            "assets/hero1.png".to_owned(),
            "assets/badge1.png".to_owned(),
            "assets/slot1.png".to_owned(),
        ]),
        "Screen 1 must include its font, hero image, transitive child image, and slot image, and must exclude Screen 2/3 assets and spurious PlatformFont from UI text \"System\""
    );

    let card_frame_ordinals = query_session_screen_assets(session_a, "CardFrame");
    let card_frame_names = asset_names_for_ordinals(session_a, &card_frame_ordinals);
    assert_eq!(
        card_frame_names,
        BTreeSet::from(["assets/slot1.png".to_owned()]),
        "direct component query on slot receiver CardFrame must include its supplied slot fill without pulling in ScreenOne's hero/badge/font"
    );

    let details_ordinals = query_session_screen_assets(session_a, "details");
    let details_names = asset_names_for_ordinals(session_a, &details_ordinals);
    assert_eq!(
        details_names,
        BTreeSet::from([
            "System".to_owned(),
            "assets/hero2.png".to_owned(),
            "assets/intro2.mp4".to_owned(),
        ])
    );

    let fx_ordinals = query_session_screen_assets(session_a, "canvas_fx");
    let fx_names = asset_names_for_ordinals(session_a, &fx_ordinals);
    assert_eq!(
        fx_names,
        BTreeSet::from([
            "scripts/fx.luau".to_owned(),
            "shaders/glow.wgsl".to_owned(),
        ])
    );

    // Unknown screen on session returns NUX_MACHINE_UNKNOWN_SCREEN.
    assert_eq!(
        unsafe {
            nux_machine_scene_screen_assets(
                session_a,
                str_view("missing"),
                ptr::null_mut(),
                0,
                &mut full_count,
            )
        },
        NUX_MACHINE_UNKNOWN_SCREEN
    );

    // Plans opened via `nux_machine_plan_open_app` succeed with standalone
    // sessions and are refused by cloud-synced `nux_machine_session_open_plan`.
    let mut app_plan = ptr::null_mut();
    let mut app_plan_name = 0u64;
    assert_eq!(
        unsafe {
            nux_machine_plan_open_app(
                plan_bytes.as_ptr(),
                plan_bytes.len(),
                &mut app_plan,
                &mut app_plan_name,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
            )
        },
        NUX_MACHINE_OK
    );
    assert_eq!(app_plan_name, plan_name);

    let mut refused_cloud_session = ptr::null_mut();
    let mut refused_name = 0u64;
    let mut refusal_buf = [0u8; 256];
    let mut refusal_len = 0usize;
    assert_eq!(
        unsafe {
            nux_machine_session_open_plan(
                app_plan,
                &mut refused_cloud_session,
                &mut refused_name,
                refusal_buf.as_mut_ptr(),
                refusal_buf.len(),
                &mut refusal_len,
            )
        },
        NUX_MACHINE_REFUSED
    );
    assert!(refused_cloud_session.is_null());
    assert!(refusal_len > 0);

    let mut app_standalone_session = ptr::null_mut();
    let mut app_standalone_name = 0u64;
    assert_eq!(
        unsafe {
            nux_machine_session_open_plan_standalone(
                app_plan,
                &mut app_standalone_session,
                &mut app_standalone_name,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
            )
        },
        NUX_MACHINE_OK
    );
    assert_eq!(app_standalone_name, plan_name);
    assert_eq!(
        query_session_screen_assets(app_standalone_session, "welcome"),
        welcome_ordinals
    );
    assert_eq!(unsafe { nux_machine_plan_free(app_plan) }, NUX_MACHINE_OK);
    unsafe { nux_machine_session_free(app_standalone_session) };

    // Both sessions can start independently after NuxMachinePlan was freed.
    let mut declined = NuxMachineStr { ptr: ptr::null(), len: 0 };
    assert_eq!(
        unsafe { nux_machine_start(session_a, str_view("app_opened"), 1_000, &mut declined) },
        NUX_MACHINE_OK
    );
    assert_eq!(
        unsafe { nux_machine_start(session_b, str_view("app_opened"), 2_000, &mut declined) },
        NUX_MACHINE_OK
    );

    assert_eq!(unsafe { nux_machine_session_free(session_a) }, NUX_MACHINE_OK);
    assert_eq!(unsafe { nux_machine_session_free(session_b) }, NUX_MACHINE_OK);
}
