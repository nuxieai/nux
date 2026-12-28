//! `nux explain [<name>] [--json]`: what a name means in Nux, read from
//! the compiler's tables and printed, never written here.
//!
//! A name is answered, in this order, by every one of these that knows it:
//!
//! - a refusal id of the compiler ([`refusals::kind_of`]): its rule, its
//!   wrong program with the place it refuses marked, the same program
//!   fixed, its general fix, and the other files of the folder both
//!   programs are checked beside, when there are any;
//! - a warning id of the compiler ([`warnings::kind_of`]): its rule, the
//!   program that gets it with the place marked, the same program with its
//!   fix made, its general fix, and the folder's other files, as a refusal
//!   id's;
//! - an id under `command.`: the row of the command's own table
//!   ([`MISTAKES`]);
//! - a word of Nux ([`words::all`]): each place it is written, what it does
//!   there, and the example that shows it, the lines that hold the word
//!   marked;
//! - a declaration of a shipped library ([`LIBRARIES`]): its own text, read
//!   from the library by the compiler's reader, and the `use` line that
//!   brings it in;
//! - the path of a shipped library, bare or quoted as a `use` line writes
//!   it: every declaration of the library, as above;
//! - a form from another language ([`foreign::TABLE`]): what Nux writes in
//!   its place, and what a refusal of it says;
//! - the name of a recipe of the Primer Skill, or a word one teaches
//!   ([`RECIPES`], [`RECIPE_WORDS`]), and a term that is not a word of the
//!   language, such as `Experience`, in any case ([`TERMS`]): the two
//!   tables written here.
//!
//! A name nothing knows is refused with [`said::UNKNOWN_NAME`], and the
//! refusal names every name the command answers for that is near the one
//! written ([`near_names`]), as the compiler judges a name near a word
//! nothing declares ([`primer_compile::near_name`]): the one such name as the
//! command to run, the name quoted where a shell would read it otherwise
//! ([`explain_command`]), several as a list. A name of more than one word
//! with no name near it names instead each of its words the command
//! answers for on its own ([`known_words`]). The JSON form says them in its
//! message alone: a refusal of the command has the fields of the
//! compiler's, and none of them is a list of names. With no
//! name, the command prints the two references of the Nux Skill this
//! module writes ([`words_reference`], [`refusals_reference`]), words
//! first: the same text as the committed files, so there is one writer.
//!
//! A name of more than one word, such as `else if`, may be written as one
//! argument or as several: the arguments are joined with one space.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write;

use primer_compile::foreign::{self, Foreign};
use primer_compile::library::LIBRARIES;
use primer_compile::limits::{MAX_LISTED, MAX_NAME_BYTES};
use primer_compile::refusals::{self, File, Kind, Mark};
use primer_compile::syntax::{Declaration, Pos};
use primer_compile::warnings;
use primer_compile::words::{self, Program, Word};
use primer_compile::{Asset, AssetKind, json_string, near_name, printed, read};
use primer_folder::SOURCE;

use crate::glb_budget::{self, BudgetAdvisoryKind};
use crate::said::{self, Mistake, Said};
use crate::{CLEAN, JSON, MISTAKES, asks_help, lossy, usage};

pub(crate) const USAGE: &str = concat!(
    "  nux explain [<name>] [--json]
      Says what a name means in Primer: a refusal id, a ",
    primer_compile::warning_word!(),
    " id, a word, a
      shipped library or one of its declarations, a form from another
      language, a recipe of the Primer Skill, or a term such as Experience.
      As text, or with --json as one JSON value. A name of more than one
      word, such as else if, may be written as several arguments. With no
      name, lists every word, every refusal id and every ",
    primer_compile::warning_word!(),
    " id.
      Exits 0 when the name is known, and 2 when nothing knows it, naming
      the known names near the one written.
"
);

/// The folder of the Nux Skills, from the repository's root. The two
/// generated references are written under it.
pub const SKILL_FOLDER: &str = "packages/core/agent-content/skills";

/// The word list, by its path under [`SKILL_FOLDER`].
pub const WORDS_FILE: &str = "core/references/words-generated.md";

/// The refusal list, by its path under [`SKILL_FOLDER`].
pub const REFUSALS_FILE: &str = "core/references/refusals-generated.md";

/// The most bytes one row of the word list may hold: one `- ` line, a
/// word and its sentence. The list is a page an agent looks one word up
/// in, so another word costs nothing, while one long row makes every
/// lookup worse. Each row stays a sentence or two; the longer account of
/// a word belongs in what `nux explain <word>` prints. Set a little above
/// the longest row the compiler's table gives.
pub const WORD_ROW_LIMIT: usize = 160;

/// The most bytes one row of the refusal list may hold: one `- ` line, an
/// id with its rule or a form from another language with its fix. The
/// list is looked up by id, so another refusal costs nothing, while one
/// long row makes every lookup worse. Each row stays a sentence or two;
/// the longer account, with its programs, belongs in what
/// `nux explain <id>` prints. Set a little above the longest row the
/// compiler's tables give.
pub const REFUSAL_ROW_LIMIT: usize = 420;

/// The command that writes both references, from the repository's root.
pub const REGENERATE: &str = "bash tools/nuxie-editor/scripts/bazel.sh run -p nux-cli --example references";

/// A recipe of the Nux Skill: its name, and its file under
/// [`SKILL_FOLDER`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recipe {
    pub name: &'static str,
    pub file: &'static str,
}

/// Every recipe the start Skill links.
pub const RECIPES: &[Recipe] = &[
    Recipe { name: "purchase", file: "interaction/references/purchase.md" },
    Recipe { name: "ask-as-you-type", file: "interaction/references/ask-as-you-type.md" },
    Recipe { name: "evening-offer", file: "interaction/references/evening-offer.md" },
    Recipe { name: "already-owns", file: "interaction/references/already-owns.md" },
    Recipe { name: "only-with-a-connection", file: "interaction/references/only-with-a-connection.md" },
    Recipe { name: "a-persons-day", file: "interaction/references/a-persons-day.md" },
    Recipe { name: "two-devices", file: "interaction/references/two-devices.md" },
    Recipe { name: "add-a-component", file: "core/references/add-a-component.md" },
    Recipe { name: "two-ways-in", file: "interaction/references/two-ways-in.md" },
    Recipe { name: "every-week", file: "interaction/references/every-week.md" },
    Recipe { name: "start-on-an-event", file: "interaction/references/start-on-an-event.md" },
    Recipe { name: "how-often", file: "interaction/references/how-often.md" },
    Recipe { name: "come-back", file: "interaction/references/come-back.md" },
    Recipe { name: "experiment", file: "interaction/references/experiment.md" },
    Recipe { name: "paywall", file: "interaction/references/paywall.md" },
    Recipe { name: "look", file: "core/references/look.md" },
    Recipe { name: "motion", file: "animation-graphics/references/motion.md" },
    Recipe { name: "a-form", file: "interaction/references/a-form.md" },
    Recipe { name: "svg", file: "animation-graphics/references/svg.md" },
    Recipe { name: "shader", file: "animation-graphics/references/shader.md" },
    Recipe { name: "shader-cookbook", file: "animation-graphics/references/shader-cookbook.md" },
    Recipe { name: "model3d", file: "animation-graphics/references/model3d.md" },
    Recipe { name: "scene3d", file: "animation-graphics/references/scene3d.md" },
    Recipe { name: "canvas", file: "animation-graphics/references/canvas.md" },
    Recipe { name: "text-motion", file: "animation-graphics/references/text-motion.md" },
    Recipe { name: "ask-for-a-permission", file: "interaction/references/ask-for-a-permission.md" },
    Recipe { name: "health-access", file: "interaction/references/health-access.md" },
    Recipe { name: "sign-in-and-auth", file: "interaction/references/sign-in-and-auth.md" },
    Recipe { name: "system-sheets-and-review", file: "interaction/references/system-sheets-and-review.md" },
    Recipe { name: "soft-keyboards-and-inputs", file: "interaction/references/soft-keyboards-and-inputs.md" },
    Recipe { name: "a-picture-a-model-makes", file: "media/references/a-picture-a-model-makes.md" },
    Recipe { name: "recording", file: "recording/references/recording.md" },
    Recipe { name: "navigation", file: "interaction/references/navigation.md" },
    Recipe { name: "magic-move", file: "interaction/references/magic-move.md" },
    Recipe { name: "controls-and-personalization", file: "interaction/references/controls-and-personalization.md" },
    Recipe { name: "character-motion", file: "character/references/character-motion.md" },
    Recipe { name: "web-screens", file: "interaction/references/web-screens.md" },
    Recipe { name: "haptics", file: "interaction/references/haptics.md" },
];

/// Words and declarations a recipe teaches: the name, and the recipe's
/// name. Each name is one `nux explain` knows otherwise too.
pub const RECIPE_WORDS: &[(&str, &str)] = &[
    ("purchase", "purchase"),
    ("product", "purchase"),
    ("pending", "purchase"),
    ("replace", "purchase"),
    ("source", "ask-as-you-type"),
    ("current", "ask-as-you-type"),
    ("refresh", "ask-as-you-type"),
    ("task", "evening-offer"),
    ("after", "evening-offer"),
    ("access", "already-owns"),
    ("restore", "already-owns"),
    ("device", "only-with-a-connection"),
    ("given", "a-persons-day"),
    ("clock", "a-persons-day"),
    ("expect", "a-persons-day"),
    ("take", "a-persons-day"),
    ("routes", "add-a-component"),
    ("back", "add-a-component"),
    ("on", "two-ways-in"),
    ("per", "every-week"),
    ("on", "start-on-an-event"),
    ("on", "two-devices"),
    ("once", "start-on-an-event"),
    ("goal", "start-on-an-event"),
    ("track", "how-often"),
    ("count", "how-often"),
    ("since", "come-back"),
    ("away", "come-back"),
    ("last_seen", "come-back"),
    ("assigned", "experiment"),
    ("exposed", "experiment"),
    ("called", "paywall"),
    ("submit", "a-form"),
    ("valid", "a-form"),
    ("problem", "a-form"),
    ("response", "a-form"),
    (primer_compile::library::UPDATE_CUSTOMER.1, "a-form"),
    (primer_compile::library::UNSET_CUSTOMER.1, "a-form"),
    ("keyframes", "motion"),
    ("animation", "motion"),
    ("animationend", "motion"),
    ("snap", "motion"),
    ("snap-align", "motion"),
    ("index", "motion"),
    ("scroll-to", "motion"),
    ("PermissionStatus", "ask-for-a-permission"),
    ("notificationStatus", "ask-for-a-permission"),
    ("requestNotificationPermission", "ask-for-a-permission"),
    ("trackingStatus", "ask-for-a-permission"),
    ("requestTrackingPermission", "ask-for-a-permission"),
    (primer_compile::words::ANIMATIONCUE, "motion"),
    ("preview", "look"),
    ("take", "recording"),
    (primer_compile::library::RECORDING_DEVICE, "recording"),
    (primer_compile::library::RECORDING_CAMERA, "recording"),
    (primer_compile::library::RECORDING_AUDIO, "recording"),
    (primer_compile::library::RECORDING_EXPORT, "recording"),
    (primer_compile::library::CANVAS, "canvas"),
    (primer_compile::library::SHADER, "shader"),
    (primer_compile::library::SHADER_EFFECT, "shader"),
    (primer_compile::library::SHADER_PAINT, "shader"),
    (primer_compile::library::MODEL3D, "model3d"),
    (primer_compile::library::SCENE3D, "scene3d"),
    ("transferable", "magic-move"),
    ("presentation", "navigation"),
    ("presentation", "magic-move"),
    ("detent", "navigation"),
    ("swipe", "navigation"),
    ("push", "navigation"),
    ("go", "navigation"),
    ("open", "navigation"),
    ("empty", "navigation"),
    ("toggle", "controls-and-personalization"),
    ("slider", "controls-and-personalization"),
    ("select", "controls-and-personalization"),
    ("animator", "character-motion"),
    ("surface", "web-screens"),
    ("web", "web-screens"),
    ("haptic", "haptics"),
    ("intensity", "haptics"),
];

/// A term: a name a task or the Nux Skill uses about Nux that is not a
/// word of the language, what it is, in a row for the word list and in a
/// few sentences, and the names to ask next. Each name to ask next is one
/// `nux explain` answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Term {
    pub name: &'static str,
    pub row: &'static str,
    pub says: &'static str,
    pub next: &'static [&'static str],
}

/// Every term, each answered in any case.
pub const TERMS: &[Term] = &[
    Term {
        name: "Experience",
        row: "A folder of `.pr` files: one root component, and the components it shows.",
        says: "An Experience is a folder of `.pr` files. Its root component, in `main.pr`, holds the `on` lines that start it, its `state`, its actions, its tasks and the `view` that draws the stack; the `routes` table at the top of its file names the components it can show; the other components are what it shows. Its tests are in test files, beside them. `nux check <folder>` compiles the folder and runs its tests.",
        next: &["component", "on", "routes", "test", "test file"],
    },
    Term {
        name: "test file",
        row: "A file beside `main.pr` whose name ends in `.test.pr`: tests, nothing else.",
        says: "A test file is a file of the Experience whose name ends in `.test.pr`; `main.test.pr` is the usual one, and there may be more. It sits beside `main.pr` and holds tests and nothing else. Its tests run the Experience in its folder, and each step finds its names as `main.pr` does. A test that starts with `call` names a send `main.pr` can see, and finds the names in its other steps as that send's own file does. `nux check <folder>` runs `main.test.pr`'s tests, then each other test file's in name order.",
        next: &["test", "call", "Experience"],
    },
];

/// A file shown whole, marks and all, when it has at most this many lines;
/// a longer one is shown as the lines that hold the word, the lines they
/// are written in, and a few beneath each.
const WHOLE_LINES: usize = 24;

/// The most lines that hold the word marked in a longer file.
const MOST_MARKED: usize = 3;

/// The most lines shown beneath a marked line in a longer file.
const BENEATH: usize = 2;

/// A declaration of a shipped library: the library's path, the name it
/// declares, and its text as the library writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    pub library: &'static str,
    pub name: String,
    pub text: String,
}

impl Declared {
    /// The line that brings it into a file.
    pub fn use_line(&self) -> String {
        format!("use {} from \"{}\"", self.name, self.library)
    }
}

/// Every declaration of every shipped library, in the order written, as
/// the compiler's reader reads them.
pub fn declarations() -> Vec<Declared> {
    let mut found = Vec::new();
    for (library, text) in LIBRARIES {
        let lines: Vec<&str> = text.split('\n').collect();
        for declaration in read(text).file.declarations {
            let span = declaration.span();
            let first = line_index(span.start.line);
            let last = line_index(span.end.line).max(first);
            let mut own: Vec<&str> = lines.iter().skip(first).take(last.saturating_sub(first).saturating_add(1)).copied().collect();
            while own.last().is_some_and(|line| line.trim().is_empty()) {
                own.pop();
            }
            found.push(Declared { library, name: declared_name(&declaration).to_string(), text: own.join("\n") });
        }
    }
    found
}

/// A line's number, from 1, as an index from 0.
fn line_index(line: u32) -> usize {
    usize::try_from(line).unwrap_or(usize::MAX).saturating_sub(1)
}

fn declared_name(declaration: &Declaration) -> &str {
    match declaration {
        Declaration::Component(declared) => &declared.name.text,
        Declaration::Shape(declared) => &declared.name.text,
        Declaration::TypeAlias(declared) => &declared.name.text,
        Declaration::Resource(declared) => &declared.name.text,
        Declaration::Send(declared) => &declared.name.text,
        Declaration::Function(declared) => &declared.name.text,
        Declaration::Operation(declared) => &declared.name.text,
        Declaration::Derive(declared) => &declared.name.text,
        Declaration::Style(declared) => &declared.name.text,
        Declaration::Event(declared) => &declared.name.text,
        Declaration::Theme(_) => "theme",
        Declaration::Font(_) => "font",
        Declaration::Keyframes(declared) => &declared.name.text,
        Declaration::Haptic(declared) => &declared.name.text,
        Declaration::Tag(declared) => &declared.name.text,
    }
}

/// One thing that knows a name.
enum Answer {
    Refusal(Kind),
    Warning(warnings::Kind),
    BudgetAdvisory(&'static BudgetAdvisoryKind),
    Command(&'static Mistake),
    /// Every row of the word's spelling, in the table's order.
    Words(Vec<&'static Word>),
    Declaration(Declared),
    /// A shipped library by its path, and every declaration of it.
    Library(&'static str, Vec<Declared>),
    Foreign(&'static Foreign),
    Recipe(&'static Recipe),
    Term(&'static Term),
}

/// The path of a shipped library `name` is: the path itself, or the path
/// in double quotes, as a `use` line writes it.
fn library_path(name: &str) -> Option<&'static str> {
    let path = name.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')).unwrap_or(name);
    LIBRARIES.iter().map(|(library, _)| *library).find(|library| *library == path)
}

/// Everything that knows `name`, in the order the module names.
fn answers(name: &str) -> Vec<Answer> {
    let mut answers = Vec::new();
    if let Some(kind) = refusals::kind_of(name) {
        answers.push(Answer::Refusal(kind));
    }
    if let Some(kind) = warnings::kind_of(name) {
        answers.push(Answer::Warning(kind));
    }
    if let Some(kind) = glb_budget::advisory_kind_of(name) {
        answers.push(Answer::BudgetAdvisory(kind));
    }
    if let Some(mistake) = MISTAKES.iter().find(|mistake| mistake.id == name) {
        answers.push(Answer::Command(mistake));
    }
    let rows: Vec<&Word> = words::all().iter().filter(|row| row.text == name).collect();
    if !rows.is_empty() {
        answers.push(Answer::Words(rows));
    }
    answers.extend(declarations().into_iter().filter(|declared| declared.name == name).map(Answer::Declaration));
    if let Some(library) = library_path(name) {
        answers.push(Answer::Library(library, declarations().into_iter().filter(|declared| declared.library == library).collect()));
    }
    answers.extend(foreign::TABLE.iter().filter(|row| row.form == name).map(Answer::Foreign));
    let taught: Vec<&str> = RECIPE_WORDS.iter().filter(|(word, _)| *word == name).map(|(_, recipe)| *recipe).collect();
    answers.extend(RECIPES.iter().filter(|recipe| recipe.name == name || taught.contains(&recipe.name)).map(Answer::Recipe));
    answers.extend(TERMS.iter().filter(|term| term.name.eq_ignore_ascii_case(name)).map(Answer::Term));
    answers
}

pub(crate) fn run(args: &[OsString], out: &mut dyn Write) -> i32 {
    if asks_help(args) {
        usage(out);
        return CLEAN;
    }
    let json = args.iter().filter(|arg| *arg == JSON).count();
    if json > 1 {
        return said::say(out, true, &[Said::about_line(&said::FLAG_TWICE, format!("`{JSON}` is given twice"))]);
    }
    let json = json == 1;
    let name = args.iter().filter(|arg| *arg != JSON).map(|arg| lossy(arg)).collect::<Vec<_>>().join(" ");
    let written = if name.is_empty() {
        if json {
            lists_json()
        } else {
            format!("{}\n{}{}", words_reference(), refusals_reference(), cli_advisories_text())
        }
    } else {
        let answers = answers(&name);
        if answers.is_empty() {
            return said::say(out, json, &[Said::about_line(&said::UNKNOWN_NAME, unknown(&name))]);
        }
        if json { answers_json(&name, &answers) } else { answers_text(&name, &answers) }
    };
    let _ = out.write_all(written.as_bytes());
    CLEAN
}

// A name nothing knows.

/// The fewest characters a name written has for names near it to be
/// offered: the checker's own, which judges no shorter word.
const SHORTEST: usize = 3;

/// Every name `explain` answers for, from the tables [`answers`] reads and
/// in that order, each once.
fn known_names() -> Vec<String> {
    let all = refusals::ALL
        .iter()
        .map(|kind| kind.id.to_string())
        .chain(warnings::ALL.iter().map(|kind| kind.id.to_string()))
        .chain(glb_budget::ADVISORIES.iter().map(|kind| kind.id.to_string()))
        .chain(MISTAKES.iter().map(|mistake| mistake.id.to_string()))
        .chain(words::all().iter().map(|row| row.text.to_string()))
        .chain(declarations().into_iter().map(|declared| declared.name))
        .chain(LIBRARIES.iter().map(|(library, _)| (*library).to_string()))
        .chain(foreign::TABLE.iter().map(|row| row.form.to_string()))
        .chain(RECIPES.iter().map(|recipe| recipe.name.to_string()))
        .chain(RECIPE_WORDS.iter().map(|(word, _)| (*word).to_string()))
        .chain(TERMS.iter().map(|term| term.name.to_string()));
    let mut seen = BTreeSet::new();
    all.filter(|name| seen.insert(name.clone())).collect()
}

/// Every name `explain` answers for that is near `name`, as the compiler
/// judges a name near a word ([`near_name`]), in the order of
/// [`known_names`]. None for a name of fewer than [`SHORTEST`]
/// characters, and none of more than [`MAX_NAME_BYTES`] bytes is compared,
/// as the checker does.
pub fn near_names(name: &str) -> Vec<String> {
    if name.chars().nth(SHORTEST.saturating_sub(1)).is_none() || name.len() > MAX_NAME_BYTES {
        return Vec::new();
    }
    known_names().into_iter().filter(|known| known.len() <= MAX_NAME_BYTES && near_name(name, known)).collect()
}

/// The command line that explains `name`, to copy into a shell: `nux
/// explain` and the name as [`shell_argument`] writes it.
pub fn explain_command(name: &str) -> String {
    format!("nux explain {}", shell_argument(name))
}

/// `name` as a POSIX shell reads it back: bare when it is made only of
/// ASCII letters, digits, `.`, `_` and `-`, in words with one space
/// between them, which the command joins again with one space; otherwise
/// in single quotes, a single quote within it written `'\''`.
fn shell_argument(name: &str) -> String {
    let plain = |word: &str| !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if name.split(' ').all(plain) { name.to_string() } else { format!("'{}'", name.replace('\'', "'\\''")) }
}

/// The words of a name of more than one word that the command answers for
/// on their own, in the order written, each once. None for a name of one
/// word, and none for one of more than [`MAX_NAME_BYTES`] bytes, as
/// [`near_names`] compares none.
pub fn known_words(name: &str) -> Vec<String> {
    let words: Vec<&str> = name.split(' ').filter(|word| !word.is_empty()).collect();
    if words.len() < 2 || name.len() > MAX_NAME_BYTES {
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    words.into_iter().filter(|word| seen.insert(*word) && !answers(word).is_empty()).map(str::to_string).collect()
}

/// What the refusal of a name nothing knows says: the name, and the names
/// near it, when there are any; with none, the words of it known on their
/// own.
fn unknown(name: &str) -> String {
    let said = format!("nothing in Primer is known by {}", code(&printed(name)));
    let near = near_names(name);
    match near.as_slice() {
        [] => match known_words(name).as_slice() {
            [] => said,
            [one] => format!("{said}; {} answers for the one word in it that is known", code(&printed(&explain_command(one)))),
            known => {
                let shown: Vec<String> = known.iter().map(|word| code(&printed(word))).collect();
                let listed = match shown.split_last() {
                    Some((last, before)) => format!("{} and {last}", before.join(", ")),
                    None => String::new(),
                };
                format!("{said}; the words in it that are known are {listed}, each answered by `nux explain <word>`")
            }
        },
        [one] => format!("{said}; {} answers for the one name near it", code(&printed(&explain_command(one)))),
        _ => {
            let shown: Vec<String> = near.iter().take(MAX_LISTED).map(|near| code(&printed(near))).collect();
            let rest = near.len().saturating_sub(shown.len());
            let listed = match shown.split_last() {
                Some((last, before)) if rest == 0 => format!("{} and {last}", before.join(", ")),
                _ => format!("{} and {rest} more", shown.join(", ")),
            };
            format!("{said}; names near it are {listed}, each answered by `nux explain <name>`")
        }
    }
}

// The text form.

fn answers_text(name: &str, answers: &[Answer]) -> String {
    let texts: Vec<String> = answers
        .iter()
        .map(|answer| match answer {
            Answer::Refusal(kind) => refusal_text(kind),
            Answer::Warning(kind) => warning_text(kind),
            Answer::BudgetAdvisory(kind) => {
                let word = warnings::WORD;
                format!("{}: a {word} of `nux`\n  rule: {}\n  fix: {}\n", kind.id, kind.rule, kind.fix)
            }
            Answer::Command(mistake) => {
                format!("{}: a refusal of `nux` itself\n  rule: {}\n  fix: {}\n", mistake.id, mistake.rule(), mistake.fix)
            }
            Answer::Words(rows) => words_text(name, rows),
            Answer::Declaration(declared) => declaration_text(declared),
            Answer::Library(library, declared) => library_text(library, declared),
            Answer::Foreign(row) => foreign_text(row),
            Answer::Recipe(recipe) => recipe_text(name, recipe),
            Answer::Term(term) => term_text(term),
        })
        .collect();
    texts.join("\n")
}

fn library_text(library: &str, declared: &[Declared]) -> String {
    let count = if declared.len() == 1 { "1 declaration".to_string() } else { format!("{} declarations", declared.len()) };
    let mut text = format!("`{library}`: a shipped library, with {count}\n  A file brings in each name with `use <name> from \"{library}\"`.\n");
    for declared in declared {
        text.push('\n');
        for line in declared.text.lines() {
            text.push_str(&format!("    {}\n", printed(line)));
        }
    }
    text
}

fn term_text(term: &Term) -> String {
    let next: Vec<String> = term.next.iter().map(|name| code(&explain_command(name))).collect();
    format!("{}: a term of Primer, not a word of the language\n  {}\n  Ask next: {}\n", code(term.name), term.says, next.join(", "))
}

fn refusal_text(kind: &Kind) -> String {
    let mut text = format!("{}: a refusal of the compiler\n  rule: {}\n  fix: {}\n\n", kind.id, kind.rule, kind.fix);
    text.push_str(&assets_text(kind.wrong.assets));
    let mode_label = refusal_mode_label(kind);
    if let Some(label) = &mode_label {
        text.push_str(&format!("  Refused ({label}), at the place marked:\n"));
    } else {
        text.push_str("  Refused, at the place marked:\n");
    }
    if kind.wrong.libraries.is_empty() {
        text.push_str(&marked_text(kind.wrong.files, &kind.wrong.at, kind.wrong.padding));
    } else {
        let all: Vec<File> = kind.wrong.files.iter().chain(kind.wrong.libraries.iter()).copied().collect();
        text.push_str(&marked_text(&all, &kind.wrong.at, kind.wrong.padding));
    }
    if let Some(label) = &mode_label {
        text.push_str(&format!("\n  Compiles ({label}), once fixed:\n"));
    } else {
        text.push_str("\n  Compiles, once fixed:\n");
    }
    text.push_str(&files_text(kind.right));
    text
}

fn refusal_mode_label(kind: &Kind) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(catalog) = kind.wrong.catalog {
        parts.push(format!("with `catalog = \"{}\"`", catalog.as_str()));
    } else if kind.wrong.standalone {
        parts.push("with `--standalone`".to_owned());
    }
    if let Some(caps) = kind.wrong.declared_capabilities {
        let rendered: Vec<String> = caps.iter().map(|c| json_string(c)).collect();
        parts.push(format!("[capabilities].required = [{}]", rendered.join(", ")));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(", "))
    }
}

fn warning_text(kind: &warnings::Kind) -> String {
    let word = warnings::WORD;
    let mut text = format!("{}: a {word} of the compiler\n  rule: {}\n  fix: {}\n\n", kind.id, kind.rule, kind.fix);
    text.push_str(&assets_text(kind.warned.assets));
    if !kind.warned.targets.is_empty() {
        let joined: Vec<String> = kind.warned.targets.iter().map(|t| json_string(t)).collect();
        text.push_str(&format!("  With `nux.toml` `[app].targets = [{}]`:\n", joined.join(", ")));
    }
    text.push_str(&format!("  Gets the {word}, at the place marked:\n"));
    text.push_str(&marked_text(kind.warned.files, &kind.warned.at, 0));
    text.push_str(&format!("\n  No {word}, once fixed:\n"));
    text.push_str(&files_text(kind.quiet));
    text
}

/// The files of a program, the place `mark` covers marked beneath its
/// line, or the file it names said to be marked as a whole; that file
/// followed by `padding` spaces, when there are any.
fn marked_text(files: &[File], mark: &Mark, padding: usize) -> String {
    let mut text = String::new();
    let at = marked(files, mark);
    for (index, file) in files.iter().enumerate() {
        let here = at.as_ref().filter(|at| at.file == index);
        text.push_str(&format!("  {}", printed(file.path)));
        match here {
            Some(at) if at.whole => text.push_str(", refused as a whole file"),
            _ => {}
        }
        if here.is_some() && padding > 0 {
            text.push_str(&format!(", followed by {padding} spaces"));
        }
        text.push('\n');
        let mark = here.filter(|at| !at.whole);
        for (line_at, line) in lines(file.text).iter().enumerate() {
            text.push_str(&format!("    {}\n", printed(line)));
            if let Some(at) = mark.filter(|at| line_index(at.start.line) == line_at) {
                text.push_str(&format!("    {}\n", carets(line, at)));
            }
        }
    }
    text
}

/// The files of a program, each its path and its lines.
fn files_text(files: &[File]) -> String {
    let mut text = String::new();
    for file in files {
        text.push_str(&format!("  {}\n", printed(file.path)));
        for line in lines(file.text) {
            text.push_str(&format!("    {}\n", printed(line)));
        }
    }
    text
}

/// The other files of an example's folder, one to a line, then a blank
/// line; nothing when it has none.
fn assets_text(assets: &[Asset<'_>]) -> String {
    if assets.is_empty() {
        return String::new();
    }
    let mut text = "  The folder holds these files beside its `.pr` files:\n".to_string();
    for asset in assets {
        let bytes = if asset.bytes == 1 { "1 byte".to_string() } else { format!("{} bytes", asset.bytes) };
        let kind = match asset.kind {
            AssetKind::Picture { width, height } => format!("a picture {width} by {height} pixels, of {bytes}"),
            AssetKind::Font => format!("a font of {bytes}"),
            AssetKind::Video { width, height } => format!("a video {width} by {height} pixels, of {bytes}"),
            AssetKind::Shader => format!("a shader of {bytes}"),
            AssetKind::Model3d => format!("a 3D model of {bytes}"),
            AssetKind::Audio => format!("an audio clip of {bytes}"),
            AssetKind::Other => format!("a file of {bytes}"),
        };
        text.push_str(&format!("    `{}`, {kind}\n", printed(asset.path)));
    }
    text.push('\n');
    text
}

/// The place a wrong program marks: the index of its file, where the text
/// starts and ends, and whether the mark is the whole file.
#[derive(Debug, Clone, Copy)]
struct Marked {
    file: usize,
    start: Pos,
    end: Pos,
    whole: bool,
}

/// Where `mark` is in `files`: the `nth` occurrence of its text in the
/// file it names, or the file's start for a mark with no text.
fn marked(files: &[File], mark: &Mark) -> Option<Marked> {
    let file = files.iter().position(|file| file.path.strip_suffix(SOURCE).unwrap_or(file.path) == mark.file)?;
    let text = files.get(file)?.text;
    if mark.text.is_empty() {
        return Some(Marked { file, start: Pos::new(1, 1), end: Pos::new(1, 1), whole: true });
    }
    let (offset, _) = text.match_indices(mark.text).nth(mark.nth)?;
    let start = past(Pos::new(1, 1), text.get(..offset)?);
    Some(Marked { file, start, end: past(start, mark.text), whole: false })
}

/// The place after `text`, read from `start`.
fn past(start: Pos, text: &str) -> Pos {
    text.chars().fold(start, |at, c| if c == '\n' { Pos::new(at.line.saturating_add(1), 1) } else { Pos::new(at.line, at.column.saturating_add(1)) })
}

/// The line beneath `line` that marks what `at` covers on it, as the line
/// is printed: to the end of the line when the mark goes on past it.
fn carets(line: &str, at: &Marked) -> String {
    let before: String = line.chars().take(line_index(at.start.column)).collect();
    let length = if at.end.line == at.start.line { at.end.column.saturating_sub(at.start.column) } else { u32::MAX };
    let covered: String = line.chars().skip(line_index(at.start.column)).take(usize::try_from(length).unwrap_or(usize::MAX)).collect();
    let indent = " ".repeat(printed(&before).chars().count());
    let width = printed(&covered).chars().count().max(1);
    format!("{indent}{}", "^".repeat(width))
}

/// The lines of a file's text, without the empty one after its last line
/// break.
fn lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

fn words_text(name: &str, rows: &[&Word]) -> String {
    let places = if rows.len() == 1 { "1 place".to_string() } else { format!("{} places", rows.len()) };
    let mut text = format!("{}: a word of Primer, written in {places}\n", code(name));
    // Rows that share an example are said together, and it is shown once.
    let mut examples: Vec<Program> = Vec::new();
    for row in rows {
        if !examples.contains(&row.example) {
            examples.push(row.example);
        }
    }
    for example in examples {
        text.push('\n');
        for row in rows.iter().filter(|row| row.example == example) {
            text.push_str(&format!("  In {}: {}\n", row.place.name(), row.says));
        }
        text.push_str(&example_text(name, &example));
    }
    text
}

/// The first file of `example` that holds `word`, shown with the lines that
/// hold it marked, and the other files that hold it, named.
fn example_text(word: &str, example: &Program) -> String {
    let holding: Vec<(&File, Vec<usize>)> = example
        .files
        .iter()
        .map(|file| (file, held(file.text, word)))
        .filter(|(_, held)| !held.is_empty())
        .collect();
    let Some(((first, held), others)) = holding.split_first() else {
        return String::new();
    };
    let lines = lines(first.text);
    let mut text = format!("\n  `{}`, from an example that compiles, the lines with {} marked:\n", printed(first.path), code(word));
    let (shown, marked): (BTreeSet<usize>, Vec<usize>) = if lines.len() <= WHOLE_LINES {
        ((0..lines.len()).collect(), held.clone())
    } else {
        let marked: Vec<usize> = held.iter().copied().take(MOST_MARKED).collect();
        (outline(&lines, &marked), marked)
    };
    let mut last: Option<usize> = None;
    for index in &shown {
        if last.is_some_and(|last| last.saturating_add(1) != *index) {
            text.push_str("           ...\n");
        }
        let mark = if marked.contains(index) { '>' } else { ' ' };
        let line = lines.get(*index).copied().unwrap_or_default();
        text.push_str(format!("  {mark} {:>4}  {}", index.saturating_add(1), printed(line)).trim_end());
        text.push('\n');
        last = Some(*index);
    }
    let more = held.len().saturating_sub(marked.len());
    if more == 1 {
        text.push_str("  and 1 more line holds it\n");
    } else if more > 1 {
        text.push_str(&format!("  and {more} more lines hold it\n"));
    }
    if !others.is_empty() {
        let names: Vec<String> = others.iter().map(|(file, _)| format!("`{}`", printed(file.path))).collect();
        text.push_str(&format!("  {} holds it too.\n", names.join(", ")));
    }
    if !example.assets.is_empty() {
        text.push('\n');
        text.push_str(assets_text(example.assets).trim_end_matches('\n'));
        text.push('\n');
    }
    text
}

/// The lines a longer file shows: each marked line, the lines it is
/// written in (each one less indented, up to the top), and up to
/// [`BENEATH`] of the lines indented beneath it.
fn outline(lines: &[&str], marked: &[usize]) -> BTreeSet<usize> {
    let indent = |line: &str| line.len().saturating_sub(line.trim_start().len());
    let mut shown = BTreeSet::new();
    for &at in marked {
        shown.insert(at);
        let Some(line) = lines.get(at) else { continue };
        let mut within = indent(line);
        for above in (0..at).rev() {
            if within == 0 {
                break;
            }
            let Some(text) = lines.get(above).filter(|text| !text.trim().is_empty()) else { continue };
            if indent(text) < within {
                within = indent(text);
                shown.insert(above);
            }
        }
        let own = indent(line);
        let mut taken = 0;
        for (below, text) in lines.iter().enumerate().skip(at.saturating_add(1)) {
            if text.trim().is_empty() {
                continue;
            }
            if indent(text) <= own || taken == BENEATH {
                break;
            }
            shown.insert(below);
            taken = taken.saturating_add(1);
        }
    }
    shown
}

/// The indexes of the lines of `text` that hold `word` as the reader would
/// read it: a name, a mark, or the unit of a length of time, never inside
/// a template, and inside quoted text only the words of a look value
/// ([`look_pieces`]); `//` on a comment line.
fn held(text: &str, word: &str) -> Vec<usize> {
    let marks = marks();
    lines(text).iter().enumerate().filter(|(_, line)| pieces(line, &marks).iter().any(|piece| piece == word)).map(|(index, _)| index).collect()
}

/// Every word of the table that is a mark, longest first, so the longest
/// mark at a place is read.
fn marks() -> Vec<&'static str> {
    let mut marks: Vec<&str> = words::all().iter().map(|row| row.text).filter(|text| !text.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_')).collect();
    marks.sort_by_key(|mark| std::cmp::Reverse(mark.chars().count()));
    marks.dedup();
    marks
}

/// The pieces of one line: its names, its marks, the units of its
/// lengths of time and the words of a quoted look value, or `//` alone
/// for a comment.
fn pieces(line: &str, marks: &[&str]) -> Vec<String> {
    let text = line.trim_start();
    if text.starts_with("//") {
        return vec!["//".to_string()];
    }
    let chars: Vec<char> = text.chars().collect();
    let mut pieces = Vec::new();
    let mut at = 0;
    let char_at = |at: usize| chars.get(at).copied();
    while let Some(c) = char_at(at) {
        if c.is_whitespace() {
            at = at.saturating_add(1);
        } else if c == '"' || c == '`' {
            // Quoted text or a template, to the same mark not escaped.
            at = at.saturating_add(1);
            let from = at;
            let mut escaped = false;
            while let Some(inner) = char_at(at) {
                at = at.saturating_add(1);
                if inner == '\\' {
                    escaped = true;
                    at = at.saturating_add(1);
                } else if inner == c {
                    break;
                }
            }
            if c == '"' && !escaped {
                let content: Vec<char> = chars.get(from..at.saturating_sub(1)).unwrap_or_default().to_vec();
                pieces.extend(look_pieces(&content));
            }
        } else if c.is_ascii_digit() {
            while char_at(at).is_some_and(|c| c.is_ascii_digit() || c == '.' || c == ':') {
                at = at.saturating_add(1);
            }
            let from = at;
            while char_at(at).is_some_and(|c| c.is_ascii_alphabetic()) {
                at = at.saturating_add(1);
            }
            if at > from {
                pieces.push(chars.get(from..at).unwrap_or_default().iter().collect());
            }
        } else if c.is_alphabetic() || c == '_' {
            let from = at;
            while let Some(next) = char_at(at) {
                let joins = next == '-' && char_at(at.saturating_add(1)).is_some_and(char::is_alphanumeric);
                if next.is_alphanumeric() || next == '_' || joins {
                    at = at.saturating_add(1);
                } else {
                    break;
                }
            }
            pieces.push(chars.get(from..at).unwrap_or_default().iter().collect());
        } else {
            let rest: String = chars.get(at..).unwrap_or_default().iter().collect();
            let mark = marks.iter().find(|mark| rest.starts_with(**mark)).map_or_else(|| c.to_string(), |mark| (*mark).to_string());
            at = at.saturating_add(mark.chars().count().max(1));
            pieces.push(mark);
        }
    }
    pieces
}

/// The words of quoted text that a look value reads part by part as each
/// part is written bare, `"calc(env(safe-area-inset-top) + 8)"` or
/// `"1.5rem"`: each name written straight before `(`, and `rem` after a
/// number. Other quoted text holds no word.
fn look_pieces(content: &[char]) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut at = 0;
    let char_at = |at: usize| content.get(at).copied();
    while let Some(c) = char_at(at) {
        if c.is_ascii_digit() {
            while char_at(at).is_some_and(|c| c.is_ascii_digit() || c == '.') {
                at = at.saturating_add(1);
            }
            let from = at;
            while char_at(at).is_some_and(|c| c.is_ascii_alphabetic()) {
                at = at.saturating_add(1);
            }
            let unit: String = content.get(from..at).unwrap_or_default().iter().collect();
            if unit == words::REM {
                pieces.push(unit);
            }
        } else if c.is_alphabetic() || c == '_' {
            let from = at;
            while let Some(next) = char_at(at) {
                let joins = next == '-' && char_at(at.saturating_add(1)).is_some_and(char::is_alphanumeric);
                if next.is_alphanumeric() || next == '_' || joins {
                    at = at.saturating_add(1);
                } else {
                    break;
                }
            }
            if char_at(at) == Some('(') {
                pieces.push(content.get(from..at).unwrap_or_default().iter().collect());
            }
        } else {
            at = at.saturating_add(1);
        }
    }
    pieces
}

fn declaration_text(declared: &Declared) -> String {
    let mut text = format!("{}: a declaration of the shipped library `{}`\n  {}\n\n", code(&declared.name), declared.library, declared.use_line());
    for line in declared.text.lines() {
        text.push_str(&format!("    {}\n", printed(line)));
    }
    text
}

fn foreign_text(row: &Foreign) -> String {
    let mut text = format!("{}: a form from another language, which Primer does not have\n", code(row.form));
    if row.nux.is_empty() {
        text.push_str(&format!("  fix: {}\n", row.kind.fix));
    } else {
        text.push_str(&format!("  Primer writes: {}\n", code(row.nux)));
    }
    text.push_str(&format!("  {}\n  Refused as {}: `nux explain {}` says more.\n", row.message, row.kind.id, row.kind.id));
    text
}

fn recipe_text(name: &str, recipe: &Recipe) -> String {
    if recipe.name == name {
        format!("{}: a recipe of the Primer Skill, `{}`\n", code(name), recipe.file)
    } else {
        format!("{}: taught by the recipe {} of the Primer Skill, `{}`\n", code(name), code(recipe.name), recipe.file)
    }
}

/// `text` as code in backticks, with as many backticks around it as it
/// needs, and a space inside them when it holds one.
fn code(text: &str) -> String {
    if text.contains('`') { format!("`` {text} ``") } else { format!("`{text}`") }
}

// The JSON form.

fn answers_json(name: &str, answers: &[Answer]) -> String {
    let values: Vec<String> = answers
        .iter()
        .map(|answer| match answer {
            Answer::Refusal(kind) => refusal_json(kind),
            Answer::Warning(kind) => warning_json(kind),
            Answer::BudgetAdvisory(kind) => format!(
                "{{\"kind\":{},\"id\":{},\"rule\":{},\"fix\":{}}}",
                json_string(warnings::WORD),
                json_string(kind.id),
                json_string(kind.rule),
                json_string(kind.fix)
            ),
            Answer::Command(mistake) => format!(
                "{{\"kind\":\"command\",\"id\":{},\"rule\":{},\"fix\":{}}}",
                json_string(mistake.id),
                json_string(&mistake.rule()),
                json_string(mistake.fix)
            ),
            Answer::Words(rows) => {
                let rows: Vec<String> = rows.iter().map(|row| word_json(name, row)).collect();
                rows.join(",")
            }
            Answer::Declaration(declared) => format!(
                "{{\"kind\":\"declaration\",\"name\":{},\"library\":{},\"use\":{},\"text\":{}}}",
                json_string(&declared.name),
                json_string(declared.library),
                json_string(&declared.use_line()),
                json_string(&declared.text)
            ),
            Answer::Library(library, declared) => format!("{{\"kind\":\"library\",{}}}", library_fields(library, declared)),
            Answer::Foreign(row) => format!(
                "{{\"kind\":\"foreign\",\"form\":{},\"nux\":{},\"message\":{},\"id\":{},\"fix\":{}}}",
                json_string(row.form),
                json_string(row.nux),
                json_string(row.message),
                json_string(row.kind.id),
                json_string(row.kind.fix)
            ),
            Answer::Recipe(recipe) => {
                format!("{{\"kind\":\"recipe\",\"name\":{},\"file\":{}}}", json_string(recipe.name), json_string(recipe.file))
            }
            Answer::Term(term) => format!("{{\"kind\":\"term\",{}}}", term_fields(term)),
        })
        .collect();
    format!("{{\"name\":{},\"answers\":[{}]}}\n", json_string(name), values.join(","))
}

/// A library's fields as JSON, without the braces: its path and each of
/// its declarations.
fn library_fields(library: &str, declared: &[Declared]) -> String {
    let own: Vec<String> = declared
        .iter()
        .map(|declared| {
            format!("{{\"name\":{},\"use\":{},\"text\":{}}}", json_string(&declared.name), json_string(&declared.use_line()), json_string(&declared.text))
        })
        .collect();
    format!("\"path\":{},\"declarations\":[{}]", json_string(library), own.join(","))
}

/// A term's fields as JSON, without the braces.
fn term_fields(term: &Term) -> String {
    let next: Vec<String> = term.next.iter().map(|name| json_string(name)).collect();
    format!("\"name\":{},\"row\":{},\"says\":{},\"next\":[{}]", json_string(term.name), json_string(term.row), json_string(term.says), next.join(","))
}

fn files_json(files: &[File]) -> String {
    let files: Vec<String> =
        files.iter().map(|file| format!("{{\"path\":{},\"text\":{}}}", json_string(file.path), json_string(file.text))).collect();
    format!("[{}]", files.join(","))
}

/// The other files of an example's folder as JSON: each one's path, kind
/// (`picture`, `font` or `other`), size in bytes, and a picture's width and
/// height in pixels.
fn assets_json(assets: &[Asset<'_>]) -> String {
    let assets: Vec<String> = assets
        .iter()
        .map(|asset| {
            let kind = match asset.kind {
                AssetKind::Picture { width, height } => format!("\"picture\",\"width\":{width},\"height\":{height}"),
                AssetKind::Font => "\"font\"".to_string(),
                AssetKind::Video { width, height } => format!("\"video\",\"width\":{width},\"height\":{height}"),
                AssetKind::Shader => "\"shader\"".to_string(),
                AssetKind::Model3d => "\"model3d\"".to_string(),
                AssetKind::Audio => "\"audio\"".to_string(),
                AssetKind::Other => "\"other\"".to_string(),
            };
            format!("{{\"path\":{},\"kind\":{kind},\"bytes\":{}}}", json_string(asset.path), asset.bytes)
        })
        .collect();
    format!("[{}]", assets.join(","))
}

fn pos_json(pos: Pos) -> String {
    format!("{{\"line\":{},\"column\":{}}}", pos.line, pos.column)
}

/// The place `mark` covers in `files` as JSON: its file, start, end and
/// whether it is the whole file; `null` when the files do not hold it.
fn mark_json(files: &[File], mark: &Mark) -> String {
    marked(files, mark).map_or_else(
        || "null".to_string(),
        |at| {
            let file = files.get(at.file).map_or("", |file| file.path);
            format!("{{\"file\":{},\"start\":{},\"end\":{},\"whole\":{}}}", json_string(file), pos_json(at.start), pos_json(at.end), at.whole)
        },
    )
}

fn targets_json(targets: &[&str]) -> String {
    let items: Vec<String> = targets.iter().map(|target| json_string(target)).collect();
    format!("[{}]", items.join(","))
}

fn warning_json(kind: &warnings::Kind) -> String {
    // The quiet program is checked beside the same files as the warned one.
    let assets = assets_json(kind.warned.assets);
    let targets = targets_json(kind.warned.targets);
    format!(
        "{{\"kind\":{},\"id\":{},\"rule\":{},\"fix\":{},\"warned\":{{\"root\":{},\"files\":{},\"assets\":{assets},\"targets\":{targets},\"at\":{}}},\"quiet\":{{\"root\":{},\"files\":{},\"assets\":{assets},\"targets\":{targets}}}}}",
        json_string(warnings::WORD),
        json_string(kind.id),
        json_string(kind.rule),
        json_string(kind.fix),
        json_string(kind.warned.root),
        files_json(kind.warned.files),
        mark_json(kind.warned.files, &kind.warned.at),
        json_string(kind.warned.root),
        files_json(kind.quiet)
    )
}

fn refusal_json(kind: &Kind) -> String {
    let all_wrong: Vec<File> = kind.wrong.files.iter().chain(kind.wrong.libraries.iter()).copied().collect();
    let at = mark_json(&all_wrong, &kind.wrong.at);
    // The right program is checked beside the same files as the wrong one.
    let assets = assets_json(kind.wrong.assets);
    let catalog = kind.wrong.catalog.unwrap_or_else(|| {
        if kind.wrong.standalone {
            primer_compile::CatalogSpec::STANDALONE
        } else {
            primer_compile::CatalogSpec::HOSTED
        }
    });
    let platform = if catalog.is_standalone() { "standalone" } else { "nuxie" };
    let caps_field = match kind.wrong.declared_capabilities {
        Some(caps) => {
            let items: Vec<String> = caps.iter().map(|c| json_string(c)).collect();
            format!(",\"declaredCapabilities\":[{}]", items.join(","))
        }
        None => String::new(),
    };
    format!(
        "{{\"kind\":\"refusal\",\"id\":{},\"rule\":{},\"fix\":{},\"wrong\":{{\"root\":{},\"files\":{},\"assets\":{assets},\"at\":{at},\"padding\":{},\"platform\":{},\"catalog\":{}{caps_field}}},\"right\":{{\"root\":{},\"files\":{},\"assets\":{assets},\"platform\":{},\"catalog\":{}{caps_field}}}}}",
        json_string(kind.id),
        json_string(kind.rule),
        json_string(kind.fix),
        json_string(kind.wrong.root),
        files_json(&all_wrong),
        kind.wrong.padding,
        json_string(platform),
        json_string(catalog.as_str()),
        json_string(kind.wrong.root),
        files_json(kind.right),
        json_string(platform),
        json_string(catalog.as_str()),
    )
}

fn word_json(name: &str, row: &Word) -> String {
    let files: Vec<String> = row
        .example
        .files
        .iter()
        .map(|file| {
            let held: Vec<String> = held(file.text, name).iter().map(|index| index.saturating_add(1).to_string()).collect();
            format!("{{\"path\":{},\"text\":{},\"lines\":[{}]}}", json_string(file.path), json_string(file.text), held.join(","))
        })
        .collect();
    format!(
        "{{\"kind\":\"word\",\"text\":{},\"place\":{},\"says\":{},\"example\":{{\"root\":{},\"files\":[{}],\"assets\":{}}}}}",
        json_string(row.text),
        json_string(row.place.name()),
        json_string(row.says),
        json_string(row.example.root),
        files.join(","),
        assets_json(row.example.assets)
    )
}

/// The two lists as data: every word, every declaration of each shipped
/// library, every refusal id, every form from another language, every
/// recipe, and every term.
fn lists_json() -> String {
    let words: Vec<String> = words::all()
        .iter()
        .map(|row| format!("{{\"text\":{},\"place\":{},\"says\":{}}}", json_string(row.text), json_string(row.place.name()), json_string(row.says)))
        .collect();
    let declared = declarations();
    let libraries: Vec<String> = LIBRARIES
        .iter()
        .map(|(library, _)| {
            let own: Vec<Declared> = declared.iter().filter(|declared| declared.library == *library).cloned().collect();
            format!("{{{}}}", library_fields(library, &own))
        })
        .collect();
    let refusals: Vec<String> =
        refusals::ALL.iter().map(|kind| format!("{{\"id\":{},\"rule\":{}}}", json_string(kind.id), json_string(kind.rule))).collect();
    let warned: Vec<String> = warnings::ALL
        .iter()
        .map(|kind| format!("{{\"id\":{},\"rule\":{}}}", json_string(kind.id), json_string(kind.rule)))
        .chain(
            glb_budget::ADVISORIES
                .iter()
                .map(|kind| format!("{{\"id\":{},\"rule\":{}}}", json_string(kind.id), json_string(kind.rule))),
        )
        .collect();
    let forms: Vec<String> = foreign::TABLE
        .iter()
        .map(|row| {
            format!(
                "{{\"form\":{},\"nux\":{},\"id\":{},\"rule\":{},\"fix\":{}}}",
                json_string(row.form),
                json_string(row.nux),
                json_string(row.kind.id),
                json_string(row.kind.rule),
                json_string(row.kind.fix)
            )
        })
        .collect();
    let recipes: Vec<String> =
        RECIPES.iter().map(|recipe| format!("{{\"name\":{},\"file\":{}}}", json_string(recipe.name), json_string(recipe.file))).collect();
    let terms: Vec<String> = TERMS.iter().map(|term| format!("{{{}}}", term_fields(term))).collect();
    format!(
        "{{\"words\":[{}],\"libraries\":[{}],\"refusals\":[{}],{}:[{}],\"foreign\":[{}],\"recipes\":[{}],\"terms\":[{}]}}\n",
        words.join(","),
        libraries.join(","),
        refusals.join(","),
        json_string(warnings::PLURAL),
        warned.join(","),
        forms.join(","),
        recipes.join(","),
        terms.join(",")
    )
}

// The two references.

/// The first lines of a reference: its title, that it is generated and by
/// what, and what `nux explain` says beyond it.
fn generated(title: &str, more: &str) -> String {
    format!(
        "# {title}\n\nGenerated from the compiler's tables by `{REGENERATE}`; do not edit it by hand. `nux explain <name>` says more about any one entry: {more}\n"
    )
}

/// `references/words-generated.md`: every term, then every word of Nux,
/// grouped by where it is written, with what it does there; then each
/// shipped library's declarations.
pub fn words_reference() -> String {
    let mut text = generated("Words of Primer", "the places it is written, an example that compiles, and the recipe that teaches it.");
    text.push_str("\n## Terms\n\nNot words of the language: names used about it. `nux explain <term>` says what each is and what to ask next.\n\n");
    for term in TERMS {
        let _ = writeln!(text, "- {}: {}", code(term.name), term.row);
    }
    let mut places = Vec::new();
    for row in words::all() {
        if !places.contains(&row.place) {
            places.push(row.place);
        }
    }
    for place in places {
        let _ = write!(text, "\n## {}\n\n", capitalized(place.name()));
        for row in words::all().iter().filter(|row| row.place == place) {
            let _ = writeln!(text, "- {}: {}", code(row.text), row.says);
        }
    }
    reserved_section(&mut text);
    symbols_section(&mut text);
    text.push_str("\n## The shipped libraries\n\nA file brings in a library's names with `use`, as `use purchase from \"nux/store\"`. `nux explain <path>` lists one library's declarations.\n");
    let declared = declarations();
    for (library, _) in LIBRARIES {
        let own: Vec<&Declared> = declared.iter().filter(|declared| declared.library == *library).collect();
        let _ = write!(text, "\n### {library}\n\n```text\n");
        // A declaration of more than one line stands apart from the next.
        let mut apart = false;
        for declared in own {
            let lines = declared.text.lines().count();
            if apart || (lines > 1 && !text.ends_with("```text\n")) {
                text.push('\n');
            }
            text.push_str(&declared.text);
            text.push('\n');
            apart = lines > 1;
        }
        text.push_str("```\n");
    }
    text
}

/// The words reference's section on the names no declaration takes,
/// each list read from the table the checker refuses by (`name.reserved`).
fn reserved_section(text: &mut String) {
    let listed = |words: Vec<&str>| code(&words.join(" "));
    text.push_str("\n## Names a declaration cannot take\n\n");
    text.push_str("A word of the language means itself, so a declaration named like one is refused (`name.reserved`).\n");
    text.push_str("A send's name begins the step of a test that answers it, so a send with an answer type is not named a word a step begins with.\n\n");
    let _ = writeln!(text, "- Any declaration: {}.", listed(primer_compile::reserved_for_any().collect()));
    let _ = writeln!(text, "- A `shape`: {}. A prop, a state or another value may take one.", listed(primer_compile::reserved_for_types().collect()));
    let _ = writeln!(text, "- A send with an answer type:");
    let mut chunk: Vec<&str> = Vec::new();
    let mut width = 0usize;
    for word in primer_compile::reserved_for_answered_sends() {
        let added = if chunk.is_empty() { word.len() } else { word.len().saturating_add(1) };
        if !chunk.is_empty() && width.saturating_add(added) > 100 {
            let _ = writeln!(text, "  {}", listed(chunk));
            chunk = vec![word];
            width = word.len();
        } else {
            chunk.push(word);
            width = width.saturating_add(added);
        }
    }
    if !chunk.is_empty() {
        let _ = writeln!(text, "  {}.", listed(chunk));
    }
}

/// The words reference's section on the names a `symbol` takes bare, from
/// the compiler's table of them, and the sets an icon is named from.
fn symbols_section(text: &mut String) {
    let sets: Vec<String> = words::SYMBOL_SETS.iter().map(|set| code(set)).collect();
    let _ = write!(
        text,
        "\n## The names a `symbol` takes\n\nA `symbol` takes one of these names bare, each an icon of `{}`.\nAny other icon is named with its set, `set:name`, as `symbol \"lucide:x\"`. The sets are {}.\n\n```text\n",
        words::SYMBOL_BARE_SET,
        sets.join(", ")
    );
    // The names, a line of them at a time, each line within the row limit.
    let mut line = String::new();
    for (name, _) in words::SYMBOL_NAMES {
        if !line.is_empty() && line.len() + 1 + name.len() > SYMBOL_LINE {
            text.push_str(&line);
            text.push('\n');
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(name);
    }
    text.push_str(&line);
    text.push_str("\n```\n");
}

/// The most bytes of a line of the bare names a `symbol` takes, in the
/// words reference.
const SYMBOL_LINE: usize = 100;

/// `references/refusals-generated.md`: every refusal id of the compiler
/// with its rule, then every form from another language with the Nux to
/// write in its place, its id and its rule.
pub fn refusals_reference() -> String {
    let mut text =
        generated("Refusals of Primer", "its rule, a program it refuses with the place marked, the same program fixed, and the fix.");
    text.push_str("\n## The compiler's refusals\n\n");
    for kind in refusals::ALL {
        let _ = writeln!(text, "- `{}`: {}", kind.id, kind.rule);
    }
    // Written only once the compiler has a kind of warning.
    if !warnings::ALL.is_empty() {
        let (one, many) = (warnings::WORD, warnings::PLURAL);
        let _ = write!(
            text,
            "\n## The compiler's {many}\n\nA {one} fails nothing: the program compiles and its tests run. Each one names its place and a fix.\n\n"
        );
        for kind in warnings::ALL {
            let _ = writeln!(text, "- `{}`: {}", kind.id, kind.rule);
        }
    }
    text.push_str("\n## Forms from other languages\n\nNux has none of these. Each is refused with its own id.\n\n");
    for row in foreign::TABLE {
        let write = if row.nux.is_empty() { row.kind.fix.to_string() } else { format!("Write {}.", code(row.nux)) };
        let _ = writeln!(text, "- {} (`{}`): {write} {}", code(row.form), row.kind.id, row.kind.rule);
    }
    text
}

fn cli_advisories_text() -> String {
    if glb_budget::ADVISORIES.is_empty() {
        return String::new();
    }
    let many = warnings::PLURAL;
    let mut text = format!(
        "\n## CLI {many}\n\nChecked by `nux check` and `nux ask`; these fail nothing.\n\n"
    );
    for kind in glb_budget::ADVISORIES {
        let _ = writeln!(text, "- `{}`: {}", kind.id, kind.rule);
    }
    text
}

/// Each reference this module writes: its path under [`SKILL_FOLDER`], and
/// its text.
pub fn references() -> [(&'static str, String); 2] {
    [(WORDS_FILE, words_reference()), (REFUSALS_FILE, refusals_reference())]
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}
