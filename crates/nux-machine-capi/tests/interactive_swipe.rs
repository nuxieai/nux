//! C-ABI integration tests for `nux_machine_swipe_would` and `nux_machine_swipe`
//! interactive-press probing (`NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE` vs
//! `NUX_MACHINE_SWIPE_PRESSES`) on `"push"` and `"sheet"` routes.
#![allow(unsafe_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use core::ptr;
use nux_machine_capi::*;
use primer_compile::Header;
use primer_folder::{Compiled, Folder};

fn build_plan(main: &str) -> Vec<u8> {
    let files = [("main.pr", main)];
    let header = Header { app: "app", experience: "interactive-swipe", version: 1 };
    match primer_folder::compile(&Folder { root: "main", header, files: &files, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built.plan,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    }
}

unsafe fn open_session(plan: &[u8]) -> *mut NuxMachineSession {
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
    assert_eq!(status, NUX_MACHINE_OK, "{}", String::from_utf8_lossy(&err_buf[..err_len]));
    session
}

unsafe fn start_event(session: *mut NuxMachineSession, event: &str, now: i64) {
    let bytes = event.as_bytes();
    let mut declined = NuxMachineStr { ptr: ptr::null(), len: 0 };
    let status = unsafe {
        nux_machine_start(
            session,
            NuxMachineStr { ptr: bytes.as_ptr(), len: bytes.len() },
            now,
            &mut declined,
        )
    };
    assert_eq!(status, NUX_MACHINE_OK);
}

unsafe fn presented_count(session: *const NuxMachineSession) -> usize {
    let mut count = 0usize;
    assert_eq!(unsafe { nux_machine_presented_count(session, &mut count) }, NUX_MACHINE_OK);
    count
}

unsafe fn swipe_would(session: *const NuxMachineSession, index: usize, gesture: u32) -> u32 {
    let mut does = u32::MAX;
    assert_eq!(unsafe { nux_machine_swipe_would(session, index, gesture, &mut does) }, NUX_MACHINE_OK);
    does
}

unsafe fn deliver_swipe(session: *mut NuxMachineSession, index: usize, gesture: u32, now: i64) -> u32 {
    let mut did = u32::MAX;
    assert_eq!(unsafe { nux_machine_swipe(session, index, gesture, now, &mut did) }, NUX_MACHINE_OK);
    did
}

unsafe fn number_slot(session: *const NuxMachineSession, name: &str) -> f64 {
    let bytes = name.as_bytes();
    let mut val = NuxMachineValue {
        kind: 0,
        boolean: false,
        number: 0.0,
        text: NuxMachineStr { ptr: ptr::null(), len: 0 },
    };
    assert_eq!(
        unsafe { nux_machine_slot(session, NuxMachineStr { ptr: bytes.as_ptr(), len: bytes.len() }, &mut val) },
        NUX_MACHINE_OK
    );
    assert_eq!(val.kind, NUX_MACHINE_VALUE_NUMBER);
    val.number
}

#[test]
fn capi_swipe_would_distinguishes_interactive_clean_pop_from_confirm_modal_on_push() {
    let plan = build_plan(
        r##"
routes nav
  home "/"
  clean "/clean"
  guarded "/guarded"
  dialog "/dialog"

event client open_clean()
event client open_guarded()

component App
  state backs = 0
  state prompts = 0

  on open_clean
    go_clean

  on open_guarded
    go_guarded

  action go_clean
    nav = push(push(nav, path("home")), path("clean"))

  action go_guarded
    nav = push(push(nav, path("home")), path("guarded"))

  action clean_back
    backs = backs + 1
    nav = back(nav)

  action confirm_back
    prompts = prompts + 1
    nav = push(nav, path("dialog"))

  action close_dialog
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home
      if e.name == "clean"
        CleanPush(on_back=clean_back) presentation="push" swipe="back"
      if e.name == "guarded"
        GuardedPush(on_back=confirm_back) presentation="push" swipe="back"
      if e.name == "dialog"
        Dialog(on_close=close_dialog) presentation="sheet" swipe="close"

component Home
  view
    column
      text "Home"

component CleanPush
  props
    on_back: action
  view
    column
      button id="back" press=on_back
        text "Back"

component GuardedPush
  props
    on_back: action
  view
    column
      button id="back" press=on_back
        text "Back"

component Dialog
  props
    on_close: action
  view
    column
      button id="close" press=on_close
        text "Close"
"##,
    );

    unsafe {
        // 1. Clean-pop push route reports NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE.
        let clean = open_session(&plan);
        start_event(clean, "open_clean", 1_000);
        assert_eq!(presented_count(clean), 2);
        assert_eq!(
            swipe_would(clean, 1, NUX_MACHINE_GESTURE_BACK),
            NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE
        );
        // Probing (and simulating a cancelled gesture by not delivering) mutates zero state.
        assert_eq!(
            swipe_would(clean, 1, NUX_MACHINE_GESTURE_BACK),
            NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE
        );
        assert_eq!(number_slot(clean, "backs"), 0.0);
        assert_eq!(presented_count(clean), 2);

        // Delivering after UIKit interactive pop completes runs `clean_back` and pops cleanly.
        assert_eq!(
            deliver_swipe(clean, 1, NUX_MACHINE_GESTURE_BACK, 2_000),
            NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE
        );
        assert_eq!(number_slot(clean, "backs"), 1.0);
        assert_eq!(presented_count(clean), 1);
        assert_eq!(nux_machine_session_free(clean), NUX_MACHINE_OK);

        // 2. Push route whose back button opens a confirmation modal stays non-interactive PRESSES.
        let guarded = open_session(&plan);
        start_event(guarded, "open_guarded", 1_000);
        assert_eq!(presented_count(guarded), 2);
        assert_eq!(
            swipe_would(guarded, 1, NUX_MACHINE_GESTURE_BACK),
            NUX_MACHINE_SWIPE_PRESSES
        );
        assert_eq!(number_slot(guarded, "prompts"), 0.0);
        // Held swipe delivery invokes `confirm_back`, pushing the dialog without popping `guarded`.
        assert_eq!(
            deliver_swipe(guarded, 1, NUX_MACHINE_GESTURE_BACK, 2_000),
            NUX_MACHINE_SWIPE_PRESSES
        );
        assert_eq!(number_slot(guarded, "prompts"), 1.0);
        assert_eq!(presented_count(guarded), 3);
        assert_eq!(nux_machine_session_free(guarded), NUX_MACHINE_OK);
    }
}

#[test]
fn capi_swipe_would_distinguishes_interactive_clean_dismiss_from_confirm_modal_on_sheet() {
    let plan = build_plan(
        r##"
routes nav
  home "/"
  clean_sheet "/clean"
  root_exit_sheet "/root-exit"
  guarded_sheet "/guarded"
  confirm_modal "/confirm"

event client open_clean_sheet()
event client open_root_exit_sheet()
event client open_guarded_sheet()

component App
  state closes = 0
  state prompts = 0

  on open_clean_sheet
    go_clean_sheet

  on open_root_exit_sheet
    go_root_exit_sheet

  on open_guarded_sheet
    go_guarded_sheet

  action go_clean_sheet
    nav = push(push(nav, path("home")), path("clean_sheet"))

  action go_root_exit_sheet
    nav = push(nav, path("root_exit_sheet"))

  action go_guarded_sheet
    nav = push(push(nav, path("home")), path("guarded_sheet"))

  action dismiss_clean
    closes = closes + 1
    nav = back(nav)

  action dismiss_exit
    closes = closes + 1
    nav = empty(nav)
    exit

  action ask_confirm
    prompts = prompts + 1
    nav = push(nav, path("confirm_modal"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home
      if e.name == "clean_sheet"
        SheetPage(on_close=dismiss_clean) presentation="sheet" swipe="close"
      if e.name == "root_exit_sheet"
        SheetPage(on_close=dismiss_exit) presentation="sheet" swipe="close"
      if e.name == "guarded_sheet"
        SheetPage(on_close=ask_confirm) presentation="sheet" swipe="close"
      if e.name == "confirm_modal"
        ConfirmPage presentation="sheet" swipe=none

component Home
  view
    column
      text "Home"

component SheetPage
  props
    on_close: action
  view
    column
      button id="close" press=on_close
        text "Close"

component ConfirmPage
  view
    column
      text "Are you sure?"
"##,
    );

    unsafe {
        // 1. Clean-dismiss sheet over cover reports PRESSES_INTERACTIVE.
        let clean = open_session(&plan);
        start_event(clean, "open_clean_sheet", 1_000);
        assert_eq!(presented_count(clean), 2);
        assert_eq!(
            swipe_would(clean, 1, NUX_MACHINE_GESTURE_DOWN),
            NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE
        );
        // Cancel leaves state untouched.
        assert_eq!(number_slot(clean, "closes"), 0.0);
        // Complete delivers close handler and side effects cleanly.
        assert_eq!(
            deliver_swipe(clean, 1, NUX_MACHINE_GESTURE_DOWN, 2_000),
            NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE
        );
        assert_eq!(number_slot(clean, "closes"), 1.0);
        assert_eq!(presented_count(clean), 1);
        assert_eq!(nux_machine_session_free(clean), NUX_MACHINE_OK);

        // 2. Root sheet whose close handler exits cleanly reports PRESSES_INTERACTIVE.
        let root_exit = open_session(&plan);
        start_event(root_exit, "open_root_exit_sheet", 1_000);
        assert_eq!(presented_count(root_exit), 1);
        assert_eq!(
            swipe_would(root_exit, 0, NUX_MACHINE_GESTURE_DOWN),
            NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE
        );
        assert_eq!(number_slot(root_exit, "closes"), 0.0);
        let mut open = false;
        assert_eq!(nux_machine_record_open(root_exit, &mut open), NUX_MACHINE_OK);
        assert!(open);
        assert_eq!(
            deliver_swipe(root_exit, 0, NUX_MACHINE_GESTURE_DOWN, 2_000),
            NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE
        );
        assert_eq!(number_slot(root_exit, "closes"), 1.0);
        assert_eq!(presented_count(root_exit), 0);
        assert_eq!(nux_machine_record_open(root_exit, &mut open), NUX_MACHINE_OK);
        assert!(!open);
        assert_eq!(nux_machine_session_free(root_exit), NUX_MACHINE_OK);

        // 3. Sheet whose close button opens a confirmation modal stays non-interactive PRESSES.
        let guarded = open_session(&plan);
        start_event(guarded, "open_guarded_sheet", 1_000);
        assert_eq!(presented_count(guarded), 2);
        assert_eq!(
            swipe_would(guarded, 1, NUX_MACHINE_GESTURE_DOWN),
            NUX_MACHINE_SWIPE_PRESSES
        );
        assert_eq!(number_slot(guarded, "prompts"), 0.0);
        assert_eq!(
            deliver_swipe(guarded, 1, NUX_MACHINE_GESTURE_DOWN, 2_000),
            NUX_MACHINE_SWIPE_PRESSES
        );
        assert_eq!(number_slot(guarded, "prompts"), 1.0);
        assert_eq!(presented_count(guarded), 3);
        // Confirm sheet has swipe=none -> STAYS.
        assert_eq!(
            swipe_would(guarded, 2, NUX_MACHINE_GESTURE_DOWN),
            NUX_MACHINE_SWIPE_STAYS
        );
        assert_eq!(nux_machine_session_free(guarded), NUX_MACHINE_OK);
    }
}

#[test]
fn capi_swipe_would_rejects_non_root_sheet_exit_and_stacked_sheet_multi_pop() {
    let plan = build_plan(
        r##"
routes nav
  home "/"
  non_root_exit "/non-root-exit"
  sheet_a "/sheet-a"
  sheet_b_single "/sheet-b-single"
  sheet_b_both "/sheet-b-both"

event client open_non_root_exit()
event client open_stacked_single()
event client open_stacked_both()

component App
  on open_non_root_exit
    go_non_root_exit

  on open_stacked_single
    go_stacked_single

  on open_stacked_both
    go_stacked_both

  action go_non_root_exit
    nav = push(push(nav, path("home")), path("non_root_exit"))

  action go_stacked_single
    nav = push(push(push(nav, path("home")), path("sheet_a")), path("sheet_b_single"))

  action go_stacked_both
    nav = push(push(push(nav, path("home")), path("sheet_a")), path("sheet_b_both"))

  action exit_all
    nav = empty(nav)
    exit

  action pop_one
    nav = back(nav)

  action pop_two
    nav = back(back(nav))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home
      if e.name == "non_root_exit"
        SheetPage(on_close=exit_all) presentation="sheet" swipe="close"
      if e.name == "sheet_a"
        SheetPage(on_close=pop_one) presentation="sheet" swipe="close"
      if e.name == "sheet_b_single"
        SheetPage(on_close=pop_one) presentation="sheet" swipe="close"
      if e.name == "sheet_b_both"
        SheetPage(on_close=pop_two) presentation="sheet" swipe="close"

component Home
  view
    column
      text "Home"

component SheetPage
  props
    on_close: action
  view
    column
      button id="close" press=on_close
        text "Close"
"##,
    );

    unsafe {
        // 1. Non-root sheet over cover calling `exit` stays non-interactive PRESSES.
        let non_root = open_session(&plan);
        start_event(non_root, "open_non_root_exit", 1_000);
        assert_eq!(presented_count(non_root), 2);
        assert_eq!(
            swipe_would(non_root, 1, NUX_MACHINE_GESTURE_DOWN),
            NUX_MACHINE_SWIPE_PRESSES
        );
        assert_eq!(
            deliver_swipe(non_root, 1, NUX_MACHINE_GESTURE_DOWN, 2_000),
            NUX_MACHINE_SWIPE_PRESSES
        );
        assert_eq!(presented_count(non_root), 0);
        assert_eq!(nux_machine_session_free(non_root), NUX_MACHINE_OK);

        // 2. Stacked sheets [home, sheetA, sheetB]: popping both stays non-interactive PRESSES.
        let both = open_session(&plan);
        start_event(both, "open_stacked_both", 1_000);
        assert_eq!(presented_count(both), 3);
        assert_eq!(
            swipe_would(both, 2, NUX_MACHINE_GESTURE_DOWN),
            NUX_MACHINE_SWIPE_PRESSES
        );
        assert_eq!(
            deliver_swipe(both, 2, NUX_MACHINE_GESTURE_DOWN, 2_000),
            NUX_MACHINE_SWIPE_PRESSES
        );
        assert_eq!(presented_count(both), 1);
        assert_eq!(nux_machine_session_free(both), NUX_MACHINE_OK);

        // 3. Stacked sheets [home, sheetA, sheetB]: popping only sheetB is PRESSES_INTERACTIVE.
        let single = open_session(&plan);
        start_event(single, "open_stacked_single", 1_000);
        assert_eq!(presented_count(single), 3);
        assert_eq!(
            swipe_would(single, 2, NUX_MACHINE_GESTURE_DOWN),
            NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE
        );
        assert_eq!(
            deliver_swipe(single, 2, NUX_MACHINE_GESTURE_DOWN, 2_000),
            NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE
        );
        assert_eq!(presented_count(single), 2);
        assert_eq!(nux_machine_session_free(single), NUX_MACHINE_OK);
    }
}

#[test]
fn capi_presentation_settled_flips_e_presented_and_dispatches_presentationend_at_most_once() {
    let plan = build_plan(
        r##"
routes nav
  pack "/"
  sheet "/sheet"
  overlay "/overlay"

event client started()

component App
  state settled_log = ""
  state pack_settled_count = 0
  state sheet_settled_count = 0
  derive top_presented = top(nav)?.presented ?? false

  on started
    open_pack

  action open_pack
    nav = push(nav, path("pack"))

  action on_pack_settled
    pack_settled_count = pack_settled_count + 1
    settled_log = `${settled_log}pack,`

  action on_sheet_settled
    sheet_settled_count = sheet_settled_count + 1
    settled_log = `${settled_log}sheet,`

  action close_all
    nav = empty(nav)
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == "pack"
        Pack(presented=e.presented, close=close_all) presentation="cover" presentationend=on_pack_settled
      if e.name == "sheet"
        Sheet(presented=e.presented) presentation="sheet" swipe=none presentationend=on_sheet_settled
      if e.name == "overlay"
        Overlay(presented=e.presented) presentation="none"

component Pack
  props
    presented: boolean
    close: action
  view
    column
      if presented
        text "live" id="status_live"
      else
        text "rising" id="status_rising"
      button id="close" press=close
        text "Close"

component Sheet
  props
    presented: boolean
  view
    column
      text "Sheet"

component Overlay
  props
    presented: boolean
  view
    column
      text "Overlay"
"##,
    );

    unsafe {
        // Null session returns NUX_MACHINE_NULL_ARGUMENT.
        assert_eq!(
            nux_machine_presentation_settled(ptr::null_mut(), 1, 1, 100),
            NUX_MACHINE_NULL_ARGUMENT
        );

        let s = open_session(&plan);
        start_event(s, "started", 100);
        assert_eq!(presented_count(s), 1);

        let mut journey = 0u64;
        let mut instance = 0u64;
        let mut route = NuxMachineStr { ptr: ptr::null(), len: 0 };
        let mut presentation = 0u32;
        assert_eq!(
            nux_machine_presented(s, 0, &mut journey, &mut instance, &mut route, &mut presentation),
            NUX_MACHINE_OK
        );
        assert_eq!(number_slot(s, "pack_settled_count"), 0.0);

        // Stale journey and unknown instance are idempotent OK no-ops.
        assert_eq!(nux_machine_presentation_settled(s, journey + 99, instance, 150), NUX_MACHINE_OK);
        assert_eq!(nux_machine_presentation_settled(s, journey, instance + 99, 150), NUX_MACHINE_OK);
        assert_eq!(number_slot(s, "pack_settled_count"), 0.0);

        // Settling entry 0 fires `presentationend=` exactly once.
        assert_eq!(nux_machine_presentation_settled(s, journey, instance, 200), NUX_MACHINE_OK);
        assert_eq!(number_slot(s, "pack_settled_count"), 1.0);

        // Duplicate call is an idempotent no-op.
        assert_eq!(nux_machine_presentation_settled(s, journey, instance, 250), NUX_MACHINE_OK);
        assert_eq!(number_slot(s, "pack_settled_count"), 1.0);

        assert_eq!(nux_machine_session_free(s), NUX_MACHINE_OK);
    }
}
