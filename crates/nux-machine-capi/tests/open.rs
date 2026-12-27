//! A session opened from the bytes a server wrote, through the C interface
//! a phone calls: what it opens and what it refuses, and the world a host
//! says (whether anything is in the way, the device's connection, the
//! person's clock) reaching the record, the events that start it, and
//! what a call is made with and answered with. The bytes are built as a
//! server builds them at publish (`primer_folder::compile`).
#![allow(unsafe_code, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use core::ffi::c_void;
use core::mem::size_of;
use core::ptr;

use primer_compile::Header;
use primer_folder::{Built, Compiled, Folder};
use nux_machine_capi::*;
use primer_plan::{LoadError, Needs, Plan, Provides, decode_plan};

const HOUR: i64 = 3_600_000;
const NINE: i64 = 9 * HOUR;

/// Built as a server builds it at publish.
fn built(main: &str, experience: &str) -> Built {
    let files = [("main.pr", main)];
    let header = Header { app: "app", experience, version: 1 };
    match primer_folder::compile(&Folder { root: "main", header, files: &files, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    }
}

/// A plan that asks the device's connection as it starts: on line it
/// presents its paywall, off line it exits.
const OFFER: &str = "use device from \"nux/app\"\n\nroutes nav\n  paywall \"/\"\n\nevent client upgrade_tapped()\n\ncomponent Offer\n  on upgrade_tapped\n    open\n  action open\n    if device.onLine\n      nav = push(nav, path(\"paywall\"))\n    else\n      exit\n  view\n    for e in stack(nav) key=e.id\n      Paywall\n\ncomponent Paywall\n  view\n    text \"Go pro\"\n";

/// A plan that waits for 18:00 on the person's clock.
const EVENING: &str = "event client started()\n\ncomponent Evening\n  state shown = false\n\n  on started\n    arm\n\n  action arm\n    shown = false\n\n  task evening  when not shown\n    after(next 18:00, show)\n\n  action show\n    shown = true\n";

/// A plan with a server program: `book_call` has steps the server runs.
const BOOKING: &str = "event client started()\n\nsend post_message(text: string)  needs server\n\nsend book_call(email: string)  needs server\n  post_message(text=email)\n\ncomponent App\n  on started\n    book\n  action book\n    book_call(email=\"ana@example.com\")\n";

/// What `nux_machine_session_open` gave: the status, the session (NULL
/// unless it opened), the plan's name, and the refusal's text.
struct Opened {
    status: u32,
    session: *mut NuxMachineSession,
    name: u64,
    text: String,
}

fn open(plan: &[u8]) -> Opened {
    let mut session = ptr::null_mut();
    let mut name = 0;
    let mut buffer = vec![0u8; 4096];
    let mut len = 0;
    // SAFETY: live slices and out pointers for the call.
    let status = unsafe { nux_machine_session_open(plan.as_ptr(), plan.len(), &mut session, &mut name, buffer.as_mut_ptr(), buffer.len(), &mut len) };
    buffer.truncate(len);
    Opened { status, session, name, text: String::from_utf8(buffer).unwrap() }
}

fn free(session: *mut NuxMachineSession) {
    // SAFETY: a session `nux_machine_session_open` gave, freed once.
    assert_eq!(unsafe { nux_machine_session_free(session) }, NUX_MACHINE_OK);
}

/// Each row's kind after the last call.
fn kinds(session: *mut NuxMachineSession) -> Vec<u32> {
    let mut count = 0;
    // SAFETY: a live session and live storage.
    assert_eq!(unsafe { nux_machine_effect_count(session, &mut count) }, NUX_MACHINE_OK);
    (0..count)
        .map(|index| {
            let mut kind = 0;
            // SAFETY: a live session and live storage.
            assert_eq!(unsafe { nux_machine_effect_kind(session, index, &mut kind) }, NUX_MACHINE_OK);
            kind
        })
        .collect()
}

/// Each wake the last call's rows ask for.
fn wakes(session: *mut NuxMachineSession) -> Vec<Option<i64>> {
    kinds(session)
        .into_iter()
        .enumerate()
        .filter(|(_, kind)| *kind == NUX_MACHINE_ROW_WAKE_AT)
        .map(|(index, _)| {
            let (mut has, mut at) = (false, 0);
            // SAFETY: a live session and live storage.
            assert_eq!(unsafe { nux_machine_effect_wake_at(session, index, &mut has, &mut at) }, NUX_MACHINE_OK);
            has.then_some(at)
        })
        .collect()
}

fn start(session: *mut NuxMachineSession, event: &str, now: i64) -> u32 {
    let mut declined = NuxMachineStr { ptr: ptr::null(), len: 0 };
    // SAFETY: a live session; the event's bytes live for the call.
    unsafe { nux_machine_start(session, NuxMachineStr { ptr: event.as_ptr(), len: event.len() }, now, &mut declined) }
}

/// The plan's name as the plan itself says it, loaded apart from the
/// session, by a host that performs every extern it names.
fn name_of(bytes: &[u8]) -> u64 {
    let tables = decode_plan(bytes).unwrap();
    let provides = Provides::nothing().performing(tables.externs.iter().map(|row| (tables.string(row.name).unwrap().to_owned(), row.place)));
    Plan::load(tables, &provides).unwrap().name().0
}

#[test]
fn a_plan_opens_and_starts() {
    let built = built(EVENING, "evening");
    let opened = open(&built.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);
    assert!(!opened.session.is_null());
    assert_eq!(opened.name, name_of(&built.plan));
    assert!(opened.text.is_empty());
    assert_eq!(start(opened.session, "started", NINE), NUX_MACHINE_OK);
    free(opened.session);
}

/// Bytes that are not a plan are refused as the plan's bytes, with what
/// the plan's reader found.
#[test]
fn bytes_that_are_not_a_plan_are_refused() {
    for plan in [&b"not a plan"[..], &[][..]] {
        let opened = open(plan);
        assert_eq!(opened.status, NUX_MACHINE_REFUSED);
        assert!(opened.session.is_null());
        assert_eq!(opened.text, format!("the plan's bytes were refused: {}\n", decode_plan(plan).unwrap_err()));
    }
}

/// A server program is never a phone's: it is refused as needing the
/// server.
#[test]
fn a_server_program_is_refused() {
    let built = built(BOOKING, "booking");
    let server = built.server.as_ref().expect("a server program");
    let opened = open(server);
    assert_eq!(opened.status, NUX_MACHINE_REFUSED);
    assert!(opened.session.is_null());
    assert_eq!(opened.text, format!("the plan was not loaded: {}\n", LoadError::Needs(Needs::Server)));
    // The client's plan beside it opens.
    let client = open(&built.plan);
    assert_eq!(client.status, NUX_MACHINE_OK, "{}", client.text);
    free(client.session);
}

/// Every cut of a plan's bytes is refused: none is the plan, none panics.
#[test]
fn every_cut_of_the_bytes_is_refused() {
    let built = built(OFFER, "offer");
    for cut in 0..built.plan.len() {
        let opened = open(&built.plan[..cut]);
        assert_eq!(opened.status, NUX_MACHINE_REFUSED, "the plan cut at {cut}");
        assert!(opened.text.starts_with("the plan's bytes were refused: "), "{}", opened.text);
    }
}

#[test]
fn a_null_pointer_with_a_length_is_a_null_argument() {
    let built = built(EVENING, "evening");
    let mut session = ptr::null_mut();
    let mut name = 0;
    // SAFETY: NULL with a length is answered before anything is read.
    unsafe {
        assert_eq!(nux_machine_session_open(ptr::null(), 4, &mut session, &mut name, ptr::null_mut(), 0, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);
        assert_eq!(nux_machine_session_open(built.plan.as_ptr(), built.plan.len(), ptr::null_mut(), &mut name, ptr::null_mut(), 0, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);
        assert_eq!(nux_machine_session_open(built.plan.as_ptr(), built.plan.len(), &mut session, &mut name, ptr::null_mut(), 8, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);
    }
    assert!(session.is_null());
}

/// A buffer too small takes as much of the text as fits, and the whole
/// length says how much to ask for again.
#[test]
fn a_small_buffer_takes_the_start_of_the_text_and_its_whole_length() {
    let whole = open(b"not a plan").text;
    let mut session = ptr::null_mut();
    let mut name = 0;
    let mut buffer = [0u8; 10];
    let mut len = 0;
    let plan = b"not a plan";
    // SAFETY: live slices and out pointers for the call.
    let status = unsafe { nux_machine_session_open(plan.as_ptr(), plan.len(), &mut session, &mut name, buffer.as_mut_ptr(), buffer.len(), &mut len) };
    assert_eq!(status, NUX_MACHINE_REFUSED);
    assert_eq!(len, whole.len());
    assert_eq!(&buffer[..], &whole.as_bytes()[..10]);
}

/// The device's connection the host says before the start is the one the
/// plan reads: on line it presents its paywall; off line its first step
/// exits, which changes nothing, so the start did not happen (`unstarted`).
#[test]
fn the_connection_said_before_the_start_is_the_one_the_plan_reads() {
    let built = built(OFFER, "offer");
    for online in [false, true] {
        let opened = open(&built.plan);
        assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);
        // SAFETY: a live session.
        assert_eq!(unsafe { nux_machine_online(opened.session, online, NINE) }, NUX_MACHINE_OK);
        let started = start(opened.session, "upgrade_tapped", NINE);
        let rows = kinds(opened.session);
        if online {
            assert_eq!(started, NUX_MACHINE_OK);
            assert!(rows.contains(&NUX_MACHINE_ROW_PRESENT), "{rows:?}");
        } else {
            assert_eq!(started, NUX_MACHINE_DECLINED);
            let mut reason = 0;
            // SAFETY: a live session and live storage.
            assert_eq!(unsafe { nux_machine_declined_reason(opened.session, &mut reason) }, NUX_MACHINE_OK);
            assert_eq!(reason, NUX_MACHINE_DECLINED_UNSTARTED);
            assert!(rows.is_empty(), "{rows:?}");
        }
        free(opened.session);
    }
}

/// `clear` and `online` said with no record open deliver nothing.
#[test]
fn the_world_said_with_no_record_delivers_nothing() {
    let built = built(OFFER, "offer");
    let opened = open(&built.plan);
    // SAFETY: a live session.
    unsafe {
        assert_eq!(nux_machine_clear(opened.session, true, NINE), NUX_MACHINE_OK);
        assert_eq!(nux_machine_clear(opened.session, false, NINE), NUX_MACHINE_OK);
        assert_eq!(nux_machine_online(opened.session, false, NINE), NUX_MACHINE_OK);
        assert_eq!(nux_machine_online(opened.session, false, NINE), NUX_MACHINE_OK);
    }
    assert!(kinds(opened.session).is_empty());
    free(opened.session);
}

/// A clock that answers a fixed number of hours past each midnight of
/// the Unix epoch's days: the time zone `offset` hours behind UTC.
unsafe extern "C" fn zoned(context: *mut c_void, after: i64, hour: u32, minute: u32, out_at: *mut i64) -> bool {
    // SAFETY: the context is the test's offset, live for the session.
    let offset = unsafe { *context.cast::<i64>() };
    let day = 24 * HOUR;
    let time = i64::from(hour) * HOUR + i64::from(minute) * 60_000 + offset * HOUR;
    let today = after.div_euclid(day) * day + time;
    let at = if today > after { today } else { today + day };
    // SAFETY: the session hands a live out pointer.
    unsafe { *out_at = at };
    true
}

/// A clock that answers `after` itself, which is not after it.
unsafe extern "C" fn stopped(_: *mut c_void, after: i64, _: u32, _: u32, out_at: *mut i64) -> bool {
    // SAFETY: the session hands a live out pointer.
    unsafe { *out_at = after };
    true
}

fn clock(next: unsafe extern "C" fn(*mut c_void, i64, u32, u32, *mut i64) -> bool, context: *mut c_void) -> NuxMachineClock {
    NuxMachineClock { struct_size: size_of::<NuxMachineClock>() as u32, context, next_time_of_day: Some(next) }
}

/// `next 18:00` is read on the clock the host hands in: the record asks
/// to be woken at the moment that clock says, in its time zone.
#[test]
fn a_time_of_day_is_read_on_the_host_clock() {
    let built = built(EVENING, "evening");
    for offset in [0i64, 5] {
        let opened = open(&built.plan);
        let mut held = offset;
        let given = clock(zoned, (&raw mut held).cast());
        // SAFETY: a live session; `held` lives until the session is freed.
        assert_eq!(unsafe { nux_machine_clock(opened.session, &given, NINE) }, NUX_MACHINE_OK);
        assert_eq!(start(opened.session, "started", NINE), NUX_MACHINE_OK);
        assert_eq!(wakes(opened.session), [Some(18 * HOUR + offset * HOUR)]);
        free(opened.session);
    }
}

/// An answer that is not after the moment asked about is not taken: the
/// resource stays as the plan starts it, and nothing is woken for it.
#[test]
fn a_clock_answer_not_after_the_moment_is_not_taken() {
    let built = built(EVENING, "evening");
    let opened = open(&built.plan);
    let given = clock(stopped, ptr::null_mut());
    // SAFETY: a live session.
    assert_eq!(unsafe { nux_machine_clock(opened.session, &given, NINE) }, NUX_MACHINE_OK);
    assert_eq!(start(opened.session, "started", NINE), NUX_MACHINE_OK);
    assert!(wakes(opened.session).iter().all(Option::is_none), "{:?}", wakes(opened.session));
    free(opened.session);
}

#[test]
fn a_clock_that_does_not_fit_changes_nothing() {
    let built = built(EVENING, "evening");
    let opened = open(&built.plan);
    let mut small = clock(stopped, ptr::null_mut());
    small.struct_size -= 1;
    let none = NuxMachineClock { next_time_of_day: None, ..clock(stopped, ptr::null_mut()) };
    // SAFETY: a live session and live structs.
    unsafe {
        assert_eq!(nux_machine_clock(opened.session, &small, NINE), NUX_MACHINE_CLOCK_DOES_NOT_FIT);
        assert_eq!(nux_machine_clock(opened.session, &none, NINE), NUX_MACHINE_CLOCK_DOES_NOT_FIT);
        assert_eq!(nux_machine_clock(opened.session, ptr::null(), NINE), NUX_MACHINE_NULL_ARGUMENT);
    }
    // No clock was taken: 18:00 stays as the plan starts it.
    assert_eq!(start(opened.session, "started", NINE), NUX_MACHINE_OK);
    assert!(wakes(opened.session).iter().all(Option::is_none), "{:?}", wakes(opened.session));
    free(opened.session);
}

/// A plan with two entries, each on an event the phone sees.
const TWO_STARTS: &str = "event client opened()\n\nevent client paid(plan: string)\n\ncomponent App\n  on opened\n    go\n  on paid\n    go\n  action go\n    exit\n";

fn text(given: NuxMachineStr) -> String {
    if given.ptr.is_null() {
        assert_eq!(given.len, 0, "an absent string has no length");
        return String::new();
    }
    // SAFETY: the session keeps it readable until the next call.
    let bytes = unsafe { core::slice::from_raw_parts(given.ptr, given.len) };
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// Every start of the session's plan: each event's name and its side.
fn starts(session: *mut NuxMachineSession) -> Vec<(String, u32)> {
    let mut count = 0;
    // SAFETY: a live session and live storage.
    assert_eq!(unsafe { nux_machine_start_count(session, &mut count) }, NUX_MACHINE_OK);
    (0..count)
        .map(|index| {
            let (mut event, mut place) = (NuxMachineStr { ptr: ptr::null(), len: 0 }, 0);
            // SAFETY: a live session and live storage.
            assert_eq!(unsafe { nux_machine_start_event(session, index, &mut event, &mut place) }, NUX_MACHINE_OK);
            (text(event), place)
        })
        .collect()
}

/// The plan's starts are its `on` lines for events, in order, each the
/// client's. Oracle: the source's `event client` and `on` lines.
#[test]
fn the_starts_are_the_events_the_plan_starts_on() {
    let built = built(TWO_STARTS, "starts");
    let opened = open(&built.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);
    let client = NUX_MACHINE_PLACE_CLIENT;
    assert_eq!(starts(opened.session), [("opened".to_owned(), client), ("paid".to_owned(), client)]);
    let (mut event, mut place) = (NuxMachineStr { ptr: ptr::null(), len: 0 }, 0);
    // SAFETY: a live session and live storage; NULL out pointers are refused.
    unsafe {
        assert_eq!(nux_machine_start_event(opened.session, 2, &mut event, &mut place), NUX_MACHINE_OUT_OF_RANGE);
        assert_eq!(nux_machine_start_event(opened.session, 0, ptr::null_mut(), &mut place), NUX_MACHINE_NULL_ARGUMENT);
        assert_eq!(nux_machine_start_count(opened.session, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);
    }
    // A plan whose only entry is on an event has that one start.
    let evening = built_and_opened(EVENING, "evening");
    assert_eq!(starts(evening), [("started".to_owned(), client)]);
    free(evening);
    free(opened.session);
}

fn built_and_opened(source: &str, experience: &str) -> *mut NuxMachineSession {
    let built = built(source, experience);
    let opened = open(&built.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);
    opened.session
}

/// A plan whose action sends `order` with a value of every kind a send
/// carries but a moment and a map: a shape holding a text, an enum and an
/// optional that holds nothing, a number, a duration, an optional that
/// holds a text, and a list. Its reply's note is optional.
const ORDER: &str = "event client started()

shape Item
  name: string
  size: enum<\"small\", \"large\">
  note: option<string>

shape Answered
  ok: boolean
  note: option<string>

send order(item: Item, count: number, wait: duration, gift: option<string>, tags: string[]): Answered  needs client

component App
  state left = \"\"
  mutation ordered: Answered  then took

  on started
    buy

  action buy
    send ordered = order(item=Item(name=\"tea\", size=\"large\", note=none), count=2, wait=6h, gift=some(\"for ana\"), tags=[\"green\", \"loose\"])

  action took
    match ordered
      case some(ordered)
        left = match ordered.note { case some(note) => note, case none => \"no note\" }
      case none
";

/// A node of a call's arguments, copied out.
#[derive(Debug, PartialEq)]
enum Node {
    Bool(bool),
    Number(f64),
    Text(String),
    Enum(String),
    None,
    Duration(i64),
    Moment(i64),
    Shape(usize),
    List(usize),
}

/// The call row's index, its id, and each node of its arguments with its
/// name; the call is `order`.
fn the_call(session: *mut NuxMachineSession) -> (usize, NuxMachineCallId, Vec<(String, Node)>) {
    let index = kinds(session).iter().position(|kind| *kind == NUX_MACHINE_ROW_CALL).expect("a call row");
    let (id, ext, _, nodes) = call_at(session, index);
    assert_eq!(ext, "order");
    (index, id, nodes)
}

/// The call row `index`: its id, the extern's name, where it runs, and
/// each node of its arguments with its name.
fn call_at(session: *mut NuxMachineSession, index: usize) -> (NuxMachineCallId, String, u32, Vec<(String, Node)>) {
    let mut id = NuxMachineCallId { record: 0, generation: 0, counter: 0 };
    let (mut ext, mut awaited, mut place) = (NuxMachineStr { ptr: ptr::null(), len: 0 }, false, 0);
    let mut count = 0;
    // SAFETY: a live session and live storage, here and below.
    unsafe {
        assert_eq!(nux_machine_effect_call(session, index, &mut id, &mut ext, &mut awaited, &mut place), NUX_MACHINE_OK);
        assert_eq!(nux_machine_effect_call_argument_count(session, index, &mut count), NUX_MACHINE_OK);
    }
    let nodes = (0..count)
        .map(|node| {
            let none = NuxMachineStr { ptr: ptr::null(), len: 0 };
            let mut argument = NuxMachineArgument { name: none, kind: 0, boolean: false, number: 0.0, milliseconds: 0, text: none, children: 0 };
            // SAFETY: as above.
            assert_eq!(unsafe { nux_machine_effect_call_argument(session, index, node, &mut argument) }, NUX_MACHINE_OK);
            let value = match argument.kind {
                NUX_MACHINE_VALUE_BOOLEAN => Node::Bool(argument.boolean),
                NUX_MACHINE_VALUE_NUMBER => Node::Number(argument.number),
                NUX_MACHINE_VALUE_TEXT => Node::Text(text(argument.text)),
                NUX_MACHINE_VALUE_ENUM => Node::Enum(text(argument.text)),
                NUX_MACHINE_VALUE_NONE => Node::None,
                NUX_MACHINE_VALUE_DURATION => Node::Duration(argument.milliseconds),
                NUX_MACHINE_VALUE_MOMENT => Node::Moment(argument.milliseconds),
                NUX_MACHINE_VALUE_SHAPE => Node::Shape(argument.children),
                NUX_MACHINE_VALUE_LIST => Node::List(argument.children),
                other => panic!("a node of kind {other}"),
            };
            (text(argument.name), value)
        })
        .collect();
    (id, text(ext), place, nodes)
}

/// A send's arguments are read through C, each parameter in its order,
/// what a shape or a list holds right after it. Oracle: the `order(...)`
/// line of the source.
#[test]
fn a_call_carries_its_arguments() {
    let session = built_and_opened(ORDER, "order");
    assert_eq!(start(session, "started", NINE), NUX_MACHINE_OK);
    let (index, _, nodes) = the_call(session);
    let named = |name: &str, node: Node| (name.to_owned(), node);
    assert_eq!(
        nodes,
        [
            named("item", Node::Shape(3)),
            named("name", Node::Text("tea".to_owned())),
            named("size", Node::Enum("large".to_owned())),
            named("note", Node::None),
            named("count", Node::Number(2.0)),
            named("wait", Node::Duration(6 * HOUR)),
            named("gift", Node::Text("for ana".to_owned())),
            named("tags", Node::List(2)),
            named("", Node::Text("green".to_owned())),
            named("", Node::Text("loose".to_owned())),
        ]
    );
    let none = NuxMachineStr { ptr: ptr::null(), len: 0 };
    let mut argument = NuxMachineArgument { name: none, kind: 0, boolean: false, number: 0.0, milliseconds: 0, text: none, children: 0 };
    let mut count = 0;
    let other = kinds(session).iter().position(|kind| *kind != NUX_MACHINE_ROW_CALL).expect("a row that is not a call");
    // SAFETY: a live session and live storage.
    unsafe {
        assert_eq!(nux_machine_effect_call_argument(session, index, nodes.len(), &mut argument), NUX_MACHINE_OUT_OF_RANGE);
        assert_eq!(nux_machine_effect_call_argument(session, other, 0, &mut argument), NUX_MACHINE_WRONG_KIND);
        assert_eq!(nux_machine_effect_call_argument_count(session, other, &mut count), NUX_MACHINE_WRONG_KIND);
        assert_eq!(nux_machine_effect_call_argument(session, index, 0, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);
    }
    free(session);
}

/// The slot `name` read through C.
fn slot(session: *mut NuxMachineSession, name: &str) -> NuxMachineValue {
    let mut value = NuxMachineValue { kind: 0, boolean: false, number: 0.0, text: NuxMachineStr { ptr: ptr::null(), len: 0 } };
    // SAFETY: a live session and live storage.
    assert_eq!(unsafe { nux_machine_slot(session, NuxMachineStr { ptr: name.as_ptr(), len: name.len() }, &mut value) }, NUX_MACHINE_OK);
    value
}

/// A reply may give an optional field none, and the record takes it as
/// none. Oracle: the source's `case none => "no note"`, and a reply that gives the
/// note, which the record reads as given.
#[test]
fn a_reply_gives_an_optional_field_none() {
    let none = NuxMachineValue { kind: NUX_MACHINE_VALUE_NONE, boolean: false, number: 0.0, text: NuxMachineStr { ptr: ptr::null(), len: 0 } };
    let yes = NuxMachineValue { kind: NUX_MACHINE_VALUE_BOOLEAN, boolean: true, ..none };
    let note = "left at the door";
    let given = NuxMachineValue { kind: NUX_MACHINE_VALUE_TEXT, text: NuxMachineStr { ptr: note.as_ptr(), len: note.len() }, ..none };
    for (fields, left) in [([yes, none], "no note"), ([yes, given], note)] {
        let session = built_and_opened(ORDER, "order");
        assert_eq!(start(session, "started", NINE), NUX_MACHINE_OK);
        let (_, id, _) = the_call(session);
        // SAFETY: a live session and live fields for the call.
        assert_eq!(unsafe { nux_machine_reply(session, id, fields.as_ptr(), fields.len(), ptr::null(), NINE + 1000) }, NUX_MACHINE_OK);
        let value = slot(session, "left");
        assert_eq!((value.kind, text(value.text)), (NUX_MACHINE_VALUE_TEXT, left.to_owned()));
        free(session);
    }
}

/// Stillwater's files, which a publish builds the bytes of.
const STILLWATER: [(&str, &str); 5] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/stillwater/main.pr")),
    ("paywall.pr", include_str!("../../primer-compile/fixtures/stillwater/paywall.pr")),
    ("plan-card.pr", include_str!("../../primer-compile/fixtures/stillwater/plan-card.pr")),
    ("screens.pr", include_str!("../../primer-compile/fixtures/stillwater/screens.pr")),
    ("done.pr", include_str!("../../primer-compile/fixtures/stillwater/done.pr")),
];

/// Stillwater opened from its bytes, with no stand-in for the person,
/// asks the server who the person is and whether they have `pro` as it
/// starts, each a call row the host answers: `customer` with no argument
/// and `access` with `name` `"pro"`, both run on the server.
///
/// Oracle: Stillwater's own lines `resource who: Customer = customer()`
/// and `resource pro = access("pro")`, which its `start` reads first, and
/// the `source server` declarations of both in `nuxie/person`.
#[test]
fn stillwater_asks_who_the_person_is_as_call_rows() {
    let header = Header { app: "app", experience: "stillwater", version: 1 };
    let built = match primer_folder::compile(&Folder { root: "main", header, files: &STILLWATER, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&STILLWATER)),
    };
    let opened = open(&built.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);
    // SAFETY: a live session.
    assert_eq!(unsafe { nux_machine_online(opened.session, true, NINE) }, NUX_MACHINE_OK);
    assert_eq!(start(opened.session, "onboarding_completed", NINE), NUX_MACHINE_OK);
    let calls: Vec<(String, u32, Vec<(String, Node)>)> = kinds(opened.session)
        .iter()
        .enumerate()
        .filter(|(_, kind)| **kind == NUX_MACHINE_ROW_CALL)
        .map(|(index, _)| {
            let (_, ext, place, nodes) = call_at(opened.session, index);
            (ext, place, nodes)
        })
        .collect();
    let asked = |name: &str| calls.iter().find(|(ext, _, _)| ext == name).unwrap_or_else(|| panic!("no call row for `{name}`: {calls:?}"));
    assert_eq!(asked("customer"), &("customer".to_owned(), NUX_MACHINE_PLACE_SERVER, vec![]));
    assert_eq!(asked("access"), &("access".to_owned(), NUX_MACHINE_PLACE_SERVER, vec![("name".to_owned(), Node::Text("pro".to_owned()))]));
    free(opened.session);
}

/// The paywall whose plan cards are a `for` keyed by each product's id.
const VIEWS_FOR: [(&str, &str); 4] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/views-for/main.pr")),
    ("paywall.pr", include_str!("../../primer-compile/fixtures/views-for/paywall.pr")),
    ("plan-card.pr", include_str!("../../primer-compile/fixtures/views-for/plan-card.pr")),
    ("main.test.pr", include_str!("../../primer-compile/fixtures/views-for/main.test.pr")),
];

/// Two names the app has not handed in yet, shown by a `for` keyed by the
/// name itself.
const KEYS_WHILE_LOADING: [(&str, &str); 2] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/keys-while-loading/main.pr")),
    ("names.pr", include_str!("../../primer-compile/fixtures/keys-while-loading/names.pr")),
];

/// Built from `files` as a server builds it at publish.
fn built_folder(files: &[(&str, &str)], experience: &str) -> Built {
    let header = Header { app: "app", experience, version: 1 };
    match primer_folder::compile(&Folder { root: "main", header, files, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(files)),
    }
}

/// Views-for opens on a phone from the bytes a publish builds of it.
///
/// Oracle: UNIV-7706, where opening these bytes was refused with "the plan
/// was not loaded: regions row 1 field key at 2 trips when a new record is
/// made": its products are still loading when a plan is opened, so the
/// three plan cards' ids are all empty and their keys repeat.
#[test]
fn views_for_opens_from_its_bytes() {
    let built = built_folder(&VIEWS_FOR, "views-for");
    let opened = open(&built.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);
    free(opened.session);
}

/// A `for` keyed by two values the app has not handed in yet builds, opens,
/// and when its rows are shown while both are still empty, ends the
/// Experience on `action.check`, as any repeated key does.
///
/// Oracle: a value read before it arrives is its type's empty value (the
/// language spec, "An incoming value always has a value"), so both names
/// are `""`; and a repeated key is not refused, it ends the Experience
/// when shown (the coordinator's ruling of 2026-11-28).
#[test]
fn a_for_keyed_by_two_empty_values_builds_opens_and_ends_when_shown() {
    let built = built_folder(&KEYS_WHILE_LOADING, "keys-while-loading");
    let opened = open(&built.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);
    assert_eq!(start(opened.session, "opened", NINE), NUX_MACHINE_OK);
    let ends: Vec<(u32, Option<String>)> = kinds(opened.session)
        .iter()
        .enumerate()
        .filter(|(_, kind)| **kind == NUX_MACHINE_ROW_END)
        .map(|(index, _)| {
            let (mut reason, mut has_fault) = (0, false);
            let mut fault = NuxMachineStr { ptr: ptr::null(), len: 0 };
            // SAFETY: a live session and live storage.
            assert_eq!(unsafe { nux_machine_effect_end(opened.session, index, &mut reason, &mut has_fault, &mut fault) }, NUX_MACHINE_OK);
            (reason, has_fault.then(|| text(fault)))
        })
        .collect();
    assert_eq!(ends, [(NUX_MACHINE_END_FAULT, Some("action.check".to_owned()))]);
    free(opened.session);
}

/// The compiler's fixtures, beside this crate.
fn fixtures() -> std::path::PathBuf {
    let crate_dir = std::path::PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")));
    crate_dir.parent().expect("the folder of the crates").join("primer-compile/fixtures")
}

/// Every fixture folder that builds opens on a phone: what `nux build`
/// accepts, a phone accepts, because the compiler checks a plan with the
/// machine's own `load_plan` and a phone opens it with the same.
///
/// Oracle: the phone's own open path (`nux_machine_session_open`), held to
/// what the compiler built.
#[test]
fn every_fixture_that_builds_opens_on_a_phone() {
    let mut folders: Vec<std::path::PathBuf> = std::fs::read_dir(fixtures())
        .expect("the fixtures")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.join("main.pr").is_file())
        .collect();
    folders.sort();
    let mut opened_names = Vec::new();
    let mut refused = Vec::new();
    for folder in &folders {
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        let mut owned: Vec<(String, String)> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "pr"))
            .map(|path| (path.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&path).unwrap()))
            .collect();
        owned.sort();
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let header = Header { app: "app", experience: &name, version: 1 };
        let Compiled::Built(built) = primer_folder::compile(&Folder { root: "main", header, files: &files, assets: &[], drawings: &[] }) else {
            continue;
        };
        let opened = open(&built.plan);
        if opened.status == NUX_MACHINE_OK {
            free(opened.session);
            opened_names.push(name);
        } else {
            refused.push(format!("{name}: {}", opened.text));
        }
    }
    assert!(refused.is_empty(), "built, but refused on a phone:\n{}", refused.join("\n"));
    for name in ["stillwater", "views-for", "keys-while-loading"] {
        assert!(opened_names.iter().any(|opened| opened == name), "{name} built and opened: {opened_names:?}");
    }
    assert!(opened_names.len() > folders.len() / 2, "{} of {} folders built", opened_names.len(), folders.len());
}

const DEVICE_SYNC_CAPI: [(&str, &str); 1] = [(
    "main.pr",
    "\
routes nav
  main \"/\"

event client go()

shape Reply
  ok: boolean

send create_contact(email: string, retries: number, vip: boolean, note: option<string>): Reply  needs server

component App
  state done = false
  mutation saved: Reply  then kept

  on go
    begin

  action begin
    send saved = create_contact(email=\"ana@example.com\", retries=2, vip=true, note=none)
    nav = push(nav, path(\"main\"))

  action kept
    done = true

  view
    for e in stack(nav) key=e.id
      Main

component Main
  view
    text \"hello\"
",
)];

#[test]
fn device_sync_capi_helpers_emit_said_held_copy_call_json_and_take_by_number() {
    let built = built_folder(&DEVICE_SYNC_CAPI, "sync-capi-demo");
    let opened = open(&built.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);

    // Before start, no held copy.
    let (mut has_copy, mut rec_id, mut generation, mut has_entry, mut entry) = (true, 99, 99, true, 99);
    assert_eq!(
        unsafe { nux_machine_held_copy(opened.session, &mut has_copy, &mut rec_id, &mut generation, &mut has_entry, &mut entry) },
        NUX_MACHINE_OK
    );
    assert!(!has_copy);

    assert_eq!(start(opened.session, "go", NINE), NUX_MACHINE_OK);

    // After start, held copy is record 1, generation 0, entry 0.
    assert_eq!(
        unsafe { nux_machine_held_copy(opened.session, &mut has_copy, &mut rec_id, &mut generation, &mut has_entry, &mut entry) },
        NUX_MACHINE_OK
    );
    assert!(has_copy);
    assert_eq!(rec_id, 1);
    assert_eq!(generation, 0);
    assert!(has_entry);
    assert_eq!(entry, 0);

    // Say reports -> report_said emits standalone Said bytes (header PRMC + kind 1).
    assert_eq!(unsafe { nux_machine_reached(opened.session) }, NUX_MACHINE_OK);
    assert_eq!(unsafe { nux_machine_say(opened.session) }, NUX_MACHINE_OK);
    let mut report_count = 0usize;
    assert_eq!(unsafe { nux_machine_report_count(opened.session, &mut report_count) }, NUX_MACHINE_OK);
    assert!(report_count >= 1);
    let mut max_num = 0u64;
    let mut saw_start = false;
    for i in 0..report_count {
        let (mut num, mut kind, mut ptr, mut len) = (0u64, 0u32, ptr::null(), 0usize);
        assert_eq!(unsafe { nux_machine_report_said(opened.session, i, &mut num, &mut kind, &mut ptr, &mut len) }, NUX_MACHINE_OK);
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
        assert!(bytes.len() >= 8);
        assert_eq!(&bytes[..4], b"PRMC");
        assert_eq!(bytes[4], 1, "must encode Kind::Said (1), not Kind::Report (2)");
        if kind == NUX_MACHINE_SAID_START {
            saw_start = true;
        }
        max_num = max_num.max(num);
    }
    assert!(saw_start, "expected a NUX_MACHINE_SAID_START report");

    // Pending server call exposes send name + JSON arguments object.
    let mut call_count = 0usize;
    assert_eq!(unsafe { nux_machine_call_ask_count(opened.session, &mut call_count) }, NUX_MACHINE_OK);
    assert_eq!(call_count, 1);
    let mut call_id = NuxMachineCallId { record: 0, generation: 0, counter: 0 };
    let (mut ask_ptr, mut ask_len) = (ptr::null(), 0usize);
    assert_eq!(unsafe { nux_machine_call_ask(opened.session, 0, &mut call_id, &mut ask_ptr, &mut ask_len) }, NUX_MACHINE_OK);
    let mut send = NuxMachineStr { ptr: ptr::null(), len: 0 };
    let mut args = NuxMachineStr { ptr: ptr::null(), len: 0 };
    assert_eq!(unsafe { nux_machine_call_arrival_json(opened.session, call_id, &mut send, &mut args) }, NUX_MACHINE_OK);
    assert_eq!(text(send), "create_contact");
    assert_eq!(text(args), r#"{"email":"ana@example.com","retries":2,"vip":true,"note":null}"#);

    // taken_number acknowledges all reports without needing Kind::Taken bytes.
    assert_eq!(unsafe { nux_machine_taken_number(opened.session, max_num) }, NUX_MACHINE_OK);
    assert_eq!(unsafe { nux_machine_report_count(opened.session, &mut report_count) }, NUX_MACHINE_OK);
    assert_eq!(report_count, 0);

    free(opened.session);
}

/// Regression for UNIV-8355: `nux_machine_scene_asset_dimensions` exposes the
/// declared intrinsic `(width, height)` decoded from views v5 for `Picture`
/// and `Video` assets, writes `(0, 0)` for non-media assets (`PlatformFont`,
/// `Font`, `Script`, `Shader`), and guards out-of-range indices and NULL
/// pointers consistently with `nux_machine_scene_asset`.
#[test]
fn scene_asset_dimensions_reports_declared_picture_and_video_sizes() {
    use primer_compile::{Asset, AssetKind};

    let script = "\
type Inputs = {}
local function init(self: Inputs, context: Context): boolean
  local _s = context:shader(\"shaders/glow.wgsl\")
  return true
end
local function draw(self: Inputs, renderer: Renderer)
end
return function(): Node<Inputs>
  return { init = init, draw = draw }
end
";
    let main = "\
use canvas from \"nux/graphics\"

font \"Brand\"
  400 = \"fonts/brand.ttf\"

routes nav
  home \"/\"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      text \"Default\"
      text \"Branded\" font-family=\"Brand\"
      image \"assets/hero.png\" width=320
      video \"assets/intro.mp4\" autoplay=true muted=true width=320
      canvas \"scripts/fx.luau\" width=100 height=100
";
    let files = [("main.pr", main), ("scripts/fx.luau", script)];
    let assets = [
        Asset { path: "fonts/brand.ttf", kind: AssetKind::Font, bytes: 1024 },
        Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 1200, height: 600 }, bytes: 2048 },
        Asset { path: "assets/intro.mp4", kind: AssetKind::Video { width: 640, height: 360 }, bytes: 4096 },
        Asset { path: "shaders/glow.wgsl", kind: AssetKind::Shader, bytes: 256 },
    ];
    let header = Header { app: "app", experience: "asset-dims", version: 1 };
    let built = match primer_folder::compile(&Folder { root: "main", header, files: &files, assets: &assets, drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    let opened = open(&built.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);
    let s = opened.session;

    let mut count = 0usize;
    assert_eq!(unsafe { nux_machine_scene_asset_count(s, &mut count) }, NUX_MACHINE_OK);
    assert_eq!(count, 6);

    let mut saw_picture = false;
    let mut saw_video = false;
    let mut saw_non_media = 0usize;
    for pos in 0..count {
        let (mut kind, mut path) = (0u32, NuxMachineStr { ptr: ptr::null(), len: 0 });
        let (mut width, mut height) = (u32::MAX, u32::MAX);
        unsafe {
            assert_eq!(nux_machine_scene_asset(s, pos, &mut kind, &mut path), NUX_MACHINE_OK);
            assert_eq!(nux_machine_scene_asset_dimensions(s, pos, &mut width, &mut height), NUX_MACHINE_OK);
        }
        match kind {
            NUX_MACHINE_ASSET_PICTURE => {
                assert_eq!(text(path), "assets/hero.png");
                assert_eq!((width, height), (1200, 600));
                saw_picture = true;
            }
            NUX_MACHINE_ASSET_VIDEO => {
                assert_eq!(text(path), "assets/intro.mp4");
                assert_eq!((width, height), (640, 360));
                saw_video = true;
            }
            NUX_MACHINE_ASSET_PLATFORM_FONT
            | NUX_MACHINE_ASSET_PLATFORM_FONT_ITALIC
            | NUX_MACHINE_ASSET_FONT
            | NUX_MACHINE_ASSET_SCRIPT
            | NUX_MACHINE_ASSET_SHADER => {
                assert_eq!((width, height), (0, 0), "non-media kind {kind} must report (0, 0)");
                saw_non_media += 1;
            }
            other => panic!("unexpected asset kind {other}"),
        }
    }
    assert!(saw_picture, "expected Picture asset");
    assert!(saw_video, "expected Video asset");
    assert_eq!(saw_non_media, 4, "expected PlatformFont, Font, Script, and Shader");

    // Out-of-range and NULL pointer guards.
    let (mut width, mut height) = (77u32, 88u32);
    unsafe {
        assert_eq!(nux_machine_scene_asset_dimensions(s, count, &mut width, &mut height), NUX_MACHINE_OUT_OF_RANGE);
        assert_eq!(nux_machine_scene_asset_dimensions(s, usize::MAX, &mut width, &mut height), NUX_MACHINE_OUT_OF_RANGE);
        assert_eq!((width, height), (77, 88), "out-of-range must leave out params untouched");
        assert_eq!(nux_machine_scene_asset_dimensions(ptr::null(), 0, &mut width, &mut height), NUX_MACHINE_NULL_ARGUMENT);
        assert_eq!(nux_machine_scene_asset_dimensions(s, 0, ptr::null_mut(), &mut height), NUX_MACHINE_NULL_ARGUMENT);
        assert_eq!(nux_machine_scene_asset_dimensions(s, 0, &mut width, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);
    }

    free(s);
}

#[test]
fn capi_video_events_armed_and_scene_video_event() {
    let source = r#"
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
      Home

component Home
  state ended_seen: boolean = false
  state last_t: number = 0
  action on_done
    ended_seen = true
  action on_time(t: number)
    last_t = t
  view
    column
      video "assets/intro.mp4" id="clip" ended=on_done timeupdate=on_time width=320 height=180
"#;
    let assets = [primer_compile::Asset {
        path: "assets/intro.mp4",
        kind: primer_compile::AssetKind::Video { width: 320, height: 180 },
        bytes: 4096,
    }];
    let (plan, _names, _scene) = primer_compile::compile_with_scene_in(
        &[("main.pr", source)],
        &assets,
        &[],
        "main",
        &primer_compile::Header { app: "app", experience: "capi-video", version: 1 },
    )
    .unwrap();
    let plan_bytes = primer_plan::encode_plan(plan.tables()).unwrap();

    let opened = open(&plan_bytes);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);
    let s = opened.session;
    assert_eq!(start(s, "started", 100), NUX_MACHINE_OK);

    let mut presented_count = 0usize;
    unsafe { assert_eq!(nux_machine_presented_count(s, &mut presented_count), NUX_MACHINE_OK) };
    assert_eq!(presented_count, 1);
    let mut journey = 0u64;
    let mut instance = 0u64;
    let mut route = NuxMachineStr { ptr: ptr::null(), len: 0 };
    let mut pres_kind = 0u32;
    unsafe {
        assert_eq!(
            nux_machine_presented(s, 0, &mut journey, &mut instance, &mut route, &mut pres_kind),
            NUX_MACHINE_OK
        );
    }
    assert_ne!(journey, 0);

    // Find the created VideoBase id by probing armed flags on created ids 1..32.
    let mut video_id = None;
    let mut armed_flags = 0u32;
    for candidate in 1u64..32 {
        let obj = nux_machine_session::engine_path::NuxMachineSceneObject {
            struct_size: size_of::<nux_machine_session::engine_path::NuxMachineSceneObject>() as u32,
            local_id: 0,
            path: ptr::null(),
            path_len: 0,
            row_keys: ptr::null(),
            row_key_count: 0,
            created_id: candidate,
            object_kind: 2,
        };
        let mut flags = 0u32;
        unsafe {
            assert_eq!(
                nux_machine_video_events_armed(s, journey, instance, &obj, &mut flags),
                NUX_MACHINE_OK
            );
        }
        if flags != 0 {
            video_id = Some(candidate);
            armed_flags = flags;
            break;
        }
    }
    let video_id = video_id.expect("created VideoBase id with armed flags");
    assert_eq!(armed_flags, NUX_MACHINE_VIDEO_ARMED_ENDED | NUX_MACHINE_VIDEO_ARMED_TIMEUPDATE);

    let obj = nux_machine_session::engine_path::NuxMachineSceneObject {
        struct_size: size_of::<nux_machine_session::engine_path::NuxMachineSceneObject>() as u32,
        local_id: 0,
        path: ptr::null(),
        path_len: 0,
        row_keys: ptr::null(),
        row_key_count: 0,
        created_id: video_id,
        object_kind: 2,
    };
    unsafe {
        // Valid events succeed.
        assert_eq!(
            nux_machine_scene_video_event(s, journey, instance, &obj, NUX_MACHINE_VIDEO_EVENT_TIMEUPDATE, 4.5, 500),
            NUX_MACHINE_OK
        );
        assert_eq!(
            nux_machine_scene_video_event(s, journey, instance, &obj, NUX_MACHINE_VIDEO_EVENT_ENDED, 0.0, 600),
            NUX_MACHINE_OK
        );
        // Invalid seconds (negative / NaN) or unknown event return WRONG_KIND.
        assert_eq!(
            nux_machine_scene_video_event(s, journey, instance, &obj, NUX_MACHINE_VIDEO_EVENT_TIMEUPDATE, -1.0, 700),
            NUX_MACHINE_WRONG_KIND
        );
        assert_eq!(
            nux_machine_scene_video_event(s, journey, instance, &obj, NUX_MACHINE_VIDEO_EVENT_DURATIONCHANGE, f64::NAN, 700),
            NUX_MACHINE_WRONG_KIND
        );
        assert_eq!(
            nux_machine_scene_video_event(s, journey, instance, &obj, 99, 0.0, 700),
            NUX_MACHINE_WRONG_KIND
        );
        // NULL pointer guards.
        assert_eq!(
            nux_machine_scene_video_event(s, journey, instance, ptr::null(), NUX_MACHINE_VIDEO_EVENT_ENDED, 0.0, 700),
            NUX_MACHINE_NULL_ARGUMENT
        );
        assert_eq!(
            nux_machine_video_events_armed(s, journey, instance, &obj, ptr::null_mut()),
            NUX_MACHINE_NULL_ARGUMENT
        );
    }

    free(s);
}

fn open_standalone(plan: &[u8]) -> Opened {
    let mut session = ptr::null_mut();
    let mut name = 0u64;
    let mut buf = vec![0u8; 4096];
    let mut len = 0usize;
    let status = unsafe {
        nux_machine_session_open_standalone(
            plan.as_ptr(),
            plan.len(),
            &mut session,
            &mut name,
            buf.as_mut_ptr(),
            buf.len(),
            &mut len,
        )
    };
    buf.truncate(len.min(buf.len()));
    Opened {
        status,
        session,
        name,
        text: String::from_utf8_lossy(&buf).into_owned(),
    }
}

#[test]
fn standalone_session_capi_refuses_sync_and_server_and_restores_on_relaunch() {
    let server_plan = built(BOOKING, "standalone-capi-server");
    let opened_srv = open_standalone(&server_plan.plan);
    assert_eq!(opened_srv.status, NUX_MACHINE_OK, "{}", opened_srv.text);
    assert_eq!(start(opened_srv.session, "started", NINE), NUX_MACHINE_SERVER_UNAVAILABLE);
    assert!(kinds(opened_srv.session).is_empty());
    free(opened_srv.session);

    let persist_src = r#"
routes nav
  home "/"

event client started()

component Root
  state count = 0  persist

  on started
    open

  action open
    count = 1
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column
      text "Hello"
"#;
    let built_plan = built(persist_src, "standalone-capi-persist");
    let opened1 = open_standalone(&built_plan.plan);
    assert_eq!(opened1.status, NUX_MACHINE_OK, "{}", opened1.text);
    assert_eq!(start(opened1.session, "started", NINE), NUX_MACHINE_OK);

    // Sync control calls are no-ops or return NUX_MACHINE_SERVER_UNAVAILABLE.
    unsafe {
        assert_eq!(nux_machine_reached(opened1.session), NUX_MACHINE_OK);
        assert_eq!(nux_machine_say(opened1.session), NUX_MACHINE_OK);
        let mut report_count = 99usize;
        assert_eq!(nux_machine_report_count(opened1.session, &mut report_count), NUX_MACHINE_OK);
        assert_eq!(report_count, 0);
        let mut has_ask = true;
        let mut ask_ptr = ptr::null();
        let mut ask_len = 99usize;
        assert_eq!(nux_machine_ask_if_current(opened1.session, &mut has_ask, &mut ask_ptr, &mut ask_len), NUX_MACHINE_OK);
        assert!(!has_ask);
        assert_eq!(ask_len, 0);
        assert_eq!(nux_machine_taken_number(opened1.session, 1), NUX_MACHINE_SERVER_UNAVAILABLE);
        assert_eq!(nux_machine_taken(opened1.session, ptr::null(), 0), NUX_MACHINE_SERVER_UNAVAILABLE);
        assert_eq!(nux_machine_answer(opened1.session, ptr::null(), 0), NUX_MACHINE_SERVER_UNAVAILABLE);
        assert_eq!(nux_machine_copy(opened1.session, ptr::null(), 0, NINE), NUX_MACHINE_SERVER_UNAVAILABLE);
    }

    let count_name = NuxMachineStr {
        ptr: b"count".as_ptr(),
        len: 5,
    };
    let mut val = NuxMachineValue {
        kind: 0,
        boolean: false,
        number: 0.0,
        text: NuxMachineStr { ptr: ptr::null(), len: 0 },
    };
    let disk_bytes = unsafe {
        assert_eq!(nux_machine_slot(opened1.session, count_name, &mut val), NUX_MACHINE_OK);
        assert_eq!(val.kind, NUX_MACHINE_VALUE_NUMBER);
        assert_eq!(val.number, 1.0);
        let mut disk_ptr = ptr::null();
        let mut disk_len = 0usize;
        assert_eq!(nux_machine_disk(opened1.session, &mut disk_ptr, &mut disk_len), NUX_MACHINE_OK);
        core::slice::from_raw_parts(disk_ptr, disk_len).to_vec()
    };
    free(opened1.session);

    // Relaunch via nux_machine_resume (does not require original start event):
    // restores open Experience with persisted count preserved and emits
    // NUX_MACHINE_ROW_PRESENT.
    let opened2 = open_standalone(&built_plan.plan);
    assert_eq!(opened2.status, NUX_MACHINE_OK, "{}", opened2.text);
    unsafe {
        let mut resumed_empty = true;
        assert_eq!(nux_machine_resume(opened2.session, NINE + 500, &mut resumed_empty), NUX_MACHINE_OK);
        assert!(!resumed_empty);
        assert_eq!(
            nux_machine_restore(opened2.session, disk_bytes.as_ptr(), disk_bytes.len()),
            NUX_MACHINE_OK
        );
        let mut resumed = false;
        assert_eq!(nux_machine_resume(opened2.session, NINE + 1_000, &mut resumed), NUX_MACHINE_OK);
        assert!(resumed);
    }
    assert!(
        kinds(opened2.session).contains(&NUX_MACHINE_ROW_PRESENT),
        "relaunch must emit NUX_MACHINE_ROW_PRESENT for the restored open page"
    );
    unsafe {
        assert_eq!(nux_machine_slot(opened2.session, count_name, &mut val), NUX_MACHINE_OK);
        assert_eq!(val.kind, NUX_MACHINE_VALUE_NUMBER);
        assert_eq!(val.number, 1.0);
        // Round-refusal getter returns OK when no driver refusal occurred, and
        // guards NULL out pointer.
        let mut round_refusal = 99u32;
        assert_eq!(nux_machine_take_round_refusal(opened2.session, &mut round_refusal), NUX_MACHINE_OK);
        assert_eq!(round_refusal, NUX_MACHINE_OK);
        assert_eq!(nux_machine_take_round_refusal(opened2.session, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);
    }
    free(opened2.session);

    // Restoring a cloud-synced snapshot into a standalone session is refused with
    // NUX_MACHINE_DISK_REFUSED.
    let cloud = open(&built_plan.plan);
    assert_eq!(cloud.status, NUX_MACHINE_OK, "{}", cloud.text);
    assert_eq!(start(cloud.session, "started", NINE), NUX_MACHINE_OK);
    let cloud_disk = unsafe {
        assert_eq!(nux_machine_say(cloud.session), NUX_MACHINE_OK);
        let mut disk_ptr = ptr::null();
        let mut disk_len = 0usize;
        assert_eq!(nux_machine_disk(cloud.session, &mut disk_ptr, &mut disk_len), NUX_MACHINE_OK);
        core::slice::from_raw_parts(disk_ptr, disk_len).to_vec()
    };
    free(cloud.session);

    let standalone_refuse = open_standalone(&built_plan.plan);
    assert_eq!(standalone_refuse.status, NUX_MACHINE_OK, "{}", standalone_refuse.text);
    unsafe {
        assert_eq!(
            nux_machine_restore(standalone_refuse.session, cloud_disk.as_ptr(), cloud_disk.len()),
            NUX_MACHINE_DISK_REFUSED
        );
    }
    free(standalone_refuse.session);
}

#[test]
fn c_abi_resources_and_row_call_library_work_end_to_end() {
    let source = r#"
use device, open_link from "nux/app"
use Purchase, restore from "nux/store"

routes nav
  home "/"

shape Profile
  name: string
  note: option<string>

resource profile: Profile  needs client
resource flag: boolean  needs client
send local_ping(tag: string)  needs client
event client go()

component Root
  state captured = ""
  state flag_seen = false
  state online_seen = false
  mutation restored: Purchase

  on go
    begin

  action begin
    captured = profile.name
    flag_seen = flag
    online_seen = device.onLine
    open_link(url="https://nuxie.io")
    send restored = restore()
    local_ping(tag="hi")
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column
      text "ok"
"#;
    unsafe fn read_str(text: NuxMachineStr) -> String {
        if text.ptr.is_null() || text.len == 0 {
            return String::new();
        }
        String::from_utf8(unsafe { core::slice::from_raw_parts(text.ptr, text.len) }.to_vec()).unwrap()
    }
    let built_plan = built(source, "c_abi_resources");
    let opened = open_standalone(&built_plan.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);

    // 1. Resource introspection
    let mut count = 0usize;
    unsafe {
        assert_eq!(nux_machine_resource_count(opened.session, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);
        assert_eq!(nux_machine_resource_count(opened.session, &mut count), NUX_MACHINE_OK);
    }
    assert_eq!(count, 3);
    let mut saw = std::collections::BTreeMap::new();
    for i in 0..count {
        let mut name = NuxMachineStr { ptr: ptr::null(), len: 0 };
        let mut kind = 0u32;
        let mut optional = false;
        let mut place = 99u32;
        let mut host_settable = false;
        unsafe {
            assert_eq!(
                nux_machine_resource_info(opened.session, i, &mut name, &mut kind, &mut optional, &mut place, &mut host_settable),
                NUX_MACHINE_OK
            );
            saw.insert(read_str(name), (kind, optional, place, host_settable));
        }
    }
    assert_eq!(saw.get("device"), Some(&(NUX_MACHINE_VALUE_SHAPE, false, NUX_MACHINE_PLACE_CLIENT, false)));
    assert_eq!(saw.get("profile"), Some(&(NUX_MACHINE_VALUE_SHAPE, false, NUX_MACHINE_PLACE_CLIENT, true)));
    assert_eq!(saw.get("flag"), Some(&(NUX_MACHINE_VALUE_BOOLEAN, false, NUX_MACHINE_PLACE_CLIENT, true)));
    unsafe {
        let mut name = NuxMachineStr { ptr: ptr::null(), len: 0 };
        let mut kind = 0u32;
        let mut optional = false;
        let mut place = 0u32;
        let mut host_settable = false;
        assert_eq!(
            nux_machine_resource_info(opened.session, count, &mut name, &mut kind, &mut optional, &mut place, &mut host_settable),
            NUX_MACHINE_OUT_OF_RANGE
        );
        assert_eq!(
            nux_machine_resource_info(opened.session, 0, ptr::null_mut(), &mut kind, &mut optional, &mut place, &mut host_settable),
            NUX_MACHINE_NULL_ARGUMENT
        );
    }

    // 2. Setting host-supplied resources vs rejecting runtime-owned `device`, unknown, bad JSON, bad kind.
    let s = |text: &str| NuxMachineStr { ptr: text.as_ptr(), len: text.len() };
    let v_bool = |b: bool| NuxMachineValue {
        kind: NUX_MACHINE_VALUE_BOOLEAN,
        boolean: b,
        number: 0.0,
        text: NuxMachineStr { ptr: ptr::null(), len: 0 },
    };
    let v_bad_kind = NuxMachineValue {
        kind: NUX_MACHINE_VALUE_SHAPE,
        boolean: false,
        number: 0.0,
        text: NuxMachineStr { ptr: ptr::null(), len: 0 },
    };
    unsafe {
        assert_eq!(
            nux_machine_set_resource_json(opened.session, s("device"), s(r#"{"onLine":true,"prefersReducedMotion":false,"platform":"ios"}"#), NINE),
            NUX_MACHINE_RESOURCE_DOES_NOT_FIT
        );
        assert_eq!(nux_machine_set_resource(opened.session, s("unknown"), v_bool(true), NINE), NUX_MACHINE_UNKNOWN_RESOURCE);
        assert_eq!(nux_machine_set_resource(opened.session, s("flag"), v_bad_kind, NINE), NUX_MACHINE_RESOURCE_DOES_NOT_FIT);
        assert_eq!(
            nux_machine_set_resource_json(opened.session, s("profile"), s(r#"{"name":"Ada","extra":1}"#), NINE),
            NUX_MACHINE_RESOURCE_DOES_NOT_FIT
        );
        let bad_utf8 = NuxMachineStr { ptr: [0xFFu8].as_ptr(), len: 1 };
        assert_eq!(nux_machine_set_resource_json(opened.session, s("profile"), bad_utf8, NINE), NUX_MACHINE_NOT_UTF8);

        // Both runtime-owned `online` + host-supplied `flag`/`profile` work together.
        assert_eq!(nux_machine_online(opened.session, true, NINE), NUX_MACHINE_OK);
        assert_eq!(nux_machine_set_resource(opened.session, s("flag"), v_bool(true), NINE), NUX_MACHINE_OK);
        assert_eq!(
            nux_machine_set_resource_json(opened.session, s("profile"), s(r#"{"name":"Ada"}"#), NINE),
            NUX_MACHINE_OK
        );
    }

    assert_eq!(start(opened.session, "go", NINE + 10), NUX_MACHINE_OK);

    // 3. Verify `captured`, `flag_seen`, `online_seen` AND `nux_machine_row_call_library`!
    let mut slot_val = v_bool(false);
    unsafe {
        assert_eq!(nux_machine_slot(opened.session, s("captured"), &mut slot_val), NUX_MACHINE_OK);
        assert_eq!(slot_val.kind, NUX_MACHINE_VALUE_TEXT);
        assert_eq!(read_str(slot_val.text), "Ada");
        assert_eq!(nux_machine_slot(opened.session, s("flag_seen"), &mut slot_val), NUX_MACHINE_OK);
        assert!(slot_val.boolean);
        assert_eq!(nux_machine_slot(opened.session, s("online_seen"), &mut slot_val), NUX_MACHINE_OK);
        assert!(slot_val.boolean);
    }

    let mut row_count = 0usize;
    unsafe {
        assert_eq!(nux_machine_effect_count(opened.session, &mut row_count), NUX_MACHINE_OK);
    }
    let mut call_libs = Vec::new();
    let mut non_call_idx = None;
    for i in 0..row_count {
        let mut kind = 0u32;
        unsafe {
            assert_eq!(nux_machine_effect_kind(opened.session, i, &mut kind), NUX_MACHINE_OK);
        }
        if kind == NUX_MACHINE_ROW_CALL {
            let mut id = NuxMachineCallId { record: 0, generation: 0, counter: 0 };
            let mut ext_name = NuxMachineStr { ptr: ptr::null(), len: 0 };
            let mut awaited = false;
            let mut call_place = 0u32;
            let mut lib = NuxMachineStr { ptr: ptr::null(), len: 0 };
            unsafe {
                assert_eq!(
                    nux_machine_effect_call(opened.session, i, &mut id, &mut ext_name, &mut awaited, &mut call_place),
                    NUX_MACHINE_OK
                );
                let ext_copied = read_str(ext_name);
                assert_eq!(nux_machine_row_call_library(opened.session, i, &mut lib), NUX_MACHINE_OK);
                let lib_opt = if lib.ptr.is_null() && lib.len == 0 {
                    None
                } else {
                    Some(read_str(lib))
                };
                call_libs.push((ext_copied, lib_opt));
            }
        } else {
            non_call_idx = Some(i);
        }
    }
    assert_eq!(
        call_libs,
        vec![
            ("open_link".to_owned(), Some("nux/app".to_owned())),
            ("restore".to_owned(), Some("nux/store".to_owned())),
            ("local_ping".to_owned(), None),
        ]
    );
    let non_call = non_call_idx.expect("expected a non-call row such as PRESENT");
    unsafe {
        let mut lib = NuxMachineStr { ptr: ptr::null(), len: 0 };
        assert_eq!(nux_machine_row_call_library(opened.session, non_call, &mut lib), NUX_MACHINE_WRONG_KIND);
        assert_eq!(nux_machine_row_call_library(opened.session, row_count, &mut lib), NUX_MACHINE_OUT_OF_RANGE);
        assert_eq!(nux_machine_row_call_library(opened.session, 0, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);
    }

    // 4. Live mid-session resource update succeeds without error.
    unsafe {
        assert_eq!(
            nux_machine_set_resource_json(opened.session, s("profile"), s(r#"{"name":"Grace","note":"updated"}"#), NINE + 20),
            NUX_MACHINE_OK
        );
    }
    free(opened.session);
}

#[test]
fn shared_plan_handle_opens_cloud_and_standalone_sessions_without_reparsing() {
    let built = built(OFFER, "shared-plan");
    let mut plan: *mut NuxMachinePlan = ptr::null_mut();
    let mut plan_name = 0u64;
    let mut buf = vec![0u8; 1024];
    let mut refusals_len = 0usize;
    unsafe {
        assert_eq!(
            nux_machine_plan_open(
                built.plan.as_ptr(),
                built.plan.len(),
                &mut plan,
                &mut plan_name,
                buf.as_mut_ptr(),
                buf.len(),
                &mut refusals_len
            ),
            NUX_MACHINE_OK
        );
        assert!(!plan.is_null());
        assert_eq!(plan_name, name_of(&built.plan));
        assert_eq!(refusals_len, 0);

        let mut start_count = 0usize;
        assert_eq!(nux_machine_plan_start_count(plan, &mut start_count), NUX_MACHINE_OK);
        assert_eq!(start_count, 1);

        let mut event = NuxMachineStr { ptr: ptr::null(), len: 0 };
        let mut start_place = 99u32;
        assert_eq!(nux_machine_plan_start_event(plan, 0, &mut event, &mut start_place), NUX_MACHINE_OK);
        let event_str = core::str::from_utf8(core::slice::from_raw_parts(event.ptr, event.len)).unwrap();
        assert_eq!(event_str, "upgrade_tapped");
        assert_eq!(start_place, NUX_MACHINE_PLACE_CLIENT);

        let mut requires_server = true;
        assert_eq!(
            nux_machine_plan_start_entry_requires_server_answers(plan, 0, &mut requires_server),
            NUX_MACHINE_OK
        );
        assert!(!requires_server, "client-only device.onLine plan must not require server answers");

        let mut s1: *mut NuxMachineSession = ptr::null_mut();
        let mut s1_name = 0u64;
        assert_eq!(
            nux_machine_session_open_plan(plan, &mut s1, &mut s1_name, ptr::null_mut(), 0, ptr::null_mut()),
            NUX_MACHINE_OK
        );
        assert_eq!(s1_name, plan_name);

        let mut s2: *mut NuxMachineSession = ptr::null_mut();
        let mut s2_name = 0u64;
        assert_eq!(
            nux_machine_session_open_plan_standalone(plan, &mut s2, &mut s2_name, ptr::null_mut(), 0, ptr::null_mut()),
            NUX_MACHINE_OK
        );
        assert_eq!(s2_name, plan_name);

        // Sessions remain valid after freeing the shared plan handle.
        assert_eq!(nux_machine_plan_free(plan), NUX_MACHINE_OK);
        assert_eq!(nux_machine_plan_free(ptr::null_mut()), NUX_MACHINE_OK);
        assert_eq!(nux_machine_plan_free(plan), NUX_MACHINE_NOT_A_PLAN);

        // `OFFER` checks `device.onLine`; mark both sessions online before starting.
        assert_eq!(nux_machine_online(s1, true, NINE), NUX_MACHINE_OK);
        assert_eq!(nux_machine_online(s2, true, NINE), NUX_MACHINE_OK);
        assert_eq!(start(s1, "upgrade_tapped", NINE), NUX_MACHINE_OK);
        assert_eq!(start(s2, "upgrade_tapped", NINE), NUX_MACHINE_OK);
        free(s1);
        free(s2);
    }
}

#[test]
fn entry_server_dependency_detects_server_facts_actions_and_startup_tasks() {
    // 1. Entry action reading server `count(...)` (unconditional start) must require server answers.
    let counted_pr = "\
use count from \"nuxie/person\"

routes nav
  home \"/\"

event client go()

component Root
  resource shown = count(\"go\")
  state seen = 0
  on go
    open
  action open
    seen = shown
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
    let built_counted = built(counted_pr, "counted-action");
    let opened = open(&built_counted.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);
    let mut requires = false;
    unsafe {
        assert_eq!(
            nux_machine_start_entry_requires_server_answers(opened.session, 0, &mut requires),
            NUX_MACHINE_OK
        );
    }
    assert!(requires, "entry action reading server count() must require server answers");
    free(opened.session);

    // 2. Entry whose action only sets local state while a startup task checks server count() must require server answers.
    let task_pr = "\
use count from \"nuxie/person\"

routes nav
  home \"/\"

event client go()

component Root
  resource shown = count(\"go\")
  state asked = false
  on go
    mark
  action mark
    asked = true
  task route_on_count  when asked and shown > 0  needs ui
    change(present)
  action present
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
    let built_task = built(task_pr, "startup-task");
    let opened_task = open(&built_task.plan);
    assert_eq!(opened_task.status, NUX_MACHINE_OK, "{}", opened_task.text);
    let mut task_requires = false;
    unsafe {
        assert_eq!(
            nux_machine_start_entry_requires_server_answers(opened_task.session, 0, &mut task_requires),
            NUX_MACHINE_OK
        );
    }
    assert!(task_requires, "startup-reachable task reading server count() must require server answers");
    free(opened_task.session);
}

#[test]
fn screen_assets_preserve_global_ordinals_and_include_in_scene_custom_transitions() {
    let pr = "\
routes nav
  first \"/\"
  overlay \"/overlay\"
  sheet_page \"/sheet\"

event client go()

component Root
  on go
    open
  action open
    nav = push(nav, path(\"first\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"first\"
        First  presentation=\"cover\"
      if e.name == \"overlay\"
        Overlay  presentation=\"custom\"
      if e.name == \"sheet_page\"
        SheetPage  presentation=\"sheet\" swipe=none

component SheetPage
  view
    image \"assets/a_sheet_only.png\"

component First
  view
    image \"assets/b_first.png\"

component Overlay
  view
    image \"assets/c_custom_overlay.png\"
";
    let files = [("main.pr", pr)];
    let assets = [
        primer_compile::Asset {
            path: "assets/a_sheet_only.png",
            kind: primer_compile::AssetKind::Picture { width: 64, height: 64 },
            bytes: 128,
        },
        primer_compile::Asset {
            path: "assets/b_first.png",
            kind: primer_compile::AssetKind::Picture { width: 64, height: 64 },
            bytes: 128,
        },
        primer_compile::Asset {
            path: "assets/c_custom_overlay.png",
            kind: primer_compile::AssetKind::Picture { width: 64, height: 64 },
            bytes: 128,
        },
    ];
    let header = Header { app: "app", experience: "screen-assets", version: 1 };
    let built = match primer_folder::compile(&Folder { root: "main", header, files: &files, assets: &assets, drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    let opened = open(&built.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);

    // Collect global asset paths by original global ordinal.
    let mut total_assets = 0usize;
    unsafe {
        assert_eq!(nux_machine_scene_asset_count(opened.session, &mut total_assets), NUX_MACHINE_OK);
    }
    let mut global_paths = Vec::new();
    for pos in 0..total_assets {
        let mut kind = 0u32;
        let mut path = NuxMachineStr { ptr: ptr::null(), len: 0 };
        unsafe {
            assert_eq!(nux_machine_scene_asset(opened.session, pos, &mut kind, &mut path), NUX_MACHINE_OK);
            let s = if path.ptr.is_null() {
                String::new()
            } else {
                core::str::from_utf8(core::slice::from_raw_parts(path.ptr, path.len)).unwrap().to_owned()
            };
            global_paths.push(s);
        }
    }
    let sheet_ord = global_paths.iter().position(|p| p == "assets/a_sheet_only.png").expect("sheet asset");
    let first_ord = global_paths.iter().position(|p| p == "assets/b_first.png").expect("first asset");
    let custom_ord = global_paths.iter().position(|p| p == "assets/c_custom_overlay.png").expect("custom overlay asset");

    // Query Screen 1 ("first"): must preserve original global ordinals, include `first_ord`
    // AND in-scene `custom` transition `custom_ord`, and exclude separate-page `sheet_ord`!
    let route = "first";
    let route_str = NuxMachineStr { ptr: route.as_ptr(), len: route.len() };
    let mut count = 0usize;
    unsafe {
        assert_eq!(nux_machine_scene_screen_assets(opened.session, route_str, ptr::null_mut(), 0, &mut count), NUX_MACHINE_OK);
    }
    let mut ordinals = vec![usize::MAX; count];
    let mut count2 = 0usize;
    unsafe {
        assert_eq!(
            nux_machine_scene_screen_assets(opened.session, route_str, ordinals.as_mut_ptr(), ordinals.len(), &mut count2),
            NUX_MACHINE_OK
        );
    }
    assert_eq!(count, count2);
    assert!(ordinals.contains(&first_ord), "first screen must include its own original global ordinal {first_ord}: {ordinals:?}");
    assert!(ordinals.contains(&custom_ord), "first screen must include in-scene custom transition asset {custom_ord}: {ordinals:?}");
    assert!(!ordinals.contains(&sheet_ord), "first screen must exclude separate-page sheet asset {sheet_ord}: {ordinals:?}");

    // Unknown route returns NUX_MACHINE_OUT_OF_RANGE; NULL ptr with nonzero len returns NULL_ARGUMENT.
    let unknown = "does_not_exist";
    let unknown_str = NuxMachineStr { ptr: unknown.as_ptr(), len: unknown.len() };
    let null_route = NuxMachineStr { ptr: ptr::null(), len: 4 };
    unsafe {
        assert_eq!(
            nux_machine_scene_screen_assets(opened.session, unknown_str, ptr::null_mut(), 0, &mut count),
            NUX_MACHINE_OUT_OF_RANGE
        );
        assert_eq!(
            nux_machine_scene_screen_assets(opened.session, null_route, ptr::null_mut(), 0, &mut count),
            NUX_MACHINE_NULL_ARGUMENT
        );
    }
    free(opened.session);
}

#[test]
fn entry_server_dependency_handles_route_params_auto_server_reads_and_isolated_rest_tasks() {
    // 1. Parameterized stack route prop (`Detail(which=e.params.id)`) compiles to
    //    `Instr::Router(EntryParam(0))` and must not recurse/overflow.
    let param_route_pr = "\
routes nav
  detail \"/detail/:id\"

event client go()

component Root
  on go
    open
  action open
    nav = push(nav, path(\"detail\", \"abc\"))
  view
    for e in stack(nav) key=e.id
      Detail(which=e.params.id)

component Detail
  props
    which: string
  view
    text which
";
    let built_param = built(param_route_pr, "param-route");
    let opened_param = open(&built_param.plan);
    assert_eq!(opened_param.status, NUX_MACHINE_OK, "{}", opened_param.text);
    let mut requires_param = true;
    unsafe {
        assert_eq!(
            nux_machine_start_entry_requires_server_answers(opened_param.session, 0, &mut requires_param),
            NUX_MACHINE_OK
        );
    }
    assert!(!requires_param, "client-only parameterized route must return false without overflowing");
    free(opened_param.session);

    // 2. Unconditional server read (`assigned(...)`) used only in a later button action is still
    //    automatically issued by `Stepping::look` during startup and must return true.
    let auto_read_pr = "\
use assigned from \"nuxie/experiments\"

routes nav
  home \"/\"

event client go()

component Root
  resource headline: enum<\"a\", \"b\"> = assigned(\"headline\")
  state picked = \"\"
  on go
    open
  action open
    nav = push(nav, path(\"home\"))
  action choose
    picked = headline
  view
    for e in stack(nav) key=e.id
      Home(choose=choose)

component Home
  props
    choose: action
  view
    button id=\"choose\" press=choose
      text \"Pick\"
";
    let built_auto = built(auto_read_pr, "auto-server-read");
    let opened_auto = open(&built_auto.plan);
    assert_eq!(opened_auto.status, NUX_MACHINE_OK, "{}", opened_auto.text);
    let mut requires_auto = false;
    unsafe {
        assert_eq!(
            nux_machine_start_entry_requires_server_answers(opened_auto.session, 0, &mut requires_auto),
            NUX_MACHINE_OK
        );
    }
    assert!(requires_auto, "automatically asked server read must require server answers");
    free(opened_auto.session);

    // 3. A separate `change(once(greet))` server task owns its own `On::Rest(Some(task))` entry
    //    and must NOT mark an unrelated client-only `on go` entry as server-dependent.
    let isolated_task_pr = "\
send notify_server()  needs server

routes nav
  home \"/\"

event client go()

component Root
  on go
    open
  action open
    nav = push(nav, path(\"home\"))
  task announce  needs ui
    change(once(greet))
  action greet
    notify_server()
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
    let built_isolated = built(isolated_task_pr, "isolated-rest-task");
    let opened_isolated = open(&built_isolated.plan);
    assert_eq!(opened_isolated.status, NUX_MACHINE_OK, "{}", opened_isolated.text);
    let mut start_count = 0usize;
    unsafe {
        assert_eq!(nux_machine_start_count(opened_isolated.session, &mut start_count), NUX_MACHINE_OK);
    }
    let mut found_go = false;
    for idx in 0..start_count {
        let mut ev = NuxMachineStr { ptr: ptr::null(), len: 0 };
        let mut place = 0u32;
        unsafe {
            assert_eq!(nux_machine_start_event(opened_isolated.session, idx, &mut ev, &mut place), NUX_MACHINE_OK);
            let ev_str = if ev.ptr.is_null() {
                ""
            } else {
                core::str::from_utf8(core::slice::from_raw_parts(ev.ptr, ev.len)).unwrap()
            };
            if ev_str == "go" {
                found_go = true;
                let mut requires_go = true;
                assert_eq!(
                    nux_machine_start_entry_requires_server_answers(opened_isolated.session, idx, &mut requires_go),
                    NUX_MACHINE_OK
                );
                assert!(!requires_go, "client-only `on go` must ignore tasks owned by separate On::Rest entries");
            }
        }
    }
    assert!(found_go, "expected `go` start entry");
    free(opened_isolated.session);

    // 4. An eagerly evaluated root derive reading a server fact (`count(...)`) must return true
    //    even if the entry action never directly references that derive.
    let eager_derive_pr = "\
use count from \"nuxie/person\"

routes nav
  home \"/\"

event client go()

component Root
  resource seen = count(\"go\")
  derive many = seen > 2
  on go
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
    let built_derive = built(eager_derive_pr, "eager-derive");
    let opened_derive = open(&built_derive.plan);
    assert_eq!(opened_derive.status, NUX_MACHINE_OK, "{}", opened_derive.text);
    let mut requires_derive = false;
    unsafe {
        assert_eq!(
            nux_machine_start_entry_requires_server_answers(opened_derive.session, 0, &mut requires_derive),
            NUX_MACHINE_OK
        );
    }
    assert!(requires_derive, "eagerly evaluated derive over server fact must require server answers");
    free(opened_derive.session);

    // 5. A client mutation whose `then` continuation reads a server fact must return true.
    let mutation_then_pr = "\
use count from \"nuxie/person\"

shape Reply
  ok: boolean

send local_check(): Reply  needs client

routes nav
  home \"/\"

event client go()

component Root
  resource seen = count(\"go\")
  mutation checked: Reply  then after_check
  on go
    begin
  action begin
    send checked = local_check()
  action after_check
    if seen > 0
      nav = push(nav, path(\"home\"))
    else
      exit
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
    let built_mut = built(mutation_then_pr, "mutation-then");
    let opened_mut = open(&built_mut.plan);
    assert_eq!(opened_mut.status, NUX_MACHINE_OK, "{}", opened_mut.text);
    let mut requires_mut = false;
    unsafe {
        assert_eq!(
            nux_machine_start_entry_requires_server_answers(opened_mut.session, 0, &mut requires_mut),
            NUX_MACHINE_OK
        );
    }
    assert!(requires_mut, "client mutation whose `then` continuation reads a server fact must require server answers");
    free(opened_mut.session);
}

#[test]
fn cached_event_start_index_excludes_non_event_entries_and_matches_tables_starts() {
    use primer_plan::{Builder, EntrySurface, On, Place, Value, encode_plan};

    let mut b = Builder::new("app", "mixed-starts", 1);
    let bool_ty = b.boolean();
    let flag_fact = b.fact("vip", bool_ty, Value::Bool(false));
    let seen_slot = b.slot("seen", bool_ty, |e| {
        e.boolean(false);
    });
    let client_action = b.action("client_noop", &[], &[], |_| {});
    let fact_action = b.action("read_vip", &[], &[seen_slot], |e| {
        e.fact(flag_fact).store(seen_slot);
    });

    // Interleave non-event entries (Api, Becomes, BecomesNot, Rest) before,
    // between, and after event starts so cached event indices diverge from
    // raw EntryId ordinals.
    let e_api = b.entry(client_action, &[]);
    b.entry_on(e_api, Place::Client, On::Api);

    let e_client_only = b.entry(client_action, &[]);
    b.entry_on_event(e_client_only, Place::Client, "client_only");

    let e_becomes = b.entry(client_action, &[]);
    b.entry_on(e_becomes, Place::Server, On::Becomes(flag_fact));

    let e_server_event = b.entry(client_action, &[]);
    b.entry_on_event(e_server_event, Place::Server, "server_event");

    let e_becomes_not = b.entry(client_action, &[]);
    b.entry_on(e_becomes_not, Place::Server, On::BecomesNot(flag_fact));

    let e_client_fact = b.entry(fact_action, &[]);
    b.entry_on_event(e_client_fact, Place::Client, "client_uses_fact");

    let e_rest = b.entry(client_action, &[]);
    b.entry_on(e_rest, Place::Client, On::Rest(None));

    let e_web = b.entry(client_action, &[]);
    b.entry_on_event(e_web, Place::Client, "web_landing");
    b.entry_surface(e_web, EntrySurface::Web);

    let loaded = Plan::load(b.finish(), &Provides::nothing()).expect("mixed-start plan loads");
    let expected_starts = loaded.tables().starts();
    let plan_bytes = encode_plan(loaded.tables()).expect("mixed-start plan encodes");

    let mut plan: *mut NuxMachinePlan = ptr::null_mut();
    let mut plan_name = 0u64;
    let mut refusals = vec![0u8; 1024];
    let mut refusals_len = 0usize;
    unsafe {
        assert_eq!(
            nux_machine_plan_open(
                plan_bytes.as_ptr(),
                plan_bytes.len(),
                &mut plan,
                &mut plan_name,
                refusals.as_mut_ptr(),
                refusals.len(),
                &mut refusals_len,
            ),
            NUX_MACHINE_OK
        );

        let mut session: *mut NuxMachineSession = ptr::null_mut();
        let mut session_name = 0u64;
        assert_eq!(
            nux_machine_session_open_plan(plan, &mut session, &mut session_name, ptr::null_mut(), 0, ptr::null_mut()),
            NUX_MACHINE_OK
        );
        assert_eq!(session_name, plan_name);

        let mut plan_count = 0usize;
        let mut session_count = 0usize;
        assert_eq!(nux_machine_plan_start_count(plan, &mut plan_count), NUX_MACHINE_OK);
        assert_eq!(nux_machine_start_count(session, &mut session_count), NUX_MACHINE_OK);
        assert_eq!(plan_count, 4);
        assert_eq!(session_count, expected_starts.len());

        let expected = [
            ("client_only", NUX_MACHINE_PLACE_CLIENT, NUX_MACHINE_ENTRY_SURFACE_CLIENT, false),
            ("server_event", NUX_MACHINE_PLACE_SERVER, NUX_MACHINE_ENTRY_SURFACE_SERVER, true),
            ("client_uses_fact", NUX_MACHINE_PLACE_CLIENT, NUX_MACHINE_ENTRY_SURFACE_CLIENT, true),
            ("web_landing", NUX_MACHINE_PLACE_CLIENT, NUX_MACHINE_ENTRY_SURFACE_WEB, false),
        ];

        for (idx, &(exp_name, exp_place, exp_surface, exp_requires_server)) in expected.iter().enumerate() {
            let mut p_ev = NuxMachineStr { ptr: ptr::null(), len: 0 };
            let mut p_place = 99u32;
            let mut p_req = !exp_requires_server;
            assert_eq!(nux_machine_plan_start_event(plan, idx, &mut p_ev, &mut p_place), NUX_MACHINE_OK);
            assert_eq!(text(p_ev), exp_name);
            assert_eq!(p_place, exp_place);
            assert_eq!(expected_starts[idx].event, exp_name);
            assert_eq!(nux_machine_plan_start_entry_requires_server_answers(plan, idx, &mut p_req), NUX_MACHINE_OK);
            assert_eq!(p_req, exp_requires_server, "plan start {idx} ({exp_name})");

            let mut s_ev = NuxMachineStr { ptr: ptr::null(), len: 0 };
            let mut s_place = 99u32;
            let mut s_req = !exp_requires_server;
            let mut s_surface = 99u32;
            let mut s_read_count = 99usize;
            assert_eq!(nux_machine_start_event(session, idx, &mut s_ev, &mut s_place), NUX_MACHINE_OK);
            assert_eq!(text(s_ev), exp_name);
            assert_eq!(s_place, exp_place);
            assert_eq!(nux_machine_start_entry_requires_server_answers(session, idx, &mut s_req), NUX_MACHINE_OK);
            assert_eq!(s_req, exp_requires_server, "session start {idx} ({exp_name})");
            assert_eq!(nux_machine_start_entry_surface(session, idx, &mut s_surface), NUX_MACHINE_OK);
            assert_eq!(s_surface, exp_surface, "session surface {idx} ({exp_name})");
            assert_eq!(
                nux_machine_start_entry_client_reads(session, idx, ptr::null_mut(), 0, &mut s_read_count),
                NUX_MACHINE_OK
            );
            assert_eq!(s_read_count, 0);
        }

        // Out-of-range indices return NUX_MACHINE_OUT_OF_RANGE on every indexed API.
        for bad_idx in [expected.len(), usize::MAX] {
            let mut ev = NuxMachineStr { ptr: ptr::null(), len: 0 };
            let mut place = 0u32;
            let mut req = false;
            let mut surface = 0u32;
            let mut read_count = 0usize;
            assert_eq!(nux_machine_plan_start_event(plan, bad_idx, &mut ev, &mut place), NUX_MACHINE_OUT_OF_RANGE);
            assert_eq!(nux_machine_plan_start_entry_requires_server_answers(plan, bad_idx, &mut req), NUX_MACHINE_OUT_OF_RANGE);
            assert_eq!(nux_machine_start_event(session, bad_idx, &mut ev, &mut place), NUX_MACHINE_OUT_OF_RANGE);
            assert_eq!(nux_machine_start_entry_requires_server_answers(session, bad_idx, &mut req), NUX_MACHINE_OUT_OF_RANGE);
            assert_eq!(nux_machine_start_entry_surface(session, bad_idx, &mut surface), NUX_MACHINE_OUT_OF_RANGE);
            assert_eq!(
                nux_machine_start_entry_client_reads(session, bad_idx, ptr::null_mut(), 0, &mut read_count),
                NUX_MACHINE_OUT_OF_RANGE
            );
        }

        // NULL out pointers return NUX_MACHINE_NULL_ARGUMENT.
        let mut ev = NuxMachineStr { ptr: ptr::null(), len: 0 };
        let mut place = 0u32;
        assert_eq!(nux_machine_plan_start_count(plan, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);
        assert_eq!(nux_machine_plan_start_event(plan, 0, ptr::null_mut(), &mut place), NUX_MACHINE_NULL_ARGUMENT);
        assert_eq!(nux_machine_plan_start_event(plan, 0, &mut ev, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);
        assert_eq!(nux_machine_plan_start_entry_requires_server_answers(plan, 0, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);

        assert_eq!(nux_machine_plan_free(plan), NUX_MACHINE_OK);
        free(session);
    }

    // Plan with zero event starts (only `On::Api`) yields count == 0 and OUT_OF_RANGE at 0.
    let mut b0 = Builder::new("app", "no-event-starts", 1);
    let act0 = b0.action("noop", &[], &[], |_| {});
    let e0 = b0.entry(act0, &[]);
    b0.entry_on(e0, Place::Client, On::Api);
    let loaded0 = Plan::load(b0.finish(), &Provides::nothing()).expect("no-event-start plan loads");
    let bytes0 = encode_plan(loaded0.tables()).expect("no-event-start plan encodes");
    let mut plan0: *mut NuxMachinePlan = ptr::null_mut();
    let mut name0 = 0u64;
    unsafe {
        assert_eq!(
            nux_machine_plan_open(bytes0.as_ptr(), bytes0.len(), &mut plan0, &mut name0, ptr::null_mut(), 0, ptr::null_mut()),
            NUX_MACHINE_OK
        );
        let mut count0 = 99usize;
        let mut ev = NuxMachineStr { ptr: ptr::null(), len: 0 };
        let mut place = 0u32;
        let mut req = false;
        assert_eq!(nux_machine_plan_start_count(plan0, &mut count0), NUX_MACHINE_OK);
        assert_eq!(count0, 0);
        assert_eq!(nux_machine_plan_start_event(plan0, 0, &mut ev, &mut place), NUX_MACHINE_OUT_OF_RANGE);
        assert_eq!(nux_machine_plan_start_entry_requires_server_answers(plan0, 0, &mut req), NUX_MACHINE_OUT_OF_RANGE);
        assert_eq!(nux_machine_plan_free(plan0), NUX_MACHINE_OK);
    }
}

#[test]
fn capi_haptic_row_and_environment_struct_size_versioning() {
    use core::mem::size_of;
    use nux_machine_capi::{
        NUX_MACHINE_ROW_HAPTIC, NUX_MACHINE_WRONG_KIND, NuxMachineEnvironment, NuxMachineStr,
        nux_machine_effect_haptic_intensity, nux_machine_effect_haptic_preset, nux_machine_environment,
    };

    // 64-bit ABI size: 232 (pre-v34) -> 240 (v34 with trailing `supports_haptics: bool`).
    assert_eq!(size_of::<NuxMachineEnvironment>(), 240);

    let mut b = primer_plan::Builder::new("app", "capi_haptic", 1);
    let act = b.action("buzz", &[], &[], |e| {
        e.text("medium");
        e.number(0.75);
        e.haptic(true);
        e.exit();
    });
    let entry = b.entry(act, &[]);
    b.entry_on_event(entry, primer_plan::Place::Client, "go");
    let bytes = primer_plan::encode_plan(&b.finish()).unwrap();
    let opened = open(&bytes);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);

    // Pre-v34 caller (232-byte struct_size without supports_haptics) still succeeds cleanly.
    #[repr(C)]
    struct EnvV29 {
        struct_size: u32,
        dark: bool,
        platform_controls: bool,
        text_size: f64,
        style_sizes: [f64; 11],
        style_weights: [f64; 11],
        reduce_motion: bool,
        locale: NuxMachineStr,
        platform: NuxMachineStr,
    }
    assert_eq!(size_of::<EnvV29>(), 232);
    let ios = "ios";
    let env_v29 = EnvV29 {
        struct_size: 232,
        dark: false,
        platform_controls: false,
        text_size: 17.0,
        style_sizes: [17.0; 11],
        style_weights: [400.0; 11],
        reduce_motion: false,
        locale: NuxMachineStr { ptr: std::ptr::null(), len: 0 },
        platform: NuxMachineStr { ptr: ios.as_ptr(), len: ios.len() },
    };
    unsafe {
        assert_eq!(
            nux_machine_environment(
                opened.session,
                (&raw const env_v29).cast::<NuxMachineEnvironment>(),
                0,
            ),
            NUX_MACHINE_OK
        );
    }

    // Full v34 caller (240 bytes with supports_haptics = true) also succeeds.
    let env_v34 = NuxMachineEnvironment {
        struct_size: 240,
        dark: false,
        platform_controls: false,
        text_size: 17.0,
        style_sizes: [17.0; 11],
        style_weights: [400.0; 11],
        reduce_motion: false,
        locale: NuxMachineStr { ptr: std::ptr::null(), len: 0 },
        platform: NuxMachineStr { ptr: ios.as_ptr(), len: ios.len() },
        supports_haptics: true,
    };
    unsafe {
        assert_eq!(nux_machine_environment(opened.session, &raw const env_v34, 1), NUX_MACHINE_OK);
    }
    assert_eq!(start(opened.session, "go", 10), NUX_MACHINE_OK);

    let ks = kinds(opened.session);
    let haptic_idx = ks
        .iter()
        .position(|k| *k == NUX_MACHINE_ROW_HAPTIC)
        .expect("expected NUX_MACHINE_ROW_HAPTIC row");
    let mut preset = NuxMachineStr { ptr: std::ptr::null(), len: 0 };
    let mut intensity = 0.0_f32;
    unsafe {
        assert_eq!(nux_machine_effect_haptic_preset(opened.session, haptic_idx, &mut preset), NUX_MACHINE_OK);
        assert_eq!(nux_machine_effect_haptic_intensity(opened.session, haptic_idx, &mut intensity), NUX_MACHINE_OK);
        let slice = std::slice::from_raw_parts(preset.ptr, preset.len);
        assert_eq!(std::str::from_utf8(slice).unwrap(), "medium");
        assert!((intensity - 0.75).abs() < 1e-6);

        let non_haptic = ks.iter().position(|k| *k != NUX_MACHINE_ROW_HAPTIC).unwrap();
        assert_eq!(nux_machine_effect_haptic_preset(opened.session, non_haptic, &mut preset), NUX_MACHINE_WRONG_KIND);
        assert_eq!(
            nux_machine_effect_haptic_intensity(opened.session, non_haptic, &mut intensity),
            NUX_MACHINE_WRONG_KIND
        );
    }
    free(opened.session);
}

#[test]
fn start_entry_server_reads_ready_detects_empty_held_assigned_and_counted_entries() {
    // Exact wire `Answer` fixtures from `fixtures/sdk/fast-launch/fast-launch-vectors.json`:
    // - `currentEmptyHeldHex`: current=true, held=[]
    // - `currentAssignedSleepHex`: current=true, held=[ReadId(0) => "sleep"]
    const EMPTY_HELD_ANSWER: &[u8] =
        b"PRMC\x04\x05\x00\x01\x00\x00\x00\x00\x00\x00\x00";
    const ASSIGNED_SLEEP_ANSWER: &[u8] =
        b"PRMC\x04\x05\x00\x01\x00\x00\x00\x01\x00\x00\x00\x00\x00\x00\x00\x03\x05\x00\x00\x00sleep";

    // 1. UNIV-8813 assigned-experiment plan (`assigned("headline")` + `exposed("headline")`).
    let assigned_pr = "\
use assigned, exposed from \"nuxie/experiments\"

routes nav
  welcome \"/\"

event client opened()

component Root
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")
  state asked = false

  on opened
    request

  action request
    asked = true

  task show  when asked and not pending(headline)  needs ui
    change(present)

  action present
    exposed(\"headline\")
    nav = push(nav, path(\"welcome\"))

  view
    for e in stack(nav) key=e.id
      Welcome(headline=headline)  presentation=\"cover\"

component Welcome
  props
    headline: enum<\"calm\", \"sleep\">
  view
    text (headline == \"calm\" ? \"Calm\" : \"Sleep\")
";
    let built_assigned = built(assigned_pr, "assigned-exp");
    let opened_assigned = open(&built_assigned.plan);
    assert_eq!(opened_assigned.status, NUX_MACHINE_OK, "{}", opened_assigned.text);
    let s = opened_assigned.session;

    let mut requires = false;
    let mut ready = true;
    unsafe {
        assert_eq!(nux_machine_start_entry_requires_server_answers(s, 0, &mut requires), NUX_MACHINE_OK);
        assert!(requires);
        // Before any `answer` arrives -> false.
        assert_eq!(nux_machine_start_entry_server_reads_ready(s, 0, &mut ready), NUX_MACHINE_OK);
        assert!(!ready, "before any answer arrives, assigned() entry must NOT be ready");

        // Invalid answer bytes -> BytesRefused and still not ready.
        assert_eq!(nux_machine_answer(s, b"bad".as_ptr(), 3), NUX_MACHINE_BYTES_REFUSED);
        assert_eq!(nux_machine_start_entry_server_reads_ready(s, 0, &mut ready), NUX_MACHINE_OK);
        assert!(!ready, "refused answer bytes must leave server_reads_ready false");

        // HTTP 200 `emptyHeld` answer (omitting unassigned ReadId(0)) -> STILL false!
        assert_eq!(
            nux_machine_answer(s, EMPTY_HELD_ANSWER.as_ptr(), EMPTY_HELD_ANSWER.len()),
            NUX_MACHINE_OK
        );
        assert_eq!(nux_machine_start_entry_server_reads_ready(s, 0, &mut ready), NUX_MACHINE_OK);
        assert!(!ready, "emptyHeld omitting unassigned assigned() read must report ready = false");

        // Answer carrying `assigned("headline") = "sleep"` -> true!
        assert_eq!(
            nux_machine_answer(s, ASSIGNED_SLEEP_ANSWER.as_ptr(), ASSIGNED_SLEEP_ANSWER.len()),
            NUX_MACHINE_OK
        );
        assert_eq!(nux_machine_start_entry_server_reads_ready(s, 0, &mut ready), NUX_MACHINE_OK);
        assert!(ready, "answer carrying assigned(\"headline\") = \"sleep\" must report ready = true");

        // Starting now presents `"welcome"` immediately without pending!
        assert_eq!(nux_machine_online(s, true, NINE), NUX_MACHINE_OK);
        assert_eq!(nux_machine_clear(s, true, NINE), NUX_MACHINE_OK);
        assert_eq!(nux_machine_presence(s, true, NINE), NUX_MACHINE_OK);
        assert_eq!(start(s, "opened", NINE), NUX_MACHINE_OK);
        let mut presented = 0usize;
        assert_eq!(nux_machine_presented_count(s, &mut presented), NUX_MACHINE_OK);
        assert_eq!(presented, 1, "assigned() start with held sleep answer must present welcome");

        // Subsequent `emptyHeld` answer replaces held answers -> ready flips back to false.
        assert_eq!(
            nux_machine_answer(s, EMPTY_HELD_ANSWER.as_ptr(), EMPTY_HELD_ANSWER.len()),
            NUX_MACHINE_OK
        );
        assert_eq!(nux_machine_start_entry_server_reads_ready(s, 0, &mut ready), NUX_MACHINE_OK);
        assert!(!ready, "subsequent emptyHeld answer must flip ready back to false");

        // Out-of-range and NULL error codes.
        assert_eq!(nux_machine_start_entry_server_reads_ready(s, 1, &mut ready), NUX_MACHINE_OUT_OF_RANGE);
        assert_eq!(nux_machine_start_entry_server_reads_ready(s, usize::MAX, &mut ready), NUX_MACHINE_OUT_OF_RANGE);
        assert_eq!(nux_machine_start_entry_server_reads_ready(s, 0, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);
        assert_eq!(nux_machine_start_entry_server_reads_ready(ptr::null(), 0, &mut ready), NUX_MACHINE_NULL_ARGUMENT);
    }
    free(s);

    // 2. Client-ready entry (`requires_server_answers == false`) is ready = true before any answer
    //    AND on standalone sessions.
    let built_offer = built(OFFER, "client-ready-check");
    let opened_offer = open(&built_offer.plan);
    assert_eq!(opened_offer.status, NUX_MACHINE_OK, "{}", opened_offer.text);
    let offer_s = opened_offer.session;
    let mut offer_standalone: *mut NuxMachineSession = ptr::null_mut();
    let mut offer_name = 0u64;
    unsafe {
        assert_eq!(
            nux_machine_session_open_standalone(
                built_offer.plan.as_ptr(),
                built_offer.plan.len(),
                &mut offer_standalone,
                &mut offer_name,
                ptr::null_mut(),
                0,
                ptr::null_mut()
            ),
            NUX_MACHINE_OK
        );
        let mut r1 = false;
        let mut r2 = false;
        assert_eq!(nux_machine_start_entry_server_reads_ready(offer_s, 0, &mut r1), NUX_MACHINE_OK);
        assert_eq!(nux_machine_start_entry_server_reads_ready(offer_standalone, 0, &mut r2), NUX_MACHINE_OK);
        assert!(r1, "client-ready entry must be ready before any server answer");
        assert!(r2, "client-ready entry must be ready on standalone session");
    }
    free(offer_s);
    free(offer_standalone);

    // 3. Mixed entries (`quick_open` client-only + `promo_open` reading server `count(...)`):
    //    - Before any answer: quick_open => true, promo_open => false.
    //    - After HTTP 200 `emptyHeld` (count() == 0, 0 server reads): BOTH => true!
    let mixed_pr = "\
use count from \"nuxie/person\"

routes nav
  quick \"/\"
  promo \"/promo\"

event client quick_open()
event client promo_open()

component Root
  resource seen = count(\"promo_open\")

  on quick_open
    open_quick
  on promo_open
    open_promo

  action open_quick
    nav = push(nav, path(\"quick\"))
  action open_promo
    if seen < 3
      nav = push(nav, path(\"promo\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"quick\"
        Quick
      if e.name == \"promo\"
        Promo

component Quick
  view
    text \"Quick\"

component Promo
  view
    text \"Promo\"
";
    let built_mixed = built(mixed_pr, "mixed-ready");
    let opened_mixed = open(&built_mixed.plan);
    assert_eq!(opened_mixed.status, NUX_MACHINE_OK, "{}", opened_mixed.text);
    let ms = opened_mixed.session;
    unsafe {
        let mut quick_ready = false;
        let mut promo_ready = true;
        assert_eq!(nux_machine_start_entry_server_reads_ready(ms, 0, &mut quick_ready), NUX_MACHINE_OK);
        assert_eq!(nux_machine_start_entry_server_reads_ready(ms, 1, &mut promo_ready), NUX_MACHINE_OK);
        assert!(quick_ready, "client-only entry 0 must be ready before answer");
        assert!(!promo_ready, "counted-event entry 1 must NOT be ready before answer");

        assert_eq!(
            nux_machine_answer(ms, EMPTY_HELD_ANSWER.as_ptr(), EMPTY_HELD_ANSWER.len()),
            NUX_MACHINE_OK
        );
        assert_eq!(nux_machine_start_entry_server_reads_ready(ms, 0, &mut quick_ready), NUX_MACHINE_OK);
        assert_eq!(nux_machine_start_entry_server_reads_ready(ms, 1, &mut promo_ready), NUX_MACHINE_OK);
        assert!(quick_ready);
        assert!(promo_ready, "counted-event entry 1 must be ready once live emptyHeld answer arrives");
    }
    free(ms);

    // 4. Standalone session on an assigned() plan remains fail-closed (ready = false).
    let mut assigned_standalone: *mut NuxMachineSession = ptr::null_mut();
    let mut assigned_name = 0u64;
    unsafe {
        assert_eq!(
            nux_machine_session_open_standalone(
                built_assigned.plan.as_ptr(),
                built_assigned.plan.len(),
                &mut assigned_standalone,
                &mut assigned_name,
                ptr::null_mut(),
                0,
                ptr::null_mut()
            ),
            NUX_MACHINE_OK
        );
        let mut standalone_ready = true;
        assert_eq!(
            nux_machine_start_entry_server_reads_ready(assigned_standalone, 0, &mut standalone_ready),
            NUX_MACHINE_OK
        );
        assert!(!standalone_ready, "server-dependent entry on standalone session must stay false");
    }
    free(assigned_standalone);

    // 5. Client entry that emits an awaited server mutation and presents a page:
    //    false before server admission, true after live EMPTY_HELD_ANSWER (starting
    //    presents 1 page and emits 1 pending server call), and false in standalone.
    let startup_mut_pr = "\
routes nav
  home \"/\"

shape Ack
  ok: boolean

event client opened()
send submit(v: string): Ack  needs server

component Root
  mutation m: Ack

  on opened
    open

  action open
    send m = submit(v=\"hi\")
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
    let built_mut = built(startup_mut_pr, "startup-mut-capi");
    let opened_mut = open(&built_mut.plan);
    assert_eq!(opened_mut.status, NUX_MACHINE_OK, "{}", opened_mut.text);
    let mut_s = opened_mut.session;
    let mut mut_standalone: *mut NuxMachineSession = ptr::null_mut();
    let mut mut_name = 0u64;
    unsafe {
        let mut r = true;
        assert_eq!(nux_machine_start_entry_server_reads_ready(mut_s, 0, &mut r), NUX_MACHINE_OK);
        assert!(!r, "startup server mutation must not be ready before server admission");

        assert_eq!(
            nux_machine_answer(mut_s, EMPTY_HELD_ANSWER.as_ptr(), EMPTY_HELD_ANSWER.len()),
            NUX_MACHINE_OK
        );
        assert_eq!(nux_machine_start_entry_server_reads_ready(mut_s, 0, &mut r), NUX_MACHINE_OK);
        assert!(r, "startup server mutation with 0 server reads must be ready after live server admission");

        assert_eq!(nux_machine_online(mut_s, true, NINE), NUX_MACHINE_OK);
        assert_eq!(nux_machine_clear(mut_s, true, NINE), NUX_MACHINE_OK);
        assert_eq!(nux_machine_presence(mut_s, true, NINE), NUX_MACHINE_OK);
        assert_eq!(start(mut_s, "opened", NINE), NUX_MACHINE_OK);
        let mut presented = 0usize;
        assert_eq!(nux_machine_presented_count(mut_s, &mut presented), NUX_MACHINE_OK);
        assert_eq!(presented, 1, "admitted startup server mutation must present home");

        assert_eq!(
            nux_machine_session_open_standalone(
                built_mut.plan.as_ptr(),
                built_mut.plan.len(),
                &mut mut_standalone,
                &mut mut_name,
                ptr::null_mut(),
                0,
                ptr::null_mut()
            ),
            NUX_MACHINE_OK
        );
        let mut standalone_mut_ready = true;
        assert_eq!(
            nux_machine_start_entry_server_reads_ready(mut_standalone, 0, &mut standalone_mut_ready),
            NUX_MACHINE_OK
        );
        assert!(!standalone_mut_ready, "startup server mutation must remain false on standalone session");
    }
    free(mut_s);
    free(mut_standalone);
}

#[test]
fn c_abi_reply_json_delivers_health_and_media_list_answers() {
    let source = r#"
use HealthAccessResult, requestHealthAccess from "nux/health"
use MediaPickResult, pickMedia from "nux/system"

routes nav
  home "/"
  done "/done"

event client go()

component Root
  mutation health: HealthAccessResult  then after_health
  mutation media: MediaPickResult  then after_media

  on go
    begin

  action begin
    nav = push(nav, path("home"))
    send health = requestHealthAccess(read=["steps", "sleep"], write=["workouts"])

  action after_health
    match health
      case some(h)
        if h.status == "completed"
          send media = pickMedia(kind="images", limit=2)
      case none
        // ignored

  action after_media
    match media
      case some(m)
        if m.status == "selected"
          match first(m.items)
            case some(item)
              if item.uri == "file:///tmp/photo.jpg" and item.width == 1200
                nav = replace(nav, path("done"))
            case none
              // ignored
      case none
        // ignored

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home  presentation="cover"
      if e.name == "done"
        Done  presentation="cover"

component Home
  view
    column
      text "home"

component Done
  view
    column
      text "done"
"#;
    let built_plan = built(source, "c_abi_reply_json");
    let opened = open_standalone(&built_plan.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);
    let session = opened.session;

    unsafe fn find_call(session: *const NuxMachineSession, want: &str) -> NuxMachineCallId {
        let mut count = 0usize;
        assert_eq!(unsafe { nux_machine_effect_count(session, &mut count) }, NUX_MACHINE_OK);
        for i in 0..count {
            let mut kind = 0u32;
            assert_eq!(unsafe { nux_machine_effect_kind(session, i, &mut kind) }, NUX_MACHINE_OK);
            if kind != NUX_MACHINE_ROW_CALL {
                continue;
            }
            let mut id = NuxMachineCallId { record: 0, generation: 0, counter: 0 };
            let mut name = NuxMachineStr { ptr: ptr::null(), len: 0 };
            let mut awaited = false;
            let mut place = 0u32;
            assert_eq!(
                unsafe { nux_machine_effect_call(session, i, &mut id, &mut name, &mut awaited, &mut place) },
                NUX_MACHINE_OK
            );
            let name_str = String::from_utf8(unsafe { core::slice::from_raw_parts(name.ptr, name.len) }.to_vec()).unwrap();
            if name_str == want {
                return id;
            }
        }
        panic!("expected outgoing call `{want}`");
    }

    assert_eq!(start(session, "go", NINE), NUX_MACHINE_OK);
    let health_call = unsafe { find_call(session, "requestHealthAccess") };

    // Malformed / unknown-field JSON must fail closed with NUX_MACHINE_REPLY_DOES_NOT_FIT.
    let bad_json = r#"{"status":"completed","write_granted":[],"extra":1}"#;
    assert_eq!(
        unsafe { nux_machine_reply_json(session, health_call, NuxMachineStr { ptr: bad_json.as_ptr(), len: bad_json.len() }, NINE + 100) },
        NUX_MACHINE_REPLY_DOES_NOT_FIT
    );

    // Valid HealthAccessResult JSON with list-valued fields succeeds and triggers pickMedia.
    let health_json = r#"{"status":"completed","read_granted":["steps","sleep"],"write_granted":["workouts"]}"#;
    assert_eq!(
        unsafe { nux_machine_reply_json(session, health_call, NuxMachineStr { ptr: health_json.as_ptr(), len: health_json.len() }, NINE + 200) },
        NUX_MACHINE_OK
    );

    let media_call = unsafe { find_call(session, "pickMedia") };
    // Valid MediaPickResult JSON with nested PickedMediaItem[] succeeds and advances route to "done".
    let media_json = r#"{"status":"selected","items":[{"uri":"file:///tmp/photo.jpg","kind":"image","width":1200,"height":900}]}"#;
    assert_eq!(
        unsafe { nux_machine_reply_json(session, media_call, NuxMachineStr { ptr: media_json.as_ptr(), len: media_json.len() }, NINE + 300) },
        NUX_MACHINE_OK
    );

    let mut has_route = false;
    let mut route = NuxMachineStr { ptr: ptr::null(), len: 0 };
    let mut instance = 0u64;
    assert_eq!(
        unsafe { nux_machine_top_route(session, &mut has_route, &mut route, &mut instance) },
        NUX_MACHINE_OK
    );
    assert!(has_route);
    let route_name =
        String::from_utf8(unsafe { core::slice::from_raw_parts(route.ptr, route.len) }.to_vec()).unwrap();
    assert_eq!(route_name, "done");

    free(session);
}

#[test]
fn c_abi_reply_json_rejects_malformed_json_on_stated_source_read_without_consuming_call() {
    let source = r#"
use customer from "nuxie/person"

shape Who
  name: string

routes nav
  home "/"

event client go()

component Root
  resource who: Who = customer()

  on go
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column
      text "ok"
"#;
    let built_plan = built(source, "c_abi_reply_json_stated");
    let opened = open(&built_plan.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);
    let session = opened.session;

    assert_eq!(unsafe { nux_machine_online(session, true, NINE) }, NUX_MACHINE_OK);
    assert_eq!(unsafe { nux_machine_clear(session, true, NINE) }, NUX_MACHINE_OK);
    assert_eq!(unsafe { nux_machine_presence(session, true, NINE) }, NUX_MACHINE_OK);
    assert_eq!(start(session, "go", NINE), NUX_MACHINE_OK);

    let mut count = 0usize;
    assert_eq!(unsafe { nux_machine_effect_count(session, &mut count) }, NUX_MACHINE_OK);
    let mut read_call = None;
    for i in 0..count {
        let mut kind = 0u32;
        assert_eq!(unsafe { nux_machine_effect_kind(session, i, &mut kind) }, NUX_MACHINE_OK);
        if kind != NUX_MACHINE_ROW_CALL {
            continue;
        }
        let mut id = NuxMachineCallId { record: 0, generation: 0, counter: 0 };
        let mut name = NuxMachineStr { ptr: ptr::null(), len: 0 };
        let mut awaited = false;
        let mut place = 0u32;
        assert_eq!(
            unsafe { nux_machine_effect_call(session, i, &mut id, &mut name, &mut awaited, &mut place) },
            NUX_MACHINE_OK
        );
        let name_str = String::from_utf8(unsafe { core::slice::from_raw_parts(name.ptr, name.len) }.to_vec()).unwrap();
        if name_str == "customer" {
            read_call = Some(id);
            break;
        }
    }
    let call_id = read_call.expect("expected customer source call");

    // Malformed JSON must return REPLY_DOES_NOT_FIT and leave the call pending for retry.
    let malformed = "{";
    assert_eq!(
        unsafe {
            nux_machine_reply_json(
                session,
                call_id,
                NuxMachineStr { ptr: malformed.as_ptr(), len: malformed.len() },
                NINE + 100,
            )
        },
        NUX_MACHINE_REPLY_DOES_NOT_FIT
    );

    // Oversized JSON exceeding value limits must also return REPLY_DOES_NOT_FIT
    // without consuming the pending stated read.
    let oversized = format!(r#"{{"name":"{}"}}"#, "x".repeat(66_000));
    assert_eq!(
        unsafe {
            nux_machine_reply_json(
                session,
                call_id,
                NuxMachineStr { ptr: oversized.as_ptr(), len: oversized.len() },
                NINE + 150,
            )
        },
        NUX_MACHINE_REPLY_DOES_NOT_FIT
    );

    // Retrying with valid JSON must succeed on the same call_id.
    let valid = r#"{"name":"Ada"}"#;
    assert_eq!(
        unsafe {
            nux_machine_reply_json(
                session,
                call_id,
                NuxMachineStr { ptr: valid.as_ptr(), len: valid.len() },
                NINE + 200,
            )
        },
        NUX_MACHINE_OK
    );

    free(session);
}

#[test]
fn scene_component_artboards_capi_exposes_topological_nxcb_dimensions_and_guards() {
    use primer_compile::{Asset, AssetKind};

    const STAGE_SCRIPT: &str = "\
type Inputs = {
    card: Input<Component>,
    overlay: Input<Component>,
}
return function(): Node<Inputs>
    return {
        draw = function(_self, _renderer) end,
    }
end
";
    const BADGE_HOLDER_SCRIPT: &str = "\
type Inputs = {
    badge: Input<Component>,
}
return function(): Node<Inputs>
    return {
        draw = function(_self, _renderer) end,
    }
end
";
    const MAIN_PR: &str = "\
use canvas from \"nux/graphics\"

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
      Home

component Badge
  view
    box width=60 height=30 background-color=\"light-dark(#e11d48, #112233)\"
      image \"assets/badge_icon.png\" width=16 height=16

component Card
  view
    box width=160 height=100 background-color=#2563eb
      canvas \"scripts/badge_holder.luau\" id=\"inner\" width=60 height=30 badge=Badge

component Overlay
  view
    box width=\"100%\" height=\"100%\" background-color=#10b981
      box width=\"calc(env(width) - 40)\" height=\"env(height)\"

component Home
  view
    column width=240 height=160
      canvas \"scripts/stage.luau\" id=\"stage\" width=240 height=160 card=Card overlay=Overlay
";

    let files = [
        ("main.pr", MAIN_PR),
        ("scripts/stage.luau", STAGE_SCRIPT),
        ("scripts/badge_holder.luau", BADGE_HOLDER_SCRIPT),
    ];
    let assets = [Asset {
        path: "assets/badge_icon.png",
        kind: AssetKind::Picture { width: 32, height: 32 },
        bytes: 64,
    }];
    let header = Header { app: "app", experience: "comp-artboards", version: 1 };
    let compiled = match primer_folder::compile(&Folder {
        root: "main",
        header,
        files: &files,
        assets: &assets,
        drawings: &[],
    }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    let opened = open(&compiled.plan);
    assert_eq!(opened.status, NUX_MACHINE_OK, "{}", opened.text);
    let s = opened.session;

    let mut count = 0usize;
    assert_eq!(unsafe { nux_machine_scene_component_artboard_count(s, &mut count) }, NUX_MACHINE_OK);
    assert_eq!(count, 3);

    // Collect every component artboard entry, copying borrowed bytes before the next call.
    let mut entries: Vec<(String, f32, f32, Vec<u8>)> = Vec::with_capacity(count);
    for idx in 0..count {
        let mut name = NuxMachineStr { ptr: ptr::null(), len: 0 };
        let (mut w, mut h) = (0.0f32, 0.0f32);
        let mut nxcb_ptr: *const u8 = ptr::null();
        let mut nxcb_len = 0usize;
        unsafe {
            assert_eq!(
                nux_machine_scene_component_artboard(
                    s,
                    idx,
                    390.0,
                    844.0,
                    &mut name,
                    &mut w,
                    &mut h,
                    &mut nxcb_ptr,
                    &mut nxcb_len,
                ),
                NUX_MACHINE_OK
            );
            let name_str = text(name);
            assert!(name_str.starts_with("nux:component:"), "unexpected name: {name_str}");
            assert!(!nxcb_ptr.is_null());
            assert!(nxcb_len >= 4, "expected non-empty NXCB batch for {name_str}");
            let nxcb = core::slice::from_raw_parts(nxcb_ptr, nxcb_len).to_vec();
            assert_eq!(&nxcb[..4], b"NXCB", "expected NXCB magic header for {name_str}");
            entries.push((name_str, w, h, nxcb));
        }
    }

    // Verify topological order: `Badge` (60x30) must come before `Card` (160x100), and
    // `Card`'s NXCB batch references `Badge`'s `"nux:component:<id>"` name.
    let badge_idx = entries.iter().position(|e| (e.1, e.2) == (60.0, 30.0)).expect("Badge 60x30");
    let card_idx = entries.iter().position(|e| (e.1, e.2) == (160.0, 100.0)).expect("Card 160x100");
    let overlay_idx = entries.iter().position(|e| (e.1, e.2) == (390.0, 844.0)).expect("Overlay 390x844");
    assert!(badge_idx < card_idx, "nested Badge must precede Card in topological order");
    let badge_name = &entries[badge_idx].0;
    assert!(
        entries[card_idx]
            .3
            .windows(badge_name.len())
            .any(|w| w == badge_name.as_bytes()),
        "Card's NXCB must reference nested Badge artboard `{badge_name}`"
    );

    // Non-positive / non-finite fallback dimensions default to 320x240 for percentage-sized `Overlay`
    // and re-evaluate `env(width)` / `env(height)` bindings against the resolved artboard dimensions.
    assert!(
        entries[overlay_idx].3.windows(4).any(|w| w == 350.0f32.to_le_bytes()),
        "Overlay NXCB at 390x844 must evaluate calc(env(width) - 40) == 350.0"
    );
    {
        let mut name = NuxMachineStr { ptr: ptr::null(), len: 0 };
        let (mut w, mut h) = (0.0f32, 0.0f32);
        let mut nxcb_ptr: *const u8 = ptr::null();
        let mut nxcb_len = 0usize;
        assert_eq!(
            unsafe {
                nux_machine_scene_component_artboard(
                    s,
                    overlay_idx,
                    0.0,
                    f32::NAN,
                    &mut name,
                    &mut w,
                    &mut h,
                    &mut nxcb_ptr,
                    &mut nxcb_len,
                )
            },
            NUX_MACHINE_OK
        );
        assert_eq!((w, h), (320.0, 240.0));
        let default_nxcb = unsafe { core::slice::from_raw_parts(nxcb_ptr, nxcb_len) };
        assert!(
            default_nxcb.windows(4).any(|w| w == 280.0f32.to_le_bytes()),
            "Overlay NXCB at default 320x240 must evaluate calc(env(width) - 40) == 280.0"
        );
        assert_ne!(default_nxcb, entries[overlay_idx].3.as_slice());
    }

    // Switching the session environment to dark mode updates `Badge`'s NXCB bytes.
    let dark_env = NuxMachineEnvironment {
        struct_size: size_of::<NuxMachineEnvironment>() as u32,
        dark: true,
        platform_controls: true,
        text_size: 17.0,
        style_sizes: [34.0, 28.0, 22.0, 20.0, 17.0, 17.0, 16.0, 15.0, 13.0, 12.0, 11.0],
        style_weights: [400.0, 400.0, 400.0, 400.0, 600.0, 400.0, 400.0, 400.0, 400.0, 400.0, 400.0],
        reduce_motion: false,
        locale: NuxMachineStr { ptr: ptr::null(), len: 0 },
        platform: NuxMachineStr { ptr: ptr::null(), len: 0 },
        supports_haptics: false,
    };
    assert_eq!(unsafe { nux_machine_environment(s, &dark_env, NINE) }, NUX_MACHINE_OK);
    {
        let mut name = NuxMachineStr { ptr: ptr::null(), len: 0 };
        let (mut w, mut h) = (0.0f32, 0.0f32);
        let mut nxcb_ptr: *const u8 = ptr::null();
        let mut nxcb_len = 0usize;
        assert_eq!(
            unsafe {
                nux_machine_scene_component_artboard(
                    s,
                    badge_idx,
                    390.0,
                    844.0,
                    &mut name,
                    &mut w,
                    &mut h,
                    &mut nxcb_ptr,
                    &mut nxcb_len,
                )
            },
            NUX_MACHINE_OK
        );
        let dark_nxcb = unsafe { core::slice::from_raw_parts(nxcb_ptr, nxcb_len) };
        assert_ne!(dark_nxcb, entries[badge_idx].3.as_slice(), "dark env must re-materialize Badge NXCB");
    }

    // Verify `nux_machine_scene_screen_assets` for `"home"` includes nested `Badge`'s image asset.
    let mut total_assets = 0usize;
    assert_eq!(unsafe { nux_machine_scene_asset_count(s, &mut total_assets) }, NUX_MACHINE_OK);
    let mut badge_icon_ord = None;
    for pos in 0..total_assets {
        let mut kind = 0u32;
        let mut path = NuxMachineStr { ptr: ptr::null(), len: 0 };
        assert_eq!(unsafe { nux_machine_scene_asset(s, pos, &mut kind, &mut path) }, NUX_MACHINE_OK);
        if kind == NUX_MACHINE_ASSET_PICTURE && text(path) == "assets/badge_icon.png" {
            badge_icon_ord = Some(pos);
        }
    }
    let badge_icon_ord = badge_icon_ord.expect("badge_icon.png in scene assets");
    let home = "home";
    let home_str = NuxMachineStr { ptr: home.as_ptr(), len: home.len() };
    let mut screen_asset_count = 0usize;
    assert_eq!(
        unsafe { nux_machine_scene_screen_assets(s, home_str, ptr::null_mut(), 0, &mut screen_asset_count) },
        NUX_MACHINE_OK
    );
    let mut ordinals = vec![usize::MAX; screen_asset_count];
    assert_eq!(
        unsafe { nux_machine_scene_screen_assets(s, home_str, ordinals.as_mut_ptr(), ordinals.len(), &mut screen_asset_count) },
        NUX_MACHINE_OK
    );
    assert!(
        ordinals.contains(&badge_icon_ord),
        "screen_assets for home must include nested Badge's image ordinal {badge_icon_ord}: {ordinals:?}"
    );

    // Out-of-range leaves out params untouched; NULL pointer guards reject cleanly.
    let mut sentinel_name = NuxMachineStr { ptr: ptr::null(), len: 99 };
    let (mut sentinel_w, mut sentinel_h) = (77.0f32, 88.0f32);
    let mut sentinel_ptr: *const u8 = ptr::null();
    let mut sentinel_len = 55usize;
    unsafe {
        assert_eq!(
            nux_machine_scene_component_artboard(
                s,
                count,
                390.0,
                844.0,
                &mut sentinel_name,
                &mut sentinel_w,
                &mut sentinel_h,
                &mut sentinel_ptr,
                &mut sentinel_len,
            ),
            NUX_MACHINE_OUT_OF_RANGE
        );
        assert_eq!((sentinel_name.len, sentinel_w, sentinel_h, sentinel_len), (99, 77.0, 88.0, 55));

        assert_eq!(nux_machine_scene_component_artboard_count(ptr::null(), &mut count), NUX_MACHINE_NULL_ARGUMENT);
        assert_eq!(nux_machine_scene_component_artboard_count(s, ptr::null_mut()), NUX_MACHINE_NULL_ARGUMENT);
        assert_eq!(
            nux_machine_scene_component_artboard(
                ptr::null_mut(), 0, 0.0, 0.0,
                &mut sentinel_name, &mut sentinel_w, &mut sentinel_h, &mut sentinel_ptr, &mut sentinel_len,
            ),
            NUX_MACHINE_NULL_ARGUMENT
        );
        assert_eq!(
            nux_machine_scene_component_artboard(
                s, 0, 0.0, 0.0,
                ptr::null_mut(), &mut sentinel_w, &mut sentinel_h, &mut sentinel_ptr, &mut sentinel_len,
            ),
            NUX_MACHINE_NULL_ARGUMENT
        );
        assert_eq!(
            nux_machine_scene_component_artboard(
                s, 0, 0.0, 0.0,
                &mut sentinel_name, ptr::null_mut(), &mut sentinel_h, &mut sentinel_ptr, &mut sentinel_len,
            ),
            NUX_MACHINE_NULL_ARGUMENT
        );
        assert_eq!(
            nux_machine_scene_component_artboard(
                s, 0, 0.0, 0.0,
                &mut sentinel_name, &mut sentinel_w, ptr::null_mut(), &mut sentinel_ptr, &mut sentinel_len,
            ),
            NUX_MACHINE_NULL_ARGUMENT
        );
        assert_eq!(
            nux_machine_scene_component_artboard(
                s, 0, 0.0, 0.0,
                &mut sentinel_name, &mut sentinel_w, &mut sentinel_h, ptr::null_mut(), &mut sentinel_len,
            ),
            NUX_MACHINE_NULL_ARGUMENT
        );
        assert_eq!(
            nux_machine_scene_component_artboard(
                s, 0, 0.0, 0.0,
                &mut sentinel_name, &mut sentinel_w, &mut sentinel_h, &mut sentinel_ptr, ptr::null_mut(),
            ),
            NUX_MACHINE_NULL_ARGUMENT
        );
    }

    free(s);

    // Freed session is refused with NOT_A_SESSION.
    assert_eq!(
        unsafe { nux_machine_scene_component_artboard_count(s, &mut count) },
        NUX_MACHINE_NOT_A_SESSION
    );

    // Plan with zero `Input<Component>` returns count 0 and OUT_OF_RANGE for index 0.
    let plain_built = built(OFFER, "plain");
    let plain_opened = open(&plain_built.plan);
    assert_eq!(plain_opened.status, NUX_MACHINE_OK);
    let mut plain_count = 99usize;
    assert_eq!(
        unsafe { nux_machine_scene_component_artboard_count(plain_opened.session, &mut plain_count) },
        NUX_MACHINE_OK
    );
    assert_eq!(plain_count, 0);
    assert_eq!(
        unsafe {
            nux_machine_scene_component_artboard(
                plain_opened.session,
                0,
                0.0,
                0.0,
                &mut sentinel_name,
                &mut sentinel_w,
                &mut sentinel_h,
                &mut sentinel_ptr,
                &mut sentinel_len,
            )
        },
        NUX_MACHINE_OUT_OF_RANGE
    );
    free(plain_opened.session);
}
