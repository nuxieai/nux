#ifndef NUX_MACHINE_H
#define NUX_MACHINE_H

// One session of the Nux machine behind a C interface: a plan and its
// views, opened from the bytes a server compiled them to, the record of one
// Experience running through it, the view of what is presented, the
// person's counts, what is known, and the effects of the last call, read as
// flat rows by index. The library carries no compiler. What is known of the
// world is what the host says (THE WORLD below). What is shown is read from
// the record (WHAT IS SHOWN below). A session also hands out, for each
// presentation, a driver for the engine's player (THE DRIVER PATH below).
//
// Written by hand. A Rust test in `nux-machine-capi` requires every exported
// `nux_machine_*` function and every `NUX_MACHINE_*` constant to be declared
// here, with the same values, and nothing else.
//
// OWNERSHIP AND THREADS
//
// 1. `nux_machine_session_open` gives the caller a session it owns. Pass it
//    exactly once to `nux_machine_session_free`. `nux_machine_session_free(NULL)`
//    returns NUX_MACHINE_OK. A session that was freed, or a pointer that was
//    never a session, is answered with NUX_MACHINE_NOT_A_SESSION when the
//    session list can tell; that check is a diagnostic, not a promise about
//    a pointer whose memory has been reused.
// 2. A session is used from one thread at a time. It is not tied to a thread:
//    any thread may make the next call once the last one has returned. A call
//    made while another call on the same session is running returns
//    NUX_MACHINE_BUSY and changes nothing.
// 3. Every string the interface gives back (`NuxMachineStr` out values), and
//    the records' bytes, are borrowed from the session and stay valid until
//    the next call on that session (a driver's round is such a call). Copy
//    them to keep them. Strings are UTF-8 and are not terminated by NUL. An
//    absent string is { NULL, 0 }.
// 4. Strings and arrays handed in are read during the call only. A string
//    handed in must be UTF-8; { NULL, 0 } is the empty string.
// 5. Every call returns a status. NUX_MACHINE_OK is 0. Out values are written
//    only when the call returns NUX_MACHINE_OK, except where a function says
//    otherwise. Every out pointer must be non-NULL unless its function says it
//    may be NULL.
// 6. No call can crash the process on a NULL pointer or a handle the session
//    list does not hold. Shipping mobile binaries compile with abort-on-panic
//    and enforce panic-freedom structurally; in non-abort host/test builds
//    compiled with unwind, a panic inside a call is caught, the call returns
//    NUX_MACHINE_PANICKED, and every later call on that session returns
//    NUX_MACHINE_PANICKED except `nux_machine_session_free`.
//
// THE EFFECT ROWS
//
// Each call that delivers something to the machine (start, closed, reply,
// wake, presence, clear, online, clock, environment, place, host fault, a
// step said to have begun, and the server's answers: taken, answer, asked,
// copy) replaces the session's rows with the effects that call
// produced, in the machine's order. A `scene` effect becomes no row: its
// writes are held for the presented instance's driver (THE DRIVER PATH). A
// call that enters the
// session and returns any status other than NUX_MACHINE_OK or
// NUX_MACHINE_FAULTED leaves no rows; NUX_MACHINE_BUSY changes nothing, as
// rule 2 says. A step the machine turns away (a wake for a moment it did
// not ask for) returns NUX_MACHINE_OK and leaves no rows.
//
// The NUX_MACHINE_ROW_PRESENT, NUX_MACHINE_ROW_POP and NUX_MACHINE_ROW_DISMISS
// rows say that what is shown changed in the call, and why: a dismissal
// carries its reason. A host does not perform them one by one; it shows what
// is presented (WHAT IS SHOWN).
//
// A driver's rounds deliver too, inside the engine's `nux_player_step`. The
// step's first round replaces the rows, and each round adds the effects it
// produced after them, so once `nux_player_step` returns the rows are that
// step's, in order. Read them after every step of a player that has a
// session's driver, before the next call on the session.
//
// THE WORLD
//
// A record knows what the host says of the world, and nothing else: no
// call reads the device. Each start makes the record knowing what the
// host has said by then; while a record is open each change is delivered
// to it as it is said.
//   here    Whether the person is in the app (`nux_machine_presence`).
//           True until the host says otherwise.
//   clear   Whether nothing else is in the way on the device
//           (`nux_machine_clear`): false while another Experience's page
//           is showing. True until the host says otherwise.
//   device  Whether the device has a connection (`nux_machine_online`), the
//           `onLine` field of a plan's `device` resource. Until the host
//           says, a record holds it as the plan starts it: say it before
//           the first start.
//   clock   The person's clock (`nux_machine_clock`), which a `next HH:MM`
//           resource is read on: the next moment her clock shows that time,
//           in her time zone. The session asks it again before each wake
//           and each change of presence, at that moment, and when a new
//           clock is handed in. With none handed in, each `next HH:MM`
//           stays as the plan starts it: hand one in before the first
//           start, and again when her time zone changes.
//
// THE DEVICE AND THE SERVER
//
// A session runs on a device: its copy of the record, what it has still to
// say to the server, and what outlives the app's process. The session holds
// the rules; the host carries bytes. Every byte form here is
// `nux-conversation`'s, which the server reads and writes with the same
// functions. Bytes handed in are read during the call only. Bytes handed
// out (`nux_machine_disk`, `nux_machine_report`, `nux_machine_ask_if_current`,
// `nux_machine_call_ask`, `nux_machine_call_arrival`, a track's name and properties) are borrowed from the session as rule 3 says: they
// stay valid until the next call on that session, the next of these calls
// included. Copy them to keep them.
//
// How a host uses it:
//   1. After a launch, open the session and, before anything else, hand in
//      what the device kept on disk (`nux_machine_restore`), if it kept
//      anything. The copy the phone was running is not kept: after a kill
//      the phone throws it away, says what it had not said, and asks; the
//      server's record decides what happens next. After every call that
//      delivers something, and after `nux_machine_reached` and
//      `nux_machine_say`, write `nux_machine_disk`'s bytes where a kill
//      does not reach them.
//   2. Before it runs anything, ask whether its copy (or none) is current:
//      post `nux_machine_ask_if_current`'s bytes when it asks, and hand the
//      server's answer to `nux_machine_answer`. Then say she is here
//      (`nux_machine_presence`). The answer may instead come with her
//      profile, which carries one for each of her Experiences: hand that in
//      only when it answers the ask the session would post now (the same
//      plan, and the same ask bytes, or none named and no copy held), and
//      post the ask for any Experience it did not answer.
//   3. Each time it reaches the server: `nux_machine_reached`, then
//      `nux_machine_say`, then post every report (`nux_machine_report_count`,
//      `nux_machine_report`), oldest first, and hand the server's answer to
//      `nux_machine_taken`. A post that failed, or a kill, posts the same
//      reports again with the same numbers: the server takes each number
//      once.
//   4. A device that holds no copy asks the server for one and hands the
//      answer to `nux_machine_copy`.
//   5. For a NUX_MACHINE_ROW_CALL whose place is NUX_MACHINE_PLACE_SERVER,
//      a host that posts server calls reads its arrival bytes with
//      `nux_machine_call_arrival`, posts them, and hands the server's
//      answer to `nux_machine_asked` (and on NUX_MACHINE_ASKED_OFFLINE
//      replies to the call with NUX_MACHINE_FAILURE_OFFLINE through
//      `nux_machine_reply`). A host that does not post server calls keeps
//      answering the row at once with `nux_machine_reply`. As the app opens,
//      or as it gets a connection with the app open, ask about each send
//      into a mutation this device's own copy made that is placed at the
//      server (NUX_MACHINE_PLACE_SERVER) and still has out
//      (`nux_machine_call_ask_count`, `nux_machine_call_ask`), and hand each
//      answer to `nux_machine_asked`. Order rule: never post
//      `nux_machine_call_ask`'s bytes for a call before its arrival has been
//      taken by the server, because the server writes any name it has never
//      seen as refused (`Outcomes::asked` in `nux-server-host`) and answers
//      offline permanently; posting the arrival again is safe.
//   6. Queue her tracks in the app's own event queue (THE TRACKS A PHONE
//      QUEUES below): after every call that delivers something, first write
//      the disk, then read the tracks and queue each; again right after
//      `nux_machine_restore`.
//
// An event the host sees before the plan and its views are open starts
// nothing, and is not offered again once they are: a host offers only the
// events it sees with a session open (`nux_machine_start`).
//
// Each `next HH:MM` is read on the person's own clock, in her time zone, as
// the host's clock says (`nux_machine_clock`); each one the session works
// out is said to the server too.
//
// What the device has still to say waits for a connection in order so
// cross-device state replays losslessly when the connection returns.
//
// WHAT A SESSION CANNOT CARRY
//
// A session carries setting a property, and hiding, showing and resetting a
// side of an `if`, on the presented instance's own artboard, each by the
// address the compiler wrote beside the records. Any other write ends the session: the call returns
// NUX_MACHINE_FAULTED, its rows are the effects up to that write followed by
// a NUX_MACHINE_ROW_DISMISS with no reason and a NUX_MACHINE_ROW_END whose
// fault is "engine.failed", and every later call that delivers something
// returns NUX_MACHINE_ENDED. That is the one fault path; a driver's round
// takes it too (THE DRIVER PATH, rule 4). A host's own fault takes it too
// (`nux_machine_host_fault`), with the host's code in place of
// `engine.failed`.
//
// WHAT IS SHOWN
//
// What is shown is the record's presented stack, read with
// `nux_machine_presented_count` and `nux_machine_presented`, bottom first.
// Each presentation has an identity that is never used again in the
// session: its Journey (the session's count of Journeys started, which each
// start that makes a record raises by one) and its instance (which the
// record numbers from the start and never reuses). After every call that
// delivers something, and after every `nux_player_step` of a player that has
// one of the session's drivers, a host compares that stack with the native
// presentations it holds, by identity: it closes the ones that are gone,
// from the top, and opens the ones that are missing, each over the one below
// it, a native page for each bottom entry and a row of its page for each
// presentation drawn inside one (ROWS INSIDE A PAGE). It keeps nothing about a presentation that this comparison did not
// create. So a presentation begun and ended in one call is never opened, a
// route shown again is a new presentation with nothing carried over, and a
// fault, which leaves nothing presented, closes everything once. A swipe a
// host lets a person make on a presentation is asked with
// `nux_machine_swipe_would` and delivered with `nux_machine_swipe`; any
// other native close of a presentation is delivered as `nux_machine_closed`.
// The next comparison shows what the machine then says.
//
// In a plan with a router, the stack is the router's: each presentation is
// an entry of it, and its route is a row of the router's own table. That row
// also says the heights a sheet may rest at
// (`nux_machine_presented_detent_count`, `nux_machine_presented_detent`) and
// what a swipe down on it does (`nux_machine_presented_swipe`): a swipe
// that names a control does what a press of that control on the page
// showing in the sheet does.
//
// THE DRIVER PATH
//
// A session never gives a scene write as a row: each is an engine operation
// on the compiled records, held for the instance it writes until the driver
// of the native page that instance is drawn in applies it. What a person
// does on a presentation (a tap, an edit of a text field, Return in one)
// reaches the machine as the engine's report, in a round of that page's
// driver, or, in a field a phone host draws as the platform's own (ISLANDS
// below), through `nux_machine_control`, whose writes land in the page's
// next round.
//
// A native page is a run of presentations: its bottom entry, which the
// host presents as the platform's own page (a push, a sheet or a cover, or
// the first entry whatever it says), then each presentation over it that
// is drawn inside it (`fade` or `none`), as a row of the same page
// (`nux_machine_scene_native_page` names the bottom entry). One player and
// one driver stand for the whole page. ROWS INSIDE A PAGE, below, says how
// a host plays a row's arrival and leaving. Steps 3 to 9 speak of the
// page's bottom entry; every other presentation of the page is a row of it.
//
// How a host uses it, in order:
//   1. Open the session (`nux_machine_session_open`), and tell it the
//      world (THE WORLD) and the client's environment
//      (`nux_machine_environment`), so the first step knows them and the
//      first frame is drawn in it.
//   2. Start (`nux_machine_start`), read the rows, and read what is shown
//      (WHAT IS SHOWN). The presenting step's scene writes are held, not
//      rows; a presentation's first writes are worked out with no insets
//      and no size.
//   3. For each presentation to open: tell the session where it is shown
//      (`nux_machine_place`), its insets and the size available to it, and
//      read the rows that call left. Each presentation is told its own:
//      the session holds no rule about which presentation gets which
//      insets. The place's step writes only what reads a field that
//      changed, held after the presenting step's writes, so the first
//      round applies both and the first frame is drawn in its place. Then
//      read the records (`nux_machine_scene_records`), the artboard it is
//      drawn in (`nux_machine_scene_artboard`), walk the records'
//      assets (`nux_machine_scene_asset_count`, `nux_machine_scene_asset`,
//      `nux_machine_scene_asset_dimensions`): what each is, its path, and for a
//      picture or video its declared intrinsic pixel dimensions, and walk any
//      referenced `Input<Component>` artboards
//      (`nux_machine_scene_component_artboard_count`,
//      `nux_machine_scene_component_artboard`) in topological order so each
//      `"nux:component:<id>"` template is registered and committed on the
//      empty `NuxFile` before stepping the presentation.
//      That artboard is the records' page, the same one for every
//      presentation: the presentation's own artboard is the page's row
//      keyed by its instance, which its driver's first round mounts, and
//      every write and report names that row first in its path.
//   4. Import the records into the engine, fill each asset (the
//      platform's face into the platform font, each picture's bytes into
//      its picture), make an artboard instance of the page and a player on
//      its state machine. Give the page the size available to the
//      presentation (the engine's `nux_player_layout_size_set`), as its
//      place says, before each step: a place that changes that size sizes
//      the presentation's row to it, in the round of the step that
//      resizes the page.
//   5. Ask for the page's driver (`nux_machine_scene_driver`), for its
//      bottom entry, handing in the engine's eleven writer functions, and
//      pass it to the engine's `nux_player_driver_set`.
//   6. Each frame: tell the session the moment (`nux_machine_set_now`), call
//      `nux_player_step` with the frame's pointers, then read the rows the
//      step left and what is shown. The held writes land in the first
//      step's first round, so the first frame drawn already shows them.
//   7. Perform call, wake at and end rows, and deliver closed, reply and
//      wake, the environment each time a field of it changes, and a
//      presentation's place each time its insets or the size available to
//      it change; their scene writes are held and land in the
//      presentation's next round.
//   8. A presentation that holds writes (`nux_machine_scene_holds_writes`)
//      owes its player a step, which is the only way its round runs. Ask
//      after every delivery and after every player's step: a round of one
//      presentation can hold writes for another (a tap on a sheet that
//      changes what the cover under it shows). Before a frame is shown, step
//      again every player whose presentation holds writes, until none does,
//      so the frame shows what the machine wrote in it; with no
//      presentation holding writes and the engine quiet, nothing is owed.
//   9. When a presentation is no longer shown, free its player (which
//      releases the driver), then its artboard instance and file. Free the
//      session last.
//
// Rules:
//   1. The moment. A round steps the machine at the session's moment: the
//      `now` of the last call that handed one in (start, closed, reply,
//      wake, presence, environment, or `nux_machine_set_now`). Set it before each
//      `nux_player_step`.
//   2. Threads. A round runs inside `nux_player_step`, on the thread that
//      calls it, and enters the session as a call does (rule 2 above).
//      Step a player only on a thread that may call the session then. A
//      round that finds another call in the session (NUX_MACHINE_BUSY) does
//      not enter it: the round fails, the engine fails the step and poisons
//      the player, and the session is unchanged. A round in the session is
//      a call in it: freeing the session meanwhile returns NUX_MACHINE_BUSY.
//      A round checks that its session is the one it was handed out for and
//      enters it in one step, so a session freed before the round, even with
//      a new one made at the same address, is never entered.
//   3. What a round does. The engine calls the driver once after the step's
//      advance and again after each round that changed the scene. A round
//      applies what is held for each row of its page, bottom first, then
//      what is held for the rows that have left it (ROWS INSIDE A PAGE),
//      then hears each report from the row its path starts in: a report a
//      listener raised, whose listener and event a handler of that row's
//      component hears, is stepped at the session's moment, and what that
//      step writes for the page is applied in the same round. A report no
//      handler hears is passed over: the engine may report more than was
//      asked. So is a report from a row that has left. The end of a half of
//      a row's step is recorded for that row (`nux_machine_scene_row_half`).
//      Writes for another page are held for its driver.
//      A `for`'s rows are the engine's keyed list's: each is mounted,
//      removed and moved by the machine's key, one call at a time in the
//      machine's order, and a write into a row and a report from one name
//      it by its key beside the path (`NuxMachineSceneRowKey`).
//      A text field's edit is its `change`, heard with the field's whole
//      text from the report; an edit whose text the field already showed,
//      as last reported or written, is passed over. Return in a field is
//      its `submit`. After a round that heard an edit, a field whose text
//      is not what the machine last wrote to it is written back to that
//      text, in the same round.
//   4. When a round fails. A write the records cannot carry (an input or a
//      trigger), a writer function that returns other than the engine's
//      NUX_STATUS_OK, a report whose path the records hold no host for, or a
//      report from a row that is not of the round's page ends the session
//      by the one fault path: the rows are
//      the step's up to then, then the dismissal and the end in
//      "engine.failed". A record that ends in a fault in the round leaves
//      the machine's own dismissal and end in the rows. A failed round
//      returns the engine's NUX_STATUS_RUNTIME_ERROR: the step fails and the
//      engine poisons the player.
//   5. Lifetime. A driver stands for one native page: the Journey and the
//      instance of its bottom entry it was handed out for (WHAT IS SHOWN).
//      The rows drawn inside the page come and go under the same driver.
//      The page ends, for good, when its bottom entry is popped or
//      dismissed, when its Journey ends, when a start begins another
//      Journey (whose instances may have the same numbers), when a fault
//      ends the session, and when the session is freed; it takes every row
//      inside it, and every row that was leaving it, with it. From then on
//      every round of the driver does nothing (no write, no step, rows
//      untouched) and returns NUX_STATUS_OK; nothing held for another page
//      is ever applied through it. A driver is a context number and the session's
//      two callbacks; it holds no pointer into the session. The engine
//      copies the table in `nux_player_driver_set` and calls `release`
//      once, when the driver is cleared or replaced or the player is freed;
//      after that its rounds do nothing too. Freeing the player or the
//      session first are both safe. A driver handed out and never set on a
//      player needs no freeing; its session forgets it when it is freed.
//      Hand out one driver per player, and a new one for each native page.

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct NuxMachineSession NuxMachineSession;
typedef struct NuxMachinePlan NuxMachinePlan;

// A run of UTF-8 bytes, not terminated by NUL.
typedef struct NuxMachineStr {
  const uint8_t *ptr;
  size_t len;
} NuxMachineStr;

// An extern call's id: the record's number, its generation, and a number from
// its counter. A reply names its call by it.
typedef struct NuxMachineCallId {
  uint64_t record;
  uint32_t generation;
  uint64_t counter;
} NuxMachineCallId;

// A value read out of the session, or handed in. `kind` says which field
// holds it: NUX_MACHINE_VALUE_BOOLEAN `boolean`, NUX_MACHINE_VALUE_NUMBER
// `number`, NUX_MACHINE_VALUE_TEXT `text`, and NUX_MACHINE_VALUE_ENUM
// `text`, the enum value's name. NUX_MACHINE_VALUE_NONE is an optional that
// holds nothing, and no field holds it. An optional is read out as the
// value it holds, and any of these kinds but NONE fits an optional of its
// type when handed in. No other kind is a NuxMachineValue's.
typedef struct NuxMachineValue {
  uint32_t kind;
  bool boolean;
  double number;
  NuxMachineStr text;
} NuxMachineValue;

// One node of a call's arguments (`nux_machine_effect_call_argument`). The
// nodes are in pre-order: each parameter of the declaration in its order,
// and right after a node of kind NUX_MACHINE_VALUE_SHAPE or
// NUX_MACHINE_VALUE_LIST, the `children` nodes it holds, each followed by
// what it holds in turn. `name` is the parameter's name, a field's name in
// a shape, a key's name in a map (a map is a shape whose fields are its
// keys), and empty for an item of a list. `kind` says which field holds the
// value: as in NuxMachineValue, and `milliseconds` for
// NUX_MACHINE_VALUE_DURATION (whole milliseconds) and
// NUX_MACHINE_VALUE_MOMENT (whole milliseconds since the Unix epoch). An
// optional is the node of the value it holds, or a node of kind
// NUX_MACHINE_VALUE_NONE. `name` and `text` are borrowed, as rule 3 says.
typedef struct NuxMachineArgument {
  NuxMachineStr name;
  uint32_t kind;
  bool boolean;
  double number;
  int64_t milliseconds;
  NuxMachineStr text;
  size_t children;
} NuxMachineArgument;

// One value of an event, by the name its `event` line gives it
// (`event client signed_up(plan: string)` names `plan`), as
// `nux_machine_start_with` takes it.
typedef struct NuxMachineNamedValue {
  NuxMachineStr name;
  NuxMachineValue value;
} NuxMachineNamedValue;

// Why a send into a mutation got no answer: a code (NUX_MACHINE_FAILURE_*),
// a short reason for the program and a message for the person.
typedef struct NuxMachineFailure {
  uint32_t code;
  NuxMachineStr reason;
  NuxMachineStr message;
} NuxMachineFailure;

// A run of bytes, read during the call only: the engine's `NuxByteView`,
// with its layout.
typedef struct NuxMachineBytes {
  const uint8_t *data;
  size_t len;
} NuxMachineBytes;

// The engine's `NuxScenePathSegment`, with its layout: one nested artboard
// on the way from the player's artboard, the host's local id in the artboard
// reached so far and that artboard's id in the file.
typedef struct NuxMachineScenePathSegment {
  uint32_t artboard_global_id;
  size_t local_id;
} NuxMachineScenePathSegment;

// The engine's `NuxSceneRowKey`, with its layout: the row a path goes
// through in the keyed list whose host is `host_local_id` in the artboard
// `artboard_global_id`, by its key's bytes.
typedef struct NuxMachineSceneRowKey {
  uint32_t artboard_global_id;
  size_t host_local_id;
  NuxMachineBytes key;
} NuxMachineSceneRowKey;

// The engine's `NuxSceneObject`, with its layout: one object of the
// player's artboard, or of an artboard nested in it, by its local id in the
// artboard `path` leads to, with the key of each row of a keyed list the
// path goes through beside it, in path order. `object_kind` is 0 or
// `NUX_SCENE_COMMAND_OBJECT_LOADED` (1) for a loaded object named by
// `local_id`, or `NUX_SCENE_COMMAND_OBJECT_ID` (2) for an object a batch of
// commands created named by `created_id`. The session writes every field; a
// host passes the object on to the engine unread.
typedef struct NuxMachineSceneObject {
  uint32_t struct_size;
  size_t local_id;
  const NuxMachineScenePathSegment *path;
  size_t path_len;
  const NuxMachineSceneRowKey *row_keys;
  size_t row_key_count;
  uint64_t created_id;
  uint32_t object_kind;
} NuxMachineSceneObject;

// The engine's `NuxSceneCommandObject`, with its layout: an object a
// batch's receipt names, by its kind (NUX_SCENE_COMMAND_OBJECT_*) and its
// table index or the id its create gave it.
typedef struct NuxMachineSceneCommandObject {
  uint32_t kind;
  uint32_t reserved;
  uint64_t value;
} NuxMachineSceneCommandObject;

// The engine's `NuxSceneCommandOutcome`, with its layout: what
// `apply_commands` answered, the receipt of a batch that applied or the
// engine's refusal of one that did not (its kind, NUX_SCENE_COMMAND_REFUSAL_*,
// its code, the command or byte it names, and its words). Its views point
// into memory the engine's writer owns until the round's `drive` returns.
typedef struct NuxMachineSceneCommandOutcome {
  uint32_t struct_size;
  uint32_t refusal;
  uint32_t problem;
  bool has_command_index;
  size_t command_index;
  bool has_byte_offset;
  size_t byte_offset;
  NuxMachineStr reason;
  uint64_t revision;
  bool rebuilt;
  const uint64_t *created;
  size_t created_count;
  const NuxMachineSceneCommandObject *dropped;
  size_t dropped_count;
  const NuxMachineSceneCommandObject *moved;
  size_t moved_count;
  const uint64_t *played;
  size_t played_count;
  const uint64_t *ended;
  size_t ended_count;
} NuxMachineSceneCommandOutcome;

// The engine's twelve scene writer functions, which the host puts here:
// `nux_scene_writer_set_number`, `_set_unsigned`, `_set_bool`, `_set_color`,
// `_set_text`, `_reset`, `_mount_row`, `_remove_row`, `_move_row`,
// `_mount_row_from`, `_set_row_input_number` and `_apply_commands`, each
// cast to the type of its field. Each field's type
// has the engine function's layout: `writer` is the engine's
// `NuxSceneWriter *`, `NuxMachineSceneObject` its `NuxSceneObject`,
// `NuxMachineStr` its `NuxStringView`, `NuxMachineBytes` its `NuxByteView`,
// and the result its `NuxStatus`. The five row calls name a keyed list as
// `list` and one of its rows by its key's bytes; `place` is a row's place
// among the list's rows, `artboard` the artboard a row is made from, by
// its position among the records' artboards, and `input` the name of a
// number input of the row's state machine, which `set_row_input_number`
// sets to `value` (a row's phase, ROWS INSIDE A PAGE). `apply_commands`
// takes the artboard instance a command buffer goes to as `target` (local
// id 0 there) and the buffer, which makes, sets and drops the content of an
// arm on the created route, and writes its answer to the outcome the
// session hands it, whose size the session sets. The session reads only the
// status, and a refused batch ends the Experience with `engine.failed`. The
// outcome carries the engine's whole refusal: a host that wants it puts a
// function here that calls `nux_scene_writer_apply_commands` and copies
// what it needs from the outcome before its `drive` returns. None may be
// NULL. The table gained the three row calls after `reset`,
// `mount_row_from` after `move_row`, `set_row_input_number` after
// `mount_row_from`, and `apply_commands` after `set_row_input_number`. The
// table has no size or version field: the library reads it as this
// header's whole struct, so a host is built against the header of the
// library it links and fills every field. Hosts change with the table in
// the same release; an older table is never read.
typedef struct NuxMachineSceneWriterCalls {
  uint32_t (*set_number)(void *writer, const NuxMachineSceneObject *object, uint16_t property_key,
                         float value, bool *out_changed);
  uint32_t (*set_unsigned)(void *writer, const NuxMachineSceneObject *object,
                           uint16_t property_key, uint32_t value, bool *out_changed);
  uint32_t (*set_bool)(void *writer, const NuxMachineSceneObject *object, uint16_t property_key,
                       bool value, bool *out_changed);
  uint32_t (*set_color)(void *writer, const NuxMachineSceneObject *object, uint16_t property_key,
                        uint32_t value, bool *out_changed);
  uint32_t (*set_text)(void *writer, const NuxMachineSceneObject *object, uint16_t property_key,
                       NuxMachineStr value, bool *out_changed);
  uint32_t (*reset)(void *writer, const NuxMachineSceneObject *object, bool *out_changed);
  uint32_t (*mount_row)(void *writer, const NuxMachineSceneObject *list, NuxMachineBytes key,
                        bool *out_changed);
  uint32_t (*remove_row)(void *writer, const NuxMachineSceneObject *list, NuxMachineBytes key,
                         bool *out_changed);
  uint32_t (*move_row)(void *writer, const NuxMachineSceneObject *list, NuxMachineBytes key,
                       size_t place, bool *out_changed);
  uint32_t (*mount_row_from)(void *writer, const NuxMachineSceneObject *list, NuxMachineBytes key,
                             uint32_t artboard, bool *out_changed);
  uint32_t (*set_row_input_number)(void *writer, const NuxMachineSceneObject *list,
                                   NuxMachineBytes key, NuxMachineStr input, float value,
                                   bool *out_changed);
  uint32_t (*apply_commands)(void *writer, const NuxMachineSceneObject *target,
                             const uint8_t *commands, size_t commands_len,
                             NuxMachineSceneCommandOutcome *out_outcome);
} NuxMachineSceneWriterCalls;

// The engine's `NuxPlayerDriver`, with its layout: copy it into one (or cast
// it) and pass that to `nux_player_driver_set`. `round` is the engine's
// `const NuxPlayerDriverRound *` and `writer` its `NuxSceneWriter *`; `drive`
// returns the engine's NUX_STATUS_OK or NUX_STATUS_RUNTIME_ERROR.
typedef struct NuxMachinePlayerDriver {
  uint32_t struct_size;
  void *context;
  uint32_t (*drive)(void *context, const void *round, void *writer);
  void (*release)(void *context);
} NuxMachinePlayerDriver;

// The phone's text styles, by their place in an environment's
// `style_sizes` and `style_weights`; NUX_MACHINE_TEXT_STYLE_COUNT is how
// many there are.
enum {
  NUX_MACHINE_TEXT_STYLE_LARGE_TITLE = 0,
  NUX_MACHINE_TEXT_STYLE_TITLE1 = 1,
  NUX_MACHINE_TEXT_STYLE_TITLE2 = 2,
  NUX_MACHINE_TEXT_STYLE_TITLE3 = 3,
  NUX_MACHINE_TEXT_STYLE_HEADLINE = 4,
  NUX_MACHINE_TEXT_STYLE_BODY = 5,
  NUX_MACHINE_TEXT_STYLE_CALLOUT = 6,
  NUX_MACHINE_TEXT_STYLE_SUBHEADLINE = 7,
  NUX_MACHINE_TEXT_STYLE_FOOTNOTE = 8,
  NUX_MACHINE_TEXT_STYLE_CAPTION1 = 9,
  NUX_MACHINE_TEXT_STYLE_CAPTION2 = 10,
  NUX_MACHINE_TEXT_STYLE_COUNT = 11,
};

// The client's environment: what is the same for everything the session
// presents. `dark` is the scheme the client shows in. `platform_controls`
// is true when this host places the platform's own controls over the
// boxes the plan marks for them in the top presentation of each native
// page (ISLANDS): the engine's copy of each then draws as its box alone
// and takes no focus, press or key, while its text still follows the
// machine. Every other presentation's copy draws its text. A host that
// places none leaves it false. `text_size` is the body text size in points,
// which one `rem` is: 17 at an iPhone's default size. `style_sizes` and
// `style_weights` are each text style's size in points and its weight at
// the person's text setting, at the style's place
// (NUX_MACHINE_TEXT_STYLE_*). At an iPhone's default size the
// sizes are 34, 28, 22, 20, 17, 17, 16, 15, 13, 12 and 11, and every
// weight is 400 but `headline`'s, which is 600. `reduce_motion` is true
// when the person has asked the device to reduce motion: a `move` row then
// plays the plain fade, with nothing flying (ROWS INSIDE A PAGE). `locale`
// is a BCP-47 locale tag (e.g. "en-US") and `platform` is the host platform
// ("ios", "android", or "web"); `supports_haptics` reports whether the client
// hardware supports haptic playback (`device.supportsHaptics`). Older callers
// passing the pre-v29 struct size (without `locale`/`platform`) or pre-v34
// struct size (without `supports_haptics`) are still accepted and default the
// omitted trailing fields to empty/false.
// Each number must be finite. Set `struct_size` to
// sizeof(NuxMachineEnvironment): a size smaller than the base struct
// (through `reduce_motion`) is refused, and a larger one is read for the
// fields declared here.
typedef struct NuxMachineEnvironment {
  uint32_t struct_size;
  bool dark;
  bool platform_controls;
  double text_size;
  double style_sizes[NUX_MACHINE_TEXT_STYLE_COUNT];
  double style_weights[NUX_MACHINE_TEXT_STYLE_COUNT];
  bool reduce_motion;
  NuxMachineStr locale;
  NuxMachineStr platform;
  bool supports_haptics;
} NuxMachineEnvironment;

// Where one presentation is shown: its four safe area insets, and `width`
// and `height`, the size available to it, all in points. A cover over the
// whole screen is told the screen's insets; a sheet that keeps its own
// content clear of the screen's edges is told none. Every number must be
// finite. Set `struct_size` to sizeof(NuxMachinePlace): a smaller size is
// refused, and a larger one is read for the fields declared here.
typedef struct NuxMachinePlace {
  uint32_t struct_size;
  double inset_top;
  double inset_right;
  double inset_bottom;
  double inset_left;
  double width;
  double height;
  double keyboard_inset_height;
} NuxMachinePlace;

// Statuses.
enum {
  NUX_MACHINE_OK = 0,
  NUX_MACHINE_NULL_ARGUMENT = 1,
  NUX_MACHINE_NOT_A_SESSION = 2,
  NUX_MACHINE_BUSY = 3,
  NUX_MACHINE_PANICKED = 4,
  NUX_MACHINE_NOT_UTF8 = 5,
  // The bytes a session was to open are not a plan, the plan was not
  // loaded or admitted, or the views are not this plan's.
  NUX_MACHINE_REFUSED = 6,
  // `begin` started nothing for the event.
  NUX_MACHINE_DECLINED = 7,
  // A fault ended the session earlier.
  NUX_MACHINE_ENDED = 8,
  // This call met something the session cannot carry and ended the session.
  NUX_MACHINE_FAULTED = 9,
  // No record has started yet.
  NUX_MACHINE_NO_RECORD = 10,
  // No entry starts on an event of this name.
  NUX_MACHINE_UNKNOWN_EVENT = 11,
  // No presented instance has this number, or no presentation shown has
  // this Journey and instance.
  NUX_MACHINE_UNKNOWN_INSTANCE = 12,
  // No send into a mutation that is still out has this id.
  NUX_MACHINE_UNKNOWN_CALL = 15,
  // The plan has no root slot of this name.
  NUX_MACHINE_UNKNOWN_SLOT = 18,
  // The slot holds a value of a kind NuxMachineValue does not carry.
  NUX_MACHINE_VALUE_NOT_CARRIED = 19,
  // No row has this index.
  NUX_MACHINE_OUT_OF_RANGE = 20,
  // The row at this index is of another kind.
  NUX_MACHINE_WRONG_KIND = 21,
  // The instance's component has no view, so no artboard.
  NUX_MACHINE_NO_ARTBOARD = 24,
  // The reply's fields are not the fields of the declaration's answer
  // type, or its failure's code is not one of NUX_MACHINE_FAILURE_*.
  NUX_MACHINE_REPLY_DOES_NOT_FIT = 25,
  // The environment's `struct_size` is smaller than this header's
  // NuxMachineEnvironment, or a number in it is not finite.
  NUX_MACHINE_ENVIRONMENT_DOES_NOT_FIT = 26,
  // The place's `struct_size` is smaller than this header's
  // NuxMachinePlace, or a number in it is not finite.
  NUX_MACHINE_PLACE_DOES_NOT_FIT = 27,
  // `code` is not one of NUX_MACHINE_HOST_FAULT_*.
  NUX_MACHINE_HOST_FAULT_DOES_NOT_FIT = 29,
  // `nux_machine_control` was handed an event that is not
  // NUX_MACHINE_CONTROL_CHANGE or NUX_MACHINE_CONTROL_SUBMIT, text with a
  // submit, or a field whose `struct_size` is smaller than this header's
  // NuxMachineSceneObject or whose path and row keys do not hold what they
  // say. Pass a change with the field's whole text, a submit with none
  // (`text_len` 0), and the field as the island read gave it.
  NUX_MACHINE_CONTROL_DOES_NOT_FIT = 30,
  // `nux_machine_control` was handed a field that is no `input` of that
  // presentation. Pass an island's `field` with its `box`'s path and row
  // keys, as the last island read gave them.
  NUX_MACHINE_NOT_AN_ISLAND = 31,
  // The NuxMachineIsland's `struct_size` is smaller than this header's.
  // Set it to sizeof(NuxMachineIsland) before the call.
  NUX_MACHINE_ISLAND_DOES_NOT_FIT = 32,
  // The presentation is a row drawn inside the native page beneath it,
  // which has no driver, artboard, place or held writes of its own: ask
  // `nux_machine_scene_native_page` for its page's bottom entry and call
  // with that.
  NUX_MACHINE_IN_A_PAGE = 33,
  // The NuxMachineRowStep's `struct_size` is smaller than this header's.
  // Set it to sizeof(NuxMachineRowStep) before the call.
  NUX_MACHINE_ROW_STEP_DOES_NOT_FIT = 34,
  // The NuxMachineClock's `struct_size` is smaller than this header's, or
  // its `next_time_of_day` is NULL.
  NUX_MACHINE_CLOCK_DOES_NOT_FIT = 35,
  // The bytes handed in are not what the server answers in the form the
  // device and the server share, not that answer's kind, or not of this
  // plan; or a report could not be written. Nothing changed.
  NUX_MACHINE_BYTES_REFUSED = 36,
  // `nux_machine_restore` on a session that holds a copy, has started a
  // Journey or has anything to say already: restore right after opening.
  // Nothing changed.
  NUX_MACHINE_NOT_NEW = 38,
  // The bytes handed to `nux_machine_restore` are not what a device of this
  // plan keeps on disk, or the device holds something `nux_machine_disk`
  // cannot write. Nothing changed.
  NUX_MACHINE_DISK_REFUSED = 39,
  // Strict Ed25519 signature verification failed, `signature.json` was
  // malformed, or `manifestSha256` did not match the raw `manifest.json` bytes.
  NUX_MACHINE_SIGNATURE_INVALID = 40,
  // A supplied Ed25519 public key was malformed, weak/small-order, empty, or
  // exceeded the pinned-key limit (16).
  NUX_MACHINE_KEY_INVALID = 41,
  // A standalone session (`nux_machine_session_open_standalone`) has no Nuxie
  // cloud service and refused a `server` extern invocation or cloud-sync call
  // atomically. Nothing changed.
  NUX_MACHINE_SERVER_UNAVAILABLE = 42,
  // The plan declares no `resource` of this name.
  NUX_MACHINE_UNKNOWN_RESOURCE = 43,
  // The resource is runtime-owned (`"device"`, `next HH:MM`), not a
  // host-settable client resource, or the supplied value or JSON does not fit
  // its declared type or size limits. Nothing changed.
  NUX_MACHINE_RESOURCE_DOES_NOT_FIT = 44,
  // The pointer is not a live `NuxMachinePlan` opened by `nux_machine_plan_open`.
  NUX_MACHINE_NOT_A_PLAN = 45,
};

// Row kinds.
enum {
  NUX_MACHINE_ROW_PRESENT = 1,
  NUX_MACHINE_ROW_POP = 2,
  NUX_MACHINE_ROW_DISMISS = 3,
  NUX_MACHINE_ROW_CALL = 5,
  NUX_MACHINE_ROW_WAKE_AT = 6,
  NUX_MACHINE_ROW_END = 7,
  NUX_MACHINE_ROW_NOTE = 8,
  // This copy has ended its Client Experience on this device: nothing is
  // presented, nothing is owed, no task is due for a client and nothing is
  // awaited. The record is not ended. The device says the copy's ending to
  // the server; until the server has taken it (`nux_machine_taken`) the
  // session keeps the record and honors the wake it asked for, and once it
  // has, the copy is let go and the server runs the record from there.
  NUX_MACHINE_ROW_HAND_OVER = 9,
  // The step changed slots the record saves as she goes (the plan says
  // which): their values now, each by its slot's name
  // (`nux_machine_effect_save_value`), after every other row but
  // NUX_MACHINE_ROW_HAND_OVER. The device says them to the server as well;
  // the row is for what the host keeps of its own.
  NUX_MACHINE_ROW_SAVE = 10,
  // Cross-surface handoff on a native client (`ios` / `android`): navigation
  // crossed onto a `surface="web"` route, so the machine holds the native
  // stack in waiting mode and asks the host to open the hosted web surface
  // (`nux_machine_effect_open_web_surface_*`).
  NUX_MACHINE_ROW_OPEN_WEB_SURFACE = 11,
  // Ephemeral client haptic actuation (`Effect::Haptic`,
  // `nux_machine_effect_haptic_preset` / `nux_machine_effect_haptic_intensity`).
  NUX_MACHINE_ROW_HAPTIC = 12,
};

// Entry surfaces (`nux_machine_start_entry_surface`).
enum {
  NUX_MACHINE_ENTRY_SURFACE_CLIENT = 0,
  NUX_MACHINE_ENTRY_SURFACE_SERVER = 1,
  NUX_MACHINE_ENTRY_SURFACE_WEB = 2,
};

// Return navigation modes for `nux_machine_web_surface_resume`.
enum {
  NUX_MACHINE_WEB_RETURN_PUSH = 0,
  NUX_MACHINE_WEB_RETURN_REPLACE = 1,
  NUX_MACHINE_WEB_RETURN_GO = 2,
};

// Presentations.
enum {
  NUX_MACHINE_PRESENTATION_PUSH = 0,
  NUX_MACHINE_PRESENTATION_SHEET = 1,
  NUX_MACHINE_PRESENTATION_COVER = 2,
  NUX_MACHINE_PRESENTATION_FADE = 3,
  NUX_MACHINE_PRESENTATION_NONE = 4,
  NUX_MACHINE_PRESENTATION_CUSTOM = 5,
};

// Heights a sheet may rest at. POINTS and PERCENT carry a number: a height
// in points, finite and above zero, or a percent of the height available,
// above zero and at most 100.
enum {
  NUX_MACHINE_DETENT_MEDIUM = 0,
  NUX_MACHINE_DETENT_LARGE = 1,
  NUX_MACHINE_DETENT_POINTS = 2,
  NUX_MACHINE_DETENT_PERCENT = 3,
  NUX_MACHINE_DETENT_FIT_CONTENT = 4,
};

// What a swipe down on a sheet does: not said, nothing, or a press of the
// control with this id.
enum {
  NUX_MACHINE_SWIPE_UNSAID = 0,
  NUX_MACHINE_SWIPE_NONE = 1,
  NUX_MACHINE_SWIPE_CONTROL = 2,
};

// Where an extern runs.
enum {
  NUX_MACHINE_PLACE_CLIENT = 0,
  NUX_MACHINE_PLACE_SERVER = 1,
};

// Why a record ended.
enum {
  NUX_MACHINE_END_FINISHED = 0,
  NUX_MACHINE_END_EXITED = 1,
  NUX_MACHINE_END_FAULT = 2,
};

// Kinds of note.
enum {
  NUX_MACHINE_NOTE_STARTED = 0,
  NUX_MACHINE_NOTE_SHOWN = 1,
  NUX_MACHINE_NOTE_ENDED = 2,
};

// Value kinds.
enum {
  NUX_MACHINE_VALUE_BOOLEAN = 1,
  NUX_MACHINE_VALUE_NUMBER = 2,
  NUX_MACHINE_VALUE_TEXT = 3,
  NUX_MACHINE_VALUE_ENUM = 4,
  NUX_MACHINE_VALUE_NONE = 5,
  NUX_MACHINE_VALUE_DURATION = 6,
  NUX_MACHINE_VALUE_MOMENT = 7,
  NUX_MACHINE_VALUE_SHAPE = 8,
  NUX_MACHINE_VALUE_LIST = 9,
};

// Kinds of asset. An asset of the records (`nux_machine_scene_asset`) is a
// picture, a font's face or a video, which the host fills with the
// Experience's file at its path, or a platform font: the face a text with no
// font of its own is drawn in, which the host fills with the platform's own,
// upright (NUX_MACHINE_ASSET_PLATFORM_FONT) or italic
// (NUX_MACHINE_ASSET_PLATFORM_FONT_ITALIC).
enum {
  NUX_MACHINE_ASSET_PICTURE = 1,
  NUX_MACHINE_ASSET_FONT = 2,
  NUX_MACHINE_ASSET_PLATFORM_FONT = 4,
  NUX_MACHINE_ASSET_PLATFORM_FONT_ITALIC = 5,
  NUX_MACHINE_ASSET_VIDEO = 6,
  NUX_MACHINE_ASSET_SCRIPT = 7,
  NUX_MACHINE_ASSET_SHADER = 8,
  NUX_MACHINE_ASSET_MODEL3D = 9,
  NUX_MACHINE_ASSET_AUDIO = 10,
};

// Failure codes.
enum {
  NUX_MACHINE_FAILURE_OFFLINE = 0,
  NUX_MACHINE_FAILURE_TIMEOUT = 1,
  NUX_MACHINE_FAILURE_REFUSED = 2,
  NUX_MACHINE_FAILURE_SHAPE = 3,
  NUX_MACHINE_FAILURE_ERROR = 4,
};

// Faults a host reports itself. NUX_MACHINE_HOST_FAULT_FIRST_FRAME_DEADLINE:
// the first frame of what the record presents did not come.
// NUX_MACHINE_HOST_FAULT_ENGINE_DEADLINE: the host's engine deadline expired.
enum {
  NUX_MACHINE_HOST_FAULT_FIRST_FRAME_DEADLINE = 0,
  NUX_MACHINE_HOST_FAULT_ENGINE_DEADLINE = 1,
};

// Opens a session over the plan a server compiled, `plan_len` bytes at
// `plan`, with no record yet and a world the host has said nothing of (THE
// WORLD). `plan` is read during the call only: the caller keeps ownership and
// may free it once the call returns. The plan is loaded as a phone loads it
// (it must be a client's plan, and it is admitted).
//
// On NUX_MACHINE_OK, `*out_session` is the new session, which the caller
// owns (rule 1), and `*out_plan_name` the plan's name. On
// NUX_MACHINE_REFUSED, `*out_session` is NULL and why, as UTF-8 text ending
// in a newline, is written to `refusals`: at most `refusals_capacity` bytes,
// and its whole length to `*out_refusals_len`, so a caller whose buffer was
// too small can call again with a larger one. `refusals` may be NULL when
// `refusals_capacity` is 0, and `out_refusals_len` may be NULL. `plan` may be
// NULL only when its length is 0, which is refused as bytes that hold nothing;
// NULL with a length is NUX_MACHINE_NULL_ARGUMENT.
uint32_t nux_machine_session_open(const uint8_t *plan, size_t plan_len,
                                  NuxMachineSession **out_session,
                                  uint64_t *out_plan_name, uint8_t *refusals,
                                  size_t refusals_capacity, size_t *out_refusals_len);

// Opens a standalone session on `plan` with no Nuxie cloud service: runs the
// state machine and local persistence (`Counts`, `Marks`, `Known`, `persist`
// slots) with zero server outbox recording and retires dispatched client sends
// locally. `nux_machine_reached` and `nux_machine_say` are explicit no-ops
// returning NUX_MACHINE_OK (zero reports queued), and
// `nux_machine_ask_if_current` writes `out_has_ask = false`; server-answer
// deliveries (`taken`, `taken_number`, `answer`, `asked`, `copy`) and any
// `server` extern invocation return NUX_MACHINE_SERVER_UNAVAILABLE atomically.
// Same ownership and refusal-buffer rules as `nux_machine_session_open`.
uint32_t nux_machine_session_open_standalone(const uint8_t *plan, size_t plan_len,
                                             NuxMachineSession **out_session,
                                             uint64_t *out_plan_name, uint8_t *refusals,
                                             size_t refusals_capacity, size_t *out_refusals_len);

// Reads and clears the last non-fatal refusal recorded during a driver round on
// `session` (such as NUX_MACHINE_SERVER_UNAVAILABLE on a standalone session),
// writing NUX_MACHINE_OK into `*out_status` when no refusal occurred since the
// last call. Engine driver callbacks return engine OK on non-fatal refusals so
// the native player stays usable instead of poisoning itself; hosts inspect
// this getter after stepping to observe them.
uint32_t nux_machine_take_round_refusal(NuxMachineSession *session,
                                        uint32_t *out_status);

// Frees a session. NULL is NUX_MACHINE_OK.
uint32_t nux_machine_session_free(NuxMachineSession *session);

// How many entries of the session's plan start on an event the host sees:
// the events a host offers it (`nux_machine_start`). Read from the plan, so
// the same for the session's whole life.
uint32_t nux_machine_start_count(const NuxMachineSession *session, size_t *out_count);

// Entry `index` of those, in the plan's order of entries: the event's name,
// borrowed as rule 3 says, and the side that starts it (NUX_MACHINE_PLACE_*).
// A phone's host offers the events of the entries its own side starts.
// NUX_MACHINE_OUT_OF_RANGE when `index` is not below the count.
uint32_t nux_machine_start_event(const NuxMachineSession *session, size_t index,
                                 NuxMachineStr *out_event, uint32_t *out_place);

// Client-side ReadIds that start entry `start_index` (in the same index space
// as `nux_machine_start_count` / `nux_machine_start_event`) waits on
// before evaluating its `if` guard and entry action (`EntryRow.wait_reads`).
// Writes the total count to `*out_count` and up to `capacity` ReadIds into
// `out_read_ids` (`out_read_ids` may be NULL when `capacity` is 0).
// NUX_MACHINE_OUT_OF_RANGE when `start_index` is not below the start count.
uint32_t nux_machine_start_entry_client_reads(const NuxMachineSession *session, size_t start_index,
                                                 uint32_t *out_read_ids, size_t capacity, size_t *out_count);

// Entry surface (NUX_MACHINE_ENTRY_SURFACE_*) for start entry `start_index`
// (aligned with `nux_machine_start_count` / `nux_machine_start_event`).
// NUX_MACHINE_OUT_OF_RANGE when `start_index` is not below the start count.
uint32_t nux_machine_start_entry_surface(const NuxMachineSession *session, size_t start_index,
                                         uint32_t *out_surface);

// The host saw the event `event` at `now` (milliseconds since the Unix
// epoch). Each entry that starts on it is offered it through `begin`, in
// order, with what the host has said of the world (THE WORLD); the first that starts makes the
// record, and its `start` is delivered. When none starts the call returns
// NUX_MACHINE_DECLINED and, if `out_declined` is not NULL, the reason (a
// static string: it does not expire): of the entries that declined, the
// last whose reason is at or above NUX_MACHINE_DECLINED_WRONG, or else the
// last tried. `nux_machine_declined_reason` gives the same reason as a
// number. A start whose step
// changed nothing did not happen: the session is as it was, with no rows,
// and the call returns NUX_MACHINE_DECLINED with the reason `unstarted`.
uint32_t nux_machine_start(NuxMachineSession *session, NuxMachineStr event, int64_t now,
                           NuxMachineStr *out_declined);

// Resumes an open standalone checkpoint previously installed via
// `nux_machine_restore` without requiring the original start event or its
// arguments, emitting NUX_MACHINE_ROW_PRESENT and scene writes for the restored
// pages and settling any abandoned in-flight client calls as interrupted.
// Writes `*out_resumed = true` when a checkpoint was resumed, or `false` when
// no open standalone checkpoint is pending (or on a cloud session / live copy);
// `out_resumed` may be NULL.
uint32_t nux_machine_resume(NuxMachineSession *session, int64_t now, bool *out_resumed);

// `nux_machine_start` with the event's values, `value_count` of them, each
// by its name (an enum's value by its name, as a slot is read out); `values`
// may be NULL when `value_count` is 0, and `nux_machine_start` is this call
// with none. The root's `on` line for the event decides what each is: its
// action takes the event's first values, in the order the event declares
// them, as many as it has parameters, each as its parameter's type. A value
// the event does not declare, one named twice, or one that does not fit its
// parameter's type (or whose kind is not a NUX_MACHINE_VALUE_*) is not
// delivered, and the others are. An optional value not given is none; an
// action that misses a value it needs does not start, and the call returns
// NUX_MACHINE_DECLINED with the reason `fields`. If `out_dropped` is not
// NULL it is set to what was not delivered, a line for each, its name and
// why, for the host to log; empty when everything was delivered. It is held
// by the session until the next call that delivers something. A name or a
// text that cannot be read returns its status and changes nothing.
uint32_t nux_machine_start_with(NuxMachineSession *session, NuxMachineStr event,
                                const NuxMachineNamedValue *values, size_t value_count,
                                int64_t now, NuxMachineStr *out_declined,
                                NuxMachineStr *out_dropped);

// Why the last start was declined. Reasons below NUX_MACHINE_DECLINED_WRONG
// mean the start did not happen and nothing is wrong: a host stays quiet.
// Reasons at or above it mean the author's file, the host's call or the
// counts are wrong: a host reports a fault. A reason this header does not
// name yet falls in its group by the same test.
enum {
  NUX_MACHINE_DECLINED_NOT_ITS_TRIGGER = 1,
  NUX_MACHINE_DECLINED_OTHER_SIDE = 2,
  NUX_MACHINE_DECLINED_IF = 3,
  NUX_MACHINE_DECLINED_ONCE = 4,
  NUX_MACHINE_DECLINED_TOO_SOON = 5,
  NUX_MACHINE_DECLINED_OPEN = 6,
  NUX_MACHINE_DECLINED_NOT_HERE = 7,
  NUX_MACHINE_DECLINED_NOT_CLEAR = 8,
  NUX_MACHINE_DECLINED_REST = 9,
  NUX_MACHINE_DECLINED_UNSTARTED = 10,

  NUX_MACHINE_DECLINED_WRONG = 64,
  NUX_MACHINE_DECLINED_FIELDS = 64,
  NUX_MACHINE_DECLINED_IF_TRIPS = 65,
  NUX_MACHINE_DECLINED_COUNTS = 66,
  NUX_MACHINE_DECLINED_UNMADE = 67,
  NUX_MACHINE_DECLINED_KNOWN = 68,
  NUX_MACHINE_DECLINED_FULL = 69,
};

// The reason the session's last start was declined, as one of the values
// above. Valid after nux_machine_start or nux_machine_start_with returned
// NUX_MACHINE_DECLINED, until the next call that delivers something to the
// session; otherwise it returns NUX_MACHINE_NO_RECORD and writes 0.
uint32_t nux_machine_declined_reason(const NuxMachineSession *session, uint32_t *out_reason);

// The person closed the presented instance `instance` with a system gesture.
uint32_t nux_machine_closed(NuxMachineSession *session, uint64_t instance, int64_t now);

// The host cannot go on with the open record, for the reason `code`
// (NUX_MACHINE_HOST_FAULT_*). The session ends as it does for a write it
// cannot carry: the rows are a NUX_MACHINE_ROW_DISMISS with no reason and a
// NUX_MACHINE_ROW_END whose fault is the code's name
// (`first_frame.deadline`), nothing is shown, and every later call that
// delivers something returns NUX_MACHINE_ENDED. The call returns
// NUX_MACHINE_OK. With no record open (before the first start, or once the
// record has ended) it returns NUX_MACHINE_NO_RECORD and changes nothing.
// NUX_MACHINE_HOST_FAULT_DOES_NOT_FIT when `code` is not in the list;
// nothing changes. Nothing is promised here about what the fault makes of
// the record, of `once` or of the counts: UNIV-7120 decides that. A host
// that needs to start again makes a new session.
uint32_t nux_machine_host_fault(NuxMachineSession *session, uint32_t code);

// The reply to the send `call` into a mutation. When `failure` is NULL it
// is a value: `fields` holds the fields of the declaration's answer type,
// in its order, `field_count` of them, each as a slot is read out (an
// enum's by its value's name, an optional's that holds nothing as
// NUX_MACHINE_VALUE_NONE); `fields` may be NULL when `field_count` is 0. Otherwise it is that failure, and `fields` is not read. A send no
// longer out (a newer send let it go, `none` was assigned, the record
// ended) is NUX_MACHINE_UNKNOWN_CALL.
uint32_t nux_machine_reply(NuxMachineSession *session, NuxMachineCallId call,
                           const NuxMachineValue *fields, size_t field_count,
                           const NuxMachineFailure *failure, int64_t now);

// Replies to an outgoing send or source read `call` with a UTF-8 JSON object
// (for shape answers) or JSON value (for non-shape answers), validated strictly
// against the call's declared answer type. Supports lists, optionals, and
// nested shapes (such as `HealthAccessResult` and `MediaPickResult`) that flat
// `NuxMachineValue` arrays cannot encode. Returns NUX_MACHINE_REPLY_DOES_NOT_FIT
// without consuming the call when `json` is malformed, exceeds value size/depth
// limits, or does not match the answer type of a send or unstated read. For a
// source read that states its own answer type, a well-formed, in-bounds JSON
// value that fails type checking settles the read with a `shape` failure and
// returns NUX_MACHINE_OK (matching `nux_machine_reply`).
uint32_t nux_machine_reply_json(NuxMachineSession *session, NuxMachineCallId call,
                                NuxMachineStr json, int64_t now);

// The moment the record asked for (its last `wake at`) has come. `now` is
// that moment. The session works out each `next HH:MM` again for it first.
uint32_t nux_machine_wake(NuxMachineSession *session, int64_t now);

// The person is in the app (`here` true) or has left it (`here` false), at
// `now`. A session starts with her here. A launch's first call says since
// when, and is owed to the server; after it, saying the same again does
// nothing and returns NUX_MACHINE_OK. Leaving tells an open record she is
// away. Coming back first catches up: each wake the record asked for at or
// before `now` is delivered at its own moment, in time order, with her
// still away, at most 1000 of them (what is still due then is judged as
// she comes back); then the record is told she is here. The rows are every
// step's, in order. With no record open the session keeps the value, and
// the next start knows it.
uint32_t nux_machine_presence(NuxMachineSession *session, bool here, int64_t now);

// Whether nothing else is in the way on the device, at `now` (THE WORLD):
// false while another Experience's page is showing. A session starts with
// it true. As for presence, after a launch's first call saying the same
// again does nothing and returns NUX_MACHINE_OK. An open record is told, with each `next HH:MM` worked out again for
// `now`; the rows are its step's. With no record open the session keeps
// the value, and the next start knows it.
uint32_t nux_machine_clear(NuxMachineSession *session, bool clear, int64_t now);

// Whether the device has a connection, at `now` (THE WORLD). Say it before
// the first start, and again whenever it changes. Saying the same again
// does nothing and returns NUX_MACHINE_OK. An open record of a plan with a
// `device` resource is told, with each `next HH:MM` worked out again for
// `now`; the rows are its step's. With no record open the session keeps
// the value, and the next start knows it.
uint32_t nux_machine_online(NuxMachineSession *session, bool online, int64_t now);

// How many `resource` rows the session's plan declares. Read from the plan,
// so the same for the session's whole life.
uint32_t nux_machine_resource_count(const NuxMachineSession *session, size_t *out_count);

// Metadata for the plan's `resource` row at `index`: its name (borrowed as
// rule 3 says), its top-level value kind (NUX_MACHINE_VALUE_*; enum-keyed maps
// report NUX_MACHINE_VALUE_SHAPE; optionals unwrap to their inner value kind
// with `*out_optional = true`), where it is supplied (NUX_MACHINE_PLACE_*),
// and whether the host may supply it via `nux_machine_set_resource` /
// `nux_machine_set_resource_json` (false for runtime-owned `"device"`,
// `next HH:MM`, and server-owned resources).
// NUX_MACHINE_OUT_OF_RANGE when `index` is not below the count.
uint32_t nux_machine_resource_info(const NuxMachineSession *session, size_t index,
                                   NuxMachineStr *out_name, uint32_t *out_value_kind,
                                   bool *out_optional, uint32_t *out_place,
                                   bool *out_host_settable);

// Sets a host-supplied `resource client` named `name` to a scalar
// `NuxMachineValue` (`BOOLEAN`, `NUMBER`, `TEXT`, `ENUM`, or `NONE` for
// optionals) at `now`, pre-start or reactively while a record is open.
// Runtime-owned `"device"` (owned by `nux_machine_online` and
// `nux_machine_environment`) and `next HH:MM` (owned by `nux_machine_clock`),
// non-client / non-host-set resources, and type mismatches
// return NUX_MACHINE_RESOURCE_DOES_NOT_FIT; unknown names return
// NUX_MACHINE_UNKNOWN_RESOURCE.
uint32_t nux_machine_set_resource(NuxMachineSession *session, NuxMachineStr name,
                                  NuxMachineValue value, int64_t now);

// Sets a host-supplied `resource client` named `name` from UTF-8 JSON `json`
// at `now` (supporting every Primer type: booleans, numbers, strings, enums,
// null for optionals, integer milliseconds for durations, integer milliseconds
// or ISO-8601 UTC text for moments, arrays for lists, and objects for shapes
// and enum-keyed maps). Same validation and reactive semantics as
// `nux_machine_set_resource`.
uint32_t nux_machine_set_resource_json(NuxMachineSession *session, NuxMachineStr name,
                                       NuxMachineStr json, int64_t now);

// The person's clock, as the host reads it. `next_time_of_day` answers the
// first moment after `after` (milliseconds since the Unix epoch, not
// `after` itself) at which her clock, in her time zone, shows `hour`
// (0 to 23) and `minute` (0 to 59): it writes that moment to `*out_at` and
// returns true, or returns false when it cannot say, and the resource stays
// as it was. An answer that is not after `after` is not taken. It is
// called with `context`, on the thread of the call into the session that
// asks, only during such a call, and must not call into the session.
typedef struct NuxMachineClock {
  uint32_t struct_size;
  void *context;
  bool (*next_time_of_day)(void *context, int64_t after, uint32_t hour, uint32_t minute,
                           int64_t *out_at);
} NuxMachineClock;

// The person's clock is now `clock`, at `now` (THE WORLD): hand one in
// before the first start, and again when her time zone changes. Set
// `struct_size` to sizeof(NuxMachineClock). `clock` is read during the
// call; the session holds its function and `context`, which must stay
// valid until the session is freed or another clock is handed in. An open
// record is given each `next HH:MM` worked out again on the new clock at
// `now`, if any changed; the rows are its step's. With no record open the
// session keeps the clock, and the next start reads it.
// NUX_MACHINE_CLOCK_DOES_NOT_FIT, changing nothing, for a smaller
// `struct_size` or a NULL `next_time_of_day`.
uint32_t nux_machine_clock(NuxMachineSession *session, const NuxMachineClock *clock, int64_t now);

// The client's environment is now `environment`, at `now`. Call it once
// before the first start, and again whenever a field changes. While a record
// is open it is delivered to the record, as a close or a wake is: the rows
// are its step's, and what the step writes is held for the presentations'
// drivers (THE DRIVER PATH, step 8). Only what reads a field that changed is
// written: a change of `dark` writes each color that follows the scheme,
// once, and a change of `platform_controls` writes each part of each
// island's engine copy that it hides, once, and nothing for an input of a
// presentation beneath the top of its page, and the same environment again
// writes nothing. With no record open
// (before the first start, or once a record has ended) the session keeps it
// and leaves no rows, and the next start's first frame is drawn in it. The
// session keeps the last environment it was told across every record it
// starts, a record's fault included. NUX_MACHINE_NULL_ARGUMENT when
// `environment` is NULL, and NUX_MACHINE_ENVIRONMENT_DOES_NOT_FIT when it
// cannot be read; neither changes anything.
uint32_t nux_machine_environment(NuxMachineSession *session,
                                 const NuxMachineEnvironment *environment, int64_t now);

// The presented instance `instance` is now shown in `place`, at `now`. Call
// it for each native page's bottom entry before its player's first step,
// and again whenever its insets or the size available to it change (THE
// DRIVER PATH, step 3). It is the place of every row drawn inside the
// page too, insets and size, delivered to each in the same call and sized
// in the same round as its bottom entry; a row leaving the page is sized
// with it. It is delivered to the record, as a close is: the rows are its
// step's, and what the step writes is held for the presentations' drivers.
// Only what reads a field that changed, under that instance, is written:
// a place told to one presentation writes nothing on another, and the same
// place again writes nothing. A presentation that is not told one has no
// insets and no size. The place leaves with its presentation. Whether the
// presentation is the top of its native page is the session's, not the
// host's: it is told with every place, and again in the round that
// changes it (ISLANDS).
// NUX_MACHINE_NO_RECORD before the first start, and
// NUX_MACHINE_UNKNOWN_INSTANCE when the record does not present `instance`
// (closed, or the record has ended), as `nux_machine_closed` answers.
// NUX_MACHINE_NULL_ARGUMENT when `place` is NULL,
// NUX_MACHINE_PLACE_DOES_NOT_FIT when it cannot be read, and
// NUX_MACHINE_IN_A_PAGE for a row drawn inside the page beneath it. None of
// these changes anything.
uint32_t nux_machine_place(NuxMachineSession *session, uint64_t instance,
                           const NuxMachinePlace *place, int64_t now);

// What the device kept on disk, as bytes, borrowed until the next call
// (THE DEVICE AND THE SERVER): what it has still to say and has said
// unanswered, its counts and task marks, what it knows, what it last heard
// from the server and last did, and any pending server-placed mutation call
// arrivals not yet settled. Its copy is not among it.
// NUX_MACHINE_DISK_REFUSED when the device holds something it cannot
// write; nothing changes.
uint32_t nux_machine_disk(NuxMachineSession *session, const uint8_t **out_bytes, size_t *out_len);

// After a kill, the bytes the device kept (`nux_machine_disk`), `len` of
// them at `bytes`, taken into a session just opened. NUX_MACHINE_NOT_NEW
// when the session holds a copy, has started a Journey, has said anything,
// or has anything to say but this launch's own words (presence, clear, the
// next times): restore first. NUX_MACHINE_DISK_REFUSED for bytes that are
// not what a device of this plan keeps. Neither changes anything. `bytes`
// may be NULL when `len` is 0, which is refused as bytes that hold
// nothing. What the last launch's host said (presence, clear, the
// connection, the next times) is not taken: what this launch's host has
// said, and the words it owes for it, are kept, and the rest waits for it,
// so she has been here since `nux_machine_presence` says so. The rows are
// not touched.
uint32_t nux_machine_restore(NuxMachineSession *session, const uint8_t *bytes, size_t len);

// The device has reached the server: it owes first whether its app is
// open, ahead of everything it has still to say. An open app's word also
// says whether she is here and whether anything is in the way, as the host
// last said them (`nux_machine_presence`, `nux_machine_clear`), both true
// until it says otherwise. Call it before `nux_machine_say` each time. The
// rows are not touched.
uint32_t nux_machine_reached(NuxMachineSession *session);

// The device says everything it has still to say, in order: each item takes
// the next number, and is kept as a report until the server's answer passes
// that number (`nux_machine_taken`). The rows are not touched.
uint32_t nux_machine_say(NuxMachineSession *session);

// How many reports the device has said that the server's answer has not yet
// passed.
uint32_t nux_machine_report_count(const NuxMachineSession *session, size_t *out_count);

// Standalone `Said` item kinds returned by `nux_machine_report_said`
// (matching `nux_conversation::bytes::encode_said` variant tags).
enum {
  NUX_MACHINE_SAID_WORD = 1,
  NUX_MACHINE_SAID_TOLD = 2,
  NUX_MACHINE_SAID_START = 3,
  NUX_MACHINE_SAID_OPENED = 4,
  NUX_MACHINE_SAID_SAVED = 5,
  NUX_MACHINE_SAID_NOTE = 6,
  NUX_MACHINE_SAID_SEND = 7,
  NUX_MACHINE_SAID_ENDING = 8,
};

// Report `index` of those, oldest first: its number, and its bytes to post,
// borrowed until the next call. NUX_MACHINE_OUT_OF_RANGE when `index` is not
// below the count; NUX_MACHINE_BYTES_REFUSED when it cannot be written.
uint32_t nux_machine_report(NuxMachineSession *session, size_t index, uint64_t *out_number,
                            const uint8_t **out_bytes, size_t *out_len);

// Report `index` of those, oldest first, as a standalone `Said` payload
// (`encode_said`, kind 1) for `apps/nuxie-device` `POST /v1/sync`: its report
// number, its `NUX_MACHINE_SAID_*` kind, and its bytes borrowed until the next
// call. NUX_MACHINE_OUT_OF_RANGE when `index` is not below the count;
// NUX_MACHINE_BYTES_REFUSED when it cannot be written.
uint32_t nux_machine_report_said(NuxMachineSession *session, size_t index, uint64_t *out_number,
                                 uint32_t *out_kind, const uint8_t **out_bytes, size_t *out_len);

// The live copy this session currently holds, for `POST /v1/sync`'s `have`
// list: `*out_has_copy` is false when no live copy is held, and otherwise
// `*out_record`, `*out_generation`, `*out_has_entry`, and `*out_entry` hold
// its identity.
uint32_t nux_machine_held_copy(const NuxMachineSession *session, bool *out_has_copy,
                               uint64_t *out_record, uint32_t *out_generation,
                               bool *out_has_entry, uint32_t *out_entry);

// The server's answer to the reports posted, `len` bytes at `bytes`: the
// last number it has taken from this device. Every report at or below it is
// forgotten. An ending among them was heard: the device lets that copy go,
// and nothing is presented of it. NUX_MACHINE_BYTES_REFUSED for bytes that
// are not that answer, changing nothing.
uint32_t nux_machine_taken(NuxMachineSession *session, const uint8_t *bytes, size_t len);

// Numeric equivalent of `nux_machine_taken` for `apps/nuxie-device`
// `POST /v1/sync`: forgets every report at or below `taken_number` and lets go
// of any `Said::Ending` copy among them.
uint32_t nux_machine_taken_number(NuxMachineSession *session, uint64_t taken_number);

// THE TRACKS A PHONE QUEUES
//
// A `track` she caused on her phone, told by her copy with no task behind
// it, is an event of hers that the app queues in its own event queue, as it
// queues any event it tracks. The session lists them; it neither queues nor
// forgets one for the host. Listed: each `nuxie/person` `track` in what the
// device has still to say or has said and the server has not yet taken, in
// the order the device made them. Never listed: a `goal`, an `exposed`, any
// other send, a track under a name Nuxie keeps for its own events (one that
// starts with `$`), and a track a task's firing made, which the server makes
// once by the task's name. The report still carries every track, listed or
// not; the list adds nothing to what the device says.
//
// What the host does with it:
//   1. After every call that delivers something, write `nux_machine_disk`'s
//      bytes first, then read the list and queue each track. A track is
//      queued only once the disk that holds it is written, so a kill after
//      the write loses nothing, and a kill before it loses the track from
//      the report and the queue alike.
//   2. After `nux_machine_restore`, read the list again and queue each.
//   3. The same track is listed on every read until the server takes its
//      report, and again after every restore: a repeat is the queue's to
//      drop by the event's id. Read the list as often as you like.
//
// The event's id: the host builds it, the same every time the same track is
// listed, from the parts each track carries (its send's record, generation
// and counter, and `at`, the moment of the step that told it, in
// milliseconds since the epoch on the device's clock), with the event's
// name, its properties' JSON text as listed, the Experience and the host's
// own install id. Two tracks one step tells differ by their counters. `at`
// is among the parts because the send's id alone is not enough: a new copy
// of the record at the same generation (after a kill, or a copy let go) can
// reuse a counter on another path, and the step that does is a later one,
// with a later moment. The one collision left is the device clock set back
// to the same millisecond, with the same name, properties and counter. The
// item's report number is not a part: a track has none until it is said.
//
// The moment is given in milliseconds only, the form the app's event queue
// takes a moment in; a host that wants it as text writes it.

// How many tracks the device lists. Reading changes nothing.
uint32_t nux_machine_track_count(const NuxMachineSession *session, size_t *out_count);

// Track `index` of those, oldest first: its send's record, generation and
// counter; `at`, the moment of the step that told it, in milliseconds since
// the epoch on the device's clock; the event's name; and its properties as
// the text of a JSON object, `{}` when it has none (a moment among them as
// UTC text to the millisecond, `2100-01-01T00:00:00.000Z`, or its
// milliseconds when its year is before 0000 or after 9999). The name and the
// properties are borrowed until the next call. NUX_MACHINE_OUT_OF_RANGE when
// `index` is not below the count. Reading changes nothing in the session.
uint32_t nux_machine_track(NuxMachineSession *session, size_t index, uint64_t *out_record,
                           uint32_t *out_generation, uint64_t *out_counter, int64_t *out_at,
                           NuxMachineStr *out_name, NuxMachineStr *out_props);

// What the device asks the server before it runs anything: whether the copy
// it holds, or none, is current. `*out_asks` is false, and the bytes empty,
// while a start it made is still unsaid: that copy was made here, and the
// server decides once it hears the start. Otherwise post the bytes,
// borrowed until the next call, and hand the answer to
// `nux_machine_answer`.
uint32_t nux_machine_ask_if_current(NuxMachineSession *session, bool *out_asks,
                                    const uint8_t **out_bytes, size_t *out_len);

// The server's answer to `nux_machine_ask_if_current`, `len` bytes at
// `bytes`, whether the ask's own reply or the answer her profile carried
// for that ask (step 2 of the order above). The device keeps the latest record she has, so a start it makes
// names the record after it, and the answer's held answers, in place of
// those it held, so each start it makes from here begins with them (a read
// they answer is not asked); these last until the process ends, and are
// not on disk. Then a copy that is not current is let go:
// nothing runs on it, nothing is said from it but what it had already
// made, and nothing is presented. Hand it in before saying she is here
// (`nux_machine_presence`). NUX_MACHINE_BYTES_REFUSED for bytes that are
// not that answer, changing nothing.
uint32_t nux_machine_answer(NuxMachineSession *session, const uint8_t *bytes, size_t len);

// How many sends into a mutation this device made that are placed at the
// server (NUX_MACHINE_PLACE_SERVER) and are still pending — either out on
// the live copy or restored from disk after a kill: the calls the device
// posts or asks about by their names. Order rule: never post
// `nux_machine_call_ask`'s bytes for a call before its arrival
// (`nux_machine_call_arrival`) has been taken by the server, because the
// server writes a name it has never seen as refused (`Outcomes::asked` in
// `nux-server-host`) and answers offline permanently.
uint32_t nux_machine_call_ask_count(const NuxMachineSession *session, size_t *out_count);

// Send `index` of those, oldest first: its id, and the bytes that ask about
// it, borrowed until the next call. NUX_MACHINE_OUT_OF_RANGE when `index`
// is not below the count. Keep the order rule above: post these bytes only
// after the server has taken that call's arrival.
uint32_t nux_machine_call_ask(NuxMachineSession *session, size_t index, NuxMachineCallId *out_call,
                              const uint8_t **out_bytes, size_t *out_len);

// The arrival bytes for a NUX_MACHINE_PLACE_SERVER send into a mutation that
// this device made and still has pending — either out on the live copy or
// restored from disk after a kill — by `call`: the call's id, the Experience
// plan's extern and its arguments, borrowed until the next call.
// Post these bytes to the server and hand the server's answer (the existing
// `Asked` form) to `nux_machine_asked`; on NUX_MACHINE_ASKED_OFFLINE reply
// with `nux_machine_reply` and NUX_MACHINE_FAILURE_OFFLINE. Reading changes
// nothing in the session and leaves its effect rows intact, so a host may
// call it while walking rows or again to retry a failed post or after a kill
// (the server answers a repeated arrival as already taken). Order rule: never
// post `nux_machine_call_ask`'s bytes for `call` before the server has taken
// this arrival, because the server writes any name it has never seen as
// refused (`Outcomes::asked` in `nux-server-host`) and refuses any later
// arrival. Existing hosts that answer a server call at once with
// `nux_machine_reply` keep working unchanged. NUX_MACHINE_NO_RECORD with no
// copy and no persisted call arrivals, NUX_MACHINE_UNKNOWN_CALL when no such
// unanswered server send is pending, and NUX_MACHINE_BYTES_REFUSED if the
// arrival does not encode.
uint32_t nux_machine_call_arrival(NuxMachineSession *session, NuxMachineCallId call,
                                  const uint8_t **out_bytes, size_t *out_len);

// The extern name and JSON arguments object (matching `apps/nuxie-device`
// `POST /v1/call`) for a pending NUX_MACHINE_PLACE_SERVER send into a mutation
// by `call`, both borrowed as UTF-8 strings until the next call.
uint32_t nux_machine_call_arrival_json(NuxMachineSession *session, NuxMachineCallId call,
                                       NuxMachineStr *out_send, NuxMachineStr *out_arguments);

// What the server answered about a send by its name.
//   REPLIED  It settled: its kept reply was delivered, and the rows are its
//            step's.
//   WAITS    It is still out: nothing was delivered.
//   OFFLINE  It never arrived, or the device asked before it did: nothing
//            was delivered. The host replies to it as to a call made with
//            no connection (`nux_machine_reply` with
//            NUX_MACHINE_FAILURE_OFFLINE).
enum {
  NUX_MACHINE_ASKED_REPLIED = 0,
  NUX_MACHINE_ASKED_WAITS = 1,
  NUX_MACHINE_ASKED_OFFLINE = 2,
};

// The server's answer about the send `call`, `len` bytes at `bytes`, at
// `now`, and what the session made of it at `*out_answered`
// (NUX_MACHINE_ASKED_*): works for the response to `nux_machine_call_arrival`
// and to `nux_machine_call_ask`, both while the copy is alive and for a
// persisted call restored from disk after a kill. For a restored call with no
// matching copy, REPLIED forgets it from disk, WAITS keeps it on disk, and
// OFFLINE leaves it until the host calls `nux_machine_reply` with
// NUX_MACHINE_FAILURE_OFFLINE (which forgets it from disk). On
// NUX_MACHINE_ASKED_OFFLINE, nothing was delivered and the host replies to
// `call` with the offline failure (NUX_MACHINE_FAILURE_OFFLINE) through
// `nux_machine_reply`.
// NUX_MACHINE_NO_RECORD with no copy and no persisted call arrivals,
// NUX_MACHINE_UNKNOWN_CALL when no such send is pending, and
// NUX_MACHINE_BYTES_REFUSED for bytes that are not that answer.
uint32_t nux_machine_asked(NuxMachineSession *session, NuxMachineCallId call, const uint8_t *bytes,
                           size_t len, int64_t now, uint32_t *out_answered);

// The copy the server gives a device that takes one, or none, `len` bytes
// at `bytes`, at `now`. It is taken only when the device holds no copy,
// did not end that one, and it is not too late to open it; then a new
// Journey begins on it, and the rows are its step's. A copy nothing ran on
// as it arrived is let go and nothing is said of it. Otherwise the call
// returns NUX_MACHINE_OK, with no rows, and changes nothing.
// NUX_MACHINE_BYTES_REFUSED for bytes that are not a copy of this plan's
// record.
uint32_t nux_machine_copy(NuxMachineSession *session, const uint8_t *bytes, size_t len, int64_t now);

// How many rows the last call left.
uint32_t nux_machine_effect_count(const NuxMachineSession *session, size_t *out_count);

// The kind of row `index`, one of NUX_MACHINE_ROW_*.
uint32_t nux_machine_effect_kind(const NuxMachineSession *session, size_t index, uint32_t *out_kind);

// A NUX_MACHINE_ROW_PRESENT row: this route was presented as this instance.
uint32_t nux_machine_effect_present(const NuxMachineSession *session, size_t index,
                                    NuxMachineStr *out_route, uint64_t *out_instance,
                                    uint32_t *out_presentation);

// A NUX_MACHINE_ROW_POP row: this presented instance was removed.
uint32_t nux_machine_effect_pop(const NuxMachineSession *session, size_t index, uint64_t *out_instance);

// A NUX_MACHINE_ROW_DISMISS row: whatever was presented was closed, with a
// reason or none.
uint32_t nux_machine_effect_dismiss(const NuxMachineSession *session, size_t index,
                                    bool *out_has_reason, NuxMachineStr *out_reason);

// A NUX_MACHINE_ROW_CALL row: perform the extern named `extern_name` under
// this id, where it runs (NUX_MACHINE_PLACE_*), with its arguments
// (`nux_machine_effect_call_argument`); an awaited call waits for its
// reply (`nux_machine_reply`).
uint32_t nux_machine_effect_call(const NuxMachineSession *session, size_t index,
                                 NuxMachineCallId *out_id, NuxMachineStr *out_extern_name,
                                 bool *out_awaited, uint32_t *out_place);

// The library specifier that declared the NUX_MACHINE_ROW_CALL row `index`
// (such as `"nux/store"`, `"nux/app"`, or `"acme/account"`), or `{ NULL, 0 }`
// for a local Experience declaration. Borrowed until the next call on
// `session`. NUX_MACHINE_WRONG_KIND for a row of another kind, and
// NUX_MACHINE_OUT_OF_RANGE when `index` is not below the count.
uint32_t nux_machine_row_call_library(const NuxMachineSession *session, size_t index,
                                      NuxMachineStr *out_library);

// How many nodes the arguments of the NUX_MACHINE_ROW_CALL row `index` have
// (NuxMachineArgument): one for each parameter, and one for each value
// inside a shape, a map or a list. NUX_MACHINE_WRONG_KIND for a row of
// another kind.
uint32_t nux_machine_effect_call_argument_count(const NuxMachineSession *session, size_t index,
                                                size_t *out_count);

// Node `node` of the arguments of the NUX_MACHINE_ROW_CALL row `index`, in
// pre-order (NuxMachineArgument). NUX_MACHINE_WRONG_KIND for a row of
// another kind, and NUX_MACHINE_OUT_OF_RANGE when `node` is not below the
// count.
uint32_t nux_machine_effect_call_argument(const NuxMachineSession *session, size_t index,
                                          size_t node, NuxMachineArgument *out_argument);

// How many nodes the values of the NUX_MACHINE_ROW_SAVE row `index` have
// (NuxMachineArgument): one for each slot it saves, and one for each value
// inside a shape, a map or a list. NUX_MACHINE_WRONG_KIND for a row of
// another kind.
uint32_t nux_machine_effect_save_value_count(const NuxMachineSession *session, size_t index,
                                             size_t *out_count);

// Node `node` of the values of the NUX_MACHINE_ROW_SAVE row `index`, in
// pre-order, as a call's arguments are read (NuxMachineArgument): each slot
// saved, in slot order, named by the slot's name, each read as its slot's
// type (an enum by its value's name). NUX_MACHINE_WRONG_KIND
// for a row of another kind, and NUX_MACHINE_OUT_OF_RANGE when `node` is not
// below the count.
uint32_t nux_machine_effect_save_value(const NuxMachineSession *session, size_t index, size_t node,
                                       NuxMachineArgument *out_value);

// Route name of an NUX_MACHINE_ROW_OPEN_WEB_SURFACE row `index`, borrowed as
// rule 3 says. NUX_MACHINE_WRONG_KIND for a row of another kind.
uint32_t nux_machine_effect_open_web_surface_route(const NuxMachineSession *session, size_t index,
                                                   NuxMachineStr *out_route);

// Raw query string (without leading `?`, empty when constructed by `path(...)`)
// of an NUX_MACHINE_ROW_OPEN_WEB_SURFACE row `index`.
uint32_t nux_machine_effect_open_web_surface_query(const NuxMachineSession *session, size_t index,
                                                   NuxMachineStr *out_query);

// Number of named path parameters carried by NUX_MACHINE_ROW_OPEN_WEB_SURFACE
// row `index`. NUX_MACHINE_WRONG_KIND for a row of another kind.
uint32_t nux_machine_effect_open_web_surface_param_count(const NuxMachineSession *session,
                                                         size_t index, size_t *out_count);

// Named path parameter `param_index` of NUX_MACHINE_ROW_OPEN_WEB_SURFACE row
// `index`. NUX_MACHINE_OUT_OF_RANGE when `param_index` is not below the count.
uint32_t nux_machine_effect_open_web_surface_param(const NuxMachineSession *session, size_t index,
                                                   size_t param_index, NuxMachineStr *out_name,
                                                   NuxMachineStr *out_value);

// Number of pre-order nodes in the persisted state payload of
// NUX_MACHINE_ROW_OPEN_WEB_SURFACE row `index` (same encoding as
// NUX_MACHINE_ROW_SAVE). NUX_MACHINE_WRONG_KIND for a row of another kind.
uint32_t nux_machine_effect_open_web_surface_state_count(const NuxMachineSession *session,
                                                         size_t index, size_t *out_count);

// Node `node` of the persisted state payload of
// NUX_MACHINE_ROW_OPEN_WEB_SURFACE row `index`.
uint32_t nux_machine_effect_open_web_surface_state_value(const NuxMachineSession *session,
                                                         size_t index, size_t node,
                                                         NuxMachineArgument *out_value);

// Resumes an open native session from a completed hosted `surface="web"`
// session onto default-surface route `route` with positional text `params`,
// optional UTF-8 JSON object `state_json` mapping `persist` slot names to
// values, and stack mode `mode` (NUX_MACHINE_WEB_RETURN_*).
uint32_t nux_machine_web_surface_resume(NuxMachineSession *session, NuxMachineStr route,
                                        const NuxMachineStr *params, size_t param_count,
                                        NuxMachineStr state_json, uint32_t mode, int64_t now);

// Cancels a pending hosted `surface="web"` handoff, rolling back slots changed
// by the transition step and leaving the held native route mounted.
uint32_t nux_machine_web_surface_cancel(NuxMachineSession *session, int64_t now);

// Preset name of an NUX_MACHINE_ROW_HAPTIC row `index`, borrowed as UTF-8.
// NUX_MACHINE_WRONG_KIND for a row of another kind.
uint32_t nux_machine_effect_haptic_preset(const NuxMachineSession *session, size_t index,
                                          NuxMachineStr *out_preset);

// Clamped actuation intensity (0.0..=1.0) of an NUX_MACHINE_ROW_HAPTIC row
// `index`. NUX_MACHINE_WRONG_KIND for a row of another kind.
uint32_t nux_machine_effect_haptic_intensity(const NuxMachineSession *session, size_t index,
                                             float *out_intensity);

// A NUX_MACHINE_ROW_WAKE_AT row: deliver a wake at this moment, or at none.
uint32_t nux_machine_effect_wake_at(const NuxMachineSession *session, size_t index,
                                    bool *out_has_moment, int64_t *out_moment);

// A NUX_MACHINE_ROW_END row: the record has ended, for this reason
// (NUX_MACHINE_END_*), with the fault's code when the reason is a fault.
uint32_t nux_machine_effect_end(const NuxMachineSession *session, size_t index, uint32_t *out_reason,
                                bool *out_has_fault, NuxMachineStr *out_fault);

// A NUX_MACHINE_ROW_NOTE row: a line for the person's log
// (NUX_MACHINE_NOTE_*).
uint32_t nux_machine_effect_note(const NuxMachineSession *session, size_t index, uint32_t *out_kind);

// Whether a record is open: one has started, it has not ended, and no fault
// has ended the session.
uint32_t nux_machine_record_open(const NuxMachineSession *session, bool *out_open);

// Whether the open native record is currently waiting for a hosted
// `surface="web"` session to complete or cancel.
uint32_t nux_machine_is_waiting_web_surface(const NuxMachineSession *session, bool *out_waiting);

// The route presented on top and its instance, or none. None once a fault
// has ended the session.
uint32_t nux_machine_top_route(const NuxMachineSession *session, bool *out_has_route,
                               NuxMachineStr *out_route, uint64_t *out_instance);

// How many presentations are shown (WHAT IS SHOWN): 0 before the first
// start, once the record has ended, and once a fault has ended the session.
uint32_t nux_machine_presented_count(const NuxMachineSession *session, size_t *out_count);

// The presentation at `index` of what is shown, bottom first: its identity
// (its Journey and its instance), its route's name, and how the route is
// presented (NUX_MACHINE_PRESENTATION_*). A row drawn inside the page
// beneath it is counted as every presentation is; its native page is
// `nux_machine_scene_native_page`'s. NUX_MACHINE_OUT_OF_RANGE at or past
// the count.
uint32_t nux_machine_presented(const NuxMachineSession *session, size_t index, uint64_t *out_journey,
                               uint64_t *out_instance, NuxMachineStr *out_route,
                               uint32_t *out_presentation);

// How many heights the presentation at `index` of what is shown may rest
// at, as its row of the router's table writes them: 0 when the row writes
// none, and for every presentation of a plan with `routes`. Pass the index
// of a native page's bottom entry: a row drawn inside a page writes none.
// NUX_MACHINE_OUT_OF_RANGE at or past the count of what is shown.
uint32_t nux_machine_presented_detent_count(const NuxMachineSession *session, size_t index,
                                            size_t *out_count);

// The height `nth` the presentation at `index` of what is shown may rest at,
// in the order its row writes them: its kind (NUX_MACHINE_DETENT_*), and for
// NUX_MACHINE_DETENT_POINTS and NUX_MACHINE_DETENT_PERCENT its number (0 for
// the others). NUX_MACHINE_OUT_OF_RANGE at or past either count.
uint32_t nux_machine_presented_detent(const NuxMachineSession *session, size_t index, size_t nth,
                                      uint32_t *out_kind, double *out_value);

// What a swipe down on the presentation at `index` of what is shown does, as
// its row of the router's table says (pass the index of a native page's
// bottom entry: a row drawn inside a page says no swipe of its own) (NUX_MACHINE_SWIPE_*), and for
// NUX_MACHINE_SWIPE_CONTROL the control's id, borrowed from the session as
// rule 3 says (none for the others). NUX_MACHINE_SWIPE_UNSAID for every
// presentation of a plan with `routes`. NUX_MACHINE_OUT_OF_RANGE at or past
// the count of what is shown.
uint32_t nux_machine_presented_swipe(const NuxMachineSession *session, size_t index, uint32_t *out_kind,
                                     NuxMachineStr *out_control);

// A swipe a host lets a person make on a presentation.
typedef enum NuxMachineGesture {
  // Down, on a sheet.
  NUX_MACHINE_GESTURE_DOWN = 0,
  // From the edge, on a pushed page.
  NUX_MACHINE_GESTURE_BACK = 1,
} NuxMachineGesture;

// What a swipe does.
typedef enum NuxMachineSwipeDoes {
  // Nothing: the presentation stays, and nothing is delivered.
  NUX_MACHINE_SWIPE_STAYS = 0,
  // The control its row names is pressed, and pressing it does not cleanly
  // pop this pushed page or dismiss this sheet (for example, it opens a
  // confirmation dialog or stays on screen), so the host holds the native
  // gesture back.
  NUX_MACHINE_SWIPE_PRESSES = 1,
  // The presentation closes.
  NUX_MACHINE_SWIPE_CLOSES = 2,
  // The control its row names is pressed, and a pure read-only probe verified
  // that pressing it cleanly pops this pushed page to the entry beneath it or
  // cleanly dismisses this sheet segment back to the presentations beneath it
  // (or exits cleanly when this sheet is the sole root presentation), so the
  // host may run its native interactive transition and deliver the swipe on
  // completion.
  NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE = 3,
} NuxMachineSwipeDoes;

// What `gesture` on the presentation at `index` of what is shown (bottom
// first, as `nux_machine_presented` counts) would do now. `index` is a
// native page's bottom entry. For NUX_MACHINE_GESTURE_DOWN, `index` is the
// sheet dragged; the page read is the one on top of that sheet's native
// page, a row drawn inside it among them. For NUX_MACHINE_GESTURE_BACK,
// `index` is the pushed page.
//
// NUX_MACHINE_SWIPE_STAYS: the presentation takes no such swipe (down on
// what is not a sheet; back on what is not a pushed page, on the first page
// of the Experience, of a sheet or of a cover, or on a page whose native
// page is not on top), its row says `swipe=none`, or its control is showing and disabled.
// NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE: its control is showing and enabled,
// and a read-only probe verified that pressing it cleanly pops this pushed
// page to the entry beneath it (for NUX_MACHINE_GESTURE_BACK) or cleanly
// dismisses this sheet segment back to the presentations beneath it, or exits
// cleanly when this sheet is the sole root presentation (for
// NUX_MACHINE_GESTURE_DOWN).
// NUX_MACHINE_SWIPE_PRESSES: its control is showing and enabled, and does not
// satisfy the interactive clean-pop/clean-dismiss probe.
// NUX_MACHINE_SWIPE_CLOSES: every other case. In a plan with `routes`, down
// on a sheet answers NUX_MACHINE_SWIPE_CLOSES and back answers
// NUX_MACHINE_SWIPE_STAYS.
//
// Reads only: delivers nothing and leaves the rows as they are. A host asks
// before it lets a gesture begin: on STAYS and PRESSES it holds the native
// dismissal or pop back, on CLOSES and PRESSES_INTERACTIVE it lets it run.
// NUX_MACHINE_OUT_OF_RANGE at or past the count of what is shown.
uint32_t nux_machine_swipe_would(const NuxMachineSession *session, size_t index, uint32_t gesture,
                                 uint32_t *out_does);

// Delivers `gesture` on the presentation at `index` (a native page's bottom
// entry, as `nux_machine_swipe_would` takes it) at `now`, and says in
// `out_did` what happened. The answer is worked out again here: it may
// differ from what `nux_machine_swipe_would` last said, and a host acts on
// `out_did`, not on what it was told before.
//
// NUX_MACHINE_SWIPE_PRESSES / NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE: the
// control's `press` was stepped, as a tap the engine reports in a round is.
// NUX_MACHINE_SWIPE_CLOSES: the presentation was reported closed, as
// `nux_machine_closed` reports it. In both, the rows are replaced with that
// step's effects. NUX_MACHINE_SWIPE_STAYS: nothing was delivered and the rows
// are as they were.
//
// A host calls this once for a gesture: when the gesture is held back and
// would press, at the gesture; when the native dismissal or pop ran, at its
// completion. It does not also call `nux_machine_closed` for that gesture.
// Where the native dismissal ran and `out_did` is neither
// NUX_MACHINE_SWIPE_CLOSES nor NUX_MACHINE_SWIPE_PRESSES_INTERACTIVE, the
// host shows what the rows now say, as after any delivery.
// NUX_MACHINE_OUT_OF_RANGE at or past the count of what is shown.
uint32_t nux_machine_swipe(NuxMachineSession *session, size_t index, uint32_t gesture, int64_t now,
                           uint32_t *out_did);

// Whether the address of a link the person opened would be taken: the
// root hears `navigate` (it has an `on navigate` line), and the address
// matches a route's path or the routes have a `notfound` row. `address` is
// `length` bytes of UTF-8: the path, then an optional `?query`, as the host
// has it, not percent-decoded, with no scheme or domain. The answer depends
// on the plan alone, never on the record, so it is the same whatever is
// shown; what the author's code does with a taken address is not judged.
// An address longer than a text value may be is not taken, and nor is one
// whose path does not decode to text.
//
// Reads only: delivers nothing and leaves the rows as they are. A host asks
// before it claims a link for the Experience that is showing; with no
// Experience showing it answers false itself and does not ask.
// NUX_MACHINE_NOT_UTF8 when `address` is not UTF-8.
uint32_t nux_machine_navigate_would(const NuxMachineSession *session, const uint8_t *address, size_t length,
                                    bool *out_takes);

// Delivers the address of a link the person opened at `now`, as
// `nux_machine_navigate_would` describes it, and says in `out_taken`
// whether it was taken. It is taken when a record is open and
// `nux_machine_navigate_would` would say so: then the root's `on navigate`
// line hears the location the address matched, its query included, as one
// step, and the rows are replaced with that step's effects, whatever the
// author's code then does. Not taken, nothing is delivered and the rows
// are as they were. A record that has ended takes nothing.
// NUX_MACHINE_NOT_UTF8 when `address` is not UTF-8.
uint32_t nux_machine_navigate(NuxMachineSession *session, const uint8_t *address, size_t length, int64_t now,
                              bool *out_taken);

// The value of the root slot named `name` in the record: an optional as
// the value it holds, or NUX_MACHINE_VALUE_NONE. NUX_MACHINE_VALUE_NOT_CARRIED
// for a list, a shape, a map, a duration or a moment.
uint32_t nux_machine_slot(const NuxMachineSession *session, NuxMachineStr name,
                          NuxMachineValue *out_value);

// The engine's records of the plan's views: one artboard for each component
// with a view, then the page a presentation is drawn in, whose rows are made
// from the artboards of the components a route presents. Borrowed, as rule 3
// says.
uint32_t nux_machine_scene_records(const NuxMachineSession *session, const uint8_t **out_bytes,
                                   size_t *out_len);

// The artboard the native page whose bottom entry is the presentation of
// `instance` by `journey` is drawn in, by its position among the records'
// artboards (the index the engine's `nux_artboard_instance_new` takes):
// the page, the same for every presentation (THE DRIVER PATH, step 3).
// NUX_MACHINE_UNKNOWN_INSTANCE when that presentation is not shown,
// NUX_MACHINE_NO_ARTBOARD when its component has no view, and
// NUX_MACHINE_IN_A_PAGE for a row drawn inside the page beneath it.
uint32_t nux_machine_scene_artboard(const NuxMachineSession *session, uint64_t journey,
                                    uint64_t instance, size_t *out_artboard);

// The color, 0xAARRGGBB, opaque or 0, the host clears the surface the
// presentation of `instance` by `journey` is drawn on to before each draw:
// its component's canvas, CSS's `Canvas`. 0 is a clear surface, as when
// the plan gives none. A row drawn inside a page answers its own
// component's, which the page's surface does not take: clear it to the
// bottom entry's. NUX_MACHINE_UNKNOWN_INSTANCE when that presentation is
// not shown.
uint32_t nux_machine_scene_canvas(const NuxMachineSession *session, uint64_t journey,
                                  uint64_t instance, uint32_t *out_argb);

// Resolved system status bar and home/navigation bar appearance for a presented
// screen: ink polarity (true = white/light ink, false = dark ink), status bar
// visibility, and home indicator auto-hide preference.
typedef struct NuxMachineSystemBars {
    bool status_light_ink;
    bool status_visible;
    bool home_light_ink;
    bool home_auto_hide;
} NuxMachineSystemBars;

// Resolves the effective system status bar and home/navigation bar appearance
// for the presentation of `instance` by `journey`. Combines authored
// `status-bar=` / `home-bar=` attributes (static or reactive), root
// `color-scheme`, opaque backdrop WCAG contrast, device `env(dark)`, and sheet
// presentation rules. NUX_MACHINE_UNKNOWN_INSTANCE when not shown.
uint32_t nux_machine_scene_system_bars(const NuxMachineSession *session, uint64_t journey,
                                       uint64_t instance, NuxMachineSystemBars *out_bars);

// How many assets the records hold: 0 when no view shows text or a
// picture.
uint32_t nux_machine_scene_asset_count(const NuxMachineSession *session, size_t *out_count);

// The asset at `position` among the records' assets (the index the
// engine's `nux_file_asset_descriptor` takes, and the id the records that
// draw it name), and what the host fills it with: its kind
// (NUX_MACHINE_ASSET_PLATFORM_FONT, NUX_MACHINE_ASSET_PLATFORM_FONT_ITALIC,
// NUX_MACHINE_ASSET_FONT, NUX_MACHINE_ASSET_PICTURE or
// NUX_MACHINE_ASSET_VIDEO) and, for a font's face, a picture or a video, its
// path in the Experience's folder, as the views name it. A platform font's
// path is absent. The platform's upright font is first when a view shows
// upright text with no `font-family`, and its italic font next when a view
// shows italic text with none; each face of a font follows once, in the order
// the views first draw text in it, then each picture once, in the order the
// views first show it, then each video once, in the order the views first
// play it. The path is borrowed, as rule 3 says. NUX_MACHINE_OUT_OF_RANGE at
// or past the count.
uint32_t nux_machine_scene_asset(const NuxMachineSession *session, size_t position,
                                 uint32_t *out_kind, NuxMachineStr *out_path);

// The declared intrinsic pixel dimensions of the asset at `position` among
// the records' assets (the same index `nux_machine_scene_asset` takes): for a
// picture (`NUX_MACHINE_ASSET_PICTURE`) or a video (`NUX_MACHINE_ASSET_VIDEO`),
// `*out_width` and `*out_height` receive its declared pixel size (`0` when
// unset) so a native host on an empty surface can register a placeholder via
// `nux_file_register_image` or `nux_file_register_video` before bytes arrive.
// For any other asset kind (`NUX_MACHINE_ASSET_PLATFORM_FONT`,
// `NUX_MACHINE_ASSET_PLATFORM_FONT_ITALIC`, `NUX_MACHINE_ASSET_FONT`,
// `NUX_MACHINE_ASSET_SCRIPT`, `NUX_MACHINE_ASSET_SHADER`), both `*out_width`
// and `*out_height` are written as `0`. Returns NUX_MACHINE_OUT_OF_RANGE at or
// past the count, and NUX_MACHINE_NULL_ARGUMENT when `session`, `out_width`,
// or `out_height` is NULL.
uint32_t nux_machine_scene_asset_dimensions(const NuxMachineSession *session, size_t position,
                                            uint32_t *out_width, uint32_t *out_height);

// How many distinct `Input<Component>` artboards this session's plan
// references (`"nux:component:<id>"`), in topological dependency order
// (nested component inputs before the components whose `canvas` or placed
// children reference them). Writes `0` when the plan has no `Input<Component>`
// bindings. Returns NUX_MACHINE_NULL_ARGUMENT when `session` or `out_count` is
// NULL.
uint32_t nux_machine_scene_component_artboard_count(const NuxMachineSession *session,
                                                    size_t *out_count);

// Materializes the `index`-th referenced `Input<Component>` artboard in
// topological dependency order using the session's current environment
// (`dark`, `text_size`, `style_sizes`, `style_weights`, `locale`, `platform`,
// evaluated with the resolved artboard `(width, height)` for `env(width)` /
// `env(height)` bindings and with engine-drawn controls since nested component
// artboards have no platform control overlays).
//
// Writes its runtime artboard name (`"nux:component:<id>"`) to `*out_name`,
// its initial size in points to `*out_width` and `*out_height` (authored root
// point size when present, else `(fallback_width, fallback_height)` when
// finite and `> 0`, else `320 x 240`), and its initial `NXCB` command buffer
// to `*out_nxcb` and `*out_nxcb_len` (0 bytes when the component emits no
// writes). Both `*out_name` and `*out_nxcb` are borrowed from the session
// until the next call on `session` (rule 3): copy them before calling again.
//
// Hosts register each entry `0..count` on the empty `NuxFile` in order via
// `nux_file_register_empty_artboard`, apply the `NXCB` batch on an empty
// template artboard instance, and commit it via
// `nux_file_commit_artboard_instance` after registering scene assets and
// before stepping the main presentation. Returns NUX_MACHINE_OUT_OF_RANGE when
// `index` is at or past the count, NUX_MACHINE_NULL_ARGUMENT when any pointer
// is NULL, and NUX_MACHINE_NO_ARTBOARD if the component's view cannot be built
// or lowered into an `NXCB` command batch.
uint32_t nux_machine_scene_component_artboard(NuxMachineSession *session, size_t index,
                                              float fallback_width, float fallback_height,
                                              NuxMachineStr *out_name, float *out_width,
                                              float *out_height, const uint8_t **out_nxcb,
                                              size_t *out_nxcb_len);

// Sets the session's moment (milliseconds since the Unix epoch): the `now` a
// driver's later rounds step the machine at, until another call hands one
// in. Delivers nothing and leaves the rows as they are.
uint32_t nux_machine_set_now(NuxMachineSession *session, int64_t now);

// Whether the session holds scene writes for the native page whose bottom
// entry is the presentation of `instance` by `journey` that no round has
// applied yet (THE DRIVER PATH, step 8): for any row of the page, its
// bottom entry among them, and any row that has left it (a phase, or the
// removal `nux_machine_scene_row_left` released). Written by any delivery
// or phase write, a round of another page's driver included, and applied
// by the page's next round. A row waiting for its first phase write (ROWS
// INSIDE A PAGE) is not counted: what is held for it waits with it. NUX_MACHINE_ENDED once a fault has ended the
// session, NUX_MACHINE_UNKNOWN_INSTANCE when that presentation is not
// shown, and NUX_MACHINE_IN_A_PAGE for a row drawn inside the page beneath
// it.
uint32_t nux_machine_scene_holds_writes(const NuxMachineSession *session, uint64_t journey,
                                        uint64_t instance, bool *out_holds);

// Writes to `*out_driver` a driver for the native page whose bottom entry
// is the presentation of `instance` by `journey`, whose rounds apply the
// writes of every row of the page through `calls`, copied. Pass it to the
// engine's `nux_player_driver_set` for the player of that page's artboard;
// THE DRIVER PATH says what its rounds do and how long it lives.
// NUX_MACHINE_ENDED once a fault has ended the session,
// NUX_MACHINE_UNKNOWN_INSTANCE when that presentation is not shown,
// NUX_MACHINE_NO_ARTBOARD when its component has no view,
// NUX_MACHINE_IN_A_PAGE for a row drawn inside the page beneath it, and
// NUX_MACHINE_NULL_ARGUMENT when a function of `calls` is NULL.
uint32_t nux_machine_scene_driver(NuxMachineSession *session, uint64_t journey, uint64_t instance,
                                  const NuxMachineSceneWriterCalls *calls,
                                  NuxMachinePlayerDriver *out_driver);

// ROWS INSIDE A PAGE
//
// A presentation that says `fade`, `none` or `move` is drawn inside the
// native page beneath it, as a row of that page's keyed list, over the row
// beneath. The session mounts its row, writes into it and hears its
// reports through the page's one driver; the host plays its arrival and
// its leaving, and says when each is over. Its row is named to the engine
// by the list's name (`nux_machine_scene_page_list`) and its key
// (`nux_machine_scene_row_key`), as the engine's
// `nux_player_step_begin_row`, `nux_player_step_end_row`,
// `nux_player_step_begin_between`, `nux_player_step_end_between` and
// `nux_player_set_keyed_row_collapsed` take them.
//
// A row's arrival and leaving are each one half of a step, played by its
// own state machine on the phase the host writes
// (`nux_machine_scene_row_phase`): entering, then idle once it has
// arrived; exiting, then nothing more once it has left. The end of each
// half is the row's own report, which the session records
// (`nux_machine_scene_row_half`). Which step a row plays is the session's
// to choose, and `nux_machine_scene_row_step` says which, with its lengths
// for the host's own watchdog:
//   NUX_MACHINE_ROW_STEP_CUT: nothing. Its phase write holds nothing and
//     says so, and its step is the same batch with no wait. A `none` row
//     cuts, and so does a page's own bottom entry, which the platform
//     presents, and a first entry that says `move`, which has no page
//     beneath and arrives as a cover.
//   NUX_MACHINE_ROW_STEP_FADE: the plain fade, on a row step
//     (`nux_player_step_begin_row`). A `fade` row fades.
//   NUX_MACHINE_ROW_STEP_MOVE: a named step between the row and another
//     row of its page, `other`, on a step between the two
//     (`nux_player_step_begin_between`): what the two components name with
//     the same `id` flies from one to the other while the rest of the row
//     fades. A `move` row plays its step over the row that was on top of
//     the page when it arrived, and its step back to the row on top when it
//     leaves.
// A `move` row plays the plain fade instead when the environment says to
// reduce motion (NuxMachineEnvironment's `reduce_motion`), when it and the
// other row share no `id` that flies, when its page arrived with it, and
// as the top of several rows that leave at once.
// A `move` step can carry: when both rows use one `transferable`
// component with the same `id`, one living instance of it flies from one
// row to the other and keeps what it holds, its state and its typed text.
// The host says the step began (`nux_machine_scene_row_begun`), and the
// session moves the instance's state with it. With Reduce Motion on, a
// step that carries answers NUX_MACHINE_ROW_STEP_FADE with `other` and
// `name` filled: in one round, begin that step between the two rows as a
// move does, call `nux_machine_scene_row_begun`, end the step, then play
// the fade on a row step. The instance is carried, with no motion. A step
// that carries nothing answers the plain fade with `other` 0 and `name`
// { NULL, 0 }. A host that ignores `other` and `name` plays a plain fade
// and nothing is carried. A step is chosen as the
// host writes the entering or exiting phase that starts it, and holds until
// the row's next such write: the environment changing mid-step changes
// nothing in flight, and the next step reads it. Read
// `nux_machine_scene_row_step` after that write; before it, it says what
// the write would choose now.
// What a row plays follows its own route's word, before and after it is
// popped: a `none` row of a component that a `fade` or a `move` row also
// presents plays nothing. The host never reads Reduce Motion to choose: it
// tells the environment, and the session chooses.
//
// A row has no place of its own: the place told for its page's bottom
// entry (`nux_machine_place`), its insets and its size, is every row's,
// from the row's first round and in the step of every later place.
// Whether its inputs are islands is its own: only the top of a page has
// islands (ISLANDS).
//
// A row is mounted in the page's round after the host first writes its
// phase, never before. Until that write the row waits: it is not drawn,
// has no islands (`nux_machine_scene_island_count` answers 0), and owes
// the page no round (`nux_machine_scene_holds_writes` for the bottom entry
// does not count it), while its step (`nux_machine_scene_row_step`), key
// and native page already answer. Everything the session holds for it,
// its mount, its size and place, and each write the machine makes for it
// meanwhile, is kept in order; the first phase write releases it all, so
// the next round mounts the row, applies those writes after the mount and
// its phase after them. A `none` row's first write holds no phase and
// says so, and still releases its mount. A host may delay the first phase
// write for as long as it likes, for example until a step already running
// ends, and the row is not drawn until then. A row popped before its first
// phase write was never mounted: it is forgotten, with no leaving and no
// fault, and `nux_machine_scene_row_left` answers
// NUX_MACHINE_UNKNOWN_INSTANCE for it.
//
// A row popped from a page still shown stays mounted. What the session held
// for it when it was popped (a row of a list inside it, a field's value,
// its page's new size, the engine's copy of each of its inputs) is applied
// in the page's next round; after that it takes nothing more but
// its phase and its page's size, until the host says it has left
// (`nux_machine_scene_row_left`); the page's next round then removes it.
// It has no islands from the delivery that pops it, and the page's next
// round draws its inputs' text in the engine. No pointer input reaches the
// page during a step, and an edit or Return reported for a leaving row's
// field is dropped. A pop of the page's own bottom entry takes every row of the
// page, leaving ones among them, with no step. The order of a step's calls
// within a frame is the host's, as the transitions spec's "SDK flow inside
// a page" lays it out; the session holds what each call writes for the
// page's next round, so a host steps the page again before it shows a
// frame (THE DRIVER PATH, step 8). The engine's
// `nux_player_step_begin_row` and `nux_player_step_begin_between` refuse a
// key not yet mounted, and a step while another is running, so a step
// begins only after the round that mounts its row.
//
// What a host does, by step:
//   A fade forward (a present over the page): write the arriving row's
//     phase to entering, which releases its mount; step the page once
//     (it holds writes now), and that round mounts the row, sized to the
//     page, with its opacity at 0 in its first drawn frame; the same round
//     takes the islands of the row beneath and draws its inputs' text; begin a row
//     step on it (`nux_player_step_begin_row`); step until its half
//     reports NUX_MACHINE_HALF_ENTERED, or its watchdog ends it; write its
//     phase to idle, end the row step, and put the row beneath to sleep.
//   A fade back (a pop of the top row): wake the row beneath, write the
//     leaving row's phase to exiting, and begin a row step naming the row
//     beneath; step until the leaving row reports NUX_MACHINE_HALF_EXITED,
//     or its watchdog ends it; end the row step and say the row has left.
//     The page's next round removes it and gives the row beneath its
//     islands back.
//   A move forward: write the arriving row's phase to entering, which
//     releases its mount and holds its step's number; step the page until
//     `nux_machine_scene_holds_writes` is false, and that round mounts the
//     row; begin a step between the two rows
//     (`nux_player_step_begin_between`: the key of `other`, the row
//     beneath, then the arriving row's key, and the step's `name`); step
//     until the arriving row reports NUX_MACHINE_HALF_ENTERED, or its
//     watchdog ends it at the step's `length_ms` and 250 ms more; write its
//     phase to idle, end the step (`nux_player_step_end_between`), and put
//     the row beneath to sleep. Right after the begin is accepted, call
//     `nux_machine_scene_row_begun` for the arriving row.
//   A move back (a pop of the top row): wake `other`, the row beneath;
//     write the leaving row's phase to exiting; begin a step between the
//     two (the leaving row's key, then the key of `other`, and the step's
//     `name`); right after the begin is accepted, call
//     `nux_machine_scene_row_begun` for the leaving row; step until the
//     leaving row reports NUX_MACHINE_HALF_EXITED, or its watchdog ends it;
//     end the step, say the row has left, and step the page once more.
//     The page's next round removes it and gives the row beneath its
//     islands back.
//   A cut: the same calls in one batch, with no wait: its first phase
//     write, which holds no phase, releases its mount, and the page's next
//     round mounts it.
//   A begin the engine refuses (a flight whose box is empty at take-off,
//     for one): the step is shown as a cut. After an entering write, write
//     the row's phase to idle and put the row beneath to sleep; after an
//     exiting one, say the row has left. A page the refusal leaves unable
//     to step is a fault, as any other.
//   A replace inside a page: one forward step in the arriving row's
//     style, a `move` one from the replaced row, which is its `other`; the
//     replaced row has left once the step ends.
//   Several rows at once (`empty`, or `go` back to an entry deeper in the
//     page): one step in the style of the row on top, which for a `move`
//     row is the plain fade; every row that left has left once it ends.
//   Several rows arriving in one action: every row but the top one cuts.
//     Write each one's phase, which releases its mount, step the page, and
//     put it to sleep, so it is never shown; the top row's step names the
//     row that was on top before as `other`.
//   A native page that closes takes its rows with no step, a row in the
//     middle of one among them.

// The native page the presentation of `instance` by `journey` is drawn in,
// by its bottom entry's instance in `*out_instance`: the instance itself
// for a page's own bottom entry, and for a row that has left, the page it
// left. NUX_MACHINE_ENDED once a fault has ended the session, and
// NUX_MACHINE_UNKNOWN_INSTANCE when that presentation is neither shown nor
// leaving a page still shown.
uint32_t nux_machine_scene_native_page(const NuxMachineSession *session, uint64_t journey,
                                       uint64_t instance, uint64_t *out_instance);

// The key the row of the presentation of `instance` by `journey` is mounted
// by in the page's list, its bytes written to `out_key`, which holds
// `capacity`; how many it has in `*out_len`, set whenever the presentation
// is known. NUX_MACHINE_OUT_OF_RANGE, with nothing written to `out_key`,
// when `capacity` is less; NUX_MACHINE_ENDED and
// NUX_MACHINE_UNKNOWN_INSTANCE as `nux_machine_scene_native_page` answers.
uint32_t nux_machine_scene_row_key(const NuxMachineSession *session, uint64_t journey,
                                   uint64_t instance, uint8_t *out_key, size_t capacity,
                                   size_t *out_len);

// The name of the page's keyed list, borrowed as rule 3 says: the
// `list_name` the engine's `nux_player_set_keyed_row_collapsed` takes.
// NUX_MACHINE_NO_ARTBOARD when no view is drawn.
uint32_t nux_machine_scene_page_list(const NuxMachineSession *session, NuxMachineStr *out_name);

// A row's phase in a step inside its page (`nux_machine_scene_row_phase`).
enum {
  NUX_MACHINE_PHASE_IDLE = 0,
  NUX_MACHINE_PHASE_ENTERING = 1,
  NUX_MACHINE_PHASE_EXITING = 2,
};

// The half of a row's step its state machine said had ended
// (`nux_machine_scene_row_half`).
enum {
  NUX_MACHINE_HALF_ENTERED = 1,
  NUX_MACHINE_HALF_EXITED = 2,
};

// Holds `phase` (NUX_MACHINE_PHASE_*) for the row of the presentation of
// `instance` by `journey`, applied in its page's next round, and clears the
// half it last said had ended. Allowed for a row that has left. The first
// phase write for a row releases its mount and what waited with it (ROWS
// INSIDE A PAGE), all applied in that same round, the mount first.
// An entering or an exiting write chooses the step the row plays, and the
// phase holds its number (`nux_machine_scene_row_step`); an idle write
// ends it. `*out_held` says whether a phase was held: false for a row
// that cuts, whose first write still releases its mount, and for a page's
// own bottom entry, which the platform presents. NUX_MACHINE_WRONG_KIND
// for any other `phase`;
// NUX_MACHINE_ENDED and NUX_MACHINE_UNKNOWN_INSTANCE as
// `nux_machine_scene_native_page` answers. Delivers nothing and leaves the
// rows as they are.
uint32_t nux_machine_scene_row_phase(NuxMachineSession *session, uint64_t journey, uint64_t instance,
                                     uint32_t phase, bool *out_held);

// Whether the row of the presentation of `instance` by `journey` said a
// half of its step had ended since its phase was last written, and which
// (NUX_MACHINE_HALF_*, or 0 when none has). NUX_MACHINE_ENDED and
// NUX_MACHINE_UNKNOWN_INSTANCE as `nux_machine_scene_native_page` answers.
uint32_t nux_machine_scene_row_half(const NuxMachineSession *session, uint64_t journey,
                                    uint64_t instance, bool *out_done, uint32_t *out_half);

// The step a row plays inside its page (NuxMachineRowStep's `style`).
enum {
  NUX_MACHINE_ROW_STEP_CUT = 0,
  NUX_MACHINE_ROW_STEP_FADE = 1,
  NUX_MACHINE_ROW_STEP_MOVE = 2,
};

// The step a row plays (ROWS INSIDE A PAGE), by `style`
// (NUX_MACHINE_ROW_STEP_*). For NUX_MACHINE_ROW_STEP_MOVE, `other` is the
// instance of the row at the step's other end, presented by the same
// Journey: the row beneath as the row arrives, the row it returns to as it
// leaves; `name` is the step's name for the engine, borrowed as rule 3
// says; and `length_ms` is how long it lasts, in milliseconds. For
// NUX_MACHINE_ROW_STEP_FADE, `entering_ms` and `exiting_ms` are how long
// each half lasts, and with Reduce Motion on, a step that carries also
// fills `other` and `name` (ROWS INSIDE A PAGE). Every other field is 0,
// and `name` { NULL, 0 }. Set
// `struct_size` to sizeof(NuxMachineRowStep).
typedef struct NuxMachineRowStep {
  uint32_t struct_size;
  uint32_t style;
  uint64_t other;
  NuxMachineStr name;
  uint32_t length_ms;
  uint32_t entering_ms;
  uint32_t exiting_ms;
} NuxMachineRowStep;

// Writes to `*out` the step the row of the presentation of `instance` by
// `journey` plays, shown or left (ROWS INSIDE A PAGE): the one its last
// entering or exiting phase write chose, and before such a write, the one
// it would choose now. A page's own bottom entry cuts.
// NUX_MACHINE_ROW_STEP_DOES_NOT_FIT when `out`'s `struct_size` is smaller
// than this header's; NUX_MACHINE_ENDED and NUX_MACHINE_UNKNOWN_INSTANCE
// as `nux_machine_scene_native_page` answers.
uint32_t nux_machine_scene_row_step(const NuxMachineSession *session, uint64_t journey,
                                    uint64_t instance, NuxMachineRowStep *out);

// Call this after `nux_player_step_begin_between` accepted a `move` step's
// begin, naming the row whose step it is: the arriving row going forward,
// the leaving row on Back. A refused begin is shown as a cut; do not call
// this.
// The row is the presentation of `instance` by `journey`, at `now`, in
// milliseconds since the Unix epoch. For each living instance the step
// carries, the session moves its state and its fields' text to the use it
// went into; a use left empty on a row still shown starts again once the
// step lands. Calling it again for the same step, or for a step that
// carries nothing, does nothing.
// It is a call that delivers (THE EFFECT ROWS): it replaces the session's
// rows with the effects the carry produced, which are none when it carries
// nothing, so read a step's rows before calling it. The islands are held
// again when it returns (ISLANDS). A carried field's island is read through
// the use it went into from then on, while that use's presentation is the
// top of its page, and a use left empty has no island until it starts
// again. NUX_MACHINE_FAULTED, with the fault's rows, when a
// write the carry makes ends the session (WHAT A SESSION CANNOT CARRY).
// NUX_MACHINE_ENDED and NUX_MACHINE_UNKNOWN_INSTANCE as
// `nux_machine_scene_native_page` answers.
uint32_t nux_machine_scene_row_begun(NuxMachineSession *session, uint64_t journey, uint64_t instance,
                                     int64_t now);

// The host says the row of the presentation of `instance` by `journey`,
// popped from a page still shown, has left it: its page's next round
// removes its row, and the session forgets it.
// NUX_MACHINE_UNKNOWN_INSTANCE for a presentation still shown, one that
// left no page still shown, and one popped before its first phase write,
// which was never mounted and is forgotten; NUX_MACHINE_ENDED once a fault has ended the
// session. It delivers nothing and leaves the rows as they are, but for a
// row that leaves before a `move` step that carried a living instance onto
// it has ended: the instance goes back into the use it left as the page's
// next round removes the row, and the record is told so, as
// `nux_machine_scene_row_begun` tells it a carry. That step's effects
// follow the rows already there, and the islands are held again (ISLANDS).
// NUX_MACHINE_FAULTED, with the fault's rows, when that step ends the
// session.
uint32_t nux_machine_scene_row_left(NuxMachineSession *session, uint64_t journey, uint64_t instance);

// ISLANDS
//
// Every `input` of the top presentation of a native page is an island: a
// phone host may draw the platform's own field over its box, in place of
// the engine's text input inside it. The top is the page's bottom entry
// when no row is drawn over it, and otherwise the row mounted last, while
// it is not leaving. A row waiting for its first phase write covers
// nothing, and nor does one that write released, until the page's round
// that mounts it. Every other presentation of the page, and a row
// leaving it, has no islands: the engine draws its inputs' text under
// whatever is drawn over it, so it fades, dims and moves with its row. The
// session says which presentation is the top as it applies a page's
// rounds. The round that mounts an arriving row takes the islands of the
// row beneath; a row has none from the delivery that pops it; and the row
// beneath gets its islands back in the round that removes the row that
// left. In each such round the session also writes the engine's copy of
// each input that gains or loses its island, so a host that reads islands
// after its frame's rounds adds or takes away each platform field in the
// frame the engine's text goes or comes.
//
// The session holds each island, one per occurrence (an `input` in a
// component used twice is two, one in a `for` is one per row), in the
// order the machine first wrote each its `value`. It holds them again at
// the end of every call that steps or reports (a delivery,
// `nux_machine_control` and `nux_machine_swipe` among them, and a driver's
// round), so an island's path and row keys are borrowed until the next
// such call on the session; calls that only read leave them. An island
// inside an `if` side that is not shown is still held: read its frame
// (`nux_player_island_frames`), which places only what is drawn. So is an
// island of a row fading in, whose frame's `opacity` is the fade's.
//
// A host that places the platform's field over each island says so with
// `platform_controls` in its environment, before the first frame
// (nux_machine_environment). Each island's engine text input then draws
// as its box alone and takes no focus, press or key, while its text still
// follows the machine; every other input's engine copy draws its text. The
// island's box is untouched: its frame, opacity and visibility read the
// same either way, and so does its text field node in the semantic
// snapshot. A host that leaves it false, as a test, the canvas and a
// recording do, shows the engine's copy everywhere and need not read
// islands.

// Which control a `NuxMachineIsland` describes (`control_kind`).
enum {
  NUX_MACHINE_ISLAND_CONTROL_INPUT = 0,
  NUX_MACHINE_ISLAND_CONTROL_BUTTON = 1,
  NUX_MACHINE_ISLAND_CONTROL_TOGGLE = 2,
  NUX_MACHINE_ISLAND_CONTROL_SLIDER = 3,
  NUX_MACHINE_ISLAND_CONTROL_SELECT = 4,
};

// A person's act in a platform control over an island.
enum {
  // `input`: the field's text changed; `text` is its whole UTF-8 text.
  NUX_MACHINE_CONTROL_CHANGE = 1,
  // `input`: Return in the field (`text_len` 0).
  NUX_MACHINE_CONTROL_SUBMIT = 2,
  // `button`: tap on the platform button (`text_len` 0).
  NUX_MACHINE_CONTROL_PRESS = 3,
  // `toggle`: switch changed; `text` is `"true"` or `"false"`.
  NUX_MACHINE_CONTROL_TOGGLE = 4,
  // `slider`: value changed; `text` is a finite decimal number in UTF-8.
  NUX_MACHINE_CONTROL_SLIDE = 5,
  // `select`: option chosen; `text` is the chosen option's UTF-8 `value`.
  NUX_MACHINE_CONTROL_SELECT = 6,
  // User or OS moved keyboard focus away from a focusable platform control.
  NUX_MACHINE_CONTROL_BLUR = 7,
};

// One control a phone host draws as the platform's own view (`appearance="platform"`).
// `box` is the object to place the control over (read its frame and clips with
// the runtime's `nux_player_island_frames`). For `NUX_MACHINE_ISLAND_CONTROL_INPUT`,
// `field` is the engine's text input inside it (`nux_machine_control` takes it),
// `placeholder` (when `has_placeholder` is 1) is its placeholder text, and `kind`
// is `type`: 0 text, 1 email, 2 password, 3 search, 4 tel, 5 url, 6 number.
// For `BUTTON`/`TOGGLE`/`SLIDER`/`SELECT`, `field` equals `box`, `has_placeholder`
// is 0, and `kind` is 0. `control_kind` is one of `NUX_MACHINE_ISLAND_CONTROL_*`.
// The path and row keys are the session's, valid until the next call that steps
// or reports. Set `struct_size` to sizeof(NuxMachineIsland): a smaller size
// than the first size (through `kind`) is refused. When `box.object_kind == 2`
// (a command-created control), `field` and `placeholder` are 0 and their created
// object ids live in `field_created_id` and `placeholder_created_id`.
typedef struct NuxMachineIsland {
  uint32_t struct_size;
  NuxMachineSceneObject box;
  uint32_t field;
  uint32_t has_placeholder;
  uint32_t placeholder;
  uint32_t kind;
  uint64_t field_created_id;
  uint64_t placeholder_created_id;
  uint8_t control_kind;
  uint8_t _reserved_control_pad[7];
  bool autofocus;
  uint8_t autocomplete;
  uint8_t return_key;
} NuxMachineIsland;

// One engine-drawn `input` (`appearance="custom"`), excluded from `islands`.
// Top presentation only, matching `NuxMachineIsland`.
typedef struct NuxMachineDrawnField {
  uint32_t struct_size;
  NuxMachineSceneObject box;
  uint32_t field;
  uint32_t has_placeholder;
  uint32_t placeholder;
  uint32_t kind;
  uint64_t field_created_id;
  uint64_t placeholder_created_id;
  bool autofocus;
  uint8_t autocomplete;
  uint8_t return_key;
} NuxMachineDrawnField;

// Live evaluated state of the platform island at `index`
// (`nux_machine_scene_island_state`). String pointers are borrowed from the
// session until the next call that steps or reports.
typedef struct NuxMachineIslandState {
  uint32_t struct_size;
  uint8_t control_kind;
  bool disabled;
  bool checked;
  bool has_slider_step;
  double slider_value;
  double slider_min;
  double slider_max;
  double slider_step;
  const uint8_t *label;
  size_t label_len;
  const uint8_t *placeholder;
  size_t placeholder_len;
  const uint8_t *select_value;
  size_t select_value_len;
  size_t option_count;
  // Declarative desired focus state (`focus=<boolean>`):
  // 0 = unbound, 1 = false (blur), 2 = true (focus).
  uint8_t focus_desired;
} NuxMachineIslandState;

// One live `option` of a platform `select` island
// (`nux_machine_scene_island_option`). String pointers are borrowed from
// the session until the next call that steps or reports.
typedef struct NuxMachineIslandOption {
  uint32_t struct_size;
  const uint8_t *value;
  size_t value_len;
  const uint8_t *label;
  size_t label_len;
  bool disabled;
} NuxMachineIslandOption;

// How many islands the presentation of `instance` by `journey` has, as the
// session holds them (ISLANDS): 0 for a row no round of its page has
// mounted yet, waiting for its first phase write or released by it (ROWS
// INSIDE A PAGE), for a presentation
// beneath the top of its native page, and for a row leaving a page still
// shown. NUX_MACHINE_ENDED
// once a fault has ended the session, and NUX_MACHINE_UNKNOWN_INSTANCE
// when that presentation is neither shown nor a row leaving a page still
// shown.
uint32_t nux_machine_scene_island_count(const NuxMachineSession *session, uint64_t journey,
                                        uint64_t instance, size_t *out_count);

// Writes to `*out` the island at `index` of the presentation of `instance`
// by `journey`, in the order the session holds them (ISLANDS). Its `box`'s
// path and row keys are borrowed from the session until the next call
// that steps or reports. NUX_MACHINE_ISLAND_DOES_NOT_FIT when `out`'s
// `struct_size` is smaller than this header's, NUX_MACHINE_OUT_OF_RANGE at
// or past the count, NUX_MACHINE_ENDED once a fault has ended the session,
// and NUX_MACHINE_UNKNOWN_INSTANCE when that presentation is neither shown
// nor a row leaving a page still shown.
uint32_t nux_machine_scene_island(const NuxMachineSession *session, uint64_t journey,
                                  uint64_t instance, size_t index, NuxMachineIsland *out);

// Writes to `*out_state` the live evaluated state of the platform island at
// `index` of the presentation of `instance` by `journey`.
uint32_t nux_machine_scene_island_state(const NuxMachineSession *session, uint64_t journey,
                                        uint64_t instance, size_t index,
                                        NuxMachineIslandState *out_state);

// Writes to `*out_option` the `option_index`-th live option of the platform
// `select` island at `island_index` of the presentation of `instance` by `journey`.
uint32_t nux_machine_scene_island_option(const NuxMachineSession *session, uint64_t journey,
                                         uint64_t instance, size_t island_index,
                                         size_t option_index,
                                         NuxMachineIslandOption *out_option);

// How many engine-drawn `input` fields (`appearance="custom"`) the presentation
// of `instance` by `journey` has (top presentation only, matching islands).
uint32_t nux_machine_scene_drawn_field_count(const NuxMachineSession *session,
                                             uint64_t journey, uint64_t instance,
                                             size_t *out_count);

// Writes to `*out` the engine-drawn `input` field at `index` of the presentation
// of `instance` by `journey`.
uint32_t nux_machine_scene_drawn_field(const NuxMachineSession *session, uint64_t journey,
                                       uint64_t instance, size_t index,
                                       NuxMachineDrawnField *out);

// A person's edit or Return in the platform's field over `field`, which
// is an island's `field` with its `box`'s path and row keys, at `now`.
// `event` is NUX_MACHINE_CONTROL_CHANGE, with `text` the whole field as
// UTF-8, or NUX_MACHINE_CONTROL_SUBMIT, with no text (`text_len` 0). It is
// heard as the engine's own report from that field is (THE DRIVER PATH,
// rule 3): a change is cut to one line and to the `input`'s `maxlength`,
// a change whose text the field already showed is no edit, and a field
// whose text is not what the machine last wrote to it is written back to
// that text. What it writes, that write-back included, is held for the
// presentation and lands in its next round: call `nux_player_step` after
// it for the change to show. `field`, its path, row keys and `text` are
// read during the call only. NUX_MACHINE_NOT_UTF8 when `text` is not
// UTF-8, NUX_MACHINE_CONTROL_DOES_NOT_FIT for another event, text with a
// submit or a field that does not fit, NUX_MACHINE_NOT_AN_ISLAND for a
// field that is no `input` of the presentation, NUX_MACHINE_ENDED once a
// fault has ended the session, and NUX_MACHINE_UNKNOWN_INSTANCE when that
// presentation is not shown. An edit or Return for an `input` of a
// presentation still shown but beneath the top of its page (a platform
// field that gave up the keyboard as a row arrived over it commits its
// marked text as it goes) is heard as any is. A row leaving a page takes
// no act: it has no islands, and the call answers NUX_MACHINE_OK and steps
// nothing.
uint32_t nux_machine_control(NuxMachineSession *session, uint64_t journey, uint64_t instance,
                             const NuxMachineSceneObject *field, uint32_t event,
                             const uint8_t *text, size_t text_len, int64_t now);

// Committed swipe directions from the engine's `nux_player_step_result_swipe`
// (`nux_machine_scene_swipe`), matching `NUX_PLAYER_SWIPE_DIRECTION_*`.
enum {
  NUX_MACHINE_SCENE_SWIPE_RIGHT = 0,
  NUX_MACHINE_SCENE_SWIPE_LEFT = 1,
  NUX_MACHINE_SCENE_SWIPE_DOWN = 2,
  NUX_MACHINE_SCENE_SWIPE_UP = 3,
};

// A committed swipe on a CSS `DragSource` element from the engine's step
// result (`nux_player_step_result_swipe`), on the native page whose bottom
// entry is the presentation of `instance` by `journey`, at `now` (milliseconds
// since the Unix epoch). Fill `object` from `NuxPlayerSwipe`: `struct_size` =
// `sizeof(NuxMachineSceneObject)`, `object_kind` = `swipe.object.kind`,
// `local_id` = `(size_t)swipe.object.value` when `object_kind` is 0 or 1
// (`NUX_SCENE_COMMAND_OBJECT_LOADED`), `created_id` = `swipe.object.value`
// when `object_kind` is 2 (`NUX_SCENE_COMMAND_OBJECT_ID`), `path`/`path_len` and
// `row_keys`/`row_key_count` directly from `swipe` (layout-identical to the
// engine's types, read during this call only). `direction` is one of
// `NUX_MACHINE_SCENE_SWIPE_*` (`swipe.direction`).
//
// It is a call that delivers (THE EFFECT ROWS): it clears and replaces the
// session's effect rows, routes the swipe through the same path and handler
// lookup as a press (passing over an unarmed direction, a leaving row, or a row
// removed in that step with NUX_MACHINE_OK), and holds any scene writes the swipe's action produces for
// the page's next round. Each call replaces the rows the call before it left,
// so after each `nux_machine_scene_swipe`, read and handle its effect rows
// before forwarding the next swipe or press. Once the step's swipes and
// presses are forwarded, call `nux_player_step` with zero elapsed time when
// `nux_machine_scene_holds_writes` is true so the writes land on screen.
// NUX_MACHINE_NULL_ARGUMENT when `object` is NULL, NUX_MACHINE_WRONG_KIND when
// `direction`, `object->object_kind` or `object`'s size/views are invalid,
// NUX_MACHINE_ENDED once a fault has ended the session,
// NUX_MACHINE_UNKNOWN_INSTANCE when `page` is not shown, and
// NUX_MACHINE_FAULTED if the path names a row outside the page or the action
// faults.
uint32_t nux_machine_scene_swipe(NuxMachineSession *session, uint64_t journey, uint64_t instance,
                                 const NuxMachineSceneObject *object, uint32_t direction,
                                 int64_t now);

// A tap on a pressable element from the engine's step result
// (`nux_player_step_result_press` with `kind == NUX_PLAYER_PRESS_TAP`), on the
// native page whose bottom entry is the presentation of `instance` by
// `journey`, at `now` (milliseconds since the Unix epoch). Fill `object` from
// `NuxPlayerPress`: `struct_size` = `sizeof(NuxMachineSceneObject)`,
// `object_kind` = `press.object.kind`, `local_id` = `(size_t)press.object.value`
// when `object_kind` is 0 or 1 (`NUX_SCENE_COMMAND_OBJECT_LOADED`),
// `created_id` = `press.object.value` when `object_kind` is 2
// (`NUX_SCENE_COMMAND_OBJECT_ID`), and `path`/`path_len` and
// `row_keys`/`row_key_count` directly from `press` (layout-identical to the
// engine's types, read during this call only).
//
// It is a call that delivers (THE EFFECT ROWS): it clears and replaces the
// session's effect rows, routes the press to the element's `press=` handler
// (for both loaded elements and command-created elements, passing over an
// element with no tap handler, a created element that is no longer live, a
// leaving row, or a row removed in that step with NUX_MACHINE_OK), and holds
// any scene writes the press's action produces for the page's next round.
// Each call replaces the rows the call before it left, so after each
// `nux_machine_scene_press`, read and handle its effect rows before forwarding
// the next press or swipe. Once the step's presses and swipes are forwarded,
// call `nux_player_step` with zero elapsed time when
// `nux_machine_scene_holds_writes` is true so the writes land on screen.
// NUX_MACHINE_NULL_ARGUMENT when `object` is NULL, NUX_MACHINE_WRONG_KIND when
// `object->object_kind` or `object`'s size/views are invalid (or `local_id`
// exceeds `UINT32_MAX` for a loaded object), NUX_MACHINE_ENDED once a fault
// has ended the session, NUX_MACHINE_UNKNOWN_INSTANCE when `page` is not
// shown, and NUX_MACHINE_FAULTED if the path names a row outside the page or
// the action faults.
uint32_t nux_machine_scene_press(NuxMachineSession *session, uint64_t journey, uint64_t instance,
                                 const NuxMachineSceneObject *object, int64_t now);

// A slider track tap/drag from the engine's step result
// (`nux_player_step_result_press` with `kind == NUX_PLAYER_PRESS_SLIDE`), on the
// native page whose bottom entry is the presentation of `instance` by
// `journey`, with `normalized` in `[0.0, 1.0]` (`press.value`), at `now`
// (milliseconds since the Unix epoch). Clamps and snaps to the slider's live
// `min`, `max`, and `step` before delivering its `change=` handler.
uint32_t nux_machine_scene_slide(NuxMachineSession *session, uint64_t journey, uint64_t instance,
                                 const NuxMachineSceneObject *object, double normalized, int64_t now);

// Playback events reported by a host for a `video` occurrence
// (`nux_machine_scene_video_event`).
enum {
  NUX_MACHINE_VIDEO_EVENT_ENDED = 0,
  NUX_MACHINE_VIDEO_EVENT_PAUSE = 1,
  NUX_MACHINE_VIDEO_EVENT_PLAYING = 2,
  NUX_MACHINE_VIDEO_EVENT_TIMEUPDATE = 3,
  NUX_MACHINE_VIDEO_EVENT_DURATIONCHANGE = 4,
};

// Bitmask flags returned by `nux_machine_video_events_armed`.
enum {
  NUX_MACHINE_VIDEO_ARMED_ENDED = 1,
  NUX_MACHINE_VIDEO_ARMED_PAUSE = 2,
  NUX_MACHINE_VIDEO_ARMED_PLAYING = 4,
  NUX_MACHINE_VIDEO_ARMED_TIMEUPDATE = 8,
  NUX_MACHINE_VIDEO_ARMED_DURATIONCHANGE = 16,
};

// Deliver one playback event for a `video` occurrence on the native page whose
// bottom entry is `(journey, instance)` at `now`. `seconds` is used for
// `NUX_MACHINE_VIDEO_EVENT_TIMEUPDATE` and `NUX_MACHINE_VIDEO_EVENT_DURATIONCHANGE`
// (must be finite and >= 0) and ignored for 0-arg events (`ENDED`, `PAUSE`,
// `PLAYING`). Unarmed events and stale targets pass over with NUX_MACHINE_OK;
// `TIMEUPDATE` is throttled to ~4 Hz (250 ms) per `(instance, video)`.
uint32_t nux_machine_scene_video_event(NuxMachineSession *session, uint64_t journey,
                                       uint64_t instance, const NuxMachineSceneObject *object,
                                       uint32_t event, double seconds, int64_t now);

// Query the bitmask of `NUX_MACHINE_VIDEO_ARMED_*` handlers currently bound on
// `object` on the native page `(journey, instance)`. Hosts only arm/poll
// `timeupdate` when `(*out_flags & NUX_MACHINE_VIDEO_ARMED_TIMEUPDATE) != 0`.
uint32_t nux_machine_video_events_armed(const NuxMachineSession *session, uint64_t journey,
                                        uint64_t instance, const NuxMachineSceneObject *object,
                                        uint32_t *out_flags);

// Begin (or re-catch mid-settle) a Wake-Beneath Lazy-Commit interactive back
// or dismiss gesture on an in-scene `"custom"` or `"fade"` route for `gesture`
// (`NUX_MACHINE_GESTURE_BACK` or `NUX_MACHINE_GESTURE_DOWN`). Writes whether
// the gesture was admitted to `*out_started` with zero `Record` mutation.
uint32_t nux_machine_presentation_begin_interactive(NuxMachineSession *session, uint64_t journey,
                                                    uint64_t instance, uint32_t gesture,
                                                    bool *out_started);

// Drive an active interactive presentation (`InteractiveBack` or active
// `SurfaceFade`) at finger `progress` (`1.0` resting on top -> `0.0` dismissed
// for `InteractiveBack`). Non-finite values are refused with
// NUX_MACHINE_REPLY_DOES_NOT_FIT.
uint32_t nux_machine_presentation_scrub(NuxMachineSession *session, uint64_t journey,
                                        uint64_t instance, float progress);

// Release an interactively scrubbed presentation to settle via the analytical
// 3-regime damped spring toward commit (`0.0` for `InteractiveBack`, `1.0` for
// entering fade) or cancel (`1.0` for `InteractiveBack`, `0.0` for entering
// fade) with release `velocity` (progress units per second). Non-finite
// velocity is refused with NUX_MACHINE_REPLY_DOES_NOT_FIT.
uint32_t nux_machine_presentation_release(NuxMachineSession *session, uint64_t journey,
                                          uint64_t instance, bool commit, float velocity);

// Force-settle any active interactive presentation (app backgrounding or host
// teardown): commits immediately if settling toward commit, otherwise cancels
// and re-sleeps the underlying route, then flushes queued external events.
uint32_t nux_machine_presentation_force_settle_interactive(NuxMachineSession *session);

// Begin a native platform interactive transition fence (UIKit pop/sheet or
// Android predictive back) so external events queue FIFO behind the gesture.
uint32_t nux_machine_presentation_begin_native_interactive(NuxMachineSession *session,
                                                           uint64_t journey, uint64_t instance);

// End a native platform interactive transition fence and flush queued external
// events in FIFO order.
uint32_t nux_machine_presentation_end_native_interactive(NuxMachineSession *session,
                                                         uint64_t journey, uint64_t instance);

// Report that the native presentation for `(journey, instance)` has settled
// on screen. Flips `e.presented` to true and dispatches the route's
// `presentationend=` action at most once per mounted instance; stale,
// non-native, or duplicate calls are no-ops.
uint32_t nux_machine_presentation_settled(NuxMachineSession *session, uint64_t journey,
                                          uint64_t instance, int64_t now);

// A pinned Ed25519 public key handed to
// `nux_machine_verify_manifest_signature`.
typedef struct NuxMachinePinnedKey {
  // Optional `keyId` filter (`{ NULL, 0 }` matches any `keyId`).
  NuxMachineStr key_id;
  // Raw 32-byte Ed25519 public key.
  uint8_t public_key[32];
} NuxMachinePinnedKey;

// Strictly verify a 64-byte RFC 8032 Ed25519 `signature` over `message`
// against raw 32-byte `public_key` (`verify_strict`: rejects small-order /
// weak public keys with NUX_MACHINE_KEY_INVALID and non-canonical `S >= L`
// or invalid signatures with NUX_MACHINE_SIGNATURE_INVALID). `message` may
// be NULL only when `message_len == 0`.
uint32_t nux_machine_verify_ed25519_strict(const uint8_t *message, size_t message_len,
                                              const uint8_t *signature, size_t signature_len,
                                              const uint8_t *public_key, size_t public_key_len);

// Strictly verify a detached `nux.signature.v1` JSON envelope
// (`signature_json_bytes`) against verbatim `manifest.json` bytes
// (`manifest_bytes`) using `"nux-bundle-sig-v1\0" || manifest_bytes` before
// parsing `manifest.json`. Accepts 1..=16 `pinned_keys`. On NUX_MACHINE_OK,
// if `out_matched_key_index` is non-NULL, writes the index in `pinned_keys`
// that verified.
uint32_t nux_machine_verify_manifest_signature(const uint8_t *manifest_bytes, size_t manifest_len,
                                                  const uint8_t *signature_json_bytes,
                                                  size_t signature_json_len,
                                                  const NuxMachinePinnedKey *pinned_keys,
                                                  size_t pinned_key_count,
                                                  size_t *out_matched_key_index);

// Decode and validate a compiled `plan.bin` once into an immutable,
// thread-safe `NuxMachinePlan` handle that can be shared across multiple
// `nux_machine_session_open_plan` / `nux_machine_session_open_plan_standalone`
// calls without reparsing. Free with `nux_machine_plan_free`.
uint32_t nux_machine_plan_open(const uint8_t *plan, size_t plan_len,
                               NuxMachinePlan **out_plan, uint64_t *out_plan_name,
                               uint8_t *refusals, size_t refusals_capacity,
                               size_t *out_refusals_len);

// Free a `NuxMachinePlan` opened by `nux_machine_plan_open`. NULL returns
// NUX_MACHINE_OK. Returns NUX_MACHINE_BUSY while another call reads `plan`.
uint32_t nux_machine_plan_free(NuxMachinePlan *plan);

// How many event start entries `plan` declares (same count as
// `nux_machine_start_count`, without opening a session).
uint32_t nux_machine_plan_start_count(const NuxMachinePlan *plan, size_t *out_count);

// The `index`-th event start entry of `plan` (`out_event` borrows from `plan`
// until `nux_machine_plan_free`). NUX_MACHINE_OUT_OF_RANGE at or past count.
uint32_t nux_machine_plan_start_event(const NuxMachinePlan *plan, size_t index,
                                      NuxMachineStr *out_event, uint32_t *out_place);

// Whether the `start_index`-th event start entry of `plan` may depend on
// server answers (entry conditions, entry actions, `else_` actions, transitive
// derives, route/stack props, or startup-eligible tasks). Fail-closed (`true`)
// whenever any server fact, resource, read, extern, or assignment is reachable.
uint32_t nux_machine_plan_start_entry_requires_server_answers(const NuxMachinePlan *plan,
                                                              size_t start_index,
                                                              bool *out_requires);

// Open a cloud-synced session reusing an immutable `NuxMachinePlan` handle.
uint32_t nux_machine_session_open_plan(const NuxMachinePlan *plan,
                                       NuxMachineSession **out_session, uint64_t *out_plan_name,
                                       uint8_t *refusals, size_t refusals_capacity,
                                       size_t *out_refusals_len);

// Open a standalone session reusing an immutable `NuxMachinePlan` handle.
uint32_t nux_machine_session_open_plan_standalone(const NuxMachinePlan *plan,
                                                  NuxMachineSession **out_session,
                                                  uint64_t *out_plan_name,
                                                  uint8_t *refusals, size_t refusals_capacity,
                                                  size_t *out_refusals_len);

// Whether the `start_index`-th event start entry of `session` may depend on
// server answers. Same semantics as
// `nux_machine_plan_start_entry_requires_server_answers`.
uint32_t nux_machine_start_entry_requires_server_answers(const NuxMachineSession *session,
                                                         size_t start_index,
                                                         bool *out_requires);

// Whether every server answer / server read required to start the
// `start_index`-th event start entry of `session` is currently satisfied by
// the session's loaded server answer and `Held` read answers. Always validates
// that the loaded `Held` answers are well-formed for this plan first (even for
// client-only entries). Returns `true` when the entry requires no server
// answers and `Held` is well-formed; returns `false` when the entry requires
// server facts, server mutations/externs, or server-side start and no live
// server answer has been delivered via `nux_machine_answer` (or on standalone
// sessions), when any active startup server read (such as an unassigned
// `assigned()` experiment read omitted from an `emptyHeld` answer) fails to
// land current from `Held` at record creation, has arguments mutated during
// startup, or may be refreshed by a startup action/task (unless provably
// skipped). Once admitted by a live server answer in cloud mode, outgoing
// server mutations initiated by startup do not block readiness. Conditional
// server reads proven inactive at startup (including non-read server facts used
// solely in their arguments) are excluded. Returns NUX_MACHINE_OUT_OF_RANGE
// when `start_index` is not below the start count.
uint32_t nux_machine_start_entry_server_reads_ready(const NuxMachineSession *session,
                                                    size_t start_index,
                                                    bool *out_ready);

// Original global asset ordinals (`0..nux_machine_scene_asset_count`) required
// by `route` (including routes reachable via `Presentation::in_scene()`
// transitions: `fade`, `none`, and `custom`). Writes up to `capacity` sorted,
// deduplicated global ordinals into `out_ordinals` and the total count into
// `*out_count`. Pass `NULL, 0` to query `*out_count` first. Returns
// NUX_MACHINE_OUT_OF_RANGE when `route` is not declared by the plan.
uint32_t nux_machine_scene_screen_assets(const NuxMachineSession *session, NuxMachineStr route,
                                         size_t *out_ordinals, size_t capacity,
                                         size_t *out_count);

#ifdef __cplusplus
}
#endif

#endif
