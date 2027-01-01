//! What a `.pr` file says, before anything is checked: the tree the reader
//! builds. Nothing in it is resolved. A name is the text written, a type is
//! the words written, and a call is a call whether it reaches an action, a
//! function or a send.
//!
//! Every node carries its [`Span`]: where it starts and where it ends.

use crate::refusals::{Edit, Kind, Remedy};
pub use primer_map::syntax::{Pos, RouteSurface, Span};

/// The text in a file that could not be read, what was expected there,
/// and what to do: the text to put in place when the reader knows it.
/// `at` covers the token or the line that is wrong; where something is
/// missing at the end of a line, the last token before it. It is empty
/// only for a file too large to read, at the file's start.
/// The reader makes each one boxed, so what its functions return through
/// every level of its recursion stays one pointer wide however much a
/// refusal holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub id: &'static str,
    pub at: Span,
    pub message: String,
    pub fix: Remedy,
    pub write: Option<Edit>,
}

impl Refused {
    /// A refusal of `kind` at `at`, with the kind's general remedy. Every
    /// kind the reader gives is listed in [`crate::refusals::READ`].
    pub(crate) fn new(kind: Kind, at: Span, message: impl Into<String>) -> Box<Self> {
        Box::new(Self { id: kind.id, at, message: message.into(), fix: kind.remedy(), write: None })
    }

    /// A token's two colors written `#432D25 dark #F3E9E0`, over the
    /// value: the edit writes them as `light-dark(#432D25, #F3E9E0)`.
    pub(crate) fn dark_word(at: Span, light: &str, dark: &str) -> Box<Self> {
        let written = format!("{}{}({light}, {dark}){0}", crate::words::QUOTE, crate::words::LIGHT_DARK);
        let message = format!(
            "`{}` after a color is not a form: a color that differs between light and dark is written `{written}`",
            crate::words::DARK
        );
        let kind = crate::refusals::COLOR_DARK_WORD;
        Box::new(Self { id: kind.id, at, message, fix: kind.remedy(), write: Some(Edit { at, text: written }) })
    }

    /// A comment after code on the same line, from its `//` to the end of
    /// the line.
    pub(crate) fn comment_after_code(at: Span) -> Box<Self> {
        let message = format!(
            "a comment is a line of its own: put `{}` and its text on the line above what it describes",
            crate::words::COMMENT
        );
        Self::new(crate::refusals::COMMENT_AFTER_CODE, at, message)
    }

    /// A line that starts with `--`, the whole comment: the edit writes
    /// `//` in place of the dashes.
    pub(crate) fn comment_dashes(at: Span) -> Box<Self> {
        let message = format!("a comment starts with `{}`, not `{}`", crate::words::COMMENT, crate::words::DASHES);
        let write = Some(Edit { at: along(at.start, count(crate::words::DASHES)), text: crate::words::COMMENT.to_string() });
        let kind = crate::refusals::COMMENT_DASHES;
        Box::new(Self { id: kind.id, at, message, fix: kind.remedy(), write })
    }

    /// Two dashes together after code on a line, over the run of them.
    /// A comment is not allowed there, and they are never a minus of a
    /// negative, so the message says how to write each. It has no edit:
    /// the reader cannot tell a note from a minus of a negative, and `//`
    /// after code is refused too.
    pub(crate) fn dashes_in_code(at: Span) -> Box<Self> {
        use crate::words::{COMMENT, DASHES, MINUS};
        let message = format!(
            "`{DASHES}` means nothing in Nux: a comment starts with `{COMMENT}` and goes on a line of its own, above what it describes, \
             and a minus of a negative is written with a space between the dashes, `a {MINUS} {MINUS}b`"
        );
        Self::new(crate::refusals::COMMENT_DASHES, at, message)
    }

    /// An `if` line of an action or a view with `then` and what follows it
    /// on the same line, over `then` and the rest of the line (`at`).
    /// `branches` is what follows `then`, and what follows `else` when the
    /// line has one, as written, when the reader can tell them apart;
    /// `bare` is whether nothing follows `then`. The edit, when there is
    /// one, writes each branch on a line of its own beneath the `if`.
    pub(crate) fn if_then(at: Span, branches: Option<(&str, Option<&str>)>, bare: bool, write: Option<Edit>) -> Box<Self> {
        use crate::words::{COLON, ELSE, IF, OPTIONAL, THEN};
        let message = format!(
            "an `{IF}` line holds only its condition: what follows `{THEN}` goes on a line of its own, indented beneath the `{IF}`, and `{ELSE}` on a line of its own; `c {OPTIONAL} a {COLON} b` chooses between two values, inside a value"
        );
        let fix = match branches {
            Some((yes, Some(no))) => format!(
                "Write `{yes}` on a line of its own, indented beneath the `{IF}`, then `{ELSE}` on a line of its own at the `{IF}`'s indent, and `{no}` indented beneath that."
            ),
            Some((yes, None)) => format!("Write `{yes}` on a line of its own, indented beneath the `{IF}`."),
            None if bare => format!("Remove `{THEN}`: the lines indented beneath the `{IF}` are what runs or shows when its condition holds."),
            None => format!(
                "Write the `{IF}` with its condition alone on its line, what runs or shows when the condition holds on a line of its own indented beneath it, and what runs otherwise beneath an `{ELSE}` line of its own at the `{IF}`'s indent. A branch that is itself an `{IF} … {THEN}` line is written the same way, beneath."
            ),
        };
        let fix = Remedy::written(crate::refusals::Written::IfThenLine, fix);
        Box::new(Self { id: crate::refusals::LINE_IF_THEN.id, at, message, fix, write })
    }

    /// A case of a `match` of lines or of a view written alone on its line
    /// with nothing beneath it, over its pattern (`at`). Every case runs
    /// or shows something; a choice where only some cases do is an `if`.
    pub(crate) fn case_empty(at: Span, chooses: Chooses) -> Box<Self> {
        use crate::words::{IF, LAMBDA, MATCH};
        let (holds, one, some) = match chooses {
            Chooses::Lines => ("the lines it runs", "one line", "only some cases run lines"),
            Chooses::Element => ("the element it shows", "the element", "only some cases show an element"),
        };
        let message = format!("a case written alone on its line holds {holds} indented beneath it, and nothing is beneath this one");
        let ways = [
            format!("write {holds} indented beneath the case"),
            format!("write {one} after `{LAMBDA}` on the case's line"),
            format!("where {some}, write an `{IF}` in place of the `{MATCH}`"),
        ];
        let fix = Remedy::one_of(crate::refusals::Written::CaseEmpty, "", &ways, ".");
        Box::new(Self { id: crate::refusals::SYNTAX_NOTHING_BENEATH.id, at, message, fix, write: None })
    }

    /// A case of a `match` in a view that gives a value where the view
    /// takes an element (`given`), over the case's line. `named` is a
    /// name a `derive` could take, a plain one, and `content` the tag of
    /// the element beneath which the `match` stands when that element
    /// shows nothing yet, so the derived name can be its content.
    /// Otherwise the fix offers two ways: the element the case shows,
    /// a `text` of its value, or the value chosen in a `derive`. A case
    /// that gives `none` shows nothing, which no case does: its fix offers
    /// an `if` in place of the `match`, or a `derive`.
    pub(crate) fn match_in_view(given: &Given, named: &str, content: Option<&str>) -> Box<Self> {
        use crate::words::{CASE, DERIVE, IF, LAMBDA, MATCH, NONE, TEXT, VIEW};
        let gives = match given.gives {
            Gives::Text => "quoted text",
            Gives::Number => "a number",
            Gives::Value => "a value",
        };
        let message = format!("a case of a `{MATCH}` in a view shows an element, and this case gives {gives}");
        let (fix, ways) = match content {
            // A case cannot show nothing: an `if` shows an element for
            // some cases only, and a `derive` chooses a value.
            _ if given.value == NONE => (
                format!(
                    "A case shows an element, and `{NONE}` shows nothing: where only some cases show an element, write an `{IF}` in place of the `{MATCH}`; or choose the value in a `{DERIVE}` and show its name in an element."
                ),
                2,
            ),
            Some(tag) => (
                format!(
                    "Declare a `{DERIVE}` in the component, before `{VIEW}`, with this `{MATCH}` beneath it, and write its name as the element's content, after `{tag}`: such as `{DERIVE} {named} =`, then `{tag} {named}`."
                ),
                1,
            ),
            None => {
                // The words a `text` shows: quoted text as written, and any
                // other value in a template.
                let words = match given.gives {
                    Gives::Text => given.value.clone(),
                    Gives::Number | Gives::Value => format!("`${{{}}}`", given.value),
                };
                let pattern = &given.pattern;
                (
                    format!(
                        "Write the element the case shows, `{CASE} {pattern} {LAMBDA} {TEXT} {words}`; or choose the value in a `{DERIVE}` and show its name in an element."
                    ),
                    2,
                )
            }
        };
        let fix = Remedy::written_ways(crate::refusals::Written::MatchInView, fix, ways);
        Box::new(Self { id: crate::refusals::VIEW_MATCH.id, at: given.at, message, fix, write: None })
    }

    /// `expect text` with no `==` after its `id`, another mark there, or
    /// no value after it, over what stands there (`at`): the whole form,
    /// with the `id` written.
    pub(crate) fn expect_text_form(at: Span, id: &str) -> Box<Self> {
        use crate::words::{EXPECT, TEXT};
        let equal = crate::words::spelled(Operator::Equal);
        let form = format!("{EXPECT} {TEXT} \"{id}\" {equal} \"…\"");
        let message = format!("`{EXPECT} {TEXT}` is written `{form}`: the `id`, then `{equal}`, then the words the element shows, in quotes");
        let fix = Remedy::written(crate::refusals::Written::ExpectTextForm, format!("Write the step as `{form}`, with the words the element shows between the quotes."));
        Box::new(Self { id: crate::refusals::SYNTAX_EXPECTED.id, at, message, fix, write: None })
    }

    /// `expect sent`, `expect called` or their `not` forms with nothing
    /// after them, at the end of the line (`at`): the whole form. `not` is
    /// whether it is the `not` form.
    pub(crate) fn expect_made_form(at: Span, made: Made, not: bool) -> Box<Self> {
        use crate::refusals::Written;
        use crate::words::{EXPECT, NOT};
        let word = made.word();
        let (named, carried, example, tag) = match made {
            Made::Sent => ("a send", "the fields it carried", "exposed name=\"headline\"", Written::ExpectSentForm),
            Made::Called => ("an answered send", "its parameters", "redeem code=\"SPRING\"", Written::ExpectCalledForm),
        };
        let (message, fix) = if not {
            let form = format!("{EXPECT} {NOT} {word} {}", made.example_name());
            (
                format!("`{EXPECT} {NOT} {word}` is written `{form}`: the name of {named} in reach, and nothing after it"),
                format!("Write the step as `{form}`, with the name of {named} the Experience must not {}.", made.verb()),
            )
        } else {
            let form = format!("{EXPECT} {word} {example}");
            (
                format!("`{EXPECT} {word}` is written `{form}`: the name of {named} in reach, then any of {carried}, by name"),
                format!("Write the step as `{form}`, with the name of {named} the Experience {}, then each to compare as `name=value`.", made.verb_s()),
            )
        };
        let fix = Remedy::written(tag, fix);
        Box::new(Self { id: crate::refusals::SYNTAX_EXPECTED.id, at, message, fix, write: None })
    }

    /// `expect sent` or `expect called` with the name in quotes, over the
    /// quoted text (`at`).
    pub(crate) fn expect_made_quoted(at: Span, made: Made, name: &str) -> Box<Self> {
        use crate::refusals::Written;
        use crate::words::EXPECT;
        let word = made.word();
        let (named, tag) = match made {
            Made::Sent => ("a send", Written::ExpectSentQuoted),
            Made::Called => ("an answered send", Written::ExpectCalledQuoted),
        };
        let message = format!("`{EXPECT} {word}` names {named} by its name, as an action names it, not in quotes: `{EXPECT} {word} {name}`");
        let fix = Remedy::written(tag, format!("Write the name without its quotes: `{EXPECT} {word} {name}`."));
        Box::new(Self { id: crate::refusals::SYNTAX_EXPECTED.id, at, message, fix, write: None })
    }

    /// `expect not sent` or `expect not called` with fields after the
    /// name, over the fields (`at`): it compares none.
    pub(crate) fn expect_not_made_fields(at: Span, made: Made, name: &str) -> Box<Self> {
        use crate::refusals::Written;
        use crate::words::{EXPECT, NOT};
        let word = made.word();
        let (none, some, tag) = match made {
            Made::Sent => (format!("no send of `{name}`"), "the fields of a send that was made", Written::ExpectNotSentFields),
            Made::Called => (format!("no call of `{name}`"), "the parameters of a call that was made", Written::ExpectNotCalledFields),
        };
        let message = format!("`{EXPECT} {NOT} {word}` says the Experience made {none}, so it compares nothing: `{EXPECT} {NOT} {word} {name}`");
        let ways = [
            format!("write `{EXPECT} {NOT} {word} {name}` with nothing after it"),
            format!("to check {some}, write `{EXPECT} {word} {name}` and what to compare"),
        ];
        let fix = Remedy::one_of(tag, "", &ways, ".");
        Box::new(Self { id: crate::refusals::SYNTAX_EXPECTED.id, at, message, fix, write: None })
    }

    /// `take "departure"` with its name in quotes, over the quoted text
    /// (`at`): a `take` takes a plain name, not quoted words.
    pub(crate) fn take_quoted_name(at: Span, name: &str) -> Box<Self> {
        use crate::refusals::Written;
        use crate::words::TAKE;
        let trimmed = name.trim();
        let plain = !trimmed.is_empty() && crate::is_name(trimmed);
        let (message, fix) = if plain {
            (
                format!("a `{TAKE}` is named by a plain name, not in quotes: `{TAKE} {trimmed}`"),
                format!("Write the name without quotes: `{TAKE} {trimmed}`."),
            )
        } else {
            (
                format!("a `{TAKE}` is named by a plain name, not in quotes, as `{TAKE} departure`"),
                format!("Give the `{TAKE}` a plain name with no quotes or spaces, such as `{TAKE} departure`."),
            )
        };
        let fix = Remedy::written(Written::TakeQuotedName, fix);
        Box::new(Self { id: crate::refusals::SYNTAX_EXPECTED.id, at, message, fix, write: None })
    }

    /// `since` with a name after it and no brackets, `since last_seen`,
    /// refused with `kind` at the name (`at`): `since` is called.
    pub(crate) fn since_brackets(kind: Kind, at: Span, name: &str) -> Box<Self> {
        use crate::words::SINCE;
        let message = format!("`{SINCE}` is called, with what it reads in brackets: `{SINCE}({name})`");
        let fix = Remedy::written(crate::refusals::Written::SinceBrackets, format!("Write `{SINCE}({name})`."));
        Box::new(Self { id: kind.id, at, message, fix, write: None })
    }

    /// An expression or a type nested past [`crate::limits::MAX_DEPTH`],
    /// at the text that goes too deep. Every tree the reader builds is
    /// checked against its limit before it grows, so no input can make a
    /// tree too deep to build, walk or drop. How much deeper the text goes
    /// is not read, so the message says only that it goes deeper.
    pub(crate) fn too_deep(at: Span) -> Box<Self> {
        let message = format!("an expression or a type nests at most {} levels deep, and this one goes deeper", crate::limits::MAX_DEPTH);
        Self::new(crate::refusals::LIMIT_DEPTH, at, message)
    }
}

/// From `at` to `length` characters after it, on its line.
pub(crate) fn along(at: Pos, length: u32) -> Span {
    Span::new(at, Pos::new(at.line, at.column.saturating_add(length)))
}

/// How many characters `text` is, as a column counts them.
pub(crate) fn count(text: &str) -> u32 {
    u32::try_from(text.chars().count()).unwrap_or(u32::MAX)
}

/// A file as read, and every place it could not be read, in file order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Parsed {
    pub file: File,
    pub refusals: Vec<Refused>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct File {
    pub uses: Vec<Use>,
    pub declarations: Vec<Declaration>,
    /// Parallel to [`Self::declarations`]: `true` when the declaration at the
    /// same index was written with a leading `export` keyword.
    pub exported_declarations: Vec<bool>,
    /// The comments after the last line of code: nothing is below them.
    pub comments_after: Vec<Comment>,
    /// What every refusal at the top of the file leaves, in file order
    /// ([`Broken`]): each line there the reader refused, but for a line of
    /// a component's own straight below a component, which is that
    /// component's ([`Component::broken`]); each declaration it read,
    /// other than a component, with a refusal on its lines; and each
    /// refusal elsewhere at the top of the file, or on a component's own
    /// line, that no line accounts for (a comment written the wrong way).
    pub broken: Vec<Broken>,
    /// Its tests written at the top of the file, beneath no component.
    pub tests: Vec<Test>,
    /// Its takes written at the top of the file, beneath no component.
    pub takes: Vec<Take>,
    /// Its previews written at the top of the file, beneath no component.
    pub previews: Vec<Preview>,
    /// Its named people for Play written at the top of the root file, beneath no component.
    pub people: Vec<Person>,
    /// The lines at the top of the file that set what every test of a
    /// test file starts with (`size`, `prefer`, `text-size`), each read as
    /// a step of a test, in file order.
    pub settings: Vec<TestStep>,
    /// Each `routes <name>` table written at the left edge of the file, in
    /// file order. A root file that has one is a program whose stack is
    /// that table's router.
    pub tables: Vec<RouteTable>,
    /// Each `goal "<event>" within <duration>` line written at the left edge
    /// of the file, in file order. At most one may appear, and only in the
    /// root file.
    pub goals: Vec<Goal>,
    /// Where blocks end that a refused line straight below may belong to:
    /// for each refusal, the end of the line of code before its line,
    /// where that line's previous sibling ends and the last line beneath
    /// it, all the way down. Every block that ends there is incomplete,
    /// as is the block that holds the refusal, though neither may hold a
    /// refusal of its own. In file order.
    pub left: Vec<Pos>,
    /// Whether the reader refused the file as a whole, so that nothing of
    /// it is read: its text is past the longest the reader reads, or a
    /// line of it nests past the deepest, which it cannot place.
    pub unread: bool,
}

impl File {
    /// Whether the declaration at `index` in [`Self::declarations`] carries an
    /// explicit `export` modifier.
    pub fn is_declaration_exported(&self, index: usize) -> bool {
        self.exported_declarations.get(index).copied().unwrap_or(false)
    }

    /// Whether this file writes at least one explicit `export` declaration or
    /// `export use` re-export, activating file-level privacy for unexported
    /// declarations.
    pub fn has_explicit_exports(&self) -> bool {
        self.exported_declarations.iter().any(|&exported| exported)
            || self.uses.iter().any(|used| used.exported)
    }
}

/// What a refusal leaves, at the top of a file ([`File::broken`]) or in a
/// component ([`Component::broken`]): what the refused text would have
/// declared is broken. The checker takes a broken name as declared, so
/// that no read of it is refused again, and never lists or suggests it.
///
/// Every refusal of the reader lies inside one, whichever layer of the
/// reader refused it. A line refused where a declaration belongs leaves
/// one for itself, with the names it salvaged. A refusal on the lines of
/// a declaration or member the reader kept (a line of an action, of a
/// view, a row, a field, a case, a step of a test) leaves one over that
/// declaration, with what the lines beneath it may declare. Any other
/// refusal (a comment written the wrong way) leaves one over its own
/// place that may declare any name, and, at the top of the file or on a
/// component's own line, may have been a component. Each also leaves the
/// declaration that holds it incomplete, which its place says: it lies
/// inside the declaration's span ([`Parsed::refusals`]).
///
/// A line whose indentation the reader refused is refused however its
/// text reads: where it is placed is a guess. Any refused line leaves
/// every block that ends straight above it incomplete as well
/// ([`File::left`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Broken {
    /// The line refused, with the lines beneath it.
    pub span: Span,
    /// The names it declares, as far as they could be read: the name after
    /// its first word, the names a `use` brings in, the props or the
    /// routes under `props` or `routes`.
    pub names: Vec<Name>,
    /// Whether it may declare names that are not among `names`. True
    /// unless the reader proved otherwise: it read the line's own words as
    /// far as its names go, as its first word's grammar has them, the line
    /// carries nothing over from the lines beneath it and is where it was
    /// written, and it read every line beneath it, or there are none. An
    /// enum (its values) and a `use` (the values of an enum it brings in)
    /// always may.
    pub more: bool,
    /// Whether it may have been a component: its first word is
    /// `component`, or no word of the language, or a line beneath it or
    /// carried on starts `component` or another language's component, or
    /// a line straight beneath it starts a member of a component.
    pub component: bool,
    /// Whether it is a `use`: its names are brought in from another file,
    /// for this file alone.
    pub brought: bool,
}

/// One comment line: `//` and its text, on a line of its own. Nothing
/// reads one but a tool: it changes no meaning.
///
/// The reader keeps each comment with what is below it: the next line of
/// code in the file, whatever its indentation, so a comment at the end of
/// a block is kept with what follows the block. It is kept on the item
/// that line starts (a declaration, a member, a field, a route row, a line
/// of an action, an element, a `match` case, a step of a test, an `else`),
/// or, when the line is not an item of its own (the line beneath an `on`
/// line, a task's schedule, an enum's values, attributes beneath an
/// element or a row, a value beneath `=`, a line a bracket carries on),
/// on the item that holds it. Each item's comments are in file order.
/// Comments after the last line of code are [`File::comments_after`].
/// Above a library's function, a comment is its description, kept here
/// only: the checked program has no place for one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    /// From the `//` to the end of the line.
    pub span: Span,
    /// Everything after the `//`, exactly as written.
    pub text: String,
}

/// A name as written.
#[derive(Debug, Clone, PartialEq)]
pub struct Name {
    pub text: String,
    pub span: Span,
}

/// A failure's code in a test step, `"timeout"`, and whether it is
/// written in quotes, as a value of the failure codes is.
#[derive(Debug, Clone, PartialEq)]
pub struct FailsCode {
    pub name: Name,
    pub quoted: bool,
}

/// Quoted text as written, without its quotes and with its escapes read.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub text: String,
    pub span: Span,
}

/// One imported name inside a `use` statement: `Name` or `Name as Alias`.
#[derive(Debug, Clone, PartialEq)]
pub struct UseName {
    /// Name exported by the target module.
    pub name: Name,
    /// Optional local alias bound in the importing file (`as <alias>`).
    pub alias: Option<Name>,
}

impl UseName {
    /// Local name bound in the importing file (`alias` when present, else `name`).
    pub fn local(&self) -> &Name {
        self.alias.as_ref().unwrap_or(&self.name)
    }
}

/// `use a, b as c from "path"` or `export use a, b from "path"`.
#[derive(Debug, Clone, PartialEq)]
pub struct Use {
    pub span: Span,
    /// Whether this statement starts with `export use`, re-exporting each
    /// locally bound name from this file.
    pub exported: bool,
    pub names: Vec<UseName>,
    pub from: Text,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Declaration {
    Component(Component),
    Shape(Shape),
    /// `[export] enum Name` and its indented variant lines.
    Enum(EnumDecl),
    /// `[export] type Name = Type`: a compile-time structural type alias.
    TypeAlias(TypeAlias),
    Resource(Resource),
    Send(Send),
    Function(Function),
    /// `export operation name(params...): Shape` and its bounded steps.
    Operation(Operation),
    /// A `derive` outside any component: a fact.
    Derive(Derive),
    /// A reused look, which an element takes with `class=`.
    Style(Style),
    /// The colors the Experience names, each for light and dark.
    Theme(Theme),
    /// A font of the Experience, by its name, and its files.
    Font(Font),
    /// `event client signed_up(plan: string)`: something that happens,
    /// with values, that the root hears on an `on` line.
    Event(Event),
    /// `keyframes breathe` and its frames: a timeline an element plays
    /// with `animation=`.
    Keyframes(Keyframes),
    /// `haptic confirm = "success"` or `haptic coin_burst` and its pulses:
    /// a named haptic preset alias or reusable multi-pulse pattern.
    Haptic(Haptic),
    /// `tag text-range  engine="TextModifierRange"  inside="text-motion"`
    /// and its attributes beneath it, as fields: a tag of the view that
    /// is an engine object, which only a library Nuxie ships declares.
    Tag(Tag),
}

/// `[export] type Name = Type`: a structural compile-time alias for a type.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeAlias {
    pub span: Span,
    pub name: Name,
    pub is: Type,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `[export] enum Name` and its indented cases (`closed`, `creating(draft: string)`).
#[derive(Debug, Clone, PartialEq)]
pub struct EnumDecl {
    pub span: Span,
    pub name: Name,
    pub variants: Vec<EnumVariant>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// One variant line inside an [`EnumDecl`]: `closed` or `creating(draft: string)`.
#[derive(Debug, Clone, PartialEq)]
pub struct EnumVariant {
    pub span: Span,
    pub name: Name,
    pub fields: Vec<VariantField>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// One typed payload field inside an [`EnumVariant`]: `draft: string`.
#[derive(Debug, Clone, PartialEq)]
pub struct VariantField {
    pub span: Span,
    pub name: Name,
    pub is: Type,
}

/// `case <pattern> = <value>` header of an `if case`, `else if case`, or `keep if case`.
#[derive(Debug, Clone, PartialEq)]
pub struct IfCaseHead {
    pub pattern_at: Span,
    pub pattern: Pattern,
    pub value: Expr,
}

/// `event on_select(id: string)` declared beneath a library `tag <name> host="..."`:
/// one typed host-widget event with zero or more positional payload parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct TagEvent {
    pub span: Span,
    pub name: Name,
    pub parameters: Vec<Parameter>,
    pub comments: Vec<Comment>,
}

/// One capability item written inside a `needs` clause: a built-in core
/// capability (`ui`, `device`, `cloud`, `host_ui`, `draft`) or a dotted
/// capability pattern (`drafts.read`, `sibling.<alias>.<operation>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub span: Span,
    pub pattern: String,
}

/// A brace-free `needs a, b` clause or indented `needs` block.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NeedsClause {
    /// Span covering from `needs` through the final listed capability item
    /// (or `None` when no `needs` clause was written).
    pub span: Option<Span>,
    pub items: Vec<Need>,
}

impl NeedsClause {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// `tag name`, the attributes on its line (`engine=`, `inside=`, `host=`), the
/// attributes the tag takes, one `name: type` field a line beneath it (each
/// with what follows its type kept as a shape's field's rules are), and any
/// `event name(params...)` lines declared beneath a host widget tag.
#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    pub span: Span,
    /// The word `tag`.
    pub word: Span,
    pub name: Name,
    /// The attributes written on its line, in the order written.
    pub attributes: Vec<Attribute>,
    /// In the order written.
    pub fields: Vec<Field>,
    /// Typed events declared beneath a host widget tag, in the order written.
    pub events: Vec<TagEvent>,
    /// Optional `needs` capabilities declared on this library tag.
    pub needs: NeedsClause,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `keyframes name`, the attributes on its line (`work-start=`,
/// `work-end=`), and its frames, one to a line beneath it.
#[derive(Debug, Clone, PartialEq)]
pub struct Keyframes {
    pub span: Span,
    /// The word `keyframes`.
    pub word: Span,
    pub name: Name,
    /// The attributes written on its line, in the order written.
    pub attributes: Vec<Attribute>,
    /// The frames written beneath it under no heading, in the order
    /// written.
    pub frames: Vec<Frame>,
    /// Its headings, in the order written, each the quoted `id` of an
    /// element with that element's frames beneath it ([`Heading`]).
    pub headings: Vec<Heading>,
    /// Bare `haptic` track headings written beneath `keyframes`, in the order
    /// written (at most one is permitted by the checker).
    pub haptics: Vec<HapticTrack>,
    /// Whether the reader refused a line beneath it, so its frames are not
    /// all known.
    pub broken: bool,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// Bare `haptic` track or quoted `haptic "<name>"` reference inside a
/// `keyframes` block: its line, optional referenced pattern name, any
/// erroneously written heading attributes, and its pulse lines beneath it.
#[derive(Debug, Clone, PartialEq)]
pub struct HapticTrack {
    pub span: Span,
    /// The keyword `haptic`.
    pub word: Span,
    /// Optional quoted name of a top-level `haptic <name>` pattern (`haptic "coin_burst"`).
    pub reference: Option<Text>,
    /// Attributes written on the `haptic` line (refused by checker as `haptic.heading_attr`).
    pub attributes: Vec<Attribute>,
    /// Pulse lines beneath `haptic`, in the order written (empty when `reference` is `Some`).
    pub pulses: Vec<Frame>,
}

/// Top-level `haptic <name>` declaration: either a single-line preset alias
/// (`haptic confirm = "success" [intensity=0.8]`) or a reusable multi-pulse
/// pattern (`haptic coin_burst` followed by pulse lines).
#[derive(Debug, Clone, PartialEq)]
pub struct Haptic {
    pub span: Span,
    /// The keyword `haptic`.
    pub word: Span,
    /// The declared token name.
    pub name: Name,
    /// Preset alias or multi-pulse pattern body.
    pub body: HapticBody,
    /// Whether the reader refused a line beneath a pulse pattern, so its
    /// pulses are not all known.
    pub broken: bool,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// The body of a top-level `haptic <name>` declaration.
#[derive(Debug, Clone, PartialEq)]
pub enum HapticBody {
    /// Single-line preset alias: `haptic confirm = "success" [intensity=0.8]`.
    Preset {
        preset: Text,
        intensity: Option<Expr>,
    },
    /// Multi-pulse pattern block: pulse lines beneath `haptic <name>`.
    Pattern {
        pulses: Vec<Frame>,
    },
}

/// `animator` inside a component: its state machine, a layer a line
/// beneath it ([`Layer`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Animator {
    /// Its line and every line beneath it.
    pub span: Span,
    /// The word `animator`.
    pub word: Span,
    /// `trigger <name>` declarations inside this `animator`.
    pub triggers: Vec<Name>,
    pub layers: Vec<Layer>,
    /// Whether the reader refused a line beneath it, so its layers are not
    /// all known.
    pub broken: bool,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `layer body` in an `animator`, optional layer settings (`mix=`, `additive=`),
/// and its lines beneath it (`entry`, `any`, `state`, `blend`, `mix`).
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub span: Span,
    pub name: Name,
    pub attributes: Vec<Attribute>,
    pub lines: Vec<AnimatorLine>,
}

/// A line of a layer: `entry`, `any`, `state name`, `blend name`, or `mix name`,
/// the settings on its line, optional blend/mix entries, and `to` lines beneath it.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimatorLine {
    /// Its line and every line beneath it.
    pub span: Span,
    /// Its first word.
    pub word: Span,
    pub kind: AnimatorLineKind,
    pub attributes: Vec<Attribute>,
    pub entries: Vec<BlendEntry>,
    pub moves: Vec<Move>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AnimatorLineKind {
    Entry,
    Any,
    State(Name),
    Blend(Name),
    Mix(Name),
}

/// One animation entry under a `blend` (`<number> animation="..."`) or `mix`
/// (`animation="..." weight=<expr>`).
#[derive(Debug, Clone, PartialEq)]
pub struct BlendEntry {
    pub span: Span,
    pub position: Option<(f64, Span)>,
    pub attributes: Vec<Attribute>,
}

/// `to cheer when=bought duration=200ms` beneath a line of a layer: a move
/// to the state it names, and its settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Move {
    pub span: Span,
    /// The word `to`.
    pub word: Span,
    pub to: Name,
    pub attributes: Vec<Attribute>,
}

/// A heading of a `keyframes` block: `"badge"`, the quoted `id` of an
/// element, alone on its line, and that element's frames beneath it.
#[derive(Debug, Clone, PartialEq)]
pub struct Heading {
    /// Its line and every line beneath it.
    pub span: Span,
    /// The `id` it names, and where it is written.
    pub name: Text,
    /// The attributes written on its line after the `id`, in the order
    /// written: `from=` and `to=`, the stretch of the block its element
    /// is drawn in.
    pub attributes: Vec<HeadingAttribute>,
    /// In the order written.
    pub frames: Vec<Frame>,
}

/// One attribute written on a heading line (`from=0.4s`, `to=80%`).
#[derive(Debug, Clone, PartialEq)]
pub struct HeadingAttribute {
    pub span: Span,
    pub name: Name,
    pub value_span: Span,
    pub value: HeadingValue,
}

/// The value written on a heading attribute: a time (`0.4s`, `400ms`), a
/// percent (`40%`), or any other expression read as a normal attribute value.
#[derive(Debug, Clone, PartialEq)]
pub enum HeadingValue {
    /// A time in milliseconds (`0.4s`, `400ms`), with its written unit.
    Time { ms: f64, unit: Unit },
    /// A percent (`40%`, `12.5%`).
    Percent(f64),
    /// Any other expression (refused by `heading_range`).
    Other(Expr),
}

/// One frame of a `keyframes` block: `50% opacity=0.4`, when it is and
/// the values it keys, on its line and on any lines beneath it.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// Its line and every line beneath it.
    pub span: Span,
    /// When it is, as its head writes it.
    pub at: FrameAt,
    /// Where its head is written.
    pub head: Span,
    /// In the order written: each property it keys, and an
    /// `animation-timing-function`.
    pub attributes: Vec<Attribute>,
}

/// When a frame is, as its head writes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FrameAt {
    /// A percent of the block: `from` is 0, `to` is 100.
    Percent(f64),
    /// A time from the block's start, in milliseconds: `100ms`, `1.2s`.
    Time(f64),
}

/// `event client|server <name>(<parameters>)`: something that happens,
/// with its values, which an Experience can start on. The root hears it
/// on an `on` line ([`Hearing`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub span: Span,
    /// Where it happens, written straight after `event`: none when it is
    /// left out, which the checker refuses (`event.place`).
    pub place: Option<SideAt>,
    pub name: Name,
    /// Its values, in order.
    pub parameters: Vec<Parameter>,
    /// An answer type written after the parameters, `: T`: read so the
    /// checker refuses it (`event.answer`).
    pub answer: Option<Type>,
    /// The lines written beneath it, when there are any: read so the
    /// checker refuses them (`event.answer`).
    pub beneath: Option<Span>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `style Name`, or `style Name from Base`, the attributes beneath it, and
/// its parts: `:disabled`, `:checked` or `::placeholder` on a line of its
/// own, its attributes beneath.
#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub span: Span,
    pub name: Name,
    /// The style it starts from, whose attributes its own replace.
    pub from: Option<Name>,
    /// In the order written.
    pub attributes: Vec<Attribute>,
    pub parts: Vec<StylePart>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `:disabled` in a style, and the attributes beneath it: the look the
/// element takes while the part holds. `::placeholder`, in a style or
/// under an element, is written with two.
#[derive(Debug, Clone, PartialEq)]
pub struct StylePart {
    /// Its line and every line beneath it.
    pub span: Span,
    /// The name after the `:` or `::`, which spans them too.
    pub name: Name,
    /// Whether it is written with `::`.
    pub doubled: bool,
    pub attributes: Vec<Attribute>,
}

/// `theme` (or `theme from "<module>"`) and its tokens beneath it.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub span: Span,
    /// The word `theme`.
    pub word: Span,
    /// Optional base module specifier (`theme from "brand/default"`).
    pub from: Option<Text>,
    pub tokens: Vec<ThemeToken>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `ink = #432D25`, or `ink = "light-dark(#432D25, #F3E9E0)"`: a color by
/// name, and its color in dark when it has one of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeToken {
    pub span: Span,
    pub name: Name,
    /// The color in light, as written, `#` and its digits.
    pub light: Text,
    /// The color in dark, as written, when `light-dark()` gives one.
    pub dark: Option<Text>,
    /// Where `light-dark()` is written bare, when it is: it is written in
    /// quotes, and the checker refuses it bare (`value.unquoted`).
    pub unquoted: Option<Span>,
}

/// `font "Brand" = "assets/brand.ttf"`, a font of one file, or `font
/// "Brand"` and its files by weight and slant beneath it.
#[derive(Debug, Clone, PartialEq)]
pub struct Font {
    pub span: Span,
    /// The word `font`.
    pub word: Span,
    /// The name a `font-family` names it by, as written.
    pub name: Text,
    /// In the order written: the one file on its line, or each line
    /// beneath it.
    pub faces: Vec<FontFace>,
    /// Whether the reader refused a line beneath it, so its files are not
    /// all known.
    pub broken: bool,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// One file of a font: `400 = "assets/brand-regular.ttf"`, a range of
/// weights `100 900 = "assets/brand.ttf"`, either with `italic` after its
/// weights (`400 italic = "assets/brand-italic.ttf"`), or the one file
/// written on the `font` line.
#[derive(Debug, Clone, PartialEq)]
pub struct FontFace {
    pub span: Span,
    /// The weights it draws, the lightest first, as written: one weight
    /// is both. `None` for the one file on the `font` line, which takes
    /// any weight.
    pub weights: Option<(f64, f64)>,
    /// Whether it draws italic text: `italic` written after its weights.
    pub italic: bool,
    /// Its path from the Experience's folder.
    pub path: Text,
}

/// The two sides of `light-dark(light, dark)`, when `expr` is a call of it
/// with two values handed by position: the one reading of the form, which
/// the reader takes for a token and the checker for a color in a style or
/// on a tag, each side read again as a color.
pub fn light_dark(expr: &Expr) -> Option<(&Expr, &Expr)> {
    match &expr.kind {
        ExprKind::Call { name, arguments } if name.text == crate::words::LIGHT_DARK => match arguments.as_slice() {
            [light, dark]
                if light.name.is_none()
                    && light.spread.is_none()
                    && dark.name.is_none()
                    && dark.spread.is_none() =>
            {
                Some((&light.value, &dark.value))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Whether `written`, the source where quoted text stands, its quotes and
/// all, is `text`, the text with its escapes read, in quotes letter for
/// letter, so a place inside the text is that place in the source. Text
/// written with an escape is not.
pub(crate) fn quoted_as_written(written: &str, text: &str) -> bool {
    written.strip_prefix(crate::words::QUOTE).and_then(|inner| inner.strip_suffix(crate::words::QUOTE)) == Some(text)
}

/// Whether `expr` is a call of `light-dark`, however it is written.
pub fn is_light_dark(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::Call { name, .. } if name.text == crate::words::LIGHT_DARK)
}

/// Whether `expr` is a call of `env` or `calc`, however it is written, or
/// a length in `rem`, with a `-` before it or not: a length the phone
/// gives, or one worked out.
pub fn is_length_form(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Call { name, .. } => name.text == crate::words::ENV || name.text == crate::words::CALC,
        ExprKind::Rem(_) => true,
        ExprKind::Negative(inner) => matches!(inner.kind, ExprKind::Rem(_)),
        _ => false,
    }
}

/// Where something runs or comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Client,
    Server,
    /// Hosted web surface (`event web`).
    Web,
}

/// A side and where it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideAt {
    pub side: Side,
    pub span: Span,
}

/// `shape Name` and its fields.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub span: Span,
    pub name: Name,
    /// What is written on the shape's own line after its name, read as a
    /// field's rules are so the checker refuses each where it is
    /// (`shape.attribute`): a shape's line ends at its name.
    pub rules: Vec<Rule>,
    pub fields: Vec<Field>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `resource client|server <name>: <Type>`: a value a host hands in.
#[derive(Debug, Clone, PartialEq)]
pub struct Resource {
    pub span: Span,
    /// The side whose host hands it in, written straight after `resource`:
    /// none when it is left out, which the checker refuses
    /// (`resource.place`).
    pub place: Option<SideAt>,
    pub name: Name,
    pub is: Type,
    /// `retry=...` written on its line: read so the checker refuses it
    /// (`resource.retry`), as a handed-in value is never asked.
    pub retry: Option<Box<RetryClause>>,
    /// `transient` written last on its line: read so the checker refuses
    /// it (`transient.handed_in`), as a handed-in value is never asked.
    pub transient: Option<Span>,
    /// Each `persist` written last on its line: read so the checker
    /// refuses the first (`persist.resource`).
    pub persist: Vec<Span>,
    /// Optional `needs` capabilities declared on this host resource.
    pub needs: NeedsClause,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `send client|server <name>(<parameters>)` with `: <Type>` after it when
/// it is answered: a call that makes something happen. One with an answer
/// type is sent into a mutation (`send m = name(…)`) and answered with a
/// value of that shape; one with none is told, as a line of its own, and
/// never answered.
#[derive(Debug, Clone, PartialEq)]
pub struct Send {
    pub span: Span,
    /// Declared with `source`: answered without changing anything, and
    /// asked by a `resource` of the root, never sent. A source always has
    /// its place written; its answer type may be left for each read of it
    /// to say.
    pub source: bool,
    /// Where it runs, written straight after `send`: none when it is left
    /// out, which the checker refuses (`send.place`).
    pub place: Option<SideAt>,
    pub name: Name,
    pub parameters: Vec<Parameter>,
    /// The type of its answer: a shape for a send, any type for a source.
    pub answer: Option<Type>,
    /// The steps beneath it, when lines are written beneath it: the work
    /// the server does when it is sent.
    pub body: Option<SendBody>,
    /// Optional `needs` capabilities declared on this host extern.
    pub needs: NeedsClause,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// The lines beneath a `send server` line: steps, as an action's lines are
/// read, and for a send with an answer type its last line, the answer.
#[derive(Debug, Clone, PartialEq)]
pub struct SendBody {
    /// Every line beneath the send.
    pub span: Span,
    pub steps: Vec<Step>,
    /// The last line, read as a value, when the send has an answer type
    /// and that line is not a step of its own (`let`, a block `if`, `else`,
    /// `send`, `refresh` or an assignment).
    pub answer: Option<Expr>,
}

/// `mutation <name>: <Type> [queue | parallel] [refreshes <resource>, …]
/// [then <action>] [else <action>]`, in the root: the place the answer of a
/// send lands. It reads as `<Type>?`.
#[derive(Debug, Clone, PartialEq)]
pub struct Mutation {
    pub span: Span,
    pub name: Name,
    pub is: Type,
    /// `queue` or `parallel`, when written.
    pub mode: Option<ModeAt>,
    /// `refreshes a, b`: the resources asked again each time an answer
    /// lands, as written.
    pub refreshes: Vec<Name>,
    /// `then <action>`: the action run once each time an answer lands.
    pub then: Option<ThenAt>,
    /// `else <action>`: the action run once each time a send fails at
    /// transport.
    pub else_action: Option<ThenAt>,
    /// `retry=...` written mistakenly on a mutation: read so the checker
    /// refuses it (`mutation.retry`).
    pub retry: Option<Box<RetryClause>>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `retry=backoff(<attempts>, base=<duration>, max=<duration>)` on a `resource`
/// (or mistakenly on a `mutation` / handed-in `resource`).
#[derive(Debug, Clone, PartialEq)]
pub struct RetryClause {
    pub span: Span,
    /// What follows `retry=`, as written: expected to be `backoff(...)`.
    pub policy: Expr,
}

/// `resource <name> = <source>(<arguments>) [when <condition>]
/// [retry=backoff(...)] [transient]`, in the root: a read of a source, asked
/// again each time an argument changes, and only while the condition holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub span: Span,
    pub name: Name,
    /// The type written after the name, `resource headline: Headline =
    /// …`: the answer's type, for a source that does not say it.
    pub is: Option<Type>,
    /// What follows `=`, as written: a call of a source, or its name.
    pub call: Expr,
    /// The condition after `when`.
    pub when: Option<Expr>,
    /// Optional declarative retry policy (`retry=backoff(...)`).
    pub retry: Option<Box<RetryClause>>,
    /// The word `transient`, last on the line: its answer is kept off the
    /// person's device between launches.
    pub transient: Option<Span>,
    /// Each `persist` written last on its line: read so the checker
    /// refuses the first (`persist.resource`).
    pub persist: Vec<Span>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `then <action>` on a mutation's line: where it is written, and the
/// action's name.
#[derive(Debug, Clone, PartialEq)]
pub struct ThenAt {
    pub span: Span,
    pub action: Name,
}

/// What a mutation does with a second send while one is out, as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// `latest`: a second send supersedes the one in flight, dropping the earlier answer.
    Latest,
    /// `queue`: each send waits its turn.
    Queue,
    /// `parallel`: every send goes out at once.
    Parallel,
}

/// A mode and where it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeAt {
    pub mode: Mode,
    pub span: Span,
}

/// `fn <name>(<parameters>): <Type> = <value>`: a function is worked out
/// from its body, and the reader refuses one with none (`fn.no_body`).
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub span: Span,
    pub name: Name,
    pub parameters: Vec<Parameter>,
    pub returns: Type,
    pub body: Expr,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `export operation name(params...): Shape` and its bounded body steps.
#[derive(Debug, Clone, PartialEq)]
pub struct Operation {
    pub span: Span,
    pub name: Name,
    pub parameters: Vec<Parameter>,
    pub returns: Type,
    /// Explicit `needs` capabilities declared on this operation (inline or
    /// indented block).
    pub needs: NeedsClause,
    pub steps: Vec<OperationStep>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// An `else` block inside an [`OperationStep::If`].
#[derive(Debug, Clone, PartialEq)]
pub struct OperationSteps {
    pub span: Span,
    pub steps: Vec<OperationStep>,
    pub comments: Vec<Comment>,
}

/// One step inside an `export operation` body.
#[derive(Debug, Clone, PartialEq)]
pub enum OperationStep {
    Let {
        span: Span,
        name: Name,
        is: Option<Type>,
        value: Expr,
        comments: Vec<Comment>,
    },
    If {
        span: Span,
        condition: Expr,
        then: Vec<OperationStep>,
        otherwise: Option<OperationSteps>,
        comments: Vec<Comment>,
    },
    IfCase {
        span: Span,
        head: Box<IfCaseHead>,
        then: Vec<OperationStep>,
        otherwise: Option<OperationSteps>,
        comments: Vec<Comment>,
    },
    Match {
        span: Span,
        subject: Expr,
        cases: Vec<OperationCase>,
        comments: Vec<Comment>,
    },
    /// Terminal return expression (or disallowed bare statement caught by checker).
    Expr {
        span: Span,
        value: Expr,
        comments: Vec<Comment>,
    },
}

/// One `case` arm of an [`OperationStep::Match`].
#[derive(Debug, Clone, PartialEq)]
pub struct OperationCase {
    pub span: Span,
    pub at: Span,
    /// Whether the arm started with `case`.
    pub word: bool,
    /// How the pattern was joined to its body (`=>`, `->`, `:`, or none).
    pub mark: CaseMark,
    /// Whether the arm body was written on the same line as the header.
    pub one_line: bool,
    pub pattern: Pattern,
    pub steps: Vec<OperationStep>,
    pub comments: Vec<Comment>,
}

/// One parameter of a declaration. A parameter of a `source` or `send`
/// line the host answers may leave out its type, `props`, and the call
/// states it by handing a value of a declared shape; written `props?`,
/// the call may leave it out (`optional`). The checker refuses a type left
/// out anywhere else (`parameter.type_missing`).
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    pub span: Span,
    pub name: Name,
    pub is: Option<Type>,
    /// `?` after the name of a parameter with no type.
    pub optional: bool,
}

/// `name: type`, optional `= default`, and on a shape's field the rules after the type.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub span: Span,
    pub name: Name,
    pub is: Type,
    /// Optional compile-time fixed default expression (`= <expr>`), allowed on
    /// component `props` lines and `shape` fields.
    pub default: Option<Expr>,
    /// What follows the type on a shape's field, in the order written:
    /// `required`, `min=1`. Kept as written; the checker judges each.
    /// Empty everywhere else a field is written.
    pub rules: Vec<Rule>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// One word after a shape's field's type, as written: a mark,
/// `required`, with no value, or a pair, `min=1`, with its value.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub span: Span,
    pub name: Name,
    pub value: Option<Expr>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Type {
    pub span: Span,
    pub kind: TypeKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeKind {
    /// A name: a built-in type, or a declared shape.
    Named(String),
    /// `enum<"annual", "monthly">`: a set of text values written where it
    /// is used, its members in the order written.
    Enum(Vec<Text>),
    /// `T[]`.
    List(Box<Type>),
    /// `option<T>`; also `action?`, read so the checker refuses it as an
    /// action prop that may be `none` (`prop.optional_action`).
    Optional(Box<Type>),
    /// `action`, or `action(T)` when it receives a value.
    Action(Option<Box<Type>>),
    /// `map(K, V)`.
    Map { key: Box<Type>, value: Box<Type> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Component {
    pub span: Span,
    pub name: Name,
    /// `transferable` after its name, where it is written: one living
    /// instance of it flies between two of its uses a `move` row pairs.
    pub transferable: Option<Span>,
    pub members: Vec<Member>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
    /// What every refusal in the component leaves, in file order
    /// ([`Broken`]): each line where a member belongs that the reader
    /// refused, beneath the component, or at the top of the file below it,
    /// when its first word starts a member (`props` indented with a tab),
    /// a field of `props` or a row of `routes`; each member it read with a
    /// refusal on its lines (`action leave`, indented a level too deep,
    /// declares `leave`); and each refusal among its members that no line
    /// accounts for (a comment written the wrong way).
    pub broken: Vec<Broken>,
}

/// One declaration inside a component, in the order written.
#[derive(Debug, Clone, PartialEq)]
pub enum Member {
    Props { span: Span, fields: Vec<Field>, comments: Vec<Comment> },
    State(State),
    Derive(Derive),
    Action(Action),
    /// `slot` (default slot) or `slot <name>` (named slot): allows a use of
    /// this component to pass child elements into this slot.
    Slot { span: Span, name: Option<Name>, comments: Vec<Comment> },
    View { span: Span, nodes: Vec<Node>, comments: Vec<Comment> },
    /// `animator` and its layers.
    Animator(Animator),
    /// `routes nav` and its rows, written inside a component: read so that
    /// the checker can refuse it where it is (`routes.place`).
    Table(RouteTable),
    /// `goal "..." within 14d`, written inside a component: read so that
    /// the checker can refuse it where it is (`goal.place`).
    Goal(Goal),
    /// `on signed_up` and the one line beneath it.
    Hearing(Hearing),
    Task(Task),
    Test(Test),
    /// Read so that the checker can refuse it where it is
    /// (`declaration.in_component`).
    Resource(Resource),
    Send(Send),
    Mutation(Mutation),
    /// `resource taken = check(name=name)`: a read of a source.
    Asked(Asked),
}

impl Member {
    /// Its line and every line beneath it.
    pub fn span(&self) -> Span {
        match self {
            Self::Props { span, .. } | Self::Slot { span, .. } | Self::View { span, .. } => *span,
            Self::Table(table) => table.span,
            Self::Goal(goal) => goal.span,
            Self::Animator(animator) => animator.span,
            Self::State(state) => state.span,
            Self::Derive(derive) => derive.span,
            Self::Action(action) => action.span,
            Self::Hearing(hearing) => hearing.span,
            Self::Task(task) => task.span,
            Self::Test(test) => test.span,
            Self::Resource(resource) => resource.span,
            Self::Send(send) => send.span,
            Self::Mutation(mutation) => mutation.span,
            Self::Asked(asked) => asked.span,
        }
    }
}

impl Declaration {
    /// Its line and every line beneath it.
    pub fn span(&self) -> Span {
        match self {
            Self::Component(component) => component.span,
            Self::Shape(shape) => shape.span,
            Self::Enum(decl) => decl.span,
            Self::TypeAlias(alias) => alias.span,
            Self::Resource(resource) => resource.span,
            Self::Send(send) => send.span,
            Self::Function(function) => function.span,
            Self::Operation(operation) => operation.span,
            Self::Derive(derive) => derive.span,
            Self::Style(style) => style.span,
            Self::Theme(theme) => theme.span,
            Self::Font(font) => font.span,
            Self::Event(event) => event.span,
            Self::Keyframes(keyframes) => keyframes.span,
            Self::Haptic(haptic) => haptic.span,
            Self::Tag(tag) => tag.span,
        }
    }
}

/// `state name = value`, or `state name: Type = value`, and `persist`
/// after a value written on its line.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub span: Span,
    pub name: Name,
    pub is: Option<Type>,
    pub value: Expr,
    /// Each `persist` written last on its line, after the value, in the
    /// order written: one marks the state saved to the server as the person
    /// goes; the checker refuses a second (`persist.twice`), and the word
    /// on a state of a component that is not the root (`persist.root`).
    pub persist: Vec<Span>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `derive name = value`.
#[derive(Debug, Clone, PartialEq)]
pub struct Derive {
    pub span: Span,
    pub name: Name,
    pub value: Expr,
    /// Each `persist` written last on its line, after the value: read so
    /// the checker refuses it at the first (`persist.derive`).
    pub persist: Vec<Span>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `action name(receives)` and its lines.
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub span: Span,
    pub name: Name,
    pub receives: Vec<Field>,
    /// Each value it receives written with no type, `pick(n)`, read so the
    /// checker refuses it (`parameter.type_missing`); not among `receives`.
    pub untyped: Vec<Parameter>,
    /// Optional explicit capability requirements (`needs ui, device` or
    /// indented `needs` block).
    pub needs: NeedsClause,
    pub steps: Vec<Step>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// One line of an action, with what is indented under it.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// `failed = false`.
    Assign { span: Span, name: Name, value: Expr, comments: Vec<Comment> },
    /// A call, or a name called bare: `finish()`, `exposed("headline")`,
    /// `exit`. Whether it reaches an action or a send is the checker's to
    /// say.
    Call { span: Span, call: Expr, comments: Vec<Comment> },
    /// `send contact = create_contact(email="…")`: a send whose answer
    /// lands in a mutation. `call` is what follows `=`, as written.
    Send { span: Span, mutation: Name, call: Expr, comments: Vec<Comment> },
    /// `let total = price * count`: a value named for the lines after it
    /// in its block. In steps, a type may be written after the name, `let
    /// who: Customer = customer()`: the answer's type, for a source that
    /// does not say it.
    Let { span: Span, name: Name, is: Option<Type>, value: Expr, comments: Vec<Comment> },
    /// `refresh taken`: asks a resource of the root again.
    Refresh { span: Span, read: Name, comments: Vec<Comment> },
    /// `fire celebrate`: fires a declared trigger of this component's `animator`.
    Fire { span: Span, trigger: Name, comments: Vec<Comment> },
    /// `haptic "selection"` or `haptic "medium" intensity=0.85`.
    Haptic { span: Span, preset: Expr, intensity: Option<Expr>, comments: Vec<Comment> },
    If { span: Span, condition: Expr, then: Vec<Step>, otherwise: Option<Steps>, comments: Vec<Comment> },
    /// `if case <pattern> = <value>` and its lines.
    IfCase { span: Span, head: Box<IfCaseHead>, then: Vec<Step>, otherwise: Option<Steps>, comments: Vec<Comment> },
    /// `match picked` and its cases, each the lines that run when the
    /// value matched is that case. `broken` is whether a case's line was
    /// refused as it was read, so the cases kept may leave out one
    /// written. `chooser` is the `match` as written ([`Chooser`]).
    Match { span: Span, value: Expr, cases: Vec<StepCase>, broken: bool, chooser: Box<Chooser>, comments: Vec<Comment> },
}

/// A `match` as its author wrote it, which the reader keeps for the
/// checker, the one that knows what the value matched is. A `match` takes
/// a value that may be `none`; one that matches any other is refused
/// (`match.subject`), with a fix built from these cases and, when the
/// checker finds it would compile, the edit that writes the whole `match`
/// as a choice by comparison. The reader reads past a case that starts
/// with `case`, a `=>` written for `->` and a case of a view that gives a
/// value; each is refused only where the value matched may be `none`
/// (`held`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Chooser {
    /// From `match` to the end of its last case's lines.
    pub at: Span,
    /// The value matched, as written.
    pub subject: String,
    /// How tightly the value matched binds, which says where it takes
    /// brackets in a comparison, after `not` and before `?`.
    pub binds: Binds,
    /// The spaces before `match`: the indent of the lines an edit writes.
    pub indent: usize,
    /// Each case read, in order.
    pub cases: Vec<CaseWritten>,
    /// Whether every case was read, so an edit can be built from them.
    pub whole: bool,
    /// Whether the `match` line is one line of text and the value matched
    /// is a plain value: a name, or fields of one read with `.`.
    pub plain: bool,
    /// What the reader read past, refused where the value matched may be
    /// `none`.
    pub held: Vec<Refused>,
}

impl Chooser {
    /// Whether the `match` is written simply enough that an edit writing
    /// it whole as a choice by comparison is offered: every case read, the
    /// value matched plain on a one-line `match` line ([`Self::plain`]), no
    /// comment among the cases, and every case simple
    /// ([`CaseWritten::simple`]). Then each comparison it writes reads the
    /// value matched alone and narrows nothing, so what each case gives,
    /// runs or shows is checked beneath it as it was beneath the case. Any
    /// other `match` keeps its refusal and its fix, and gets no edit: the
    /// one rule for every edit that writes a whole `match` again. The
    /// checker adds the one rule only it can ask: the value matched is not
    /// a boolean, whose own test is the condition.
    pub(crate) fn simple(&self) -> bool {
        self.whole && self.plain && self.cases.iter().all(|case| case.simple && case.above.is_empty()) // unmetered: the cases of one `match`, charged by the checker as it decided them
    }

    /// `pattern` compared with the value matched, `plan == "annual"`, the
    /// value in brackets where it binds looser than a comparison.
    pub(crate) fn compare(&self, pattern: &str) -> String {
        let equal = crate::words::spelled(Operator::Equal);
        match self.binds {
            Binds::Tight => format!("{} {equal} {pattern}", self.subject),
            _ => format!("({}) {equal} {pattern}", self.subject),
        }
    }

    /// The value matched as a choice's condition, before `?`.
    pub(crate) fn chosen(&self) -> String {
        match self.binds {
            Binds::Choice => format!("({})", self.subject),
            _ => self.subject.clone(),
        }
    }

    /// The value matched after `not`.
    pub(crate) fn negated(&self) -> String {
        match self.binds {
            Binds::Tight | Binds::Compared => self.subject.clone(),
            _ => format!("({})", self.subject),
        }
    }

    /// The case whose pattern is written `pattern`, the first.
    pub(crate) fn case(&self, pattern: &str) -> Option<&CaseWritten> {
        self.cases.iter().find(|case| case.pattern == pattern) // unmetered: the cases of one `match`, charged by the checker as it decided them
    }

    /// The cases a boolean's `if` and `else` take: the `true` case, or the
    /// `else` where a `false` case is written; and the `false` case, or the
    /// `else` where a `true` case is written.
    pub(crate) fn sides(&self) -> (Option<&CaseWritten>, Option<&CaseWritten>) {
        use crate::words::{ELSE, FALSE, TRUE};
        let (yes, no, otherwise) = (self.case(TRUE), self.case(FALSE), self.case(ELSE));
        (yes.or(otherwise.filter(|_| no.is_some())), no.or(otherwise.filter(|_| yes.is_some())))
    }

    /// At most the bytes any choice by comparison written from every case
    /// holds ([`Self::value_chain`], [`Self::chain_edit`]): the value
    /// matched once for each case, each case's pattern, what it gives,
    /// runs or shows, its comments, and the words and indent between.
    /// Worked out from the lengths alone, before anything is built: a
    /// long value matched over many cases would write it many times.
    pub(crate) fn chain_bytes(&self) -> usize {
        // The words and spaces around one case's comparison, at most:
        // `else if `, the brackets, ` == `, ` ? `, ` : ` and a line break.
        const AROUND: usize = 24;
        let mut bytes = 0usize;
        for case in &self.cases { // unmetered: the cases of one `match`, charged by the checker as it decided them
            let comments = case.above.iter().fold(0usize, |sum, comment| sum.saturating_add(comment.len()).saturating_add(self.indent).saturating_add(1)); // unmetered: the comments of one case, each written once
            let written = [self.subject.len(), case.pattern.len(), case.value.as_ref().map_or(0, String::len), case.lines.as_ref().map_or(0, CaseLines::len), comments, self.indent, AROUND];
            bytes = written.iter().fold(bytes, |sum, part| sum.saturating_add(*part)); // unmetered: a fixed list of lengths
        }
        bytes
    }

    /// At least the bytes the `match` takes as written: the value matched,
    /// and for each case its indent, pattern, `->`, value, comments and
    /// line break. What a choice built from it is held to where nothing
    /// charges for it ([`crate::foreign::switch_value`]).
    pub(crate) fn written_bytes(&self) -> usize {
        let mut bytes = self.subject.len();
        for case in &self.cases { // unmetered: the cases of one `match`, each looked at once
            let comments = case.above.iter().fold(0usize, |sum, comment| sum.saturating_add(comment.len()).saturating_add(1)); // unmetered: the comments of one case, each looked at once
            let written = [self.indent, case.pattern.len(), 2, case.value.as_ref().map_or(0, String::len), comments, 1];
            bytes = written.iter().fold(bytes, |sum, part| sum.saturating_add(*part)); // unmetered: a fixed list of lengths
        }
        bytes
    }

    /// Whether a choice written from every case fits in a source file: one
    /// that does not could never be checked ([`crate::limits::MAX_SOURCE_BYTES`]),
    /// so none is built.
    fn chain_fits(&self) -> bool {
        self.chain_bytes() <= crate::limits::MAX_SOURCE_BYTES
    }

    /// The choice that gives each case's value in turn, `plan == "annual" ?
    /// annual_product : plan == "monthly" ? monthly_product :
    /// offer_product`: every case before the last compared, and the last
    /// case's value given when no comparison holds. `None` with fewer than
    /// two cases, an `else` before the last, a case that gives no value on
    /// its line, a choice too long for a source file
    /// ([`Self::chain_bytes`]), or one the reader would refuse as a value
    /// on a line of its own: each comparison nests the choice a level
    /// deeper, so many cases pass [`crate::limits::MAX_DEPTH`]
    /// ([`crate::read::reads_as_value`]).
    pub(crate) fn value_chain(&self) -> Option<String> {
        use crate::words::{COLON, ELSE, OPTIONAL};
        let (last, before) = self.cases.split_last()?;
        if before.is_empty() || before.iter().any(|case| case.pattern == ELSE) || !self.chain_fits() { // unmetered: as above
            return None;
        }
        let mut text = String::new();
        for case in before { // unmetered: as above
            text.push_str(&format!("{} {OPTIONAL} {} {COLON} ", self.compare(&case.pattern), case.value.as_deref()?));
        }
        text.push_str(last.value.as_deref()?);
        Some(text).filter(|text| crate::read::reads_as_value(text))
    }

    /// The choice of a boolean's two values, `lit ? "On" : "Off"`, when
    /// both sides give one on their line ([`Self::sides`]) and the reader
    /// reads it as a value on a line of its own
    /// ([`crate::read::reads_as_value`]).
    pub(crate) fn boolean_choice(&self) -> Option<String> {
        use crate::words::{COLON, OPTIONAL};
        let (yes, no) = self.sides();
        Some(format!("{} {OPTIONAL} {} {COLON} {}", self.chosen(), yes?.value.as_deref()?, no?.value.as_deref()?)).filter(|text| crate::read::reads_as_value(text))
    }

    /// The edit that writes the whole `match` as a choice by comparison
    /// ([`Self::value_chain`] of every case). Asked only of a `match`
    /// written simply ([`Self::simple`]).
    pub(crate) fn value_edit(&self) -> Option<Edit> {
        let text = self.value_chain()?;
        Some(Edit { at: self.at, text })
    }

    /// The edit that writes the whole `match` as an `if`, an `else if` for
    /// each case after the first and, when `closed` (the cases cover every
    /// value, or the last is `else`), `else` for the last; each with its
    /// line beneath it as written. Asked only of a `match` written simply
    /// ([`Self::simple`]). `None` when a case's line cannot be moved, an
    /// `else` is not last, there is one case only and it covers every
    /// value, or the lines would be too long for a source file
    /// ([`Self::chain_bytes`]). `source` is the text of the file the
    /// `match` is in.
    pub(crate) fn chain_edit(&self, source: &str, closed: bool) -> Option<Edit> {
        use crate::words::{ELSE, IF};
        let count = self.cases.len();
        if (count == 1 && closed) || !self.chain_fits() {
            return None;
        }
        let mut heads = Vec::with_capacity(count);
        for (index, case) in self.cases.iter().enumerate() { // unmetered: as above
            let last = index.saturating_add(1) == count;
            if case.pattern == ELSE && !last {
                return None;
            }
            heads.push(match index {
                0 if case.pattern == ELSE => return None,
                0 => format!("{IF} {}", self.compare(&case.pattern)),
                _ if case.pattern == ELSE || (closed && last) => ELSE.to_string(),
                _ => format!("{ELSE} {IF} {}", self.compare(&case.pattern)),
            });
        }
        self.lines_edit(source, self.cases.iter().zip(heads)) // unmetered: as above
    }

    /// The edit that writes the stack's `match` as a line for each page
    /// beneath the `for` over the stack, whose item is `item`: `if
    /// e.name == "paywall"` for each case, with its component beneath it.
    /// Asked only of a `match` written simply ([`Self::simple`]). `None`
    /// when a case names no route by a plain name. `source` is the text of
    /// the file it is in.
    pub(crate) fn pages_edit(&self, source: &str, item: &str) -> Option<Edit> {
        use crate::words::{ELSE, ENTRY_NAME, IF};
        let equal = crate::words::spelled(Operator::Equal);
        let mut heads = Vec::with_capacity(self.cases.len());
        for case in &self.cases { // unmetered: as above
            if crate::tokens::leading_name(&case.pattern) != case.pattern || case.pattern.is_empty() || case.pattern == ELSE {
                return None;
            }
            heads.push(format!("{IF} {item}.{ENTRY_NAME} {equal} \"{}\"", case.pattern));
        }
        self.lines_edit(source, self.cases.iter().zip(heads)) // unmetered: as above
    }

    /// The edit that writes each case's line, `head`, at the `match`'s
    /// indent, with its line beneath it ([`CaseLines::written`] from
    /// `source`), in place of the whole `match`.
    fn lines_edit<'c>(&self, source: &str, cases: impl Iterator<Item = (&'c CaseWritten, String)>) -> Option<Edit> {
        let indent = " ".repeat(self.indent);
        let mut text = String::new();
        for (index, (case, head)) in cases.enumerate() { // unmetered: as above
            if index > 0 {
                text.push_str(&indent);
            }
            text.push_str(&head);
            text.push('\n');
            text.push_str(&case.lines.as_ref()?.written(source)?);
        }
        text.pop();
        Some(Edit { at: self.at, text })
    }
}

/// How tightly a value binds, for the brackets it takes where it is
/// written beside an operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Binds {
    /// Tighter than a comparison: a name, a field, a call, a sum.
    #[default]
    Tight,
    /// A comparison, or `not`.
    Compared,
    /// `and`, `or` or `??`.
    Loose,
    /// A choice, a function or a `match`.
    Choice,
}

/// One case of a `match` as written ([`Chooser`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CaseWritten {
    /// Where its pattern is written.
    pub at: Span,
    /// Its pattern as written: `annual`, `"FRIEND"`, `1`, `none`, `else`.
    pub pattern: String,
    /// Whether it starts with `case`.
    pub word: bool,
    /// The mark after its pattern, as written.
    pub mark: CaseMark,
    /// From the start of its line through that mark, or through the
    /// pattern when there is none: what `match.case_form`'s edit writes
    /// again.
    pub head: Span,
    /// The value it gives after `=>` (or a refused `->`), when that is on its line: a case of
    /// a value, or a case of a view that gives a value.
    pub value: Option<String>,
    /// What it runs or shows ([`CaseLines`]): a case of lines or of a view.
    pub lines: Option<CaseLines>,
    /// Whether it is one line of text with nothing beneath but, in lines
    /// or a view, one line of text holding no `if`, `match` or `for` and
    /// with nothing beneath it or above it: `annual -> 10`, `annual ->
    /// n = 10`, or `annual` and `n = 10` beneath it.
    pub simple: bool,
    /// The comments above it, each as written from `//`.
    pub above: Vec<String>,
}

/// What a case of a `match` of lines or of a view runs or shows, as an
/// edit that writes the `match` again writes it: lines indented two
/// spaces past the `match`, each ending in a line break.
#[derive(Debug, Clone, PartialEq)]
pub enum CaseLines {
    /// The line after `=>` (or a refused `->`), so written.
    One(String),
    /// The lines beneath the case: the file's text from byte `from` to
    /// `to`, each line of it with `by` spaces taken off when it is
    /// written ([`Self::written`]). Kept as a place in the text, not as
    /// a copy, since a case's lines hold every `match` beneath it, whose
    /// cases' lines would copy the same text again at each level; the
    /// text is written only when an edit is built, whose length the
    /// checker charges first ([`Chooser::chain_bytes`]).
    Beneath { from: usize, to: usize, by: usize },
}

impl CaseLines {
    /// At most the bytes the lines hold once written.
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::One(text) => text.len(),
            Self::Beneath { from, to, .. } => to.saturating_sub(*from).saturating_add(1),
        }
    }

    /// The lines, written from `source`, the text of the file they are in:
    /// each line beneath moved out by `by` spaces, comments and empty lines
    /// among them. `None` when a line has fewer spaces before it than that,
    /// or the place is not in the text. Linear in the lines.
    pub(crate) fn written(&self, source: &str) -> Option<String> {
        let (from, to, by) = match self {
            Self::One(text) => return Some(text.clone()),
            Self::Beneath { from, to, by } => (*from, *to, *by),
        };
        let written = source.get(from..to)?;
        let mut out = String::with_capacity(written.len().saturating_add(1));
        for line in written.split('\n') { // unmetered: the lines, each written once, whose length the checker charged
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.trim().is_empty() {
                out.push('\n');
                continue;
            }
            let spaces = line.len().saturating_sub(line.trim_start_matches(' ').len());
            if spaces < by {
                return None;
            }
            out.push_str(line.get(by..)?);
            out.push('\n');
        }
        Some(out)
    }
}

/// What a `match` of lines or of a view chooses by its cases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chooses {
    Lines,
    Element,
}

impl Chooses {
    /// What a case of such a `match` does with what it holds.
    pub(crate) fn verb(self) -> &'static str {
        match self {
            Self::Lines => "runs",
            Self::Element => "shows",
        }
    }
}

/// The mark written after a case's pattern ([`CaseWritten::mark`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaseMark {
    /// None: the case's lines are beneath it.
    #[default]
    None,
    /// `->`.
    Arrow,
    /// `=>`.
    Lambda,
    /// `:`, after `case`.
    Colon,
}

/// A case of a `match` in a view that gives a value after `=>` where the
/// view takes an element: its line (`at`), its pattern and the value as
/// written, and what the value is.
pub(crate) struct Given {
    pub(crate) at: Span,
    pub(crate) pattern: String,
    pub(crate) value: String,
    pub(crate) gives: Gives,
}

/// What a case of a `match` in a view gives where the view takes an
/// element ([`Given`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gives {
    /// Quoted text or a template.
    Text,
    /// A number, or a number with `-` before it.
    Number,
    /// `true`, `false`, `none`, or any other value that starts with no
    /// name.
    Value,
}

/// One case of a `match` of lines: `annual -> label = "Billed yearly"`,
/// or the case alone on its line with its lines beneath it. `at` is where
/// its pattern is written.
#[derive(Debug, Clone, PartialEq)]
pub struct StepCase {
    pub span: Span,
    pub at: Span,
    pub pattern: Pattern,
    pub steps: Vec<Step>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// The lines of an `else`, and where the `else` is written.
#[derive(Debug, Clone, PartialEq)]
pub struct Steps {
    pub span: Span,
    pub steps: Vec<Step>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// One line of a view, with what is indented under it.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    /// `written` is the condition as the author wrote it, for a test's
    /// failure that names the `if`. `keep` is true for `keep if <cond>`,
    /// which hides arms without resetting component state (`RegionKind::Hidden`).
    If { span: Span, keep: bool, condition: Expr, written: String, then: Vec<Node>, otherwise: Option<Nodes>, comments: Vec<Comment> },
    /// `if case <pattern> = <value>` or `keep if case <pattern> = <value>` in a view.
    IfCase { span: Span, keep: bool, head: Box<IfCaseHead>, written: String, then: Vec<Node>, otherwise: Option<Nodes>, comments: Vec<Comment> },
    /// `for plan in plans key=plan.id`, or `for plan, index in plans
    /// key=plan.id`: the lines of `body` once for each item of `list`.
    /// `attributes` are on its line and on attribute lines beneath it, in
    /// order, as an element's are.
    For { span: Span, item: Name, index: Option<Name>, list: Expr, attributes: Vec<Attribute>, body: Vec<Node>, comments: Vec<Comment> },
    /// `match name` in a view, and its cases: which element shows.
    /// `written` is the value matched as the author wrote it, for a
    /// test's failure that names the `match`. `broken` when a case's line
    /// was refused, so whether the cases cover every value is not asked.
    /// `chooser` is the `match` as written ([`Chooser`]).
    Match { span: Span, value: Expr, written: String, cases: Vec<NodeCase>, broken: bool, chooser: Box<Chooser>, comments: Vec<Comment> },
}

/// One case of a `match` in a view: `calm -> text "Calm"`, or the case
/// alone on its line with its element beneath it. `at` is where its
/// pattern is written.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeCase {
    pub span: Span,
    pub at: Span,
    pub pattern: Pattern,
    /// The pattern as written, for a test's failure that names the case.
    pub written: String,
    pub nodes: Vec<Node>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `routes nav` and its rows: the routes of the stack, and the name of the
/// root state that holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct RouteTable {
    pub span: Span,
    pub name: Name,
    pub rows: Vec<TableRow>,
    /// The root state the table declares, `name`, which holds the stack:
    /// it starts with nothing showing, and takes no `persist`.
    pub state: State,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// One row of a `routes` table: `detail "/detail/:id"` or
/// `checkout "/checkout"  surface="web"`.
#[derive(Debug, Clone, PartialEq)]
pub struct TableRow {
    pub span: Span,
    pub name: Name,
    pub path: Text,
    /// Which surface renders this route (`default` when omitted, or `web`).
    pub surface: RouteSurface,
    /// Where `surface="web"` is written on the row, if present.
    pub surface_at: Option<Span>,
    /// The row it is written beneath, by its position among its table's
    /// rows, which is always earlier: the row it is nested under. `None`
    /// for a row at the table's own depth, and for one beneath a row the
    /// reader refused.
    pub parent: Option<usize>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// The lines of an `else` in a view, and where the `else` is written.
#[derive(Debug, Clone, PartialEq)]
pub struct Nodes {
    pub span: Span,
    pub nodes: Vec<Node>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

impl Nodes {
    /// The `if` this `else` is, when it is an `else if` line: its one
    /// node is an `if` written on the `else`'s own line. An `else` with an
    /// `if` on a line beneath it is not one.
    pub fn else_if(&self) -> Option<&Node> {
        match self.nodes.as_slice() {
            [node @ (Node::If { span, .. } | Node::IfCase { span, .. })] if span.start == self.span.start => Some(node),
            _ => None,
        }
    }
}

/// A tag, what follows it bare, its attributes, and its children.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub span: Span,
    pub tag: Name,
    /// What the brackets straight after a name that is not one of the
    /// language's tags hold, when it has them: a component's props,
    /// `PlanCard(name="Yearly")`.
    pub arguments: Option<Vec<Argument>>,
    /// `text "Hello"`: a value straight after the tag.
    pub content: Option<Expr>,
    /// On the tag's line and on lines beneath it, in order.
    pub attributes: Vec<Attribute>,
    /// Its `::` parts, each on a line of its own beneath it with its
    /// attributes beneath that: an `input`'s `::placeholder`.
    pub parts: Vec<StylePart>,
    pub children: Vec<Node>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `name=value`.
#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    pub span: Span,
    pub name: Name,
    pub value: Expr,
}

/// `on signed_up [needs ui] [within 3d [else give_up]]` in the root, and the
/// one line beneath it: the action the event runs, alone or inside `once(…)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Hearing {
    /// Its line and the line beneath it.
    pub span: Span,
    /// The event it hears, as written after `on`.
    pub event: Name,
    /// Optional capability requirements (e.g. `needs ui`).
    pub needs: NeedsClause,
    /// Optional finite owed delivery window (e.g. `within 3d`).
    pub within: Option<Duration>,
    /// Optional fallback action name run when `within` expires while away
    /// (e.g. `else give_up`).
    pub otherwise: Option<Name>,
    /// How often it may start an Experience for her.
    pub limit: Limit,
    /// The action named beneath it, inside `once(…)` or alone, as written.
    /// None only when the reader refused that line.
    pub action: Option<Expr>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// How often a hearing may start an Experience for one person, as the
/// line beneath `on` writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// The action alone: each time the event happens.
    None,
    /// `once(begin)`: one time ever. The span is the word `once`.
    Once(Span),
    /// `once(begin, per=7d)`: at most once in each span of this length,
    /// counted from the last start.
    Per(Duration),
}

/// `task name  [when <condition>] [key=<value>] [needs <caps>]` and the one
/// schedule beneath it.
#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub span: Span,
    pub name: Name,
    /// The condition after `when`, which arms it while it holds. May be omitted
    /// when `needs` is given (for example `task greet  needs ui`).
    pub when: Option<Expr>,
    /// The value after `key=`: when it changes, the task starts again.
    pub key: Option<Expr>,
    /// Optional capability requirements (for example `needs ui` or `needs device`).
    pub needs: NeedsClause,
    /// The line beneath it. None only when the reader refused that line,
    /// and so the task.
    pub schedule: Option<Schedule>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// A task's schedule, as written: when it runs its action.
#[derive(Debug, Clone, PartialEq)]
pub struct Schedule {
    /// The line.
    pub span: Span,
    pub runs: Runs,
    /// The action it names, as written: `give_up`. In `change(once(begin))`
    /// it is the action inside `once`.
    pub action: Expr,
    /// `change(once(begin))`: the word `once`, around the action.
    pub once: Option<Span>,
    /// Optional finite owed delivery window for timed schedules (`within 6h`).
    pub within: Option<Duration>,
    /// Optional fallback action name run when `within` expires while away
    /// (`else give_up`).
    pub otherwise: Option<Name>,
}

/// When a schedule runs its action.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Runs {
    /// `after(6h, a)`: once, that long after the task is armed.
    After(Duration),
    /// `after(next 18:00, a)`: once, the next time the person's clock shows
    /// it. The span is `next` and the time.
    AfterNext { span: Span, time: TimeOfDay },
    /// `every(1h, a)`: again each length of time while it is armed.
    Every(Duration),
    /// `change(a)`: when its `when` becomes true.
    Change,
}

/// A length of time as written: `14d`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Duration {
    pub span: Span,
    pub count: u32,
    pub unit: Unit,
}

impl Duration {
    /// As it is written: `90d`.
    pub fn written(&self) -> String {
        let suffix = crate::words::UNITS.iter().find(|(_, unit)| *unit == self.unit).map_or("", |(suffix, _)| *suffix);
        format!("{}{suffix}", self.count)
    }

    /// A decimal time as the reader gives it (`Token::Time`,
    /// `ExprKind::Time`: `1.2s`, `2.5ms`) as a length in whole
    /// milliseconds, the unit a take's clock counts in: `1.2s` is
    /// `1200ms`. `None` when it is not a whole number of milliseconds,
    /// below zero, or past what a length counts.
    pub fn of_time(span: Span, value: f64, unit: Unit) -> Option<Duration> {
        let ms = match unit {
            Unit::Milliseconds => value,
            Unit::Seconds => value * 1000.0,
            _ => return None,
        };
        let whole = ms.round();
        let close = (ms - whole).abs() < 1e-6;
        (ms.is_finite() && close && whole >= 0.0 && whole <= f64::from(u32::MAX))
            // The bounds above make the cast exact.
            .then(|| Duration { span, count: whole as u32, unit: Unit::Milliseconds })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    Milliseconds,
    Seconds,
    Minutes,
    Hours,
    Days,
}

/// A time on the person's clock: `18:00`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeOfDay {
    pub span: Span,
    pub hour: u8,
    pub minute: u8,
}

/// `goal "$purchase_completed" within 14d` at the top of the root file.
#[derive(Debug, Clone, PartialEq)]
pub struct Goal {
    pub span: Span,
    pub word: Span,
    pub target: GoalTarget,
    pub within: Option<GoalLimit>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// What a `goal` line names after `goal`.
#[derive(Debug, Clone, PartialEq)]
pub enum GoalTarget {
    /// A quoted event name: `"$purchase_completed"`.
    Event(Text),
    /// A segment spelling (e.g. `goal segment "pro"` or `goal(..., segment=...)`),
    /// kept so the checker refuses it with `goal.segment`.
    Segment(Span),
    /// The removed `goal(...)` call form written at top level, kept so the
    /// checker refuses it with `goal.removed`.
    Call(Span),
}

/// The time limit on a `goal` line (`within 14d`), or a malformed limit
/// carried to the checker so it can refuse with the right id.
#[derive(Debug, Clone, PartialEq)]
pub struct GoalLimit {
    pub span: Span,
    /// Whether the word `within` was written before the limit.
    pub within: bool,
    pub kind: GoalLimitKind,
}

/// The parsed limit value on a `goal` line.
#[derive(Debug, Clone, PartialEq)]
pub enum GoalLimitKind {
    Duration(Duration),
    Time { value: f64, unit: Unit },
    Negative,
    Missing,
}

/// `test "name"` and its steps.
#[derive(Debug, Clone, PartialEq)]
pub struct Test {
    pub span: Span,
    pub name: Text,
    pub steps: Vec<TestStep>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `take name` and its steps.
#[derive(Debug, Clone, PartialEq)]
pub struct Take {
    pub span: Span,
    pub name: Name,
    pub steps: Vec<TestStep>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// `preview "name"` and the component use beneath it.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub span: Span,
    pub name: Text,
    pub nodes: Vec<Node>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// One `given <read> = <value>` line inside a `person` block.
#[derive(Debug, Clone, PartialEq)]
pub struct PersonGiven {
    pub span: Span,
    pub read: Expr,
    pub value: Expr,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// A top-level `person "<Name>"` block for Play, holding zero or more `given`
/// lines.
#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub span: Span,
    pub name: Text,
    pub given: Vec<PersonGiven>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

use crate::take_clock::SwipeDirection;

#[derive(Debug, Clone, PartialEq)]
pub struct TestStep {
    pub span: Span,
    pub does: Does,
    /// Trailing pacing words on the step (`hold=`, `duration=`, `at=`,
    /// `from=`), in the order written.
    pub pacing: Vec<StepPacing>,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

/// One pacing word written after a step: `hold=500ms`, `duration=350ms`,
/// `at=2s`, or `from=0.2 0.5`.
#[derive(Debug, Clone, PartialEq)]
pub struct StepPacing {
    pub span: Span,
    pub kind: StepPacingKind,
}

/// Which pacing word was written after a step and its value.
#[derive(Debug, Clone, PartialEq)]
pub enum StepPacingKind {
    /// `hold=<time>`: how long the finger stays down on a `tap` or `press`.
    Hold(Duration),
    /// `duration=<time>`: how long a moving gesture or `type` lasts.
    Duration(Duration),
    /// `at=<time>`: the moment on the take's own clock when the step starts.
    At(Duration),
    /// `from=<x> <y>`: where on the element's box the finger starts, as
    /// shares from 0 to 1.
    From { x: f64, y: f64, x_span: Span, y_span: Span },
}

impl StepPacingKind {
    /// The pacing word as written (`hold`, `duration`, `at`, or `from`).
    pub fn word(&self) -> &'static str {
        match self {
            Self::Hold(_) => crate::words::HOLD,
            Self::Duration(_) => crate::words::DURATION,
            Self::At(_) => crate::words::AT,
            Self::From { .. } => crate::words::FROM,
        }
    }
}

/// What a `type` step types into an `input`.
#[derive(Debug, Clone, PartialEq)]
pub enum Typed {
    /// `"ada"`: the text that replaces what was in it.
    Text(Text),
    /// `key "Enter"`: the key pressed, as written.
    Key(Text),
}

/// One literal value in a test step's `key=<lit>[, <lit>...]` clause.
#[derive(Debug, Clone, PartialEq)]
pub struct PlainKey {
    pub span: Span,
    pub kind: PlainKeyKind,
}

/// The literal payload of a [`PlainKey`].
#[derive(Debug, Clone, PartialEq)]
pub enum PlainKeyKind {
    Text(String),
    Number(f64),
    Bool(bool),
    Duration { duration: Duration, negative: bool },
}

/// An element target in a test step:
/// `"<id>" [in "<scope>" ...] [key=<lit>[, <lit>...]]`.
#[derive(Debug, Clone, PartialEq)]
pub struct ElementTarget {
    pub id: Text,
    pub scopes: Vec<Text>,
    pub keys: Vec<PlainKey>,
}

/// What a step of a test does or expects.
#[derive(Debug, Clone, PartialEq)]
pub enum Does {
    /// `given who.plan = "free"`, `given annual.owned = true`: what is
    /// read, and the value it is given.
    Given { read: Expr, value: Expr },
    /// `provide drafts.read, experiments.read` or `provide none`: sets the
    /// capability environment in a test.
    Provide(NeedsClause),
    /// `clock to 09:00`.
    ClockTo(TimeOfDay),
    /// `clock +2d`.
    ClockBy(Duration),
    /// `event signed_up plan="free"`: an event the root hears, by its
    /// name, and its values by name.
    Heard { event: Name, fields: Vec<Attribute> },
    /// `wait 1s`: pauses the take's own clock.
    Wait(Duration),
    /// `tap "close"` or `tap "close" twice`.
    Tap { target: ElementTarget, twice: bool },
    /// `press "card"`: long press on an element.
    Press(ElementTarget),
    /// `press key "Escape"`: presses a keyboard key (dismisses topmost overlay on `"Escape"`).
    PressKey(Text),
    /// `focus "email"`: moves keyboard focus to a focusable control.
    Focus(ElementTarget),
    /// `blur "email"`: moves keyboard focus away from a focused control.
    Blur(ElementTarget),
    /// `type "name" "ada"`, `type "name" key "Enter"`: an `input` by its
    /// `id`, and what is typed into it.
    Type { target: ElementTarget, typed: Typed },
    /// `slide "vol" 75`: moves a `slider` to a numeric value.
    Slide { target: ElementTarget, value: (f64, Span) },
    /// `select "plan" "pro"`: chooses an option value on a `select`.
    Select { target: ElementTarget, value: Text },
    /// `swipe`: the sheet on top is swiped down.
    Swipe,
    /// `swipe back`: the pushed page on top is swiped from the edge.
    SwipeBack,
    /// `swipe "card" right 0.7`: swipes an element in a direction,
    /// optionally with a share of its box (0 to 1).
    SwipeElement { target: ElementTarget, direction: SwipeDirection, share: Option<(f64, Span)> },
    /// `flick "feed" up`: ballistic flick of an element in a direction.
    Flick { target: ElementTarget, direction: SwipeDirection },
    /// `scroll "feed" by 0 -240`: scrolls a `scroll` element by x and y points.
    Scroll { target: ElementTarget, x: f64, y: f64 },
    /// `scroll "pages" to 2`: scrolls a `scroll` element to a 0-based snap index
    /// (for snapped scrolls) or offset in points (for non-snapped scrolls).
    ScrollTo { element: ElementTarget, target: f64 },
    /// `drag "card" by 120 0`: drags an element with `-primer-drag-timeline=`,
    /// a `scene3d`, a `canvas`, or a `model3d` with `orbit` enabled.
    Drag { target: ElementTarget, x: f64, y: f64 },
    /// `pull sheet by 0 180`: pulls the sheet on top by x and y points.
    PullSheet { x: f64, y: f64 },
    /// `back`: the platform's own back action on the top page or sheet.
    Back,
    /// `navigate "/plans?code=FRIEND"`: an opened link's address handed to
    /// the root's `on navigate` line; with `refused` after it, the address
    /// is expected turned away.
    Navigate { address: Text, refused: bool },
    /// `app closes`.
    AppCloses,
    /// `app opens`.
    AppOpens,
    /// `expect route offer`; `expect route none` has no route.
    ExpectRoute(Option<Name>),
    /// `expect owed ask`.
    ExpectOwed(Name),
    /// `expect held client`.
    ExpectHeld(SideAt),
    /// `expect ended`.
    ExpectEnded,
    /// `expect state seen == true`, `expect state contact != none`: what
    /// is read, a name then its fields and keys (`.label`, `["annual"]`),
    /// whether it is compared with `==` or `!=`, and the value.
    ExpectState { read: Expr, equal: bool, value: Expr },
    /// `expect state panel is creating` or `expect state panel is Panel.creating`.
    ExpectStateIs { read: Expr, qualifier: Option<Name>, variant: Name },
    /// `expect saved goal == "calm"`, or `!=`: what the server has of a
    /// root state marked `persist`, read by its name alone (a name
    /// expression), whether it is compared with `==` or `!=`, and the value.
    ExpectSaved { read: Expr, equal: bool, value: Expr },
    /// `expect saved panel is creating` or `expect saved panel is Panel.creating`.
    ExpectSavedIs { read: Expr, qualifier: Option<Name>, variant: Name },
    /// `expect state failed(contact)`, `expect state not pending(contact)`,
    /// `expect state current(check)`: a question asked of a mutation or a
    /// resource that asks a source, as written, and whether `not` is
    /// written before it.
    ExpectAsked { not: bool, ask: Expr },
    /// `expect text "title" == "Choose a plan"`: an element by its `id`,
    /// and the words it shows.
    ExpectText { target: ElementTarget, value: Expr },
    /// `expect has "error"`.
    ExpectHas(ElementTarget),
    /// `expect missing "error"`.
    ExpectMissing(ElementTarget),
    /// `expect focused "email"` or `expect focused none`.
    ExpectFocused(Option<ElementTarget>),
    /// `offline`.
    Offline,
    /// `online`.
    Online,
    /// `create_contact answers id="c_1"`: the oldest send of it that is out
    /// is answered with these fields of its answer; `check answers true`:
    /// with this value, for an answer that is not a shape.
    Answers { send: Name, value: Option<Expr>, fields: Vec<Attribute> },
    /// `create_contact fails "timeout" reason="busy"`: the oldest send of
    /// it that is out fails, with this code (`error` when none is written)
    /// and these fields of the failure.
    Fails { send: Name, code: Option<FailsCode>, fields: Vec<Attribute> },
    /// `on phone`: later steps act on that named client.
    On(Name),
    /// `expect sent exposed name="headline"`: a send by its name, and any
    /// of the fields it carried. Beside each field, by its position, the
    /// fields within its value it names, `props.plan="annual"`: none for a
    /// whole field.
    ExpectSent { send: Name, fields: Vec<Attribute>, paths: Vec<Vec<Name>> },
    /// `expect not sent exposed`: a send by its name.
    ExpectNotSent(Name),
    /// `call book_call email="ana@example.com"`, in a test at the top of a
    /// file: a send with steps, and the values of its parameters.
    ///
    /// PROVISIONAL, [UNIV-6819](https://universe.basis.dev/issue/UNIV-6819):
    /// the step's spelling, fields as every other step writes them.
    Call { send: Name, fields: Vec<Attribute> },
    /// `expect called purchase product.id="app.pro.yearly"`: an answered
    /// send by its name, and any of the parameters it was handed. Beside
    /// each parameter, by its position, the fields within its value it
    /// names, as `expect sent` writes them: none for a whole parameter.
    ExpectCalled { ext: Name, fields: Vec<Attribute>, paths: Vec<Vec<Name>> },
    /// `expect not called purchase`: an answered send by its name.
    ExpectNotCalled(Name),
    /// `expect haptic "selection"` or `expect haptic "medium" intensity=0.85`.
    ExpectHaptic { preset: Text, intensity: Option<Expr> },
    /// `expect not haptic` (any haptic) or `expect not haptic "selection"`.
    ExpectNotHaptic(Option<Text>),
    /// `expect status-bar "light-content"` (`"light-content"`, `"dark-content"`, or `"hidden"`).
    ExpectStatusBar(Text),
    /// `expect home-bar "auto-hide"` (`"light-content"`, `"dark-content"`, or `"auto-hide"`).
    ExpectHomeBar(Text),
    /// `size 390x844`: the size each presented page is given, a width and
    /// a height in whole points, each above zero.
    Size { width: u32, height: u32 },
    /// `prefer prefers-color-scheme dark` or `prefer prefers-reduced-motion reduce`:
    /// what the person's device prefers.
    Prefer(Preference),
    /// `text-size 23`: the person's body text size in points, above zero.
    TextSize(f64),
}

/// What a `prefer` line sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preference {
    /// `prefer prefers-color-scheme dark` or `light`.
    Scheme { dark: bool },
    /// `prefer prefers-reduced-motion reduce` or `no-preference`.
    Motion { reduce: bool },
}

/// What `expect sent` and `expect called` name: a send with no answer
/// type, or one with one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made {
    Sent,
    Called,
}

impl Made {
    /// The word after `expect`: `sent` or `called`.
    pub fn word(self) -> &'static str {
        match self {
            Made::Sent => crate::words::SENT,
            Made::Called => crate::words::CALLED,
        }
    }

    /// A name a message writes for one, as the forms are shown.
    fn example_name(self) -> &'static str {
        match self {
            Made::Sent => "exposed",
            Made::Called => "redeem",
        }
    }

    /// What the Experience does to make one: `make` a told send, `call`
    /// an answered one.
    fn verb(self) -> &'static str {
        match self {
            Made::Sent => "make",
            Made::Called => "call",
        }
    }

    fn verb_s(self) -> &'static str {
        match self {
            Made::Sent => "makes",
            Made::Called => "calls",
        }
    }
}

/// `(value, name=value, ..base)` after a call or a route's component.
#[derive(Debug, Clone, PartialEq)]
pub struct Argument {
    pub span: Span,
    pub name: Option<Name>,
    /// When written `..base`, the span of the leading `..` spread mark.
    pub spread: Option<Span>,
    /// Where the value's text starts, its brackets among it: `(1 + 2)`
    /// starts at `(`, where its expression's span starts at `1`.
    pub value_at: Pos,
    pub value: Expr,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub span: Span,
    pub kind: ExprKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Number(f64),
    Percent(f64),
    /// A number with `rem` straight after it: a length that follows the
    /// person's text size, `1rem` their body text size.
    Rem(f64),
    Duration { count: u32, unit: Unit },
    /// A decimal time in seconds or milliseconds: `3.2s`, `400.5ms`.
    Time { value: f64, unit: Unit },
    TimeOfDay { hour: u8, minute: u8 },
    Text(String),
    Template(Vec<TemplatePart>),
    Color(String),
    Boolean(bool),
    None,
    Name(String),
    List(Vec<Expr>),
    /// `a.b`, or `a?.b`.
    Field { of: Box<Expr>, name: Name, optional: bool },
    /// `a[b]`, or `a.at(b)` (`at`), which reads a list alone: the checker
    /// refuses it on a map (`map.no_at`).
    Index { of: Box<Expr>, index: Box<Expr>, at: bool },
    /// A function, an action, a send or a shape written out.
    Call { name: Name, arguments: Vec<Argument> },
    /// `Enum.Variant(args...)`: qualified enum variant constructor call.
    QualifiedCall { target: Box<Expr>, name: Name, arguments: Vec<Argument> },
    /// `panel is creating` or `panel is Panel.creating`: tag test on an enum value.
    Is { value: Box<Expr>, qualifier: Option<Box<Name>>, variant: Name },
    /// `x => value`.
    Lambda { receives: Name, value: Box<Expr> },
    Not(Box<Expr>),
    Negative(Box<Expr>),
    Binary { operator: Operator, left: Box<Expr>, right: Box<Expr> },
    If { condition: Box<Expr>, then: Box<Expr>, otherwise: Box<Expr> },
    /// `match` and its cases, and the `match` as written ([`Chooser`]).
    Match { value: Box<Expr>, cases: Vec<Case>, chooser: Box<Chooser> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Operator {
    /// `??`.
    Otherwise,
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    AtMost,
    Greater,
    AtLeast,
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TemplatePart {
    Text(String),
    Value(Expr),
}

/// `calm -> "Ten quiet minutes"`: one case of a `match`.
#[derive(Debug, Clone, PartialEq)]
pub struct Case {
    pub span: Span,
    pub pattern: Pattern,
    pub value: Expr,
    /// The comments kept with it ([`Comment`]).
    pub comments: Vec<Comment>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    Name(String),
    Text(String),
    Number(f64),
    None,
    Else,
    /// `some(v)`: the case of an option that holds a value, which it
    /// names `v` in the case.
    Some(Name),
    /// `creating(draft)`, `running(_, seconds)`, `Panel.closed`,
    /// `Panel.creating(draft)`: a tagged-enum case pattern.
    Variant { qualifier: Option<Box<Name>>, name: Name, binders: Option<Vec<Name>> },
    /// `case "a", "b"`: two or more patterns sharing one arm, each with
    /// its own span.
    Or(Vec<(Span, Pattern)>),
}
