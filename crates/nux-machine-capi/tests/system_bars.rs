//! C-ABI integration tests for `nux_machine_scene_system_bars`.
#![allow(unsafe_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use core::ptr;
use nux_machine_capi::*;
use primer_compile::Header;
use primer_folder::{Compiled, Folder};

fn build_plan(main: &str) -> Vec<u8> {
    let files = [("main.pr", main)];
    let header = Header { app: "app", experience: "sysbars", version: 1 };
    match primer_folder::compile(&Folder { root: "main", header, files: &files, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built.plan,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    }
}

#[test]
fn capi_scene_system_bars_reports_resolved_values_and_validates_args() {
    let plan = build_plan(
        r##"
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
      Hero

component Hero
  view
    column status-bar="light-content" home-bar="auto-hide" background-color="#ffffff"
      text "Hero"
"##,
    );

    let mut session = ptr::null_mut();
    let mut name = 0u64;
    let mut err_buf = vec![0u8; 4096];
    let mut err_len = 0usize;
    let status = unsafe {
        nux_machine_session_open(
            plan.as_ptr(),
            plan.len(),
            &mut session,
            &mut name,
            err_buf.as_mut_ptr(),
            err_buf.len(),
            &mut err_len,
        )
    };
    assert_eq!(status, NUX_MACHINE_OK);

    let event = b"started";
    let mut declined = NuxMachineStr { ptr: ptr::null(), len: 0 };
    let start_status = unsafe {
        nux_machine_start(
            session,
            NuxMachineStr { ptr: event.as_ptr(), len: event.len() },
            0,
            &mut declined,
        )
    };
    assert_eq!(start_status, NUX_MACHINE_OK);

    let mut count = 0usize;
    assert_eq!(unsafe { nux_machine_presented_count(session, &mut count) }, NUX_MACHINE_OK);
    assert_eq!(count, 1);

    let mut journey = 0u64;
    let mut instance = 0u64;
    let mut route_name = NuxMachineStr { ptr: ptr::null(), len: 0 };
    let mut presentation = 0u32;
    assert_eq!(
        unsafe {
            nux_machine_presented(session, 0, &mut journey, &mut instance, &mut route_name, &mut presentation)
        },
        NUX_MACHINE_OK
    );

    // NULL out pointer is rejected cleanly.
    assert_eq!(
        unsafe { nux_machine_scene_system_bars(session, journey, instance, ptr::null_mut()) },
        NUX_MACHINE_NULL_ARGUMENT
    );

    // Unknown instance returns NUX_MACHINE_UNKNOWN_INSTANCE.
    let mut bars = NuxMachineSystemBars::default();
    assert_eq!(
        unsafe { nux_machine_scene_system_bars(session, journey, 999_999, &mut bars) },
        NUX_MACHINE_UNKNOWN_INSTANCE
    );

    // Live presentation resolves expected system bars.
    assert_eq!(
        unsafe { nux_machine_scene_system_bars(session, journey, instance, &mut bars) },
        NUX_MACHINE_OK
    );
    assert_eq!(
        bars,
        NuxMachineSystemBars {
            status_light_ink: true,
            status_visible: true,
            home_light_ink: false,
            home_auto_hide: true,
        }
    );

    assert_eq!(unsafe { nux_machine_session_free(session) }, NUX_MACHINE_OK);
}
