#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 11;

pub(crate) const PENDING: &str = "pending";

/// `since(last_seen)`: how long ago a moment was, or a fact last became
/// true.
pub(crate) const SINCE: &str = "since";

pub(crate) const GO: &str = "go";

pub(crate) const BACK: &str = "back";

pub(crate) const EXIT: &str = "exit";

pub(crate) const REPLACE: &str = "replace";

/// `failed(booking)`: the latest send into a mutation failed with no
/// answer. A word only where it is called: a name may be spelled so.
pub(crate) const FAILED: &str = "failed";

/// `failure(booking)`: why. A word only where it is called.
pub(crate) const FAILURE: &str = "failure";

/// `current(taken)`: the resource shows an answer to the arguments it asks
/// with now. A word only where it is called.
pub(crate) const CURRENT: &str = "current";

/// The shape `failure(x)` gives.
pub(crate) const FAILURE_SHAPE: &str = "Failure";

/// The fields of [`FAILURE_SHAPE`], in order.
pub(crate) const FAILURE_FIELDS: [&str; 3] = ["code", "reason", "message"];

/// The values of a failure's code, in order; a test's `fails` with no code
/// gives the last.
pub(crate) const FAILURE_CODES: [&str; 5] = [OFFLINE, "timeout", "refused", "shape", "error"];

/// A step of a test, and the code of a failure with no connection.
pub(crate) const OFFLINE: &str = "offline";

pub(crate) const PUSH: &str = "push";

/// A row of the stack drawn inside the page beneath it, fading in.
pub(crate) const FADE: &str = "fade";

/// A row of the stack drawn inside the page beneath it, with optional
/// `shared-element=` hero flights and `-primer-presentation` choreography.
pub(crate) const CUSTOM: &str = "custom";

/// Interactive swipe gesture modes on in-scene presentations (`"custom"` / `"fade"`).
pub(crate) const SWIPE_CONTENT_LEFT: &str = "content-left";
pub(crate) const SWIPE_EDGE_LEFT: &str = "edge-left";
pub(crate) const SWIPE_DOWN: &str = "down";

/// `path("detail", id)`: a place to go.
pub(crate) const PATH: &str = "path";

/// `empty(nav)`: the router with nothing showing.
pub(crate) const EMPTY: &str = "empty";

/// `top(nav)`: the entry on top.
pub(crate) const TOP: &str = "top";

/// `depth(nav)`: how many entries are showing.
pub(crate) const DEPTH: &str = "depth";

/// `open(nav, path("detail", id))`: the stack replaced by that place over
/// the routes its row is nested under. [`OPEN`] is the mark `(`.
pub(crate) const ROUTER_OPEN: &str = "open";

/// The functions that change the router, in the order a message names
/// them.
pub(crate) const ROUTER_CHANGES: &[&str] = &[PUSH, BACK, REPLACE, GO, ROUTER_OPEN, EMPTY];

/// The type of a router handed on: `nav: Router`.
pub(crate) const ROUTER_TYPE: &str = "Router";

/// The type of an entry of the stack handed on: `entry: Entry`.
pub(crate) const ENTRY_TYPE: &str = "Entry";

/// The type of a location `path` makes and an action receives:
/// `to: Location`. It is a type in every program; one with no `routes`
/// table makes none.
pub(crate) const LOCATION: &str = "Location";

/// The types of the router, written where a type is: `Router` and
/// `Entry` in a table program, `Location` in any.
pub(crate) const ROUTER_TYPES: &[&str] = &[ROUTER_TYPE, ENTRY_TYPE, LOCATION];

/// `query(e, "code")`: the first value of that name in the query of the
/// address an entry came from.
pub(crate) const QUERY: &str = "query";

/// The row of `routes` an opened link's address that matches no route is
/// taken to: `notfound "/notfound"`.
pub(crate) const NOTFOUND: &str = "notfound";

/// What an entry of the stack holds: `e.id`, `e.name`, `e.params`, `e.presented`.
pub(crate) const ENTRY_ID: &str = "id";

pub(crate) const ENTRY_NAME: &str = "name";

pub(crate) const ENTRY_PARAMS: &str = "params";

pub(crate) const ENTRY_PRESENTED: &str = "presented";

/// `presentation="sheet"`, on a row of the stack.
pub(crate) const PRESENTATION: &str = "presentation";

/// `detent="medium"`, on a sheet's row.
pub(crate) const DETENT: &str = "detent";

pub(crate) const SHEET: &str = "sheet";

/// The heights a sheet rests at, written as words.
pub(crate) const MEDIUM: &str = "medium";

pub(crate) const LARGE: &str = "large";

pub(crate) const FIT_CONTENT: &str = "fit-content";

/// `parse_digits(text, width)`: exact `width` (1..=15) ASCII digits to `option<number>`.
pub(crate) const PARSE_DIGITS: &str = "parse_digits";

/// `parse_int(text)`: optional `-` and ASCII digits in safe integer range to `option<number>`.
pub(crate) const PARSE_INT: &str = "parse_int";

/// `parse_number(text)`: strict ASCII decimal (`-?[0-9]+(\.[0-9]+)?`) to `option<number>`.
pub(crate) const PARSE_NUMBER: &str = "parse_number";

/// `has_slot()` / `has_slot(<name>)`: compile-time boolean indicating whether a
/// caller filled the default or named slot on this component use.
pub(crate) const HAS_SLOT: &str = "has_slot";

pub(crate) const WORDS: &[Word] = &[
    word(PENDING, Place::Value, "`pending(bought)` is true while a send into that mutation is out or waits its turn; of a resource that asks a source, while its ask is out.", PURCHASE),
    word(FAILED, Place::Value, "`failed(bought)` is true when the latest send into that mutation, or the latest ask of that resource, failed with no answer.", PURCHASE),
    word(FAILURE, Place::Value, "`failure(bought)` is why the latest send or ask of that mutation or resource failed: a `Failure` with a `code`, `reason` and `message`, or `none`.", HOST),
    word(CURRENT, Place::Value, "`current(taken)` is true when that resource shows an answer to the arguments it asks with now, not one kept from other arguments.", HOST),
    word(VALID, Place::Value, "Whether a value passes every rule on its shape's fields: `valid(intake)`.", INTAKE),
    word(PROBLEM, Place::Value, "The first rule a field's value breaks, `\"required\"`, `\"format\"`, `\"min\"` or `\"max\"`, or `none`: `problem(intake.email)`.", INTAKE),
    word(REQUIRED, Place::Field, "After a field's type in a shape: the person must answer. Not `none`, not an empty list, and not a text that is empty or only spaces.", INTAKE),
    word(MIN, Place::Field, "After a field's type in a shape: the least and the most. A number's value, a text's length in UTF-16 code units, a list's count. A blank answer passes.", INTAKE),
    word(MAX, Place::Field, "After a field's type in a shape: the least and the most. A number's value, a text's length in UTF-16 code units, a list's count. A blank answer passes.", INTAKE),
    word(FORMAT, Place::Field, "After a text field's type in a shape: `format=\"email\"`, `format=\"url\"` or `format=\"tel\"`, the form the text takes. A blank answer passes.", INTAKE),
    word(SINCE, Place::Value, "How long ago a moment was, `since(last_seen)`, or a fact last became true, `since(app.open)`: `none` if it never was.", NUDGE),
    word(EXIT, Place::Action, "Ends the Experience once the action is done, wherever in the action it is written, and takes every component off screen.", HELLO),
    word(GO, Place::Value, "`nav = go(nav, path(\"home\"))` goes back to that place if it is showing, closing what is over it; if not, pushes it.", ONBOARDING),
    word(BACK, Place::Value, "`nav = back(nav)` closes the component on top and shows the one under it; with none showing it changes nothing.", ONBOARDING),
    word(EXIT, Place::Value, "Where an action is taken, as an `action` prop, `exit` is the action that ends the Experience and clears the screen.", TOUR),
    word(PATH, Place::Value, "A place to go: `path(\"detail\", id)` is the route `detail` with its parameters filled, in the order its path writes them.", SHOP),
    word(PUSH, Place::Value, "`nav = push(nav, path(\"paywall\"))` shows that route's component on top of what is showing.", SHOP),
    word(EMPTY, Place::Value, "`nav = empty(nav)` closes every component showing and does not end the Experience by itself; `exit` ends it.", SHOP),
    word(TOP, Place::Value, "`top(nav)` is the entry on top of the stack, with its `id`, `name` and `params`, or `none` when nothing is showing.", SHOP),
    word(DEPTH, Place::Value, "`depth(nav)` is how many components are showing, `0` when none is.", SHOP),
    word(
        "stack",
        Place::Value,
        "`stack(nav)` is the entries showing, bottom first. The root's view lists them, one component per row: `for e in stack(nav) key=e.id`.",
        SHOP,
    ),
    word(REPLACE, Place::Value, "`nav = replace(nav, path(\"done\"))` puts that route in the place of the one on top, so `back` from it skips that one.", PURCHASE),
    word(
        ROUTER_OPEN,
        Place::Value,
        "`open(nav, location)` gives the router with its stack replaced by that location over the routes its row is nested under, bottom first.",
        OPENED,
    ),
    word(
        QUERY,
        Place::Value,
        "`query(e, \"code\")` is the first value named `code` in the query of the address the entry came from, decoded; `\"\"` when there is none.",
        NAVIGATED,
    ),
    word(
        PARSE_DIGITS,
        Place::Value,
        "`parse_digits(text, width)` parses exact `width` (1..=15) ASCII digits into `option<number>`, or `none`.",
        PARSE_NUMBERS,
    ),
    word(
        PARSE_INT,
        Place::Value,
        "`parse_int(text)` parses an optional `-` and ASCII digits in safe integer range into `option<number>`, or `none`.",
        PARSE_NUMBERS,
    ),
    word(
        PARSE_NUMBER,
        Place::Value,
        "`parse_number(text)` parses a strict ASCII decimal (`-?[0-9]+(\\.[0-9]+)?`) into `option<number>`, or `none`.",
        PARSE_NUMBERS,
    ),
    word(
        app::BUILTIN_FIND,
        Place::Value,
        "Returns the first item of a list matching a predicate as an `option<T>`: `find(xs, x => x > 0)`.",
        COLLECTIONS_AND_SPREAD,
    ),
    word(
        app::BUILTIN_ANY,
        Place::Value,
        "True when at least one item of a list matches a predicate: `any(xs, x => x > 0)`.",
        COLLECTIONS_AND_SPREAD,
    ),
    word(
        app::BUILTIN_ALL,
        Place::Value,
        "True when every item of a list matches a predicate (true for `[]`): `all(xs, x => x > 0)`.",
        COLLECTIONS_AND_SPREAD,
    ),
    word(
        app::BUILTIN_COUNT,
        Place::Value,
        "Counts the items of a list matching a predicate: `count(xs, x => x > 0)`.",
        COLLECTIONS_AND_SPREAD,
    ),
    word(
        app::BUILTIN_CONTAINS,
        Place::Value,
        "True when a list holds a value equal under `==`: `contains(xs, val)`.",
        COLLECTIONS_AND_SPREAD,
    ),
    word(
        app::BUILTIN_REMOVE,
        Place::Value,
        "Returns a new list with all items equal to a value removed: `remove(xs, val)`.",
        COLLECTIONS_AND_SPREAD,
    ),
    word(
        app::BUILTIN_APPEND,
        Place::Value,
        "Returns a new list with a value appended at the end: `append(xs, val)`.",
        COLLECTIONS_AND_SPREAD,
    ),
    word(
        app::BUILTIN_TOGGLE,
        Place::Value,
        "Removes a value from a list if present, or appends it at the end: `toggle(xs, val)`.",
        COLLECTIONS_AND_SPREAD,
    ),
    word(
        HAS_SLOT,
        Place::Value,
        "`has_slot()` or `has_slot(name)` is true when the caller passed elements for that slot.",
        SLOT_EXAMPLE,
    ),
];
