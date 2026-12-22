//! Every limit the compiler holds text to, in one place. Each is refused
//! with an id of its own under `limit.` (`crate::refusals`), whose message
//! says the limit and, where it is known without unmetered work, the size
//! written. The reader's limits together bound the reader's work: its time
//! is linear in the length of the text, which is at most
//! [`MAX_SOURCE_BYTES`], and its stack is bounded by the depths below
//! whatever the text holds. The checker walks only trees the reader built,
//! so the same depths bound its stack. The checker's own limits are its
//! work budget and how deeply a type may nest.

/// The longest source text the reader reads, in bytes. A longer text is
/// refused at its start and nothing in it is read (`limit.source_bytes`).
pub const MAX_SOURCE_BYTES: usize = 16 << 20;

/// The longest name the reader reads, in bytes (not characters): every
/// name a program writes, whether it declares something, reads it, names
/// a field, an argument, an enum's value, a tag or an
/// attribute, or is a word of the language. A longer one is refused where
/// it is written, so no name longer than this is ever in a tree, and
/// anything done to one name (hashing it, copying it, comparing it,
/// quoting it in a message) is bounded work.
pub const MAX_NAME_BYTES: usize = 128;

/// The longest path, in bytes: a file's path as handed to `check`, and a
/// path written in `use … from "…"`. A longer one is refused, a `use` path
/// where it is written and a handed-in path at the start of its file,
/// which is then not read. So anything done to one path is bounded work.
pub const MAX_PATH_BYTES: usize = 1024;

/// How many levels deep a line may sit. A line indented further is refused
/// with every line beneath it before it joins the tree, so the tree of
/// lines is never deeper than this. The reader recurses once a level as it
/// reads that tree, so this also bounds every block it reads: the members
/// of a component, an action's `if` and `else`, a view's elements.
pub const MAX_LEVELS: usize = 32;

/// How many `else if` lines one chain holds, counting those of the chains
/// it sits in. Each `else if` is an `if` inside the `else` before it, so a
/// chain nests the tree one level deeper for each, though its lines stand
/// at one indent. The next is refused where it is written, with the lines
/// of the chain after it, so no `if` in a tree sits beneath more than this
/// many `else`s, and building, walking or dropping a tree cannot exhaust
/// the stack however long a chain is written (`limit.else_ifs`).
pub const MAX_ELSE_IFS: usize = 64;

/// How deep one expression or type may go, in two senses that are each
/// held to it:
///
/// - the tree: a name or a number is one level, and a node is one more
///   than its deepest part. Each node is checked before it is made, so no
///   tree deeper than this is ever built, and building, walking or
///   dropping one cannot exhaust the stack. This bounds the chains read by
///   a loop as well: `a + b + c`, `a.b.c`, `a[0][1]`, `number[][]`.
/// - the reading: each expression, term and type read inside another is a
///   level, so brackets that add nothing to the tree, `((a))`, still
///   cannot recurse without end.
///
/// A task's waiting condition is the one tree the checker builds deeper:
/// each call part in it sits under an `if` whose test waits on its calls,
/// so it may go deeper than this by at most [`MAX_GUARD_DEPTH`]. Nothing
/// after the checker holds it to this depth. The emitter bounds its own
/// recursion by [`MAX_EMIT_DEPTH`]; the loader holds a body to its stack,
/// its locals and how deeply `map` and `filter` nest (`primer_plan::limits`),
/// and a tree's depth reaches none of them, as an `if`, an `or` or a `not`
/// holds no more values on the stack than its deepest part; and dropping a
/// tree a few levels deeper takes a few frames more.
pub const MAX_DEPTH: usize = 128;

/// The most calls one part of a task's `when` waits on under the default
/// (`Mobile` / `Desktop`) budget: as many as a plan holds, its mutations and
/// its reads, each a call (`primer_plan::limits`). One more is refused as
/// `limit.work`.
pub const MAX_CALLS: usize = primer_plan::limits::MAX_MUTATIONS as usize + primer_plan::limits::MAX_READS as usize;

/// Budget-aware call cap for one part of a task's `when`: `MAX_MUTATIONS +
/// PlanLimits::for_budget(budget).max_reads` (96 for `Mobile`/`Desktop`, 128
/// for `WorkspaceTool`).
pub(crate) const fn max_calls_for_budget(budget: primer_plan::AdmissionBudget) -> usize {
    primer_plan::limits::MAX_MUTATIONS as usize + primer_plan::PlanLimits::for_budget(budget).max_reads as usize
}

/// The most levels a task's waiting condition adds to its `when`'s tree:
/// the `if` that wraps a call part, over its test, a balanced `or` of one
/// `pending` for each call the part reads, at most [`MAX_CALLS`] of them
/// (and note `96.next_power_of_two() == 128 == WORKSPACE_TOOL max_calls`, so
/// this depth bound holds for all budgets).
pub const MAX_GUARD_DEPTH: usize = 1 + MAX_CALLS.next_power_of_two().trailing_zeros() as usize + 1;

/// The checker's work budget: this many units for each byte of every file a
/// `check` call reads, the files handed in and the libraries their `use`s
/// name, counting each file's path as well as its text, and [`WORK_FLOOR`]
/// more. Every loop in the checker charges a unit
/// an iteration and every recursion a unit a node, and what it allocates
/// beyond the text it reads charges its size first. One unit pays for a
/// bounded amount of work because names and paths are bounded
/// ([`MAX_NAME_BYTES`], [`MAX_PATH_BYTES`]). When the budget is
/// spent the check stops, keeps what it refused so far, and adds one
/// refusal, `limit.work`. So the
/// checker's work and memory are linear in what it reads, whatever the
/// program holds.
///
/// Where nothing in a program is the product of two counts, checking it
/// costs a few units a byte at most: Stillwater, with the libraries it
/// uses, costs under one, and the linear programs of the `check_work`
/// tests at most about two, most of it their refusals' messages. So this
/// leaves room for a program that is such a product (route rows times
/// the props of what they present)
/// until the product is many times the program's size.
pub const WORK_PER_BYTE: u64 = 64;

/// The work every `check` call may spend however short its files: enough
/// that no small program meets the budget.
pub const WORK_FLOOR: u64 = 1 << 20;

/// How deep the emitter goes: each expression inside another, each line
/// inside an `if`, and each function, fact, derive or action it works out
/// in place where it is read, is a level. The reader bounds each tree
/// ([`MAX_DEPTH`], [`MAX_LEVELS`]) and the checker refuses every loop of
/// reads, so this bounds only how many trees deep one read reaches. Past
/// it a program is refused as `limit.read_depth`, so the emitter's stack
/// is bounded whatever the program holds. A task's waiting condition alone
/// is written to [`WAITING_LEVEL`] past it, the level a call part gains
/// there; everything the author wrote is held to this.
pub const MAX_EMIT_DEPTH: usize = 256;

/// The one level past [`MAX_EMIT_DEPTH`] the emitter writes a task's
/// waiting condition to: a call part as written sits there under the `if`
/// that waits while its calls are out, one level below where its `when`
/// has it. Wraps do not nest, as a part is replaced whole, and above a part
/// is only its `when`'s own tree (`and`, `or`, `not`, `??`, `if` over
/// state), never a function, fact or derive worked out in place, which are
/// counted the same in the part as in the `when`. The guard, the `if`'s
/// test, is a balanced `or` of `pending` with nothing worked out in place,
/// so it may go deeper than the `when` but ends at most [`MAX_DEPTH`] +
/// [`MAX_GUARD_DEPTH`] down, far short of the limit. So a waiting condition
/// is at most as deep as the larger of its `when`'s depth plus this and
/// `MAX_DEPTH + MAX_GUARD_DEPTH`, and is never refused for a depth its
/// author did not write. The recursion this allows is one frame more. The
/// loader refuses no body for its depth: it holds a body to its stack, its
/// locals and how deeply `map` and `filter` nest, which an `if` over a
/// part does not change. The clock-open condition handed to the machine
/// needs no level: its call parts are as written and its clock parts
/// become written values, so it is never deeper than its `when`.
pub const WAITING_LEVEL: usize = 1;

const _: () = assert!(MAX_DEPTH + MAX_GUARD_DEPTH < MAX_EMIT_DEPTH, "a waiting condition's guard ends short of the emitter's limit");

/// How many refusals and faults a refused compile lists. A refusal about the whole compile, such as the work
/// running out, and a fault of the compiler's own take their places
/// first; the files share the rest: refusals are taken from each file in
/// turn, files in path order, so one file with many does not hide the
/// others ([`crate::refusals`], what is shown). The rest are counted.
pub const MAX_REFUSALS: usize = 20;

/// How many warnings a compile lists ([`crate::warnings`]): the first by
/// file path and place. The rest are counted, and none of them fails
/// anything.
pub const MAX_WARNINGS: usize = 20;

/// How many refusals of one mistake written again in one file are listed
/// in full: of one id with one message ([`crate::refusals`], what is
/// shown). The last one listed counts the rest, which take no place of
/// the [`MAX_REFUSALS`].
pub const MAX_REPEATS: usize = 3;

/// How many sets one `check` call looks a name over in, for a name that
/// is not in its set ([`crate::check`]'s suggestions). A lookup costs the
/// size of the set, so a program that writes many names nothing declares
/// where many names are in reach costs the product of two counts; past
/// this many lookups, a name nothing declares is refused as it is when no
/// name of its set is near it. So the suggestions cost at most this many
/// times the names a program declares, which is linear in its size.
///
/// The lookups are made where the name is read, not after the refusals
/// to show are chosen, because what a lookup finds decides what else is
/// refused: a prop given under a near name is not refused again as a prop
/// not given. The checker reads the files in path order whatever order
/// they are handed in, so which names get a lookup is the same for every
/// order.
pub const MAX_LOOKUPS: usize = 16;

/// How many names a message lists from one set: a component's props,
/// the root's routes, an enum's values, a shape's
/// fields, or the declarations a name a file lacks may be. The rest are
/// counted, "and 12 more", so a message stays bounded however large the
/// set.
pub const MAX_LISTED: usize = 12;

/// How many sends with steps one call may start, one inside another: the
/// send a call starts is the first. A send's steps that start a deeper
/// chain are refused at the send that passes it (`limit.steps_depth`). It
/// is the depth the test harness's server host holds a call to
/// (`nux-machine-harness`'s `MAX_CALL_DEPTH`), which a test there holds
/// equal to this.
pub const MAX_STEPS_DEPTH: usize = 8;

/// The number [`MAX_TEST_DEVICES`] is, written once: the constant and the
/// rule of `test.devices` both read it, so the rule says the number the
/// checker holds a test to.
macro_rules! max_test_devices {
    () => {
        4
    };
}
pub(crate) use max_test_devices;

/// How many devices one test plays the person on: the device its first
/// steps act on, when a step comes before its first `on` line, and each
/// device an `on` line names. The test runner plays at most this many
/// devices, as a fixed array (`nux-machine-harness`'s `MAX_CLIENTS`, which
/// is this constant). A test that names one past it is refused at that
/// name (`test.devices`).
pub const MAX_TEST_DEVICES: usize = max_test_devices!();

/// How many `let`s that wait for an answer the steps of every send of one
/// program hold together: each is a mutation of the server program, which
/// holds at most `primer_plan::limits::MAX_MUTATIONS` (`limit.steps_lets`).
pub const MAX_STEPS_AWAITED: usize = primer_plan::limits::MAX_MUTATIONS as usize;

/// How many lines the steps of one send are written as, across every
/// action they are cut into, each `if` a line and the answer a line. A
/// `let` that waits inside an `if` writes the lines after the `if` once for
/// each way of reaching them, so each such `if` may double what follows;
/// past this the send is refused (`limit.steps_size`), and the inner part
/// is moved to a send of its own.
pub const MAX_STEPS_LINES: usize = 1024;

/// How many rows one `for` in a view shows: the most a plan's `for` mounts
/// (`primer_plan::limits::MAX_ROWS`). A list written out on the `for` line
/// with more items is refused when checked (`limit.rows`); a list from
/// data has no length until it runs, and the machine holds it there.
pub const MAX_ROWS: usize = primer_plan::limits::MAX_ROWS as usize;

/// The largest file an Experience holds, in MB of 2^20 bytes, and in
/// bytes: the most the phone takes of one file (`asset.too_large`).
pub const MAX_ASSET_MB: u64 = 32;
pub const MAX_ASSET_BYTES: u64 = MAX_ASSET_MB << 20;

/// The most the files an Experience's views show hold together, in MB and
/// in bytes: the most the phone takes of them all (`asset.too_large`).
pub const MAX_ASSETS_MB: u64 = 128;
pub const MAX_ASSETS_BYTES: u64 = MAX_ASSETS_MB << 20;

/// The widest and the tallest a picture is, in pixels: the most the
/// phone's reader takes on a side (`asset.too_large`).
pub const MAX_PICTURE_SIDE: u32 = 8_192;

/// The most pixels one picture holds: the phone's reader decodes a
/// picture into four bytes a pixel, at most 64 MB (`asset.too_large`).
pub const MAX_PICTURE_PIXELS: u64 = 16 << 20;
