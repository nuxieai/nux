//! Forms an author brings from other languages, in one table, the
//! reader's places that look one up: a character that starts no token
//! ([`character`]), a mark in an expression or a type ([`mark`]), a line
//! where a declaration belongs ([`declaration`]) and a line of an action
//! ([`step`]); and the checker's four: a name nothing declares
//! ([`name`]), a type ([`type_named`]), a tag ([`tag`]) and an
//! attribute's name ([`attribute`]).
//!
//! Nothing in the table is ever accepted: each row is a form Nux does not
//! have, refused with its own id, a message that quotes the form and gives
//! the rule in a clause, and what to write instead.
//!
//! **What an edit is.** An edit is the Nux spelling of the form that
//! was written, nothing more.
//!
//! 1. It is given only when the form, by its own characters and the place
//!    the reader found it (the row's [`Found`] and [`Side`]), has exactly
//!    one Nux spelling. Nothing else on the line, above it or under it is
//!    read to decide.
//! 2. Putting it in place removes this refusal: the same form is no longer
//!    at that place, and the text put there is not itself a form of the
//!    table.
//! 3. It promises nothing about the rest of the line or the lines under
//!    it. Another mistake on the same line is reported by the next
//!    compile, as with any refusal.
//! 4. It claims nothing about what the form means in another language;
//!    the row's rule says what Nux means, and where that is known to
//!    differ from the habit, how.
//! 5. Where a form has two candidate spellings, or its spelling depends on
//!    anything outside the form, there is no edit, and the fix names the
//!    Nux form or forms.
//!
//! Each kind of edit ([`Write`]) says why its form has one spelling.
//!
//! An edit of a name, by the same contract, is decided by the checker
//! from the word written and the names its place can take, in
//! `check/near.rs`.
//!
//! Each row is also a kind ([`Foreign::kind`]): its id, rule, general fix
//! and its wrong and right programs are read through the one machinery of
//! [`crate::refusals`], by the renderers and by the row test alike.
//!
//! A lookup of the reader's runs only where the reader has already refused
//! a line and would give its general answer, in place of that answer, so a
//! program that reads cleanly never reaches one. Each looks at the one
//! line it was handed, a bounded number of times, and reads nothing again:
//! no lookup starts a reading, so none starts another lookup.
//!
//! A lookup of the checker's is handed one word and its place, and runs
//! only after the checker's own lookup has found nothing the program
//! declares by that word, where it would give its general answer: a name
//! or a type the author declared is never a form of the table. So a
//! correct program pays for no lookup of the table except at an
//! attribute's name, which is looked up for each attribute that is not an
//! event or `id`, because that place has no general refusal. Each
//! lookup is a binary search of [`INDEX`], the checker's rows sorted by
//! place and form as the crate compiles, so it costs a few comparisons of
//! the word whatever the table's length, and it copies no text until it
//! finds a row.

use crate::hashed::HashSet;
use crate::lines::Line;
use crate::refusals::{Edit, File, Kind, Remedy, Stage, Unit, main, tested, wrong, wrong_in, wrong_with};
use crate::syntax::{Chooser, Pos, Refused, Span, along, count};
use crate::tokens::{Placed, Token, in_name, leading_name, name_length, past_skipped, skipped};
use crate::words;

/// What the rows of `img` and `Image` say to write.
const IMAGE_FIX: &str = "Write `image` with the file's path in the folder: `image \"assets/hero.jpg\"`.";

/// A row of the table: a form from another language, where the reader
/// meets it, what Nux writes instead, and how a refusal of it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Foreign {
    /// What is written: `===`, `function`, `;`. A form of more than one
    /// word or mark is written with a space where the author may write
    /// one: `else if`, `() =>`.
    pub form: &'static str,
    /// The places of the reader that look it up.
    pub found: &'static [Found],
    /// Where the form stands, when that tells it from another row's form
    /// of the same characters.
    pub side: Side,
    /// What Nux writes in its place; empty when Nux writes nothing there.
    pub nux: &'static str,
    /// How the edit is made, when the compiler knows the exact text.
    pub write: Write,
    /// What a refusal of it says, at every place it is met: the form, that
    /// Nux has no such form, and the rule in a clause.
    pub message: &'static str,
    /// The fix with the program's own names in it, where the reader has
    /// them: `{name}` is the name written after the form, `{rest}` what
    /// follows the form on its line. Empty when the kind's fix says all.
    pub named: &'static str,
    /// The first words of lines after it, at its indent, that belong to the
    /// same form from the other language (a `try`'s `catch`). They are not
    /// refused again.
    pub follows: &'static [&'static str],
    /// The row as a kind: its id, under `foreign.`, its rule, its general
    /// fix, and its wrong and right programs.
    pub kind: Kind,
}

/// One of the places of the reader or the checker that looks a form up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// A character that starts no token, or a `#` or `--` that is not
    /// Nux's.
    Character,
    /// A mark where an expression's form takes something else.
    Mark,
    /// A mark where a type starts, or straight after a type, where the
    /// form takes something else: `[` in `[Product]`, `<` in
    /// `Array<Product>`. Looked up with the marks of [`Found::Mark`]. The
    /// row's side is the place alone, as the type reader reads, with no
    /// reading of spaces: [`Side::BeforeValue`] where the type starts,
    /// [`Side::AfterValue`] straight after it.
    TypeMark,
    /// The first word of a line where a declaration belongs.
    Declaration,
    /// The first word of a line of an action.
    Step,
    /// The first words of a step of a test.
    TestStep,
    /// A name anywhere on a step of a test: what another language's test
    /// calls to check what it found.
    Matcher,
    /// A name read as a value, called, or run on a line of an action, that
    /// nothing in reach declares.
    Name,
    /// A name written as a type that no type in reach has, and no value
    /// either.
    Type,
    /// A tag of a view that is not one of the language's tags and that
    /// nothing in reach declares.
    Tag,
    /// An attribute's name that is not an event or an `id`.
    Attribute,
    /// The first word of a line of a view.
    View,
    /// The head of a line of a `keyframes` block that is no frame's time.
    FrameHead,
}

impl Found {
    /// Whether the reader looks forms up at this place; the others are
    /// the checker's.
    pub const fn reader(self) -> bool {
        matches!(self, Found::Character | Found::Mark | Found::TypeMark | Found::Declaration | Found::Step | Found::TestStep | Found::Matcher | Found::View | Found::FrameHead)
    }
}

/// Where a form stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Anywhere.
    Any,
    /// Straight after a value: `plans[0]!`.
    AfterValue,
    /// Not straight after a value: `!busy`, `= .annual`. A mark in an
    /// expression also has a name straight after it; a mark of a type
    /// stands where the type starts ([`Found::TypeMark`]).
    BeforeValue,
    /// With nothing that carries on a word straight after it: `# note`.
    Alone,
    /// Straight after a value, with nothing after it on its line:
    /// `count--`.
    Ending,
}

/// How a refusal's edit is made, and exactly when it is given, by the
/// contract in this module's documentation: each kind below says why its
/// form has one Nux spelling where it is found. A character inside a
/// template's `${ }` is given none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write {
    /// No edit: the form has more than one Nux spelling, or its spelling
    /// depends on what is written around it, and the fix says what to
    /// write.
    Never,
    /// `nux` in place of the form, wherever the row's form is met: `~=` as
    /// `!=`, `===` as `==`, `!==` as `!=`. Nux has one equality, so each
    /// of these marks has one spelling. The row's rule says what that
    /// equality is. At the checker's places, a word with one Nux spelling
    /// where it stands: Nux has one lack of a value, `none`, so `null`
    /// and `nil` as a value are `none`; one type for each of true or
    /// false, text and numbers, so `bool` as a type is `boolean`, `String`
    /// is `string` and `int` is `number`; one tag for each of text and the
    /// three ways of laying elements out, so `span` as a tag is `text` and
    /// `VStack` is `column`; one
    /// event a press gives, so `onClick` as an attribute is `press`; and
    /// one an animation's end gives, so `onAnimationEnd` is `animationend`.
    Swap,
    /// `nux` in place of the form where the reader wanted exactly `nux` at
    /// that token: a `=>` where a `match` case takes `->`.
    Wanted,
    /// The form removed, with the spaces and tabs before it, when it ends
    /// a line of code: code before it on its line and nothing after it.
    /// `state count = 1;` as `state count = 1`. Nux ends a line where its
    /// text does, with no mark. A form that is all of its line is given
    /// none: what Nux writes there is no line at all.
    Last,
    /// Text quoted with `'`, closed on its line, quoted with `"`, when it
    /// holds no `"` and no `\`: text has one quote in Nux, and this text
    /// needs no escape in it.
    Requote,
    /// A comment from the form to this closing mark (none: to the end of
    /// the line), closed on that line and with nothing after it, as `//`
    /// and its text, where a comment may start: at the start of a line,
    /// past its indentation (the rule [`crate::lines`] reads comments by).
    /// Nux has one comment.
    Comment(&'static str),
}

/// A `{`, which opens a block in other languages. Nux's blocks are
/// indented.
pub(crate) const BLOCK_OPEN: char = '{';
/// A `}`, which closes a block in other languages.
pub(crate) const BLOCK_CLOSE: char = '}';
/// The most marks one form of the table spells.
const MOST_MARKS: usize = 3;

/// The table. Each row's id is unique across this table and
/// [`crate::refusals::ALL`]; the row test holds that every row's wrong
/// program is refused with its id at the place it marks, and its right
/// program compiles.
pub const TABLE: &[Foreign] = &[
    // A character that starts no token.
    Foreign {
        form: ";",
        found: &[Found::Character],
        side: Side::Any,
        nux: "",
        write: Write::Last,
        message: "Nux has no `;`; a line ends where its form ends",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.semicolon",
            unit: Unit::Place,
            rule: "A line of Nux ends where its form ends: no mark ends it, and each line holds one thing.",
            fix: "Remove the `;`. Two things are written on two lines.",
            wrong: wrong(main!("\
component App
  state count = 1;
"), ";", 0, Stage::Checking),
            right: main!("\
component App
  state count = 1
"),
        },
    },
    Foreign {
        form: "{",
        found: &[Found::Character],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `{`; a block is the lines indented beneath the line that opens it",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.open_brace",
            unit: Unit::File,
            rule: "Indentation is the only block syntax: a block is the lines indented two spaces beneath the line that opens it, and nothing closes it. A value that needs grouping is written in brackets.",
            fix: "Remove the braces: indent the block's lines two spaces beneath its first line, and write a value that needs grouping in brackets, `(value)`.",
            wrong: wrong(main!("\
component App
  state count = 1
  derive more = {count + 1}
"), "{", 0, Stage::Checking),
            right: main!("\
component App
  state count = 1
  derive more = (count + 1)
"),
        },
    },
    Foreign {
        form: "}",
        found: &[Found::Character],
        side: Side::Any,
        nux: "",
        write: Write::Last,
        message: "Nux has no `}`; a block ends where the lines indented beneath its first line end",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.close_brace",
            unit: Unit::File,
            rule: "Indentation is the only block syntax: a block ends where the lines indented beneath its first line end, and nothing closes it.",
            fix: "Remove the `}`.",
            wrong: wrong(main!("\
component App
  state count = 1
}
"), "}", 0, Stage::Checking),
            right: main!("\
component App
  state count = 1
"),
        },
    },
    Foreign {
        form: "'",
        found: &[Found::Character],
        side: Side::BeforeValue,
        nux: "\"",
        write: Write::Requote,
        message: "Nux has no `'` around text; text is quoted with `\"`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.single_quote",
            unit: Unit::Place,
            rule: "Text is written between double quotes, `\"text\"`, or between backticks as a template; a `'` quotes nothing.",
            fix: "Quote the text with `\"`, and write a `\"` inside it as `\\\"`.",
            wrong: wrong(main!("\
component App
  state name = 'Ada'
"), "'Ada'", 0, Stage::Checking),
            right: main!("\
component App
  state name = \"Ada\"
"),
        },
    },
    Foreign {
        form: "!",
        found: &[Found::Character],
        side: Side::BeforeValue,
        nux: "not",
        write: Write::Never,
        message: "Nux has no `!` before a value; `not` is a word, and binds looser than a comparison",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.bang_before_value",
            unit: Unit::Place,
            rule: "`not` turns a condition around. It is a word, and it takes everything up to the next `and` or `or`: `not a == b` is `not (a == b)`.",
            fix: "Write `not` in place of `!`, with what it applies to in brackets when that is more than one value: `not (a == b)`. Where one value fits, as in an attribute, bracket the whole: `disabled=(not ready)`.",
            wrong: wrong(main!("\
component App
  state lit = false
  derive dark = !lit
"), "!", 0, Stage::Checking),
            right: main!("\
component App
  state lit = false
  derive dark = not lit
"),
        },
    },
    Foreign {
        form: "!",
        found: &[Found::Character],
        side: Side::AfterValue,
        nux: "",
        write: Write::Never,
        message: "Nux has no `!` after a value; a value that may be `none` is taken apart with `match`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.bang_after_value",
            unit: Unit::Place,
            rule: "A value that may be `none` is never forced: a `match` takes it apart, `case some(v)` for the value and `case none` for what to use then.",
            fix: "Take it apart with `match`: `match name { case some(written) => written, case none => \"\" }`.",
            wrong: wrong(main!("\
component App
  state name: option<string> = none
  derive shown = name!
"), "!", 0, Stage::Checking),
            right: main!("\
component App
  state name: option<string> = none
  derive shown = match name { case some(written) => written, case none => \"\" }
"),
        },
    },
    Foreign {
        form: "&&",
        found: &[Found::Character],
        side: Side::Any,
        nux: "and",
        write: Write::Never,
        message: "Nux has no `&&`; `and` joins two conditions",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.double_ampersand",
            unit: Unit::Place,
            rule: "Two conditions are joined with the words `and` and `or`, and `and` binds tighter than `or`.",
            fix: "Where `&&` joins two conditions, write `and` in its place: `if open and ready`. Where it gives the second value when the first holds, write `?` and `:`: `failed ? \"Try again\" : \"\"`.",
            wrong: wrong(main!("\
component App
  state lit = true
  state open = true
  derive both = lit && open
"), "&&", 0, Stage::Checking),
            right: main!("\
component App
  state lit = true
  state open = true
  derive both = lit and open
"),
        },
    },
    Foreign {
        form: "||",
        found: &[Found::Character],
        side: Side::Any,
        nux: "or",
        write: Write::Never,
        message: "Nux has no `||`; `or` joins two conditions, and a `match` gives a value for when one is `none`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.double_pipe",
            unit: Unit::Place,
            rule: "Two conditions are joined with the words `and` and `or`, and `or` binds looser than `and`. A value to use when another is `none` is given in a `match`'s `case none`.",
            fix: "Where `||` joins two conditions, write `or` in its place: `if closed or done`. Where it gives a value to use when the first is `none`, take it apart with `match`: `match name { case some(written) => written, case none => \"Guest\" }`.",
            wrong: wrong(main!("\
component App
  state lit = true
  state open = true
  derive either = lit || open
"), "||", 0, Stage::Checking),
            right: main!("\
component App
  state lit = true
  state open = true
  derive either = lit or open
"),
        },
    },
    Foreign {
        form: "~=",
        found: &[Found::Character],
        side: Side::Any,
        nux: "!=",
        write: Write::Swap,
        message: "Nux has no `~=`; `!=` asks whether two values differ",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.tilde_equals",
            unit: Unit::Place,
            rule: "`!=` asks whether two values of one type differ, and `==` whether they are the same.",
            fix: "Write `!=` in place of `~=`.",
            wrong: wrong(main!("\
component App
  state count = 1
  derive other = count ~= 2
"), "~=", 0, Stage::Checking),
            right: main!("\
component App
  state count = 1
  derive other = count != 2
"),
        },
    },
    Foreign {
        form: "#",
        found: &[Found::Character],
        side: Side::Alone,
        nux: "//",
        write: Write::Comment(""),
        message: "Nux has no `#` comment; a comment is a line of its own that starts with `//`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.hash_comment",
            unit: Unit::Place,
            rule: "A comment is a line of its own that starts with `//`, kept with the line below it; `#` starts a color.",
            fix: "Start the comment with `//`, on a line of its own above what it describes.",
            wrong: wrong(main!("\
component App
  # how many
  state count = 1
"), "# how many", 0, Stage::Checking),
            right: main!("\
component App
  // how many
  state count = 1
"),
        },
    },
    Foreign {
        form: "<!--",
        found: &[Found::Character],
        side: Side::Any,
        nux: "//",
        write: Write::Comment("-->"),
        message: "Nux has no `<!-- -->` comment; a comment is a line of its own that starts with `//`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.angle_comment",
            unit: Unit::Place,
            rule: "A comment is a line of its own that starts with `//`, kept with the line below it.",
            fix: "Start the comment with `//`, on a line of its own above what it describes, and leave out the `-->`.",
            wrong: wrong(main!("\
component App
  <!-- how many -->
  state count = 1
"), "<!-- how many -->", 0, Stage::Checking),
            right: main!("\
component App
  // how many
  state count = 1
"),
        },
    },
    Foreign {
        form: "--",
        found: &[Found::Character],
        side: Side::Ending,
        nux: "-",
        write: Write::Never,
        message: "Nux has no `--` after a name; a state is changed by writing its new value: `n = n - 1`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.double_minus",
            unit: Unit::Place,
            rule: "An action changes a state by writing its new value with `=`, worked out from the values the action started with: `count = count - 1`.",
            fix: "Write the state's new value: `count = count - 1`.",
            wrong: wrong(main!("\
component App
  state count = 1
  action down
    count--
"), "--", 0, Stage::Checking),
            right: main!("\
component App
  state count = 1
  action down
    count = count - 1
"),
        },
    },
    // A mark in an expression.
    Foreign {
        form: "===",
        found: &[Found::Mark],
        side: Side::Any,
        nux: "==",
        write: Write::Swap,
        message: "Nux has no `===`; `==` compares two values of one type",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.strict_equals",
            unit: Unit::Place,
            rule: "`==` compares two values of one type by their contents: numbers by value, text by its characters, lists item by item in order, and shapes and maps part by part; an optional equals `none` only when it holds none. An action is compared only with `none`, and comparing values of two types is refused, so Nux has one equality.",
            fix: "Write `==` in place of `===`.",
            wrong: wrong(main!("\
component App
  state count = 1
  derive one = count === 1
"), "===", 0, Stage::Checking),
            right: main!("\
component App
  state count = 1
  derive one = count == 1
"),
        },
    },
    Foreign {
        form: "!==",
        found: &[Found::Mark],
        side: Side::Any,
        nux: "!=",
        write: Write::Swap,
        message: "Nux has no `!==`; `!=` asks whether two values of one type differ",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.strict_not_equals",
            unit: Unit::Place,
            rule: "`!=` asks whether two values of one type differ by their contents, as `==` compares them: lists item by item, shapes and maps part by part. Comparing values of two types is refused, so Nux has one equality.",
            fix: "Write `!=` in place of `!==`.",
            wrong: wrong(main!("\
component App
  state count = 1
  derive other = count !== 1
"), "!==", 0, Stage::Checking),
            right: main!("\
component App
  state count = 1
  derive other = count != 1
"),
        },
    },
    Foreign {
        form: "+=",
        found: &[Found::Mark],
        side: Side::Any,
        nux: "+",
        write: Write::Never,
        message: "Nux has no `+=`; a state is changed by writing its new value: `n = n + 1`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.plus_equals",
            unit: Unit::Place,
            rule: "An action changes a state by writing its new value with `=`, worked out from the values the action started with: `count = count + 1`.",
            fix: "Write the state's new value: `count = count + 1`.",
            wrong: wrong(main!("\
component App
  state count = 0
  action up
    count += 2
"), "+=", 0, Stage::Checking),
            right: main!("\
component App
  state count = 0
  action up
    count = count + 2
"),
        },
    },
    Foreign {
        form: "-=",
        found: &[Found::Mark],
        side: Side::Any,
        nux: "-",
        write: Write::Never,
        message: "Nux has no `-=`; a state is changed by writing its new value: `n = n - 1`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.minus_equals",
            unit: Unit::Place,
            rule: "An action changes a state by writing its new value with `=`, worked out from the values the action started with: `count = count - 1`.",
            fix: "Write the state's new value: `count = count - 1`.",
            wrong: wrong(main!("\
component App
  state count = 9
  action down
    count -= 2
"), "-=", 0, Stage::Checking),
            right: main!("\
component App
  state count = 9
  action down
    count = count - 2
"),
        },
    },
    Foreign {
        form: "++",
        found: &[Found::Mark],
        side: Side::Any,
        nux: "+",
        write: Write::Never,
        message: "Nux has no `++`; a state is changed by writing its new value: `n = n + 1`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.double_plus",
            unit: Unit::Place,
            rule: "An action changes a state by writing its new value with `=`, worked out from the values the action started with: `count = count + 1`.",
            fix: "Write the state's new value: `count = count + 1`.",
            wrong: wrong(main!("\
component App
  state count = 0
  action up
    count++
"), "++", 0, Stage::Checking),
            right: main!("\
component App
  state count = 0
  action up
    count = count + 1
"),
        },
    },
    Foreign {
        form: "..",
        found: &[Found::Mark],
        side: Side::Any,
        nux: "`${}`",
        write: Write::Never,
        message: "Nux has no `..`; text is joined in a template: `` `Hi ${name}` ``",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.double_dot",
            unit: Unit::Place,
            rule: "Text is joined by writing it as a template between backticks, with each value inside `${ }`; no mark joins two texts.",
            fix: "Write the text as a template between backticks, each value inside `${ }`: `` `Hi ${name}` ``.",
            wrong: wrong(main!("\
component App
  state name = \"Ada\"
  derive hello = \"Hi \" .. name
"), "..", 0, Stage::Checking),
            right: main!("\
component App
  state name = \"Ada\"
  derive hello = `Hi ${name}`
"),
        },
    },
    Foreign {
        form: "() =>",
        found: &[Found::Mark],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `() =>`; what runs later is an `action`, handed on by its name or as the call itself",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.arrow_function",
            unit: Unit::Place,
            rule: "What runs later is an `action`, handed on as it is written: by its name, `press=close`, or as the call itself, `close=exit`; nothing wraps it in a function, and a prop that takes one has the type `action`.",
            fix: "Leave out `() =>`: hand on the action's name, `press=close`, or the call itself, `close=exit`. A prop that takes one has the type `action`.",
            wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=() => leave)

component Home
  props
    close: action
"), "() =>", 0, Stage::Checking),
            right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
"),
        },
    },
    Foreign {
        form: ".",
        found: &[Found::Mark],
        side: Side::BeforeValue,
        nux: "",
        write: Write::Never,
        message: "Nux has no `.` before an enum's value; the value is quoted text",
        named: "Write the value as quoted text, `\"{name}\"`, without the `.`.",
        follows: &[],
        kind: Kind {
            id: "foreign.leading_dot",
            unit: Unit::Place,
            rule: "An enum's value is quoted text, `\"annual\"`; nothing comes before it.",
            fix: "Write the value as quoted text, without the `.`.",
            wrong: wrong(main!("\
component App
  state level: enum<\"low\", \"high\"> = .low
"), ".", 0, Stage::Checking),
            right: main!("\
component App
  state level: enum<\"low\", \"high\"> = \"low\"
"),
        },
    },
    Foreign {
        form: "/*",
        found: &[Found::Mark, Found::Declaration, Found::Step],
        side: Side::Any,
        nux: "//",
        write: Write::Comment("*/"),
        message: "Nux has no `/* */` comment; a comment is a line of its own that starts with `//`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.slash_star_comment",
            unit: Unit::Place,
            rule: "A comment is a line of its own that starts with `//`, kept with the line below it.",
            fix: "Start the comment with `//`, on a line of its own above what it describes, and leave out the `*/`.",
            wrong: wrong(main!("\
component App
  /* how many */
  state count = 1
"), "/* how many */", 0, Stage::Checking),
            right: main!("\
component App
  // how many
  state count = 1
"),
        },
    },
    // The first word of a line where a declaration belongs.
    Foreign {
        form: "function",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "action",
        write: Write::Never,
        message: "Nux has no `function`; what changes state is an `action`, and a value worked out from others a `derive`",
        named: "Write `action {name}` for what changes state, or `derive {name} = …` for a value worked out from others; a function of its arguments is a `fn` at the top of a file.",
        follows: &[],
        kind: Kind {
            id: "foreign.function_keyword",
            unit: Unit::Place,
            rule: "What changes state is an `action`, declared in a component with its lines indented beneath it; a value worked out from others is a `derive`, and a function of its arguments a `fn` at the top of a file.",
            fix: "Write `action name` for what changes state, or `derive name = …` for a value worked out from others; a function of its arguments is a `fn` at the top of a file.",
            wrong: wrong(main!("\
component App
  state count = 0
  function reset()
    count = 0
"), "function", 0, Stage::Checking),
            right: main!("\
component App
  state count = 0
  action reset
    count = 0
"),
        },
    },
    Foreign {
        form: "func",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "action",
        write: Write::Never,
        message: "Nux has no `func`; what changes state is an `action`, and a value worked out from others a `derive`",
        named: "Write `action {name}` for what changes state, or `derive {name} = …` for a value worked out from others; a function of its arguments is a `fn` at the top of a file.",
        follows: &[],
        kind: Kind {
            id: "foreign.func_keyword",
            unit: Unit::Place,
            rule: "What changes state is an `action`, declared in a component with its lines indented beneath it; a value worked out from others is a `derive`, and a function of its arguments a `fn` at the top of a file.",
            fix: "Write `action name` for what changes state, or `derive name = …` for a value worked out from others; a function of its arguments is a `fn` at the top of a file.",
            wrong: wrong(main!("\
component App
  state count = 0
  func reset()
    count = 0
"), "func", 0, Stage::Checking),
            right: main!("\
component App
  state count = 0
  action reset
    count = 0
"),
        },
    },
    Foreign {
        form: "def",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "action",
        write: Write::Never,
        message: "Nux has no `def`; what changes state is an `action`, and a value worked out from others a `derive`",
        named: "Write `action {name}` for what changes state, or `derive {name} = …` for a value worked out from others; a function of its arguments is a `fn` at the top of a file.",
        follows: &[],
        kind: Kind {
            id: "foreign.def_keyword",
            unit: Unit::Place,
            rule: "What changes state is an `action`, declared in a component with its lines indented beneath it; a value worked out from others is a `derive`, and a function of its arguments a `fn` at the top of a file.",
            fix: "Write `action name` for what changes state, or `derive name = …` for a value worked out from others; a function of its arguments is a `fn` at the top of a file.",
            wrong: wrong(main!("\
component App
  state count = 0
  def reset():
    count = 0
"), "def", 0, Stage::Checking),
            right: main!("\
component App
  state count = 0
  action reset
    count = 0
"),
        },
    },
    Foreign {
        form: "const",
        found: &[Found::Declaration, Found::Step],
        side: Side::Any,
        nux: "derive",
        write: Write::Never,
        message: "Nux has no `const`; a value worked out from others is a `derive`, kept up to date as they change",
        named: "Write `derive {name} = …`, in a component or at the top of a file.",
        follows: &[],
        kind: Kind {
            id: "foreign.const_keyword",
            unit: Unit::Place,
            rule: "A value worked out from others is a `derive`: it is kept up to date as they change, and nothing writes it. A value an action changes is a `state`.",
            fix: "Write `derive name = …`, in a component or at the top of a file.",
            wrong: wrong(main!("\
component App
  state count = 1
  const double = count * 2
"), "const", 0, Stage::Checking),
            right: main!("\
component App
  state count = 1
  derive double = count * 2
"),
        },
    },
    Foreign {
        form: "var",
        found: &[Found::Declaration, Found::Step],
        side: Side::Any,
        nux: "state",
        write: Write::Never,
        message: "Nux has no `var`; a value an action changes is a `state`",
        named: "Write `state {name} = …`, in a component.",
        follows: &[],
        kind: Kind {
            id: "foreign.var_keyword",
            unit: Unit::Place,
            rule: "A value an action changes is a `state`, declared in a component with the value it starts with; a value worked out from others is a `derive`.",
            fix: "Write `state name = …`, in a component.",
            wrong: wrong(main!("\
component App
  var count = 1
"), "var", 0, Stage::Checking),
            right: main!("\
component App
  state count = 1
"),
        },
    },
    Foreign {
        form: "local",
        found: &[Found::Declaration, Found::Step],
        side: Side::Any,
        nux: "state",
        write: Write::Never,
        message: "Nux has no `local`; a value an action changes is a `state`, one worked out from others a `derive`, and a name from another file comes in with `use`",
        named: "Write `state {name} = …` or `derive {name} = …` in a component, or `use {name} from \"path\"` at the top of a file.",
        follows: &[],
        kind: Kind {
            id: "foreign.local_keyword",
            unit: Unit::Place,
            rule: "A value an action changes is a `state` and one worked out from others a `derive`, each declared in a component; `use` brings in a name from another file.",
            fix: "Write `state name = …` or `derive name = …` in a component, or `use Name from \"path\"` at the top of a file.",
            wrong: wrong(main!("\
component App
  local count = 1
"), "local", 0, Stage::Checking),
            right: main!("\
component App
  state count = 1
"),
        },
    },
    Foreign {
        form: "class",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "component",
        write: Write::Never,
        message: "Nux has no `class`; a part of an Experience with its own state and view is a `component`",
        named: "Write `component {name}` with its members indented beneath it, or `shape {name}` for a record of named fields.",
        follows: &[],
        kind: Kind {
            id: "foreign.class_keyword",
            unit: Unit::Place,
            rule: "A part of an Experience with its own state, actions and view is a `component`, and a record of named fields is a `shape`; both are declared at the top of a file.",
            fix: "Write `component Name` with its members indented beneath it, or `shape Name` for a record of named fields.",
            wrong: wrong(main!("\
class App
  state count = 1
"), "class", 0, Stage::Reading),
            right: main!("\
component App
  state count = 1
"),
        },
    },
    Foreign {
        form: "struct",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "component",
        write: Write::Never,
        message: "Nux has no `struct`; a part of an Experience with its own state and view is a `component`, and a record of named fields a `shape`",
        named: "Write `component {name}` with its members indented beneath it, or `shape {name}` for a record of named fields.",
        follows: &[],
        kind: Kind {
            id: "foreign.struct_keyword",
            unit: Unit::Place,
            rule: "A part of an Experience with its own state, actions and view is a `component`, and a record of named fields is a `shape`; both are declared at the top of a file.",
            fix: "Write `component Name` with its members indented beneath it, or `shape Name` for a record of named fields.",
            wrong: wrong(main!("\
struct App
  state count = 1
"), "struct", 0, Stage::Reading),
            right: main!("\
component App
  state count = 1
"),
        },
    },
    Foreign {
        form: "interface",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "shape",
        write: Write::Never,
        message: "Nux has no `interface`; a record of named fields is a `shape`",
        named: "Write `shape {name}`, with a `name: type` field on each line beneath it.",
        follows: &[],
        kind: Kind {
            id: "foreign.interface_keyword",
            unit: Unit::Place,
            rule: "A record of named fields is a `shape`, declared at the top of a file with a `name: type` field on each line beneath it; a set of text values is an `enum<…>`, written where it is used.",
            fix: "Write `shape Name`, with a `name: type` field on each line beneath it.",
            wrong: wrong(main!("\
interface Plan
  price: string

component App
"), "interface", 0, Stage::Reading),
            right: main!("\
shape Plan
  price: string

component App
"),
        },
    },
    Foreign {
        form: "form",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "shape",
        write: Write::Never,
        message: "`form` is not a word of Nux. A form is a `shape` with its rules after each field's type: `email: string  required  format=\"email\"`.",
        named: "Write `shape {name}`, with a `name: type` field on each line beneath it and its rules after the type, such as `email: string  required`.",
        follows: &[],
        kind: Kind {
            id: "foreign.form_keyword",
            unit: Unit::Place,
            rule: "What the person fills in is a `shape`, declared at the top of a file with a `name: type` field on each line beneath it, and each field's rules after its type: `required`, `min=`, `max=` and `format=`.",
            fix: "Write `shape Name`, with a `name: type` field on each line beneath it and its rules after the type.",
            wrong: wrong(main!("\
form Intake
  email: string  required

component App
  state intake: Intake = Intake(email=\"\")
  derive ready = valid(intake)
"), "form", 0, Stage::Reading),
            right: main!("\
shape Intake
  email: string  required

component App
  state intake: Intake = Intake(email=\"\")
  derive ready = valid(intake)
"),
        },
    },
    Foreign {
        form: "schema",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "shape",
        write: Write::Never,
        message: "`schema` is not a word of Nux. A form is a `shape` with its rules after each field's type: `email: string  required  format=\"email\"`.",
        named: "Write `shape {name}`, with a `name: type` field on each line beneath it and its rules after the type, such as `email: string  required`.",
        follows: &[],
        kind: Kind {
            id: "foreign.schema_keyword",
            unit: Unit::Place,
            rule: "What the person fills in is a `shape`, declared at the top of a file with a `name: type` field on each line beneath it, and each field's rules after its type: `required`, `min=`, `max=` and `format=`.",
            fix: "Write `shape Name`, with a `name: type` field on each line beneath it and its rules after the type.",
            wrong: wrong(main!("\
schema Intake
  email: string  required

component App
  state intake: Intake = Intake(email=\"\")
  derive ready = valid(intake)
"), "schema", 0, Stage::Reading),
            right: main!("\
shape Intake
  email: string  required

component App
  state intake: Intake = Intake(email=\"\")
  derive ready = valid(intake)
"),
        },
    },
    Foreign {
        form: "type",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "enum<…>",
        write: Write::Never,
        message: "Nux has no `type` declaration; a set of text values is written where it is used, inside `enum<` and `>`, and a record of named fields is a `shape`",
        named: "Write the values inside `enum<` and `>` where the type is used, each in quotes, or `shape {name}` with a `name: type` field on each line beneath it.",
        follows: &[],
        kind: Kind {
            id: "foreign.type_keyword",
            unit: Unit::Place,
            rule: "A set of text values is written where it is used, `enum<\"low\", \"high\">`, and a record of named fields is a `shape`; no type is declared as another's name.",
            fix: "Write the values inside `enum<` and `>` where the type is used, each in quotes, or `shape Name` with a `name: type` field on each line beneath it.",
            wrong: wrong(main!("\
type Level = \"low\" | \"high\"

component App
"), "type", 0, Stage::Reading),
            right: main!("\
component App
  state level: enum<\"low\", \"high\"> = \"low\"
"),
        },
    },
    Foreign {
        form: "import",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "use",
        write: Write::Never,
        message: "Nux has no `import`; `use` brings in names from another file",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.import_keyword",
            unit: Unit::Place,
            rule: "`use` brings names in from another file of the Experience, by its path from the Experience's folder without `.pr`, or from a library under `nuxie/`: `use Plan from \"plans\"`.",
            fix: "Write `use Name from \"path\"`, the path from the Experience's folder, without `./` or `.pr`.",
            wrong: wrong(&[
                File { path: "main.pr", text: "\
import Level from \"levels\"

component App
  state level = Level(low=1)
" },
                File { path: "levels.pr", text: "\
shape Level
  low: number
" },
            ], "import", 0, Stage::Checking),
            right: &[
                File { path: "main.pr", text: "\
use Level from \"levels\"

component App
  state level = Level(low=1)
" },
                File { path: "levels.pr", text: "\
shape Level
  low: number
" },
            ],
        },
    },
    Foreign {
        form: "from",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "use",
        write: Write::Never,
        message: "Nux has no `from … import`; `use` brings in names from another file",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.from_import",
            unit: Unit::Place,
            rule: "`use` brings names in from another file of the Experience, by its path from the Experience's folder without `.pr`, or from a library under `nuxie/`: `use Plan from \"plans\"`.",
            fix: "Write `use Name from \"path\"`, the path from the Experience's folder, without `./` or `.pr`.",
            wrong: wrong(&[
                File { path: "main.pr", text: "\
from \"levels\" import Level

component App
  state level = Level(low=1)
" },
                File { path: "levels.pr", text: "\
shape Level
  low: number
" },
            ], "from", 0, Stage::Checking),
            right: &[
                File { path: "main.pr", text: "\
use Level from \"levels\"

component App
  state level = Level(low=1)
" },
                File { path: "levels.pr", text: "\
shape Level
  low: number
" },
            ],
        },
    },
    Foreign {
        form: "export",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `export`; every declaration at the top of a file can be brought in with `use`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.export_keyword",
            unit: Unit::Place,
            rule: "Every declaration at the top of a file can be brought into another file with `use`; nothing marks it as shared.",
            fix: "Leave out `export`.",
            wrong: wrong(main!("\
export component App
  state count = 1
"), "export", 0, Stage::Reading),
            right: main!("\
component App
  state count = 1
"),
        },
    },
    Foreign {
        form: "async",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `async`; an action never waits, and the answer to a call lands in a `mutation`, whose `then` runs once it lands",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.async_keyword",
            unit: Unit::Place,
            rule: "An action never waits: each line runs at once. A call's answer lands in a `mutation` of the root, `send bought = purchase(plan)`, and the mutation's `then` runs once it lands.",
            fix: "Leave out `async`.",
            wrong: wrong(main!("\
component App
  state count = 0
  async action reset
    count = 0
"), "async", 0, Stage::Checking),
            right: main!("\
component App
  state count = 0
  action reset
    count = 0
"),
        },
    },
    Foreign {
        form: "end",
        found: &[Found::Declaration],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `end`; a block ends where the lines indented beneath its first line end",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.end_keyword",
            unit: Unit::Place,
            rule: "Indentation is the only block syntax: a block ends where the lines indented beneath its first line end, and nothing closes it.",
            fix: "Remove the `end`.",
            wrong: wrong(main!("\
component App
  state count = 1
  end
"), "end", 0, Stage::Checking),
            right: main!("\
component App
  state count = 1
"),
        },
    },
    // The first word of a line of an action.
    Foreign {
        form: "return",
        found: &[Found::Step, Found::Name],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `return`; an action runs every line, and ends after its last",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.return_keyword",
            unit: Unit::Place,
            rule: "An action runs each of its lines once, in order, and ends after its last; lines that run only sometimes go under an `if` and its `else`.",
            fix: "Leave out `return`. Put lines that run only sometimes under an `if`, and the others under its `else`.",
            wrong: wrong(main!("\
component App
  action leave
    return exit
"), "return", 0, Stage::Checking),
            right: main!("\
component App
  action leave
    exit
"),
        },
    },
    Foreign {
        form: "await",
        found: &[Found::Step],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `await`; an action never waits, and the answer to a call lands in a `mutation`, whose `then` runs once it lands",
        named: "Leave out `await`: send into a mutation, `send name = {rest}`, and read the answer in the mutation's `then`.",
        follows: &[],
        kind: Kind {
            id: "foreign.await_keyword",
            unit: Unit::Place,
            rule: "An action never waits: each line runs at once. A call's answer lands in a `mutation` of the root, `send bought = purchase(plan)`, and the action that reads it is the mutation's `then`: `mutation bought: Purchase  then after_purchase`.",
            fix: "Leave out `await`: write `send name = call(…)` into a mutation, and read the answer in the mutation's `then`.",
            wrong: wrong(main!("\
shape Pong
  ok: boolean

send client ping(): Pong

component App
  mutation pong: Pong  then done
  action check
    await ping()
  action done
    exit
"), "await", 0, Stage::Checking),
            right: main!("\
shape Pong
  ok: boolean

send client ping(): Pong

component App
  mutation pong: Pong  then done
  action check
    send pong = ping()
  action done
    exit
"),
        },
    },
    Foreign {
        form: "try",
        found: &[Found::Step],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `try`; a call that brings no answer leaves `failed(…)` true for its mutation, and `failure(…)` says why",
        named: "",
        follows: &["catch", "finally", "except"],
        kind: Kind {
            id: "foreign.try_keyword",
            unit: Unit::Place,
            rule: "Nothing in an action throws: a call that brings no answer leaves `failed(m)` true for the mutation it was sent into, and `failure(m)` says why, which a view, a `derive` or an action reads.",
            fix: "Leave out `try` and `catch`: send into a mutation on a line of its own, and read `failed(…)` where the failure matters.",
            wrong: wrong(main!("\
shape Pong
  ok: boolean

send client ping(): Pong

component App
  mutation pong: Pong
  action check
    try
      send pong = ping()
    catch
      exit
"), "try", 0, Stage::Checking),
            right: main!("\
shape Pong
  ok: boolean

send client ping(): Pong

component App
  mutation pong: Pong
  action check
    send pong = ping()
"),
        },
    },
    Foreign {
        form: "catch",
        found: &[Found::Step],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `catch`; a call that brings no answer leaves `failed(…)` true for its mutation, and `failure(…)` says why",
        named: "",
        follows: &["catch", "finally"],
        kind: Kind {
            id: "foreign.catch_keyword",
            unit: Unit::Place,
            rule: "Nothing in an action throws: a call that brings no answer leaves `failed(m)` true for the mutation it was sent into, and `failure(m)` says why, which a view, a `derive` or an action reads.",
            fix: "Leave out `catch`, and read `failed(…)` of the mutation where the failure matters.",
            wrong: wrong(main!("\
shape Pong
  ok: boolean

send client ping(): Pong

component App
  mutation pong: Pong
  action check
    send pong = ping()
    catch
      exit
"), "catch", 0, Stage::Checking),
            right: main!("\
shape Pong
  ok: boolean

send client ping(): Pong

component App
  mutation pong: Pong
  action check
    send pong = ping()
"),
        },
    },
    Foreign {
        form: "throw",
        found: &[Found::Step],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `throw`; nothing in an action fails, and what went wrong is a state an action writes",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.throw_keyword",
            unit: Unit::Place,
            rule: "Nothing in an action throws or fails: what went wrong is a state an action writes, and the view shows it.",
            fix: "Write a state that says what went wrong, and show it in a view.",
            wrong: wrong(main!("\
component App
  state failed = false
  action fail
    throw \"failed\"
"), "throw", 0, Stage::Checking),
            right: main!("\
component App
  state failed = false
  action fail
    failed = true
"),
        },
    },
    Foreign {
        form: "this.",
        found: &[Found::Step],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `this.`; a state of the component is named on its own",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.this_dot",
            unit: Unit::Place,
            rule: "Inside a component, its own states, derives, props and actions are named on their own, `failed`; nothing names the component itself.",
            fix: "Leave out `this.`.",
            wrong: wrong(main!("\
component App
  state lit = false
  action flip
    this.lit = true
"), "this.", 0, Stage::Checking),
            right: main!("\
component App
  state lit = false
  action flip
    lit = true
"),
        },
    },
    Foreign {
        form: "self.",
        found: &[Found::Step],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `self.`; a state of the component is named on its own",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.self_dot",
            unit: Unit::Place,
            rule: "Inside a component, its own states, derives, props and actions are named on their own, `failed`; nothing names the component itself.",
            fix: "Leave out `self.`.",
            wrong: wrong(main!("\
component App
  state lit = false
  action flip
    self.lit = true
"), "self.", 0, Stage::Checking),
            right: main!("\
component App
  state lit = false
  action flip
    lit = true
"),
        },
    },
    Foreign {
        form: "for",
        found: &[Found::Step],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `for` in an action; an action runs each of its lines once, with no loops",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.for_keyword",
            unit: Unit::Place,
            rule: "An action has no loops: it runs each of its lines once, in order, and writes each state at most once.",
            fix: "Write the state's new value once, worked out from the values the action started with.",
            wrong: wrong(main!("\
component App
  state count = 0
  action add
    for step in steps
      count = count + 1
"), "for", 0, Stage::Checking),
            right: main!("\
component App
  state count = 0
  action add
    count = count + 1
"),
        },
    },
    Foreign {
        form: "while",
        found: &[Found::Step],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `while` in an action; an action runs each of its lines once, with no loops",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.while_keyword",
            unit: Unit::Place,
            rule: "An action has no loops: it runs each of its lines once, in order, and writes each state at most once.",
            fix: "Write the state's new value once, worked out from the values the action started with.",
            wrong: wrong(main!("\
component App
  state count = 0
  action add
    while count < 3
      count = count + 1
"), "while", 0, Stage::Checking),
            right: main!("\
component App
  state count = 0
  action add
    count = count + 1
"),
        },
    },
    Foreign {
        form: "elif",
        found: &[Found::Step],
        side: Side::Any,
        nux: "else",
        write: Write::Never,
        message: "Nux has no `elif`; a further condition is written `else if`",
        named: "Write `else if {rest}`.",
        follows: &["elif", words::ELSE],
        kind: Kind {
            id: "foreign.elif_keyword",
            unit: Unit::Place,
            rule: "`else` comes straight after an `if` block at the same indent; a further condition is written `else if`, with its lines indented beneath it.",
            fix: "Write `else if` and the condition.",
            wrong: wrong(main!("\
component App
  state level = 1
  action step
    if level == 1
      level = 2
    elif level == 2
      level = 3
"), "elif", 0, Stage::Checking),
            right: main!("\
component App
  state level = 1
  action step
    if level == 1
      level = 2
    else if level == 2
      level = 3
"),
        },
    },
    Foreign {
        form: "switch",
        found: &[Found::Step],
        side: Side::Any,
        nux: "if",
        write: Write::Never,
        message: "Nux has no `switch`; choose with `if` and `else if`, comparing `{rest}` with each value",
        named: "Write `if {rest} == {case}` in place of `switch {rest}` and its first `case`, and `else if` for each case after it.",
        follows: &[],
        kind: Kind {
            id: "foreign.switch_keyword",
            unit: Unit::Place,
            rule: "A choice by value is `if` and `else if`, each comparing the value with one of its values, with the lines it runs beneath it, and `else` for the rest; inside a value it is `c ? a : b`. A `match` chooses by whether a value that may be `none` is there.",
            fix: "Write `if`, comparing the value with the first case's, in place of `switch` and its first `case`, and `else if` with the next comparison for each case after it, each with its lines beneath it.",
            wrong: wrong(main!("\
component App
  state level: enum<\"low\", \"high\"> = \"low\"
  state loud = false
  action pick
    switch level
      case high: loud = true
"), "switch", 0, Stage::Checking),
            right: main!("\
component App
  state level: enum<\"low\", \"high\"> = \"low\"
  state loud = false
  action pick
    if level == \"high\"
      loud = true
    else
      loud = false
"),
        },
    },
    // Forms from other languages the reader meets: a mark of a union, a
    // mark where a type starts or straight after one, and a line of an
    // action.
    Foreign {
        form: "@keyframes",
        found: &[Found::Character],
        side: Side::Alone,
        nux: "",
        write: Write::Never,
        message: "Nux has no `@keyframes`; a block of keys is `keyframes` and its name at the top of a file, its frames indented beneath it",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.at_keyframes",
            unit: Unit::Place,
            rule: "A `keyframes` block is a declaration at the top of a file: the word `keyframes` and the block's name, then each frame on a line of its own beneath it, as `50% opacity=0.4`, or the quoted `id` of each element it moves, with that element's frames beneath it.",
            fix: "Write `keyframes` and the block's name, and beneath it each frame on a line of its own, as `50% opacity=0.4`.",
            wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

@keyframes breathe
  50% opacity=0.4

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      text \"Saving…\" animation=\"breathe 1.6s ease-in-out infinite\"
      button press=close
        text \"Close\"
"), "@keyframes", 0, Stage::Reading),
            right: main!("\
routes nav
  home \"/\"

event client started()

keyframes breathe
  50% opacity=0.4

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      text \"Saving…\" animation=\"breathe 1.6s ease-in-out infinite\"
      button press=close
        text \"Close\"
"),
        },
    },
    // A frame's head.
    Foreign {
        form: "#",
        found: &[Found::FrameHead],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `#` selector; a heading names an element by its `id`, in quotes",
        named: "Write the heading `\"{name}\"`, the element's `id` in quotes.",
        follows: &[],
        kind: Kind {
            id: "foreign.id_selector",
            unit: Unit::Place,
            rule: "A heading in a `keyframes` block names an element by its `id`, in quotes, alone on its line with its frames beneath it: `\"badge\"`. `#` starts a color.",
            fix: "Write the element's `id` in quotes, as `\"badge\"`.",
            wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes arrive
  \"title\"
    0ms opacity=0
    300ms opacity=1
  #close
    0ms opacity=0
    450ms opacity=1

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column animation=\"arrive\"
      text \"Saving…\" id=\"title\"
      button id=\"close\" press=close
        text \"Close\"
"), "#", 0, Stage::Checking),
            right: main!("\
routes nav
  home \"/\"

event client started()

keyframes arrive
  \"title\"
    0ms opacity=0
    300ms opacity=1
  \"close\"
    0ms opacity=0
    450ms opacity=1

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column animation=\"arrive\"
      text \"Saving…\" id=\"title\"
      button id=\"close\" press=close
        text \"Close\"
"),
        },
    },
    Foreign {
        form: "|",
        found: &[Found::Character],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `|`; a value that may be `none` is an `option<T>`, and `or` joins two conditions",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.single_pipe",
            unit: Unit::Place,
            rule: "A type has no unions: a value that may be `none` has the type `option<T>`, as `option<string>`, and any other value has one type. Two conditions are joined with the word `or`.",
            fix: "Write `option<T>` for a value that may be `none`, as `option<string>`, and `or` between two conditions.",
            wrong: wrong(main!("\
component App
  state picked: string | none = none
"), "|", 0, Stage::Checking),
            right: main!("\
component App
  state picked: option<string> = none
"),
        },
    },
    Foreign {
        form: "[",
        found: &[Found::TypeMark],
        side: Side::BeforeValue,
        nux: "",
        write: Write::Never,
        message: "Nux has no `[` around a type; a list's type is the type it holds followed by `[]`",
        named: "Write `{name}[]`.",
        follows: &[],
        kind: Kind {
            id: "foreign.bracketed_type",
            unit: Unit::Place,
            rule: "A list's type is the type of what it holds followed by `[]`, as `string[]` or `Product[]`; no brackets go around a type.",
            fix: "Write the type the list holds followed by `[]`, as `string[]`.",
            wrong: wrong(main!("\
component App
  state names: [string] = []
"), "[", 0, Stage::Checking),
            right: main!("\
component App
  state names: string[] = []
"),
        },
    },
    Foreign {
        form: "<svg",
        found: &[Found::View],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `<svg>` markup; a drawing is an `svg` line with each part on a line of its own indented beneath it",
        named: "",
        follows: &["<"],
        kind: Kind {
            id: "foreign.svg_markup",
            unit: Unit::Place,
            rule: "A drawing is an `svg` line with its parts on the lines indented beneath it, each part a tag and its attributes, with no `<`, `>` or closing tag: `svg viewBox=\"0 0 24 24\" width=24`, then `path d=\"M4 12 L20 12\" stroke=\"ink\"` beneath it.",
            fix: "Write the `svg` and each part as a line of its own, with no `<`, `/>` or closing tag, its attributes as they are, the parts indented under the `svg`.",
            wrong: wrong(main!("\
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
    column
      <svg viewBox=\"0 0 24 24\" width=\"24\">
        <circle cx=\"12\" cy=\"12\" r=\"10\" fill=\"#f97316\"/>
      </svg>
      text \"Ready\"
"), "<svg", 0, Stage::Checking),
            right: main!("\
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
    column
      svg viewBox=\"0 0 24 24\" width=24
        circle cx=12 cy=12 r=10 fill=#f97316
      text \"Ready\"
"),
        },
    },
    Foreign {
        form: "<",
        found: &[Found::TypeMark],
        side: Side::AfterValue,
        nux: "",
        write: Write::Never,
        message: "Nux has no `<` after a type; a list's type is `T[]`, and a map's is `map(K, V)`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.angle_type",
            unit: Unit::Place,
            rule: "Only `enum<…>` and `option<…>` take `<` and `>`: a list's type is the type it holds followed by `[]`, as `string[]`, a value that may be `none` is an `option<T>`, and a map is `map(enum<\"low\", \"high\">, Product)`.",
            fix: "Write a list as `T[]`, a value that may be `none` as `option<T>`, and a map as `map(K, V)`.",
            wrong: wrong(main!("\
component App
  state names: Array<string> = []
"), "<", 0, Stage::Checking),
            right: main!("\
component App
  state names: string[] = []
"),
        },
    },
    Foreign {
        form: "(",
        found: &[Found::TypeMark],
        side: Side::BeforeValue,
        nux: "",
        write: Write::Never,
        message: "Nux has no `(` in a type; a prop that runs an action is an `action`, or an `action(T)` that receives a `T`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.function_type",
            unit: Unit::Place,
            rule: "A type is a name, not a function's form: a prop that takes an action has the type `action`, or `action(T)` when the action receives a `T`; brackets do not group a type.",
            fix: "Write `action`, or `action(T)` for an action that receives a `T`.",
            wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action choose(name: string)
    exit
  view
    for e in stack(nav) key=e.id
      Home(pick=choose)

component Home
  props
    pick: (name: string) => void
  view
    text \"Plans\"
"), "(", 6, Stage::Checking),
            right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action choose(name: string)
    exit
  view
    for e in stack(nav) key=e.id
      Home(pick=choose)

component Home
  props
    pick: action(string)
  view
    text \"Plans\"
"),
        },
    },
    Foreign {
        form: "console.",
        found: &[Found::Step],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `console`; a program writes nothing out, and a `test` checks what it does",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.console",
            unit: Unit::Place,
            rule: "A program shows what it holds only in a view: no line writes text out as it runs, and a `test` block checks what the program does.",
            fix: "Leave out the line. Show the value in a view, or check it in a `test`.",
            wrong: wrong(main!("\
component App
  state count = 1
  action add
    count = count + 1
    console.log(count)
"), "console.", 0, Stage::Checking),
            right: main!("\
component App
  state count = 1
  action add
    count = count + 1
"),
        },
    },
    // The first words of a step of a test, and a name anywhere on one.
    Foreign {
        form: "expect shown",
        found: &[Found::TestStep],
        side: Side::Any,
        nux: "expect has",
        write: Write::Never,
        message: "Nux has no `expect shown`; `expect has` says an element is there on the component on top",
        named: "Write `expect has {rest}`.",
        follows: &[],
        kind: Kind {
            id: "foreign.expect_shown",
            unit: Unit::Place,
            rule: "A test says an element is there with `expect has \"id\"`, and that it is not with `expect missing \"id\"`: there means on the component on top, on the showing side of every `if` above it.",
            fix: "Write `expect has` and the element's `id` in quotes.",
            wrong: wrong_in(tested!("\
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

component Home
  view
    text \"Welcome\" id=\"title\"
", "\
test \"it welcomes\"
  event started
  expect shown \"title\"
"), "main.test", "expect shown", 0, Stage::Checking),
            right: tested!("\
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

component Home
  view
    text \"Welcome\" id=\"title\"
", "\
test \"it welcomes\"
  event started
  expect has \"title\"
"),
        },
    },
    Foreign {
        form: "expect visible",
        found: &[Found::TestStep],
        side: Side::Any,
        nux: "expect has",
        write: Write::Never,
        message: "Nux has no `expect visible`; `expect has` says an element is there on the component on top",
        named: "Write `expect has {rest}`.",
        follows: &[],
        kind: Kind {
            id: "foreign.expect_visible",
            unit: Unit::Place,
            rule: "A test says an element is there with `expect has \"id\"`, and that it is not with `expect missing \"id\"`: there means on the component on top, on the showing side of every `if` above it.",
            fix: "Write `expect has` and the element's `id` in quotes.",
            wrong: wrong_in(tested!("\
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

component Home
  view
    text \"Welcome\" id=\"title\"
", "\
test \"it welcomes\"
  event started
  expect visible \"title\"
"), "main.test", "expect visible", 0, Stage::Checking),
            right: tested!("\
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

component Home
  view
    text \"Welcome\" id=\"title\"
", "\
test \"it welcomes\"
  event started
  expect has \"title\"
"),
        },
    },
    Foreign {
        form: "expect hidden",
        found: &[Found::TestStep],
        side: Side::Any,
        nux: "expect missing",
        write: Write::Never,
        message: "Nux has no `expect hidden`; `expect missing` says an element is not there on the component on top",
        named: "Write `expect missing {rest}`.",
        follows: &[],
        kind: Kind {
            id: "foreign.expect_hidden",
            unit: Unit::Place,
            rule: "A test says an element is not there with `expect missing \"id\"`: not on the component on top, or on the side of an `if` that is not showing.",
            fix: "Write `expect missing` and the element's `id` in quotes.",
            wrong: wrong_in(tested!("\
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

component Home
  view
    text \"Welcome\" id=\"title\"
", "\
test \"it welcomes\"
  expect hidden \"title\"
  event started
"), "main.test", "expect hidden", 0, Stage::Checking),
            right: tested!("\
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

component Home
  view
    text \"Welcome\" id=\"title\"
", "\
test \"it welcomes\"
  expect missing \"title\"
  event started
"),
        },
    },
    Foreign {
        form: "expect tree has",
        found: &[Found::TestStep],
        side: Side::Any,
        nux: "expect has",
        write: Write::Never,
        message: "Nux has no `expect tree has`; `expect has` says an element is there on the component on top, found by its `id`",
        named: "Write `expect has {rest}`.",
        follows: &[],
        kind: Kind {
            id: "foreign.expect_tree_has",
            unit: Unit::Place,
            rule: "A test finds an element by its `id` alone, on the component on top: `expect has \"id\"`.",
            fix: "Write `expect has` and the element's `id` in quotes.",
            wrong: wrong_in(tested!("\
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

component Home
  view
    text \"Welcome\" id=\"title\"
", "\
test \"it welcomes\"
  event started
  expect tree has \"title\"
"), "main.test", "expect tree has", 0, Stage::Checking),
            right: tested!("\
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

component Home
  view
    text \"Welcome\" id=\"title\"
", "\
test \"it welcomes\"
  event started
  expect has \"title\"
"),
        },
    },
    Foreign {
        form: "expect event",
        found: &[Found::TestStep],
        side: Side::Any,
        nux: "expect sent",
        write: Write::Never,
        message: "Nux has no `expect event`; `expect sent` names a send the Experience made, by the send's name, and any of the fields it carried",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.expect_event",
            unit: Unit::Place,
            rule: "A test says the Experience made a send with `expect sent`, the send's name as it is declared, not in quotes, and any of the fields it carried, `name=value`: `expect sent exposed name=\"headline\"`.",
            fix: "Write `expect sent`, the name of a send in reach, and any of its fields as `name=value`.",
            wrong: wrong_in(tested!("\
event client started()

send server shown(name: string)

component App
  on started
    leave
  action leave
    shown(name=\"intro\")
    exit
", "\
test \"it is counted\"
  event started
  expect event \"shown\"
"), "main.test", "expect event", 0, Stage::Checking),
            right: tested!("\
event client started()

send server shown(name: string)

component App
  on started
    leave
  action leave
    shown(name=\"intro\")
    exit
", "\
test \"it is counted\"
  event started
  expect sent shown name=\"intro\"
"),
        },
    },
    Foreign {
        form: "expect queued",
        found: &[Found::TestStep],
        side: Side::Any,
        nux: "expect sent",
        write: Write::Never,
        message: "Nux has no `expect queued`; `expect sent` names a send with no answer type that the Experience made, by its name, and any of the fields it carried",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.expect_queued",
            unit: Unit::Place,
            rule: "A test says the Experience made a send with no answer type with `expect sent`, the send's name as it is declared, not in quotes, and any of the fields it carried, `name=value`: `expect sent post_message channel=\"#sales\"`.",
            fix: "Write `expect sent`, the name of a send in reach, and any of its fields as `name=value`.",
            wrong: wrong_in(tested!("\
event client started()

send server notify(kind: string)

component App
  on started
    remind
  action remind
    notify(kind=\"reminder\")
    exit
", "\
test \"a reminder goes out\"
  event started
  expect queued notify kind=\"reminder\"
"), "main.test", "expect queued", 0, Stage::Checking),
            right: tested!("\
event client started()

send server notify(kind: string)

component App
  on started
    remind
  action remind
    notify(kind=\"reminder\")
    exit
", "\
test \"a reminder goes out\"
  event started
  expect sent notify kind=\"reminder\"
"),
        },
    },
    Foreign {
        form: "expect tracked",
        found: &[Found::TestStep],
        side: Side::Any,
        nux: "expect sent",
        write: Write::Never,
        message: "Nux has no `expect tracked`; `expect sent` names a send the Experience made, by the send's name, and any of the fields it carried",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.expect_tracked",
            unit: Unit::Place,
            rule: "A test says the Experience made a send with `expect sent`, the send's name as it is declared, not in quotes, and any of the fields it carried, `name=value`: `expect sent exposed name=\"headline\"`.",
            fix: "Write `expect sent`, the name of a send in reach, and any of its fields as `name=value`.",
            wrong: wrong_in(tested!("\
event client started()

send server shown(name: string)

component App
  on started
    leave
  action leave
    shown(name=\"intro\")
    exit
", "\
test \"it is counted\"
  event started
  expect tracked \"shown\"
"), "main.test", "expect tracked", 0, Stage::Checking),
            right: tested!("\
event client started()

send server shown(name: string)

component App
  on started
    leave
  action leave
    shown(name=\"intro\")
    exit
", "\
test \"it is counted\"
  event started
  expect sent shown name=\"intro\"
"),
        },
    },
    Foreign {
        form: "assert",
        found: &[Found::TestStep],
        side: Side::Any,
        nux: "expect",
        write: Write::Never,
        message: "Nux has no `assert`; a step of a test says what must be true with `expect`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.assert_step",
            unit: Unit::Place,
            rule: "A step of a test that says what must be true starts with `expect`: `expect route`, `expect state`, `expect text`, `expect has` or `expect missing`, and what it reads.",
            fix: "Write the step with `expect` and what it reads, such as `expect text \"title\" == \"Welcome\"`.",
            wrong: wrong_in(tested!("\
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

component Home
  view
    text \"Welcome\" id=\"title\"
", "\
test \"it welcomes\"
  event started
  assert text \"title\" == \"Welcome\"
"), "main.test", "assert", 0, Stage::Checking),
            right: tested!("\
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

component Home
  view
    text \"Welcome\" id=\"title\"
", "\
test \"it welcomes\"
  event started
  expect text \"title\" == \"Welcome\"
"),
        },
    },
    Foreign {
        form: "toHaveText",
        found: &[Found::Matcher],
        side: Side::Any,
        nux: "expect text",
        write: Write::Never,
        message: "Nux has no `toHaveText`; `expect text` names the element by its `id`, then `==` and the words it shows",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.to_have_text",
            unit: Unit::Place,
            rule: "A test reads the words an element shows with `expect text \"id\" == \"words\"`: the element by its `id`, then the words, written out in quotes.",
            fix: "Write `expect text`, the element's `id` in quotes, `==` and the words it shows in quotes.",
            wrong: wrong_in(tested!("\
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

component Home
  view
    text \"Welcome\" id=\"title\"
", "\
test \"it welcomes\"
  event started
  expect \"title\" toHaveText \"Welcome\"
"), "main.test", "toHaveText", 0, Stage::Checking),
            right: tested!("\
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

component Home
  view
    text \"Welcome\" id=\"title\"
", "\
test \"it welcomes\"
  event started
  expect text \"title\" == \"Welcome\"
"),
        },
    },
    // A name nothing in reach declares, read as a value, called or run
    // on a line: the checker looks it up.
    Foreign {
        form: "null",
        found: &[Found::Name],
        side: Side::Any,
        nux: "none",
        write: Write::Swap,
        message: "Nux has no `null`; the lack of a value is `none`, and an `option<T>` is a value that may be `none`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.null",
            unit: Unit::Place,
            rule: "The lack of a value is written `none`, in lower case, and only a value whose type is `option<T>` may be `none`; every other value always has one.",
            fix: "Write `none`.",
            wrong: wrong(main!("\
component App
  state picked: option<string> = null
"), "null", 0, Stage::Checking),
            right: main!("\
component App
  state picked: option<string> = none
"),
        },
    },
    Foreign {
        form: "nil",
        found: &[Found::Name],
        side: Side::Any,
        nux: "none",
        write: Write::Swap,
        message: "Nux has no `nil`; the lack of a value is `none`, and an `option<T>` is a value that may be `none`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.nil",
            unit: Unit::Place,
            rule: "The lack of a value is written `none`, in lower case, and only a value whose type is `option<T>` may be `none`; every other value always has one.",
            fix: "Write `none`.",
            wrong: wrong(main!("\
component App
  state picked: option<string> = none
  derive empty = picked == nil
"), "nil", 0, Stage::Checking),
            right: main!("\
component App
  state picked: option<string> = none
  derive empty = picked == none
"),
        },
    },
    Foreign {
        form: "validate",
        found: &[Found::Name],
        side: Side::Any,
        nux: "valid",
        write: Write::Swap,
        message: "Nux has no `validate`; whether a value passes its shape's rules is `valid(intake)`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.validate",
            unit: Unit::Place,
            rule: "Whether a value passes every rule on its shape's fields is `valid(intake)`, a `boolean`.",
            fix: "Write `valid`.",
            wrong: wrong(main!("\
shape Intake
  email: string  required  format=\"email\"

component App
  state intake: Intake = Intake(email=\"\")
  derive ready = validate(intake)
"), "validate", 0, Stage::Checking),
            right: main!("\
shape Intake
  email: string  required  format=\"email\"

component App
  state intake: Intake = Intake(email=\"\")
  derive ready = valid(intake)
"),
        },
    },
    Foreign {
        form: "is_valid",
        found: &[Found::Name],
        side: Side::Any,
        nux: "valid",
        write: Write::Swap,
        message: "Nux has no `is_valid`; whether a value passes its shape's rules is `valid(intake)`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.is_valid",
            unit: Unit::Place,
            rule: "Whether a value passes every rule on its shape's fields is `valid(intake)`, a `boolean`.",
            fix: "Write `valid`.",
            wrong: wrong(main!("\
shape Intake
  email: string  required  format=\"email\"

component App
  state intake: Intake = Intake(email=\"\")
  derive ready = is_valid(intake)
"), "is_valid", 0, Stage::Checking),
            right: main!("\
shape Intake
  email: string  required  format=\"email\"

component App
  state intake: Intake = Intake(email=\"\")
  derive ready = valid(intake)
"),
        },
    },
    Foreign {
        form: "isValid",
        found: &[Found::Name],
        side: Side::Any,
        nux: "valid",
        write: Write::Swap,
        message: "Nux has no `isValid`; whether a value passes its shape's rules is `valid(intake)`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.is_valid_camel",
            unit: Unit::Place,
            rule: "Whether a value passes every rule on its shape's fields is `valid(intake)`, a `boolean`.",
            fix: "Write `valid`.",
            wrong: wrong(main!("\
shape Intake
  email: string  required  format=\"email\"

component App
  state intake: Intake = Intake(email=\"\")
  derive ready = isValid(intake)
"), "isValid", 0, Stage::Checking),
            right: main!("\
shape Intake
  email: string  required  format=\"email\"

component App
  state intake: Intake = Intake(email=\"\")
  derive ready = valid(intake)
"),
        },
    },
    Foreign {
        form: "errors",
        found: &[Found::Name],
        side: Side::Any,
        nux: "problem",
        write: Write::Never,
        message: "Nux has no `errors`; the first rule a field breaks is `problem(intake.email)`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.errors",
            unit: Unit::Place,
            rule: "The first rule a field's value breaks is `problem(intake.email)`, the rule's name as a text or `none`; it reads one field, and `valid(intake)` reads the whole value.",
            fix: "Write `problem(intake.email)` for one field, or `valid(intake)` for the whole value.",
            wrong: wrong(main!("\
shape Intake
  email: string  required  format=\"email\"

component App
  state intake: Intake = Intake(email=\"\")
  derive wrong = errors(intake)
"), "errors", 0, Stage::Checking),
            right: main!("\
shape Intake
  email: string  required  format=\"email\"

component App
  state intake: Intake = Intake(email=\"\")
  derive wrong = problem(intake.email)
"),
        },
    },
    Foreign {
        form: "now",
        found: &[Found::Name],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `now`; how long ago a moment was is `since(moment)`, worked out at the time of each event",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.now",
            unit: Unit::Place,
            rule: "Nux reads no clock as a value: `since(moment)` is how long ago a moment was, and `since(fact)` how long ago a fact last became true, each worked out at the time of the event that reads it.",
            fix: "Write `since(last_seen)` in place of `now - last_seen`.",
            wrong: wrong(main!("\
resource client opened: moment

component App
  derive gone = now - opened
"), "now", 0, Stage::Checking),
            right: main!("\
resource client opened: moment

component App
  derive gone = since(opened)
"),
        },
    },
    Foreign {
        form: "undefined",
        found: &[Found::Name],
        side: Side::Any,
        nux: "none",
        write: Write::Swap,
        message: "Nux has no `undefined`; the lack of a value is `none`, and an `option<T>` is a value that may be `none`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.undefined",
            unit: Unit::Place,
            rule: "The lack of a value is written `none`, in lower case, and only a value whose type is `option<T>` may be `none`; every other value always has one.",
            fix: "Write `none`.",
            wrong: wrong(main!("\
component App
  state count: option<number> = undefined
"), "undefined", 0, Stage::Checking),
            right: main!("\
component App
  state count: option<number> = none
"),
        },
    },
    Foreign {
        form: "None",
        found: &[Found::Name],
        side: Side::Any,
        nux: "none",
        write: Write::Swap,
        message: "Nux has no `None`; the lack of a value is `none`, and an `option<T>` is a value that may be `none`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_none",
            unit: Unit::Place,
            rule: "The lack of a value is written `none`, in lower case, and only a value whose type is `option<T>` may be `none`; every other value always has one.",
            fix: "Write `none`.",
            wrong: wrong(main!("\
component App
  state picked: option<string> = None
"), "None", 0, Stage::Checking),
            right: main!("\
component App
  state picked: option<string> = none
"),
        },
    },
    Foreign {
        form: "True",
        found: &[Found::Name],
        side: Side::Any,
        nux: "true",
        write: Write::Swap,
        message: "Nux has no `True`; the two booleans are `true` and `false`, in lower case",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_true",
            unit: Unit::Place,
            rule: "The two values of a `boolean` are `true` and `false`, written in lower case.",
            fix: "Write `true`.",
            wrong: wrong(main!("\
component App
  state open = True
"), "True", 0, Stage::Checking),
            right: main!("\
component App
  state open = true
"),
        },
    },
    Foreign {
        form: "False",
        found: &[Found::Name],
        side: Side::Any,
        nux: "false",
        write: Write::Swap,
        message: "Nux has no `False`; the two booleans are `true` and `false`, in lower case",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_false",
            unit: Unit::Place,
            rule: "The two values of a `boolean` are `true` and `false`, written in lower case.",
            fix: "Write `false`.",
            wrong: wrong(main!("\
component App
  state open = False
"), "False", 0, Stage::Checking),
            right: main!("\
component App
  state open = false
"),
        },
    },
    Foreign {
        form: "navigate",
        found: &[Found::Name],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "`navigate` is not a call in Nux; a route is presented with `nav = push(nav, path(\"<route>\"))`",
        named: "Write `nav = push(nav, path(\"{name}\"))`.",
        follows: &[],
        kind: Kind {
            id: "foreign.navigate",
            unit: Unit::Place,
            rule: "A route of the root's `routes` is presented with `nav = push(nav, path(\"<route>\"))`, a line of one of the root's actions; a component the root shows runs one through an action prop the root hands it.",
            fix: "Write `nav = push(nav, path(\"<route>\"))`.",
            wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    start
  action start
    navigate(home)
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Welcome\"
"), "navigate", 0, Stage::Checking),
            right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    start
  action start
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "setTimeout",
        found: &[Found::Name],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `setTimeout`; an action that runs later is run by a task in the root",
        named: "Declare a task in the root: `task later  when due` with `after(6h, {name})` beneath it.",
        follows: &[],
        kind: Kind {
            id: "foreign.set_timeout",
            unit: Unit::Place,
            rule: "No line of an action waits: an action that runs later is run by a task in the root.",
            fix: "Declare a task in the root: `task later  when due` with `after(6h, remind)` beneath it.",
            wrong: wrong(main!("\
component App
  state due = false
  action remind
    due = false
  action close
    due = true
    setTimeout(remind, 6h)
"), "setTimeout", 0, Stage::Checking),
            right: main!("\
component App
  state due = false
  task later  when due
    after(6h, remind)
  action remind
    due = false
  action close
    due = true
"),
        },
    },
    Foreign {
        form: "setInterval",
        found: &[Found::Name],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `setInterval`; an action that runs again and again is run by a task with `every`",
        named: "`task tick  when running` with `every(1m, {name})` beneath it.",
        follows: &[],
        kind: Kind {
            id: "foreign.set_interval",
            unit: Unit::Place,
            rule: "An action that runs again and again is run by a task with `every`.",
            fix: "`task tick  when running` with `every(1m, step)` beneath it.",
            wrong: wrong(main!("\
component App
  state running = false
  state count = 0  persist
  action step
    count = count + 1
  action start
    running = true
    setInterval(step, 1m)
"), "setInterval", 0, Stage::Checking),
            right: main!("\
component App
  state running = false
  state count = 0  persist
  task tick  when running
    every(1m, step)
  action step
    count = count + 1
  action start
    running = true
"),
        },
    },
    Foreign {
        form: "debounce",
        found: &[Found::Name],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `debounce`; a pause after the last change is a task with a key",
        named: "`task settle  when name != asked  key=name` with `after(300ms, {name})` beneath it.",
        follows: &[],
        kind: Kind {
            id: "foreign.debounce",
            unit: Unit::Place,
            rule: "A pause after the last change is a task with a key.",
            fix: "`task settle  when name != asked  key=name` with `after(300ms, ask)` beneath it.",
            wrong: wrong(main!("\
component App
  state name = \"\"
  state asked = \"\"
  action ask
    asked = name
  action set_name(value: string)
    name = value
    debounce(ask, 300ms)
"), "debounce", 0, Stage::Checking),
            right: main!("\
component App
  state name = \"\"
  state asked = \"\"
  task settle  when name != asked  key=name
    after(300ms, ask)
  action ask
    asked = name
  action set_name(value: string)
    name = value
"),
        },
    },
    Foreign {
        form: "useState",
        found: &[Found::Name],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `useState`; a value that changes is a `state` of its component",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.use_state",
            unit: Unit::Place,
            rule: "A value that changes is a `state`, declared in its component as `state name = value` and written only by that component's actions.",
            fix: "Declare `state name = value` in the component, and write it in an action.",
            wrong: wrong(main!("\
component App
  derive count = useState(0)
"), "useState", 0, Stage::Checking),
            right: main!("\
component App
  state count = 0
"),
        },
    },
    Foreign {
        form: "print",
        found: &[Found::Name],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `print`; a program writes nothing out, and a `test` checks what it does",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.print",
            unit: Unit::Place,
            rule: "A program shows what it holds only in a view: no line writes text out as it runs, and a `test` block checks what the program does.",
            fix: "Leave out the line. Show the value in a view, or check it in a `test`.",
            wrong: wrong(main!("\
component App
  state count = 1
  action add
    count = count + 1
    print(count)
"), "print", 0, Stage::Checking),
            right: main!("\
component App
  state count = 1
  action add
    count = count + 1
"),
        },
    },
    // A name written as a type that no type or value in reach has.
    Foreign {
        form: "bool",
        found: &[Found::Type],
        side: Side::Any,
        nux: "boolean",
        write: Write::Swap,
        message: "Nux has no `bool`; a true or false value is a `boolean`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.bool_type",
            unit: Unit::Place,
            rule: "The type of `true` and `false` is `boolean`; the built-in types are written in lower case.",
            fix: "Write `boolean`.",
            wrong: wrong(main!("\
component App
  state busy: bool = false
"), "bool", 0, Stage::Checking),
            right: main!("\
component App
  state busy: boolean = false
"),
        },
    },
    Foreign {
        form: "Bool",
        found: &[Found::Type],
        side: Side::Any,
        nux: "boolean",
        write: Write::Swap,
        message: "Nux has no `Bool`; a true or false value is a `boolean`, in lower case",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_bool",
            unit: Unit::Place,
            rule: "The type of `true` and `false` is `boolean`; the built-in types are written in lower case.",
            fix: "Write `boolean`.",
            wrong: wrong(main!("\
component App
  state busy: Bool = false
"), "Bool", 0, Stage::Checking),
            right: main!("\
component App
  state busy: boolean = false
"),
        },
    },
    Foreign {
        form: "Boolean",
        found: &[Found::Type],
        side: Side::Any,
        nux: "boolean",
        write: Write::Swap,
        message: "Nux has no `Boolean`; a true or false value is a `boolean`, in lower case",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_boolean",
            unit: Unit::Place,
            rule: "The type of `true` and `false` is `boolean`; the built-in types are written in lower case.",
            fix: "Write `boolean`.",
            wrong: wrong(main!("\
component App
  state busy: Boolean = false
"), "Boolean", 0, Stage::Checking),
            right: main!("\
component App
  state busy: boolean = false
"),
        },
    },
    Foreign {
        form: "String",
        found: &[Found::Type],
        side: Side::Any,
        nux: "string",
        write: Write::Swap,
        message: "Nux has no `String`; text is a `string`, in lower case",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_string",
            unit: Unit::Place,
            rule: "The type of text is `string`; the built-in types are written in lower case.",
            fix: "Write `string`.",
            wrong: wrong(main!("\
component App
  state title: String = \"Ada\"
"), "String", 0, Stage::Checking),
            right: main!("\
component App
  state title: string = \"Ada\"
"),
        },
    },
    Foreign {
        form: "int",
        found: &[Found::Type],
        side: Side::Any,
        nux: "number",
        write: Write::Swap,
        message: "Nux has no `int`; every number is a `number`, whole or not",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.int_type",
            unit: Unit::Place,
            rule: "Nux has one type of number, `number`, for whole numbers and fractions alike; the built-in types are written in lower case.",
            fix: "Write `number`.",
            wrong: wrong(main!("\
component App
  state count: int = 1
"), "int", 0, Stage::Checking),
            right: main!("\
component App
  state count: number = 1
"),
        },
    },
    Foreign {
        form: "Int",
        found: &[Found::Type],
        side: Side::Any,
        nux: "number",
        write: Write::Swap,
        message: "Nux has no `Int`; every number is a `number`, whole or not",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_int",
            unit: Unit::Place,
            rule: "Nux has one type of number, `number`, for whole numbers and fractions alike; the built-in types are written in lower case.",
            fix: "Write `number`.",
            wrong: wrong(main!("\
component App
  state count: Int = 1
"), "Int", 0, Stage::Checking),
            right: main!("\
component App
  state count: number = 1
"),
        },
    },
    Foreign {
        form: "float",
        found: &[Found::Type],
        side: Side::Any,
        nux: "number",
        write: Write::Swap,
        message: "Nux has no `float`; every number is a `number`, whole or not",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.float_type",
            unit: Unit::Place,
            rule: "Nux has one type of number, `number`, for whole numbers and fractions alike; the built-in types are written in lower case.",
            fix: "Write `number`.",
            wrong: wrong(main!("\
component App
  state count: float = 1
"), "float", 0, Stage::Checking),
            right: main!("\
component App
  state count: number = 1
"),
        },
    },
    Foreign {
        form: "double",
        found: &[Found::Type],
        side: Side::Any,
        nux: "number",
        write: Write::Swap,
        message: "Nux has no `double`; every number is a `number`, whole or not",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.double_type",
            unit: Unit::Place,
            rule: "Nux has one type of number, `number`, for whole numbers and fractions alike; the built-in types are written in lower case.",
            fix: "Write `number`.",
            wrong: wrong(main!("\
component App
  state count: double = 1
"), "double", 0, Stage::Checking),
            right: main!("\
component App
  state count: number = 1
"),
        },
    },
    Foreign {
        form: "Number",
        found: &[Found::Type],
        side: Side::Any,
        nux: "number",
        write: Write::Swap,
        message: "Nux has no `Number`; every number is a `number`, in lower case",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_number",
            unit: Unit::Place,
            rule: "Nux has one type of number, `number`, for whole numbers and fractions alike; the built-in types are written in lower case.",
            fix: "Write `number`.",
            wrong: wrong(main!("\
component App
  state count: Number = 1
"), "Number", 0, Stage::Checking),
            right: main!("\
component App
  state count: number = 1
"),
        },
    },
    Foreign {
        form: "void",
        found: &[Found::Type],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `void`; an action gives no value, and a prop that runs one is an `action`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.void_type",
            unit: Unit::Place,
            rule: "An action gives no value, so no type names nothing: a prop that takes an action has the type `action`, or `action(T)` when the action receives a `T`.",
            fix: "Write `action` for a prop that takes an action, or `action(T)` for one that receives a `T`.",
            wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(done=leave)

component Home
  props
    done: void
  view
    button press=done
      text \"Done\"
"), "void", 0, Stage::Checking),
            right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(done=leave)

component Home
  props
    done: action
  view
    button press=done
      text \"Done\"
"),
        },
    },
    Foreign {
        form: "any",
        found: &[Found::Type],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `any`; each value has one type, written where it is declared",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.any_type",
            unit: Unit::Place,
            rule: "Every value has one type, known where it is declared: a built-in type, a `shape`, a set of text values written in place, `enum<\"low\", \"high\">`, or one built from them.",
            fix: "Write the type the value has: `number`, `string`, `boolean`, a `shape` declared for it, or the values it holds inside `enum<` and `>`.",
            wrong: wrong(main!("\
component App
  state count: any = 1
"), "any", 0, Stage::Checking),
            right: main!("\
component App
  state count: number = 1
"),
        },
    },
    // A tag that is not the language's and that nothing in reach
    // declares.
    Foreign {
        form: "div",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `div`; elements are held by a `column`, a `row`, a `stack` or a `box`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.div_tag",
            unit: Unit::Place,
            rule: "Elements are laid out by the tag that holds them: a `column` stacks them down, a `row` lays them side by side, a `stack` lays one over another, and a `box` holds one.",
            fix: "Write `column`, `row`, `stack` or `box`, by how the elements inside are laid out.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      div
        text \"Welcome\"
"), "div", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      column
        text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "View",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `View`; elements are held by a `column`, a `row`, a `stack` or a `box`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_view",
            unit: Unit::Place,
            rule: "Elements are laid out by the tag that holds them: a `column` stacks them down, a `row` lays them side by side, a `stack` lays one over another, and a `box` holds one.",
            fix: "Write `column`, `row`, `stack` or `box`, by how the elements inside are laid out.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      View
        text \"Welcome\"
"), "View", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      column
        text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "span",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "text",
        write: Write::Swap,
        message: "Nux has no `span`; text is shown by `text`, and its look by its own attributes",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.span_tag",
            unit: Unit::Place,
            rule: "Text is shown by the `text` tag, with what it shows straight after it, `text \"Welcome\"`, and its look given by its own attributes.",
            fix: "Write `text`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      span \"Welcome\"
"), "span", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "p",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "text",
        write: Write::Swap,
        message: "Nux has no `p`; text is shown by `text`, and its look by its own attributes",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.p_tag",
            unit: Unit::Place,
            rule: "Text is shown by the `text` tag, with what it shows straight after it, `text \"Welcome\"`, and its look given by its own attributes.",
            fix: "Write `text`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      p \"Welcome\"
"), "p", 9, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "h1",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "text",
        write: Write::Swap,
        message: "Nux has no `h1`; text is shown by `text`, and its look by its own attributes",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.h1_tag",
            unit: Unit::Place,
            rule: "Text is shown by the `text` tag, with what it shows straight after it, `text \"Welcome\"`, and its look given by its own attributes.",
            fix: "Write `text`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      h1 \"Welcome\"
"), "h1", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "h2",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "text",
        write: Write::Swap,
        message: "Nux has no `h2`; text is shown by `text`, and its look by its own attributes",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.h2_tag",
            unit: Unit::Place,
            rule: "Text is shown by the `text` tag, with what it shows straight after it, `text \"Welcome\"`, and its look given by its own attributes.",
            fix: "Write `text`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      h2 \"Welcome\"
"), "h2", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "h3",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "text",
        write: Write::Swap,
        message: "Nux has no `h3`; text is shown by `text`, and its look by its own attributes",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.h3_tag",
            unit: Unit::Place,
            rule: "Text is shown by the `text` tag, with what it shows straight after it, `text \"Welcome\"`, and its look given by its own attributes.",
            fix: "Write `text`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      h3 \"Welcome\"
"), "h3", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "img",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `img`; a picture is an `image`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.img_tag",
            unit: Unit::Place,
            rule: "A picture is shown by the `image` tag, with the path of its file in the Experience's folder quoted straight after it: `image \"assets/hero.jpg\"`.",
            fix: IMAGE_FIX,
            wrong: wrong_with(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      img \"assets/hero.jpg\" width=320
"), crate::refusals::PICTURES, "img", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      image \"assets/hero.jpg\" width=320
"),
        },
    },
    Foreign {
        form: "a",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `a` tag; what is pressed is a `button`, whose `press` runs an action",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.anchor_tag",
            unit: Unit::Place,
            rule: "An element that is pressed is a `button`, and its `press` names the action it runs; nothing links to an address.",
            fix: "Write a `button` whose `press` names the action to run.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      a href=\"/more\"
        text \"More\"
"), "a", 12, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      button press=toggle
        text \"More\"
"),
        },
    },
    Foreign {
        form: "VStack",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "column",
        write: Write::Swap,
        message: "Nux has no `VStack`; elements stacked down are held by a `column`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.vertical_stack",
            unit: Unit::Place,
            rule: "Elements are laid out by the tag that holds them: a `column` stacks them down, a `row` lays them side by side, a `stack` lays one over another, and a `box` holds one.",
            fix: "Write `column`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      VStack
        text \"Welcome\"
"), "VStack", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      column
        text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "HStack",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "row",
        write: Write::Swap,
        message: "Nux has no `HStack`; elements side by side are held by a `row`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.horizontal_stack",
            unit: Unit::Place,
            rule: "Elements are laid out by the tag that holds them: a `column` stacks them down, a `row` lays them side by side, a `stack` lays one over another, and a `box` holds one.",
            fix: "Write `row`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      HStack
        text \"Welcome\"
"), "HStack", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      row
        text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "ZStack",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "stack",
        write: Write::Swap,
        message: "Nux has no `ZStack`; elements laid one over another are held by a `stack`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.layered_stack",
            unit: Unit::Place,
            rule: "Elements are laid out by the tag that holds them: a `column` stacks them down, a `row` lays them side by side, a `stack` lays one over another, and a `box` holds one.",
            fix: "Write `stack`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      ZStack
        text \"Welcome\"
"), "ZStack", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      stack
        text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "Text",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "text",
        write: Write::Swap,
        message: "Nux has no `Text` tag; a tag is written in lower case, `text`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_text",
            unit: Unit::Place,
            rule: "The language's tags are written in lower case, as `text`, `button` and `column`; a name that starts with a capital is a component.",
            fix: "Write `text`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      Text \"Welcome\"
"), "Text", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "Button",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "button",
        write: Write::Swap,
        message: "Nux has no `Button` tag; a tag is written in lower case, `button`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_button",
            unit: Unit::Place,
            rule: "The language's tags are written in lower case, as `text`, `button` and `column`; a name that starts with a capital is a component.",
            fix: "Write `button`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      Button press=toggle
        text \"More\"
"), "Button", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      button press=toggle
        text \"More\"
"),
        },
    },
    Foreign {
        form: "Image",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `Image` tag; a picture is an `image`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_image",
            unit: Unit::Place,
            rule: "A picture is shown by the `image` tag, written in lower case, with the path of its file in the Experience's folder quoted straight after it: `image \"assets/hero.jpg\"`. A name that starts with a capital is a component.",
            fix: IMAGE_FIX,
            wrong: wrong_with(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      Image \"assets/hero.jpg\" width=320
"), crate::refusals::PICTURES, "Image", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      image \"assets/hero.jpg\" width=320
"),
        },
    },
    Foreign {
        form: "Video",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `Video` tag; a video is `video`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_video",
            unit: Unit::Place,
            rule: "A video is played by the `video` tag, written in lower case, with the path of its file in the Experience's folder quoted straight after it: `video \"assets/intro.mp4\"`. A name that starts with a capital is a component.",
            fix: "Write `video` with the file's path in the folder: `video \"assets/intro.mp4\"`.",
            wrong: wrong_with(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      Video \"assets/intro.mp4\" width=320 height=180
"), crate::refusals::VIDEOS, "Video", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      video \"assets/intro.mp4\" width=320 height=180
"),
        },
    },
    Foreign {
        form: "Column",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "column",
        write: Write::Swap,
        message: "Nux has no `Column` tag; a tag is written in lower case, `column`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_column",
            unit: Unit::Place,
            rule: "The language's tags are written in lower case, as `text`, `button` and `column`; a name that starts with a capital is a component.",
            fix: "Write `column`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      Column
        text \"Welcome\"
"), "Column", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      column
        text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "Row",
        found: &[Found::Tag],
        side: Side::Any,
        nux: "row",
        write: Write::Swap,
        message: "Nux has no `Row` tag; a tag is written in lower case, `row`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.capital_row",
            unit: Unit::Place,
            rule: "The language's tags are written in lower case, as `text`, `button` and `column`; a name that starts with a capital is a component.",
            fix: "Write `row`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      Row
        text \"Welcome\"
"), "Row", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      row
        text \"Welcome\"
"),
        },
    },
    // An attribute's name that is not an event or an `id`.
    Foreign {
        form: "onClick",
        found: &[Found::Attribute],
        side: Side::Any,
        nux: "press",
        write: Write::Swap,
        message: "Nux has no `onClick`; a press is `press`, which names the action it runs",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.on_click",
            unit: Unit::Place,
            rule: "An element's events are attributes named for the event: `press` names the action that runs when the element is pressed, `press=close`.",
            fix: "Write `press`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      button onClick=toggle
        text \"More\"
"), "onClick", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      button press=toggle
        text \"More\"
"),
        },
    },
    Foreign {
        form: "onPress",
        found: &[Found::Attribute],
        side: Side::Any,
        nux: "press",
        write: Write::Swap,
        message: "Nux has no `onPress`; a press is `press`, which names the action it runs",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.on_press",
            unit: Unit::Place,
            rule: "An element's events are attributes named for the event: `press` names the action that runs when the element is pressed, `press=close`.",
            fix: "Write `press`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      button onPress=toggle
        text \"More\"
"), "onPress", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      button press=toggle
        text \"More\"
"),
        },
    },
    Foreign {
        form: "onTap",
        found: &[Found::Attribute],
        side: Side::Any,
        nux: "press",
        write: Write::Swap,
        message: "Nux has no `onTap`; a press is `press`, which names the action it runs",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.on_tap",
            unit: Unit::Place,
            rule: "An element's events are attributes named for the event: `press` names the action that runs when the element is pressed, `press=close`.",
            fix: "Write `press`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      button onTap=toggle
        text \"More\"
"), "onTap", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      button press=toggle
        text \"More\"
"),
        },
    },
    Foreign {
        form: "onChange",
        found: &[Found::Attribute],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `onChange`; an `input` runs its `change=` action on every edit, and every other element runs one with `press`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.on_change",
            unit: Unit::Place,
            rule: "An element's event is an attribute named for the event: an element takes one, `press`, which names the action that runs when the element is pressed, `press=close`.",
            fix: "Leave out `onChange`; a press is written `press=action`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      button onChange=toggle
        text \"More\"
"), "onChange", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      button press=toggle
        text \"More\"
"),
        },
    },
    Foreign {
        form: "className",
        found: &[Found::Attribute],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `className`; an element takes the look of a `style` with `class=Name`, or is given its own attributes, such as `padding=16`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.class_name",
            unit: Unit::Place,
            rule: "An element's look is given by attributes of its own, one to a property, such as `padding=16`, or by a `style` declared at the top of a file, which it takes with `class=Name`; no attribute holds a style sheet.",
            fix: "Write `class=` with the name of a `style`, or give the element the attributes of its look, such as `padding=16`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      text \"Welcome\" className=\"title\"
"), "className", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "style",
        found: &[Found::Attribute],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `style` attribute; each property of an element's look is an attribute of its own, such as `padding=16`, or comes from a `style` it takes with `class=Name`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.style_attribute",
            unit: Unit::Place,
            rule: "An element's look is given by attributes of its own, one to a property, such as `padding=16`, or by a `style` declared at the top of a file, which it takes with `class=Name`; no attribute holds a style sheet.",
            fix: "Leave out `style`, and write each property as an attribute of its own, such as `padding=16`, or put them in a `style` the element takes with `class=`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      column style=\"padding: 24px\"
        text \"Welcome\"
"), "style", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      column padding=24
        text \"Welcome\"
"),
        },
    },
    Foreign {
        form: "key",
        found: &[Found::Attribute],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `key` attribute on an element; an element is named by its `id`, and a `for` gives its rows their key on its own line",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.key_attribute",
            unit: Unit::Place,
            rule: "An element is named by `id=\"name\"`, once in its view; a `key` is written on a `for` line, never on an element.",
            fix: "Leave out `key`, or name the element with `id=\"name\"`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      text \"Welcome\" key=\"title\"
"), "key", 1, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      text \"Welcome\" id=\"title\"
"),
        },
    },
    Foreign {
        form: "onAnimationEnd",
        found: &[Found::Attribute],
        side: Side::Any,
        nux: "animationend",
        write: Write::Swap,
        message: "Nux has no `onAnimationEnd`; the end of an animation is `animationend`, which names the action it runs",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.on_animation_end",
            unit: Unit::Place,
            rule: "An element's events are attributes named for the event: `animationend` names the action that runs when the animation the element plays ends, `animationend=reveal`.",
            fix: "Write `animationend`.",
            wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes rise
  from opacity=0

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state ready = false
  action reveal
    ready = true
  view
    column
      text \"Welcome\" animation=\"rise 300ms ease-out\" onAnimationEnd=reveal
      if ready
        text \"Your progress is saved.\"
"), "onAnimationEnd", 0, Stage::Checking),
            right: main!("\
routes nav
  home \"/\"

event client started()

keyframes rise
  from opacity=0

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state ready = false
  action reveal
    ready = true
  view
    column
      text \"Welcome\" animation=\"rise 300ms ease-out\" animationend=reveal
      if ready
        text \"Your progress is saved.\"
"),
        },
    },
    Foreign {
        form: "ref",
        found: &[Found::Attribute],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `ref` attribute; an element is named by its `id`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.ref_attribute",
            unit: Unit::Place,
            rule: "An element is named by `id=\"name\"`, once in its view; a `key` is written on a `for` line, never on an element.",
            fix: "Leave out `ref`, or name the element with `id=\"name\"`.",
            wrong: wrong(main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      text \"Welcome\" ref=title
"), "ref", 0, Stage::Checking),
            right: main!("\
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

component Home
  state open = false
  action toggle
    open = not open
  view
    column
      text \"Welcome\" id=\"title\"
"),
        },
    },
    Foreign {
        form: "src",
        found: &[Found::Attribute],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `src` attribute; name the file in quotes straight after `image` or `video`",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.src_attribute",
            unit: Unit::Place,
            rule: "An `image` or `video` names its file in quotes straight after the tag, not with `src=`: `image \"assets/hero.jpg\"` or `video \"assets/intro.mp4\"`.",
            fix: "Leave out `src=` and quote the file's path straight after the tag.",
            wrong: wrong_with(main!("\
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

component Home
  view
    column
      video src=\"assets/intro.mp4\" width=320 height=180
"), crate::refusals::VIDEOS, "src", 0, Stage::Checking),
            right: main!("\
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

component Home
  view
    column
      video \"assets/intro.mp4\" width=320 height=180
"),
        },
    },
    Foreign {
        form: "playsinline",
        found: &[Found::Attribute],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `playsinline` attribute; a `video` in a view always plays in place",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.playsinline_attribute",
            unit: Unit::Place,
            rule: "A `video` in a component always plays inside its box, so no `playsinline` attribute is written.",
            fix: "Leave out `playsinline`.",
            wrong: wrong_with(main!("\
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

component Home
  view
    column
      video \"assets/intro.mp4\" playsinline=true width=320 height=180
"), crate::refusals::VIDEOS, "playsinline", 0, Stage::Checking),
            right: main!("\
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

component Home
  view
    column
      video \"assets/intro.mp4\" width=320 height=180
"),
        },
    },
    Foreign {
        form: "controls",
        found: &[Found::Attribute],
        side: Side::Any,
        nux: "",
        write: Write::Never,
        message: "Nux has no `controls` attribute; a `video` plays without built-in playback controls",
        named: "",
        follows: &[],
        kind: Kind {
            id: "foreign.controls_attribute",
            unit: Unit::Place,
            rule: "A `video` plays without built-in playback controls; compose custom controls in a `stack` using `paused=`, `muted=`, `timeupdate=` and `press=`.",
            fix: "Leave out `controls` and compose custom controls in a `stack` with `paused=`, `muted=`, `timeupdate=` and `press=`.",
            wrong: wrong_with(main!("\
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

component Home
  view
    column
      video \"assets/intro.mp4\" controls=true width=320 height=180
"), crate::refusals::VIDEOS, "controls", 0, Stage::Checking),
            right: main!("\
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

component Home
  view
    column
      video \"assets/intro.mp4\" width=320 height=180
"),
        },
    },
];

/// The row with this id.
pub fn row(id: &str) -> Option<&'static Foreign> {
    TABLE.iter().find(|row| row.kind.id == id) // unmetered: a fixed table
}

/// The first words of lines after a refusal of this id, at its indent,
/// that belong to the same form and are not refused again.
pub(crate) fn follows(id: &str) -> &'static [&'static str] {
    row(id).map_or(&[], |row| row.follows)
}

/// Whether `line` belongs to the form a refusal just above it was about:
/// its first word, past what the tokens skip, is one of `follows`.
pub(crate) fn follows_on(line: &Line, follows: &[&str]) -> bool {
    !follows.is_empty() && follows.iter().any(|word| leads(past_skipped(first_line(&line.text)), word).is_some()) // unmetered: a few words
}

/// A refusal of `row` at `at`, with the edit `write` when the text it puts
/// in is not itself a form of the table.
fn refused(row: &Foreign, at: Span, write: Option<Edit>, fix: Remedy) -> Box<Refused> {
    Box::new(Refused { id: row.kind.id, at, message: row.message.to_string(), fix, write: kept_edit(write) })
}

/// An edit, when the text it puts in is not itself a form of the table.
fn kept_edit(write: Option<Edit>) -> Option<Edit> {
    write.filter(|edit| !TABLE.iter().any(|other| other.form == edit.text)) // unmetered: a fixed table
}

// A character that starts no token.

/// A character the reader could not start a token with, at `index` of
/// `chars` and at `at` in the file, or a `#` or `--` the reader has told
/// is not Nux's: the row whose form is written around it, else `general`.
/// `line` is whether `chars` are a line's own text (not a template's
/// value), where an edit's text is known. Bounded by the line it is on.
pub(crate) fn character(chars: &[char], index: usize, at: Pos, line: bool, general: Box<Refused>) -> Box<Refused> {
    let mut best: Option<(&Foreign, usize, usize)> = None;
    for row in TABLE.iter().filter(|row| row.found.contains(&Found::Character)) { // unmetered: a fixed table
        let length = row.form.chars().count();
        for back in 0..length { // unmetered: a form's few characters
            let Some(start) = index.checked_sub(back) else { break };
            if !written_at(chars, start, row.form) || inside_a_run(chars, start, row.form) || !side_holds(row.side, chars, start, length) {
                continue;
            }
            if best.is_none_or(|(_, _, longest)| longest < length) {
                best = Some((row, start, length));
            }
            break;
        }
    }
    let Some((row, start, length)) = best else { return general };
    let (begin, end_of_line) = physical(chars, index);
    let form_end = start.saturating_add(length);
    let place = |other: usize| beside(at, index, other);
    let end = match row.write {
        Write::Requote => closing(chars, form_end, end_of_line, row.form).map_or(form_end, |close| close.saturating_add(1)),
        Write::Comment(closer) => comment_end(chars, form_end, end_of_line, closer).0,
        _ => form_end,
    };
    let span = Span::new(place(start), place(end));
    let text = |from: usize, to: usize| -> String { chars.get(from..to).unwrap_or_default().iter().collect() };
    let rest_is_space = |from: usize| chars.get(from..end_of_line).unwrap_or_default().iter().all(|c| skipped(*c));
    let edit = |from: usize, to: usize, text: String| Some(Edit { at: Span::new(place(from), place(to)), text });
    let write = if !line {
        None
    } else {
        match row.write {
            Write::Swap => edit(start, form_end, row.nux.to_string()),
            Write::Last if rest_is_space(form_end) => {
                let before: String = chars.get(begin..start).unwrap_or_default().iter().collect();
                let code = before.trim_end_matches([' ', '\t']);
                if code.trim_start_matches([' ', '\t']).is_empty() { None } else { edit(begin.saturating_add(code.chars().count()), form_end, String::new()) }
            }
            Write::Requote => match closing(chars, form_end, end_of_line, row.form) {
                Some(close) => {
                    let inner = text(form_end, close);
                    if inner.contains([words::QUOTE, words::ESCAPE]) { None } else { edit(start, close.saturating_add(1), format!("{0}{inner}{0}", row.nux)) }
                }
                None => None,
            },
            Write::Comment(closer) => {
                let before: String = chars.get(begin..start).unwrap_or_default().iter().collect();
                let alone = crate::lines::indent_of(&before) == before.len();
                let (end, inner_end, closed) = comment_end(chars, form_end, end_of_line, closer);
                if alone && closed && rest_is_space(end) { edit(start, end, as_comment(row.nux, &text(form_end, inner_end))) } else { None }
            }
            _ => None,
        }
    };
    refused(row, span, write, row.kind.remedy())
}

/// The words the reader reads before a value on a line: an `if`'s or a
/// `when`'s condition and a `match`'s value. With the
/// words the expression reader never takes as a value
/// ([`words::NOT_VALUES`]), they are the words after which a value starts.
const LINE_WORDS_BEFORE_A_VALUE: &[&str] = &[words::IF, words::WHEN, words::MATCH];

/// Whether a value starts after this word: the expression reader never
/// takes it as a value ([`words::NOT_VALUES`]: `if`, `then`, `else`,
/// `and`, `or`, `not`), or the reader reads it at a line's start before a
/// value ([`LINE_WORDS_BEFORE_A_VALUE`]).
fn before_a_value(word: &str) -> bool {
    words::NOT_VALUES.contains(&word) || LINE_WORDS_BEFORE_A_VALUE.contains(&word)
}

/// Whether a token ends a value, so what is written after it stands after
/// a value: a name other than a word a value starts after
/// ([`before_a_value`]), a literal, or a closing bracket. Any other mark
/// (`=`, `(`, `,`, `->`, an operator) is one a value starts after. The one
/// answer to that question, for marks and characters alike
/// ([`value_ends_before`]).
fn ends_value(token: &Token) -> bool {
    match token {
        Token::Name(word) => !before_a_value(word),
        Token::Mark(mark) => words::CLOSING.contains(mark),
        _ => true,
    }
}

/// [`ends_value`] for the text straight before `start` of `chars`, the
/// characters of a line that may not read as tokens: a whole name there
/// ([`crate::tokens::name_length`]) unless a value starts after it, a
/// number, a closing bracket, or the quote or backtick that closes text.
/// Space, or nothing, ends no value: a form after a space stands where a
/// value starts. Bounded by the name before `start`, which the tokens have
/// already held to its limit.
fn value_ends_before(chars: &[char], start: usize) -> bool {
    let Some(before) = start.checked_sub(1).and_then(|before| chars.get(before)).copied() else { return false };
    if !in_name(before) {
        return words::CLOSING.iter().any(|mark| mark.starts_with(before)) || before == words::QUOTE || before == words::TEMPLATE;
    }
    // Back to where the run of name characters, joined by hyphens, starts.
    let mut begin = start;
    loop { // unmetered: the name before the form, once
        let Some(previous) = begin.checked_sub(1) else { break };
        let c = chars.get(previous).copied();
        let joined = c == Some(words::NAME_JOIN) && previous.checked_sub(1).and_then(|before| chars.get(before)).copied().is_some_and(in_name);
        if !(c.is_some_and(in_name) || joined) {
            break;
        }
        begin = previous;
    }
    let run = chars.get(begin..start).unwrap_or_default();
    let word: String = run.iter().take(name_length(run)).collect();
    word.is_empty() || !before_a_value(&word)
}

/// Whether a form of marks written from `start` of `chars` starts inside
/// a run of its first mark (`||` in `|||`, read from its second `|`):
/// the tokenizer reads a run from its start, so a form is met only where
/// the run starts, and a run is refused once, as the form its start
/// spells, with what follows it on the line left to that refusal.
fn inside_a_run(chars: &[char], start: usize, form: &str) -> bool {
    let Some(first) = form.chars().next().filter(|first| !in_name(*first)) else { return false };
    start.checked_sub(1).and_then(|before| chars.get(before)) == Some(&first)
}

/// Whether `form` is written in `chars` from `start`.
fn written_at(chars: &[char], start: usize, form: &str) -> bool {
    form.chars().enumerate().all(|(ahead, c)| chars.get(start.saturating_add(ahead)) == Some(&c))
}

/// Whether a form `length` characters long, written from `start`, stands
/// where `side` says.
fn side_holds(side: Side, chars: &[char], start: usize, length: usize) -> bool {
    let after_value = value_ends_before(chars, start);
    let past = start.saturating_add(length);
    match side {
        Side::Any => true,
        Side::AfterValue => after_value,
        Side::BeforeValue => !after_value,
        Side::Alone => !chars.get(past).copied().is_some_and(in_name),
        Side::Ending => after_value && chars.get(past..).unwrap_or_default().iter().take_while(|c| **c != '\n').all(|c| skipped(*c)),
    }
}

/// The physical line `index` is on: where it begins and where it ends,
/// not taking its line break.
fn physical(chars: &[char], index: usize) -> (usize, usize) {
    let begin = chars.get(..index).and_then(|before| before.iter().rposition(|c| *c == '\n')).map_or(0, |at| at.saturating_add(1));
    let end = chars.get(index..).and_then(|after| after.iter().position(|c| *c == '\n')).map_or(chars.len(), |at| index.saturating_add(at));
    (begin, end)
}

/// The place of the character `other` on the line of the character
/// `index`, which is at `at`.
fn beside(at: Pos, index: usize, other: usize) -> Pos {
    let ahead = u32::try_from(other.saturating_sub(index)).unwrap_or(u32::MAX);
    let behind = u32::try_from(index.saturating_sub(other)).unwrap_or(u32::MAX);
    Pos::new(at.line, at.column.saturating_add(ahead).saturating_sub(behind).max(1))
}

/// The closing `form` after `from` on the line, for a quote.
fn closing(chars: &[char], from: usize, end: usize, form: &str) -> Option<usize> {
    let quote = form.chars().next()?;
    chars.get(from..end)?.iter().position(|c| *c == quote).map(|at| from.saturating_add(at))
}

/// Where a comment that starts before `from` ends: past its closing mark
/// when that is on the line, else at the line's end; where its text ends;
/// and whether it was closed (always, with no closing mark).
fn comment_end(chars: &[char], from: usize, end: usize, closer: &str) -> (usize, usize, bool) {
    if closer.is_empty() {
        return (end, end, true);
    }
    let length = closer.chars().count();
    let found = (from..end).find(|at| written_at(chars, *at, closer)); // unmetered: the line, once
    match found {
        Some(at) => (at.saturating_add(length).min(end), at, true),
        None => (end, end, false),
    }
}

/// A comment's text as a Nux comment: `nux` and the text.
fn as_comment(nux: &str, text: &str) -> String {
    let text = text.trim();
    if text.is_empty() { nux.to_string() } else { format!("{nux} {text}") }
}

// A mark in an expression.

/// The mark at `index` of a line's `tokens`, where the line's form takes
/// something else (`wanted`, when the form wanted one mark; `in_type`,
/// when the mark is where a type starts, [`Side::BeforeValue`], or
/// straight after one, [`Side::AfterValue`]): the row whose marks are
/// written there, else `general`. Bounded by the few marks one form
/// spells.
pub(crate) fn mark(tokens: &[Placed], index: usize, wanted: Option<&str>, in_type: Option<Side>, general: Box<Refused>) -> Box<Refused> {
    if !matches!(tokens.get(index), Some(Placed { token: Token::Mark(_), .. })) {
        return general;
    }
    // The marks written straight before it, which a form may start with.
    let mut begin = index;
    while begin > index.saturating_sub(MOST_MARKS) {
        let Some(before) = begin.checked_sub(1) else { break };
        let tight = tokens.get(begin).is_some_and(|placed| !placed.spaced);
        if !tight || !matches!(tokens.get(before), Some(Placed { token: Token::Mark(_), .. })) {
            break;
        }
        begin = before;
    }
    let mut best: Option<(&Foreign, usize, usize)> = None;
    for start in (begin..=index).rev() { // unmetered: at most MOST_MARKS
        let looked_up = |row: &&Foreign| row.found.contains(&Found::Mark) || (in_type.is_some() && row.found.contains(&Found::TypeMark));
        for row in TABLE.iter().filter(looked_up) { // unmetered: a fixed table
            let Some(end) = spelled(tokens, start, row.form).filter(|end| *end > index) else { continue };
            // A mark of a type stands where the type reader is, so its
            // side is that place and no space around it counts; a mark
            // in an expression is told by what is written around it.
            let in_expression = row.found.contains(&Found::Mark) && mark_side_holds(row.side, tokens, start, end);
            let of_type = row.found.contains(&Found::TypeMark) && start == index && in_type == Some(row.side);
            if !in_expression && !of_type {
                continue;
            }
            if best.is_none_or(|(longest, _, _)| longest.form.len() < row.form.len()) {
                best = Some((row, start, end));
            }
        }
    }
    let Some((row, start, end)) = best else { return general };
    let (Some(first), Some(last)) = (tokens.get(start), end.checked_sub(1).and_then(|last| tokens.get(last))) else { return general };
    let form = Span::new(first.start, last.end);
    let span = match row.write {
        Write::Comment(closer) => Span::new(first.start, closed_by(tokens, end, first.start.line, closer).unwrap_or(last.end)),
        _ => form,
    };
    let write = match row.write {
        Write::Swap => Some(Edit { at: form, text: row.nux.to_string() }),
        Write::Wanted if wanted == Some(row.nux) => Some(Edit { at: form, text: row.nux.to_string() }),
        _ => None,
    };
    // The name written straight after the form, for a fix that names it.
    let after = match tokens.get(end) {
        Some(Placed { token: Token::Name(name), .. }) => name.as_str(),
        _ => "",
    };
    refused(row, span, write, named(row, after, ""))
}

/// Where the tokens from `start` spell `form`, each straight after the one
/// before it or after a space where the form has one: the token after the
/// last of them.
fn spelled(tokens: &[Placed], start: usize, form: &str) -> Option<usize> {
    let mut left = form;
    let mut at = start;
    while !left.is_empty() {
        let placed = tokens.get(at)?;
        if at > start {
            match (placed.spaced, left.strip_prefix(' ')) {
                (true, Some(rest)) => left = rest,
                (false, None) => {}
                _ => return None,
            }
        }
        let Token::Mark(mark) = placed.token else { return None };
        left = left.strip_prefix(mark)?;
        at = at.saturating_add(1);
    }
    Some(at)
}

fn mark_side_holds(side: Side, tokens: &[Placed], start: usize, end: usize) -> bool {
    let after_value = start.checked_sub(1).and_then(|before| tokens.get(before)).is_some_and(|placed| ends_value(&placed.token));
    match side {
        Side::Any => true,
        Side::AfterValue => after_value,
        Side::BeforeValue => !after_value && tokens.get(end).is_some_and(|next| !next.spaced && matches!(next.token, Token::Name(_))),
        Side::Alone | Side::Ending => false,
    }
}

/// The end of `closer` spelled by tokens from `from` on line `line`, or of
/// the last token on that line when it is not.
fn closed_by(tokens: &[Placed], from: usize, line: u32, closer: &str) -> Option<Pos> {
    let mut last = None;
    for at in from..tokens.len() { // unmetered: the rest of one line, once
        let placed = tokens.get(at)?;
        if placed.start.line != line {
            break;
        }
        last = Some(placed.end);
        let tight = |ahead: usize| tokens.get(at.saturating_add(ahead)).filter(|next| !next.spaced);
        if let (Token::Mark(one), Some(next)) = (&placed.token, tight(1)) {
            if let Token::Mark(other) = next.token {
                if format!("{one}{other}") == closer {
                    return Some(next.end);
                }
            }
        }
    }
    last
}

// The first word of a line where a declaration belongs, or of an action.

/// Whether `text`, past what the tokens skip, starts a form another
/// language writes a component with (`class App`), where a declaration
/// belongs.
pub(crate) fn names_component(text: &str) -> bool {
    let text = past_skipped(text);
    // unmetered: a fixed table
    TABLE.iter().any(|row| row.nux == words::COMPONENT && row.found.contains(&Found::Declaration) && leads(text, row.form).is_some())
}

/// Whether `text`, past what the tokens skip, starts a form another
/// language writes a declaration with (`def leave():`).
pub(crate) fn names_declaration(text: &str) -> bool {
    let text = past_skipped(text);
    // unmetered: a fixed table
    TABLE.iter().any(|row| row.found.contains(&Found::Declaration) && leads(text, row.form).is_some())
}

/// A line where a declaration belongs, refused with `general`: the row
/// whose form starts it, else `general`.
pub(crate) fn declaration(line: &Line, general: Box<Refused>) -> Box<Refused> {
    leading(line, Found::Declaration, general)
}

/// A line of an action, refused with `general`: the row whose form starts
/// it, else `general`.
pub(crate) fn step(line: &Line, general: Box<Refused>) -> Box<Refused> {
    leading(line, Found::Step, general)
}

/// A line of a view, refused with `general`: the row whose form starts it,
/// else `general`.
pub(crate) fn view(line: &Line, general: Box<Refused>) -> Box<Refused> {
    leading(line, Found::View, general)
}

/// A line of a `keyframes` block whose head is no frame's time, refused
/// with `general`: the row whose form starts it, else `general`.
pub(crate) fn frame_head(line: &Line, general: Box<Refused>) -> Box<Refused> {
    leading(line, Found::FrameHead, general)
}

/// A step of a test, refused with `general`: a row whose form is a name
/// anywhere on its first line ([`Found::Matcher`]), else the row whose
/// form starts it ([`Found::TestStep`]), else `general`.
pub(crate) fn test_step(line: &Line, general: Box<Refused>) -> Box<Refused> {
    let text = first_line(&line.text);
    for row in TABLE.iter().filter(|row| row.found.contains(&Found::Matcher)) { // unmetered: a fixed table
        if let Some(at) = name_in(text, row.form) {
            let before = text.get(..at).unwrap_or_default();
            let begin = Pos::new(line.start.line, line.start.column.saturating_add(count(before)));
            return refused(row, along(begin, count(row.form)), None, row.kind.remedy());
        }
    }
    leading(line, Found::TestStep, general)
}

/// Whether `name`, the first name of a step of a test, starts a form of
/// the table there: such a step is refused, never read as an answer to a
/// send of that name.
pub(crate) fn starts_test_step(name: &str) -> bool {
    TABLE.iter().any(|row| row.found.contains(&Found::TestStep) && first_name(row.form) == name)
}

/// Where in `text` the name `form` is written whole, not part of a longer
/// name: the byte it starts at.
fn name_in(text: &str, form: &str) -> Option<usize> {
    text.match_indices(form).map(|(at, _)| at).find(|&at| {
        let before = text.get(..at).and_then(|before| before.chars().next_back());
        let after = text.get(at.saturating_add(form.len())..).and_then(|after| after.chars().next());
        !before.is_some_and(in_name) && !after.is_some_and(in_name)
    })
}

/// The text of a line up to its first line break.
fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or_default()
}

/// How many bytes of `text` its start spells `form` with: each word of the
/// form in order, with what the tokens skip between them
/// ([`crate::tokens::skipped`]), and a word of the form that is
/// a name written as that whole name ([`crate::tokens::name_length`]), so
/// `catch` does not start `catch-all` or `catcher`.
fn leads(text: &str, form: &str) -> Option<usize> {
    let mut left = text;
    for (nth, word) in form.split(' ').enumerate() { // unmetered: a form's few words
        if nth > 0 {
            let trimmed = past_skipped(left);
            if trimmed.len() == left.len() {
                return None;
            }
            left = trimmed;
        }
        let is_name = !word.is_empty() && leading_name(word) == word;
        if is_name && leading_name(left) != word {
            return None;
        }
        left = left.strip_prefix(word)?;
    }
    Some(text.len().saturating_sub(left.len()))
}

/// The name a text starts with, past what the tokens skip, by the one
/// rule for where a name ends ([`crate::tokens::name_length`]).
fn first_name(text: &str) -> &str {
    leading_name(past_skipped(text))
}

/// The row whose form starts `line`, past what the tokens skip
/// ([`past_skipped`]), at `place`, refused there; else `general`. A
/// comment's edit is given only where a comment may start: past
/// indentation alone, as [`character`] gives it.
fn leading(line: &Line, place: Found, general: Box<Refused>) -> Box<Refused> {
    let full = first_line(&line.text);
    let text = past_skipped(full);
    let skip = full.get(..full.len().saturating_sub(text.len())).unwrap_or_default();
    let begin = Pos::new(line.start.line, line.start.column.saturating_add(count(skip)));
    let alone = crate::lines::indent_of(skip) == skip.len();
    let mut best: Option<(&Foreign, usize)> = None;
    for row in TABLE.iter().filter(|row| row.found.contains(&place)) { // unmetered: a fixed table
        if let Some(length) = leads(text, row.form) {
            if best.is_none_or(|(_, longest)| longest < length) {
                best = Some((row, length));
            }
        }
    }
    let Some((row, length)) = best else { return general };
    let form = text.get(..length).unwrap_or_default();
    let rest = text.get(length..).unwrap_or_default();
    let at = along(begin, count(form));
    let whole = along(begin, count(text));
    let after = |bytes: usize| Pos::new(begin.line, begin.column.saturating_add(count(text.get(..bytes).unwrap_or_default())));
    let comment = |closer: &str| -> (Pos, Option<String>) {
        if closer.is_empty() {
            return (whole.end, Some(as_comment(row.nux, rest)));
        }
        match rest.find(closer) {
            Some(close) => {
                let past = length.saturating_add(close).saturating_add(closer.len());
                let tail = text.get(past..).unwrap_or_default();
                let written = tail.trim().is_empty().then(|| as_comment(row.nux, rest.get(..close).unwrap_or_default()));
                (after(past), written)
            }
            None => (whole.end, None),
        }
    };
    let span = match row.write {
        Write::Comment(closer) => Span::new(begin, comment(closer).0),
        _ => at,
    };
    let write = match row.write {
        Write::Comment(closer) if alone => comment(closer).1.map(|written| Edit { at: whole, text: written }),
        _ => None,
    };
    let case = line.children.first().map(|first| case_value(first_line(&first.text))).unwrap_or_default();
    let mut refusal = refused(row, span, write, named(row, rest, case));
    let rest = trimmed(rest);
    if row.message.contains("{rest}") {
        refusal.message = row.message.replace("{rest}", if rest.is_empty() { "the value" } else { rest });
    }
    refusal
}

/// What follows a form on its line, without the marks another language
/// ends a line that opens a block with.
fn trimmed(rest: &str) -> &str {
    rest.trim().trim_end_matches([BLOCK_OPEN, ':', ';']).trim_end()
}

/// The value a case of a `switch` names, past `case`: what follows it up
/// to a `:`, `->` or `=>`.
fn case_value(text: &str) -> &str {
    let text = past_skipped(text);
    let text = if leading_name(text) == words::CASE { past_skipped(text.get(words::CASE.len()..).unwrap_or_default()) } else { text };
    let end = [":", "->", "=>"].iter().filter_map(|mark| text.find(mark)).min().unwrap_or(text.len()); // unmetered: three marks
    text.get(..end).unwrap_or_default().trim()
}

/// The row's fix with the program's own names in it, when the row has one
/// and the line gives each name it takes; else the kind's fix. `case` is
/// the value the first line beneath names, for a `switch`'s: a bare word
/// there may be an enum's value, which is quoted text, or a name, and the
/// reader cannot tell which, so it gives no comparison.
fn named(row: &Foreign, rest: &str, case: &str) -> Remedy {
    let name = first_name(rest);
    let rest = trimmed(rest);
    let lacks = |hole: &str, value: &str| row.named.contains(hole) && value.is_empty();
    if row.named.is_empty() || lacks("{name}", name) || lacks("{rest}", rest) || lacks("{case}", case) || (row.named.contains("{case}") && bare_word(case)) {
        return row.kind.remedy();
    }
    if row.form == "type" {
        if let Some(fix) = union_fix(rest) {
            return fix;
        }
    }
    Remedy::of_form(row.named.replace("{name}", name).replace("{rest}", rest).replace("{case}", case))
}

/// Whether `text` is a name alone, not `true` or `false`: a word that
/// may name a value or be an enum's value written bare.
fn bare_word(text: &str) -> bool {
    !text.is_empty() && leading_name(text) == text && text != words::TRUE && text != words::FALSE
}

/// The fix of `type Level = "low" | "high"`, written after `type` as
/// `rest`: the values written in place, `enum<"low", "high">`, as the
/// type of each place that holds one. `None` unless every part after `=`
/// is quoted text, each a different one, with no `\` or `$` in it. The
/// values keep their order for the fix, and a repeat is found in a set,
/// so the work is linear in the line.
fn union_fix(rest: &str) -> Option<Remedy> {
    let (_, values) = rest.split_once('=')?;
    let mut members: Vec<&str> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for part in values.split('|') { // unmetered: one line, which the reader bounds
        let inner = part.trim().strip_prefix('"')?.strip_suffix('"')?;
        if inner.contains(['"', '\\', '$']) || !seen.insert(inner) {
            return None;
        }
        members.push(inner);
    }
    let listed: Vec<String> = members.iter().map(|member| format!("\"{member}\"")).collect(); // unmetered: as above
    let written = format!("{}{}{}{}", words::ENUM, words::ENUM_OPEN, listed.join(", "), words::ENUM_CLOSE);
    Some(Remedy::of_form(format!("Write `{written}` as the type of each place that holds one of these values, and remove this line.")))
}

/// `switch`, which starts a choice by cases in other languages.
pub(crate) const SWITCH: &str = "switch";

/// How many times the bytes a `switch` takes as written the choice the
/// reader writes from it may hold ([`switch_value`]).
const SWITCH_CHOICE_TIMES: usize = 8;

/// A `switch` where a value is read, at `at`, with its cases beneath it
/// as written (`chooser`): the row's refusal, whose fix is the choice by
/// comparison built from the cases, when they give one. The reader has no
/// budget to charge, and the choice writes the value matched once for
/// each case, so it is written only when it holds at most
/// [`SWITCH_CHOICE_TIMES`] times the bytes the `switch` takes
/// ([`Chooser::written_bytes`]): what the reader writes stays linear in
/// what it reads, however long the value matched and however many the
/// cases. A longer one is left to the row's general fix.
pub(crate) fn switch_value(at: Span, chooser: &Chooser) -> Box<Refused> {
    let Some(row) = TABLE.iter().find(|row| row.form == SWITCH) else { // unmetered: a fixed table
        return Refused::new(crate::refusals::SYNTAX_EXPECTED, at, "expected a value".to_string());
    };
    let subject = if chooser.subject.is_empty() { "the value" } else { chooser.subject.as_str() };
    let message = format!("Nux has no `{SWITCH}`; choose with `{}` and `{}`, comparing `{subject}` with each value", words::OPTIONAL, words::COLON);
    let short = chooser.chain_bytes() <= chooser.written_bytes().saturating_mul(SWITCH_CHOICE_TIMES);
    // A case written as a bare word may be an enum's value, quoted text,
    // or a name: the reader cannot tell which, so it writes no choice.
    let worded = chooser.cases.iter().any(|case| case.pattern != words::ELSE && case.pattern != words::NONE && bare_word(&case.pattern)); // unmetered: the cases, which the reader bounds
    let fix = match (short && !worded).then(|| chooser.value_chain()).flatten().filter(|chain| !chooser.subject.is_empty() && !chain.contains('\n')) {
        Some(chain) => Remedy::of_form(format!("Choose with `{}` and `{}`: `{chain}`.", words::OPTIONAL, words::COLON)),
        None => row.kind.remedy(),
    };
    Box::new(Refused { id: row.kind.id, at, message, fix, write: None })
}

// The checker's places: a name, a type, a tag and an attribute's name.

/// What the checker met at one of its places: the row, where its refusal
/// is, its edit and its fix.
pub(crate) struct Met {
    pub row: &'static Foreign,
    pub at: Span,
    pub write: Option<Edit>,
    pub fix: Remedy,
}

/// A name the checker found nothing in reach declares, at `at`, read as a
/// value, called or run on a line; `given` is the first name a call of it
/// was handed, for a fix that names it. The row whose form it is, if any.
pub(crate) fn name(word: &str, at: Span, given: Option<&str>) -> Option<Met> {
    met(Found::Name, word, at, given)
}

/// A name written as a type, at `at`, that no type and no value in reach
/// has. The row whose form it is, if any.
pub(crate) fn type_named(word: &str, at: Span) -> Option<Met> {
    met(Found::Type, word, at, None)
}

/// A tag of a view, at `at`, that is not one of the language's tags and
/// that nothing in reach declares. The row whose form it is, if any.
pub(crate) fn tag(word: &str, at: Span) -> Option<Met> {
    met(Found::Tag, word, at, None)
}

/// An attribute's name, at `at`, that is not an event or an `id`. The row
/// whose form it is, if any.
pub(crate) fn attribute(word: &str, at: Span) -> Option<Met> {
    met(Found::Attribute, word, at, None)
}

/// What a lookup of the checker's costs the meter: a comparison of the
/// word for each level of the binary search, and one for the word.
pub(crate) fn lookup_work(word: &str) -> usize {
    INDEX_DEPTH.saturating_add(word.len())
}

/// The row of `place` whose form is `word`, found by a binary search of
/// [`INDEX`], refused at `at`: its edit when the row has one, and its fix
/// with `given` in it where the row's fix names `{name}`.
fn met(place: Found, word: &str, at: Span, given: Option<&str>) -> Option<Met> {
    let order = checker_order(place)?;
    let found = INDEX.binary_search_by(|(other, row)| (*other, TABLE.get(*row).map_or("", |row| row.form)).cmp(&(order, word))).ok()?;
    let row = INDEX.get(found).and_then(|(_, row)| TABLE.get(*row))?;
    let write = match row.write {
        Write::Swap => kept_edit(Some(Edit { at, text: row.nux.to_string() })),
        _ => None,
    };
    let fix = match given {
        Some(given) if !given.is_empty() && row.named.contains("{name}") && !row.named.contains("{rest}") => {
            Remedy::of_form(row.named.replace("{name}", given))
        }
        _ => row.kind.remedy(),
    };
    Some(Met { row, at, write, fix })
}

/// The order of the checker's places in [`INDEX`]; `None` for the
/// reader's.
const fn checker_order(place: Found) -> Option<u8> {
    match place {
        Found::Name => Some(0),
        Found::Type => Some(1),
        Found::Tag => Some(2),
        Found::Attribute => Some(3),
        Found::Character | Found::Mark | Found::TypeMark | Found::Declaration | Found::Step | Found::TestStep | Found::Matcher | Found::View | Found::FrameHead => None,
    }
}

// The index is built while the crate compiles: an index out of range or a
// sum past `usize` there stops the build, and never a run.

/// How many entries [`INDEX`] has: one for each row and each of the
/// checker's places it is found at.
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
const fn index_length() -> usize {
    let mut length = 0;
    let mut row = 0;
    while row < TABLE.len() {
        let found = TABLE[row].found;
        let mut each = 0;
        while each < found.len() {
            if checker_order(found[each]).is_some() {
                length += 1;
            }
            each += 1;
        }
        row += 1;
    }
    length
}

/// Whether the entry `one` sorts before `other`: by place, then by the
/// bytes of the row's form, as `str`'s own order does.
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
const fn sorts_before(one: (u8, usize), other: (u8, usize)) -> bool {
    if one.0 != other.0 {
        return one.0 < other.0;
    }
    let (one, other) = (TABLE[one.1].form.as_bytes(), TABLE[other.1].form.as_bytes());
    let mut at = 0;
    while at < one.len() && at < other.len() {
        if one[at] != other[at] {
            return one[at] < other[at];
        }
        at += 1;
    }
    one.len() < other.len()
}

/// The checker's rows, as (place, row of [`TABLE`]), sorted by place and
/// form. No two rows of one place spell one form: the build stops if two
/// do.
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
const fn index() -> [(u8, usize); INDEX_LENGTH] {
    let mut index = [(0, 0); INDEX_LENGTH];
    let mut filled = 0;
    let mut row = 0;
    while row < TABLE.len() {
        let found = TABLE[row].found;
        let mut each = 0;
        while each < found.len() {
            if let Some(order) = checker_order(found[each]) {
                index[filled] = (order, row);
                filled += 1;
            }
            each += 1;
        }
        row += 1;
    }
    // Sorted by insertion: the table is short, and this runs once, as the
    // crate compiles.
    let mut sorted = 1;
    while sorted < INDEX_LENGTH {
        let mut at = sorted;
        while at > 0 && sorts_before(index[at], index[at - 1]) {
            let before = index[at - 1];
            index[at - 1] = index[at];
            index[at] = before;
            at -= 1;
        }
        sorted += 1;
    }
    let mut at = 1;
    while at < INDEX_LENGTH {
        assert!(sorts_before(index[at - 1], index[at]), "two rows of one place of the checker spell one form");
        at += 1;
    }
    index
}

/// The levels of a binary search of [`INDEX`].
#[allow(clippy::arithmetic_side_effects)]
const fn index_depth() -> usize {
    let mut depth = 1;
    let mut left = INDEX_LENGTH;
    while left > 1 {
        left /= 2;
        depth += 1;
    }
    depth
}

const INDEX_LENGTH: usize = index_length();
/// The checker's rows, sorted by place and form, for a binary search.
const INDEX: [(u8, usize); INDEX_LENGTH] = index();
const INDEX_DEPTH: usize = index_depth();
