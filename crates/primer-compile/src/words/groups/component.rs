#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 1;

pub(crate) const ENUM: &str = "enum";

pub(crate) const PROPS: &str = "props";

pub(crate) const STATE: &str = "state";

pub(crate) const ACTION: &str = "action";

pub(crate) const VIEW: &str = "view";

/// `slot` inside a component: allows a use of the component to pass elements beneath it.
pub(crate) const SLOT: &str = "slot";

pub(crate) const ROUTES: &str = "routes";

/// `task remind  when due` and its schedule: an action run later.
pub(crate) const TASK: &str = "task";

pub(crate) const TEST: &str = "test";

/// `take departure` and its steps: one person's story at the top of any
/// `.pr` file of the Experience that is not a test file.
pub(crate) const TAKE: &str = "take";
/// `preview "Checked"` and one use of a component beneath it: a named state
/// of a component declared in the same file, kept for the editor and never
/// shipped to a device.
pub(crate) const PREVIEW: &str = "preview";
/// `person "Subscriber"` and its `given` lines: a named person Play can walk
/// the Experience as, written at the top of the root file, checked by `nux
/// check`, and never shipped to a device.
pub(crate) const PERSON: &str = "person";

/// `mutation booking: Booking queue then after_booking`: where an answer
/// lands, in the root.
pub(crate) const MUTATION: &str = "mutation";

/// On a `mutation`: a second send replaces the one in flight, dropping the earlier answer.
pub(crate) const LATEST: &str = "latest";

/// On a `mutation`: a second send waits its turn.
pub(crate) const QUEUE: &str = "queue";

/// On a `mutation`: every send goes out at once.
pub(crate) const PARALLEL: &str = "parallel";

/// On a `mutation`: the resources asked again each time an answer lands.
pub(crate) const REFRESHES: &str = "refreshes";

/// Last on a `resource` that asks a source: its answer is kept off the
/// person's device between launches.
pub(crate) const TRANSIENT: &str = "transient";

/// On a `resource` that asks a source: declarative retry policy (`retry=backoff(...)`).
pub(crate) const RETRY: &str = "retry";

/// Inside a `resource`'s `retry=` clause: exponential backoff policy.
pub(crate) const BACKOFF: &str = "backoff";

/// Last on a root `state`, after its value: the value is saved to the
/// server each time it changes.
pub(crate) const PERSIST: &str = "persist";

/// `email: string  required`: the person must answer.
pub(crate) const REQUIRED: &str = "required";

/// `days: option<number>  min=1`: the least a number, a text's length or a
/// list's count may be.
pub(crate) const MIN: &str = "min";

/// `days: option<number>  max=7`: the most.
pub(crate) const MAX: &str = "max";

/// `email: string  format="email"`: the form a text takes.
pub(crate) const FORMAT: &str = "format";

/// `valid(intake)`: whether a value passes every rule on its shape's
/// fields.
pub(crate) const VALID: &str = "valid";

/// `problem(intake.email)`: the first rule a field's value breaks.
pub(crate) const PROBLEM: &str = "problem";

/// Words written after a field's type that belong elsewhere, each refused
/// with what to write instead (`shape.attribute`): on an `input`, in
/// place of `max=` and `min=`, and in place of `?` and a state's value.
pub(crate) const MINLENGTH: &str = "minlength";

pub(crate) const OPTIONAL_WORD: &str = "optional";

pub(crate) const DEFAULT_WORD: &str = "default";

pub(crate) const TITLE_WORD: &str = "title";

/// A format word from another language that names `tel`.
pub(crate) const PHONE_WORD: &str = "phone";

/// The word that declares a send or a source: `source` when it is one,
/// `send` otherwise.
pub(crate) fn sent_word(source: bool) -> &'static str {
    if source { SOURCE } else { SEND }
}

/// `on signed_up` in the root.
pub(crate) const ON: &str = "on";

/// `event client signed_up(plan: string)` at the top of a file.
pub(crate) const EVENT: &str = "event";

/// `once(begin)` beneath an `on` line.
pub(crate) const ONCE: &str = "once";

/// `per=7d` in `once(begin, per=7d)`.
pub(crate) const PER: &str = "per";

/// What the host calls an event a Nuxie library declares: `$` and its
/// name, `$app_opened`.
pub(crate) const HOST_EVENT_MARK: &str = "$";

pub(crate) const WORDS: &[Word] = &[
    word(PROPS, Place::Component, "Lists inputs a component receives, one `name: type` (or `name: type = default`) line each; `option<T>` props default to `none`.", HELLO),
    word(STATE, Place::Component, "Declares a value the component holds, starting at the value after `=`; only an action of the component writes it.", STREAK),
    word(DERIVE, Place::Component, "Declares a value worked out from others; nothing writes it, and it follows what it reads.", STREAK),
    word(ACTION, Place::Component, "Declares an action: the lines beneath it run when a tap, an `on` line, a task or a mutation's `then` runs it.", HELLO),
    word(VIEW, Place::Component, "Says what a component shows: one element a line, each holding the lines indented beneath it.", HELLO),
    word(SLOT, Place::Component, "Allows a use of this component to pass elements beneath it, shown wherever `children` sits in its view.", SLOT_EXAMPLE),
    word(TASK, Place::Component, "Declares a task: while its `when` holds it is armed, and its schedule says when it runs its action.", EVENING),
    word(ON, Place::Root, "Hears an event: the action beneath it runs each time the event happens, with the event's values.", HEARD),
    word(ONCE, Place::Hearing, "Around the action: starts it once ever for her, `once(begin)`, or at most once in a time, `once(begin, per=7d)`.", HEARD),
    word(PER, Place::Hearing, "The time that must pass since the last start before the next: `once(begin, per=7d)`.", HEARD),
    word(TEST, Place::Top, "Tells one story in steps beneath its quoted name, in a test file (`main.test.pr`): a person's, or with `call` a send's steps.", HELLO),
    word(
        TAKE,
        Place::Top,
        "Tells one person's story in steps beneath its name, at the top of any `.pr` file but a test file; `nux check` runs it as a test.",
        TAKE_EXAMPLE,
    ),
    word(
        PREVIEW,
        Place::Top,
        "Names a state of a component in the same file, holding one use with its props written out; `action` props may be left out, and it never ships.",
        PREVIEW_EXAMPLE,
    ),
    word(
        PERSON,
        Place::Top,
        "Names a person Play walks the Experience as, at the top of the root file, holding `given` lines; checked by `nux check`, and never ships.",
        PERSON_EXAMPLE,
    ),
    word(MUTATION, Place::Component, "Declares a root mutation holding a send's answer (or `none`); single-flight by default unless `latest`, `queue`, or `parallel`.", PURCHASE),
    word(LATEST, Place::Component, "On a `mutation`, a second send replaces the one in flight, dropping the earlier answer when it arrives.", HOST),
    word(QUEUE, Place::Component, "On a `mutation`, a second send waits its turn: each is made once the one before it is answered or failed.", HOST),
    word(PARALLEL, Place::Component, "On a `mutation`, every send goes out at once, and the last answer to arrive is what it holds; it takes no `then` or `else`.", HOST),
    word(THEN, Place::Component, "On a `mutation`, names a root action (0 params, or 1 matching the shape) run once each time an answer lands; not on failure.", PURCHASE),
    word(ELSE, Place::Component, "On a `mutation`, names a root action (0 params, or 1 of type `Failure`) run once each time a send fails at transport.", PURCHASE),
    word(REFRESHES, Place::Component, "On a `mutation`, names the resources of the root asked again each time an answer lands: `refreshes taken, slots`.", HOST),
    word(RESOURCE, Place::Component, "In the root, `resource taken = check(code=code)` reads a source's newest answer, asked anew on a change; `resource n: number = …` says its type.", HOST),
    word(WHEN, Place::Component, "On a `resource` that asks a source, the condition that must hold for it to ask: `when code != \"\"`.", HOST),
    word(RETRY, Place::Component, "On a `resource` that asks a source, retries transient failures with backoff: `retry=backoff(3, base=500ms, max=5s)`.", HOST),
    word(BACKOFF, Place::Component, "In a `resource`'s `retry=` clause, exponential backoff with attempts (1..=10), `base=` (1ms..=60s), and `max=` (base..=5m).", HOST),
    word(TRANSIENT, Place::Component, "Last on a `resource` that asks a source: its answer is not kept on the person's device between launches.", HOST),
    word(ANIMATOR, Place::Component, "The component's one state machine: its `layer`s play side by side, each in one state at a time, moving between them on `to` lines.", CHEER),
    word(PERSIST, Place::Component, "Last on a root `state`: its value is saved to the server each time it changes, and reaches the person's other devices from there.", HOST),
];
