//! What the command itself refuses, and how it says it: in the form the
//! compiler says a refusal, as text ([`text`]) or as one JSON value
//! ([`json`]), each id with its rule and fix from one table,
//! [`MISTAKES`], as a kind of the compiler's has them. The compiler never
//! raises these ids, so they are not among its kinds.
//!
//! A refusal of the command is about a path (the folder, or a file or
//! folder under it), or about the command line. In the text form its place
//! is the path at line 1, column 1, as a refusal about a whole file is,
//! and nothing for the command line; in the JSON form `file` is the path,
//! or empty text, and `start` and `end` are line 1, column 1. Its `stage`
//! is `command`: nothing was compiled.

use std::io::Write;

use primer_compile::{json_string, printed};

use crate::WRONG;

/// One mistake the command refuses: its id, the rule it breaks, in the
/// language's voice, and what to do, the shape of the compiler's kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mistake {
    pub id: &'static str,
    /// The rule as written here: [`COMMAND_NAMES`] stands where the rule
    /// names the commands, which [`Mistake::rule`] reads from
    /// [`crate::COMMANDS`].
    rule: &'static str,
    pub fix: &'static str,
}

/// Where a rule names the commands of `nux`.
const COMMAND_NAMES: &str = "{commands}";

impl Mistake {
    /// The rule it breaks, the commands it names read from
    /// [`crate::COMMANDS`].
    pub fn rule(&self) -> String {
        self.rule.replace(COMMAND_NAMES, &crate::command_names())
    }
}

pub const UNKNOWN_COMMAND: Mistake = Mistake {
    id: "command.unknown_command",
    rule: "The first word after `nux` names one of its commands: {commands}, or `help` for this list.",
    fix: "Write `nux check <folder>` to compile a folder and run its tests.",
};

pub const NO_COMMAND: Mistake = Mistake {
    id: "command.no_command",
    rule: "`nux` is followed by one of its commands: {commands}, or `help` for this list.",
    fix: "Write `nux check <folder>` to compile a folder and run its tests.",
};

pub const UNKNOWN_FLAG: Mistake = Mistake {
    id: "command.unknown_flag",
    rule: "`nux check` and `nux test` take the flags `--json`, `--root <name>`, `--filter <pattern>`, `--lib <pkg>=<dir>`, `--standalone`, and `--platform <standalone|nuxie>`; `nux build` takes `--json`, `--root <name>`, `--experience <id>`, `--format <bundle|delivery>`, `--bundle-id <id>`, `--version <n>`, `--created-at <rfc3339>`, `--expires-at <rfc3339>`, `--expires-in <duration>`, `--recordings`, `--web-dom`, `--archive`, `--sign-key <key>`, `--key-id <id>` and `--signed-at <rfc3339>`; `nux note` takes `--json`, `--root <name>`, `--to <dir>`, `--needed <text>`, `--rounds <n>` and `--answer <answer>`.",
    fix: "Leave the flag out, or write one the command takes. A folder whose name starts with `-` is written `./-name`.",
};

pub const NO_FOLDER: Mistake = Mistake {
    id: "command.no_folder",
    rule: "`nux check`, `nux test`, `nux build` and `nux note` read the folder named after them.",
    fix: "Name the folder that holds the program's `.pr` files: `nux check <folder>`, `nux test <folder>`, `nux build <folder> <out>`, or `nux note <folder> \"<what happened>\"`.",
};

pub const NO_SENTENCE: Mistake = Mistake {
    id: "command.no_sentence",
    rule: "`nux note` takes, after the folder, one sentence that says what happened.",
    fix: "Write the sentence in quotes after the folder: `nux note <folder> \"<what happened>\"`.",
};

pub const NO_OUT: Mistake = Mistake {
    id: "command.no_out",
    rule: "`nux build` takes two paths: the program's folder, then the folder or archive it writes into.",
    fix: "Name the output path after the program's folder: `nux build <folder> <out>`.",
};

pub const EXTRA_ARGUMENT: Mistake = Mistake {
    id: "command.extra_argument",
    rule: "`nux check` and `nux test` take one folder, `nux build` one folder and the output path it writes into, and `nux note` one folder and one sentence.",
    fix: "Name one folder, the one that holds every file of the program. For `nux build`, name the output path after it. For `nux note`, put the sentence in quotes, so it is one argument.",
};

pub const NO_VALUE: Mistake = Mistake {
    id: "command.no_value",
    rule: "A flag that takes a value is followed by it: `--root <name>`, `--filter <pattern>`, `--experience <id>`, `--to <dir>`, `--needed <text>`, `--rounds <n>`, `--answer <answer>`.",
    fix: "Write the value after the flag, as `--root main`.",
};

pub const BAD_VALUE: Mistake = Mistake {
    id: "command.bad_value",
    rule: "`--rounds` takes a whole number from 1 up, and `--answer` takes `skill`, `message` or `language`.",
    fix: "Write a value the flag takes, as `--rounds 2` or `--answer skill`.",
};

pub const FLAG_TWICE: Mistake = Mistake {
    id: "command.flag_twice",
    rule: "Each flag of a command is given once.",
    fix: "Leave out the second.",
};

pub const NOT_FOUND: Mistake = Mistake {
    id: "command.not_found",
    rule: "The folder a command checks is one that exists.",
    fix: "Name a folder that exists, by its path from where `nux` runs.",
};

pub const NOT_FOLDER: Mistake = Mistake {
    id: "command.not_folder",
    rule: "A command checks a folder, never one file alone: a program's files are read together.",
    fix: "Name the folder the file is in.",
};

pub const UNREADABLE: Mistake = Mistake {
    id: "command.unreadable",
    rule: "Every `.pr` file under the folder is a file that can be read, and so is every folder under it, and for `nux build` every file the views draw.",
    fix: "Make it readable, or move it out of the folder.",
};

pub const NOT_TEXT: Mistake = Mistake {
    id: "command.not_text",
    rule: "A `.pr` file is UTF-8 text, and its path is too.",
    fix: "Save the file as UTF-8 text, under a name that is UTF-8.",
};

pub const NO_FILES: Mistake = Mistake {
    id: "command.no_files",
    rule: "The folder a command checks holds the program's `.pr` files, at its top or in the folders under it.",
    fix: "Name the folder that holds the `.pr` files.",
};

pub const UNKNOWN_NAME: Mistake = Mistake {
    id: "command.unknown_name",
    rule: concat!(
        "`nux explain` answers for a refusal id, a ",
        primer_compile::warning_word!(),
        " id, a word of Primer, a shipped library or one of its declarations, a form from another language, the name of a recipe of the Primer Skill, or a term such as `Experience`."
    ),
    fix: concat!("Run `nux explain` with no name: it lists every word, every refusal id and every ", primer_compile::warning_word!(), " id it answers for."),
};

pub const NOT_WRITTEN: Mistake = Mistake {
    id: "command.not_written",
    rule: "`nux build` writes into a path it can make and write in: the one named after the program's folder. `nux note` writes its file in one too: the one `--to` names, or `friction` in the folder `nux` runs from.",
    fix: "Name a path that can be written in: after the program's folder for `nux build`, or with `--to <dir>` for `nux note`.",
};

/// Every mistake the command refuses.
pub const MISTAKES: &[Mistake] = &[
    NO_COMMAND,
    UNKNOWN_COMMAND,
    UNKNOWN_FLAG,
    NO_FOLDER,
    NO_SENTENCE,
    NO_OUT,
    EXTRA_ARGUMENT,
    NO_VALUE,
    BAD_VALUE,
    FLAG_TWICE,
    NOT_FOUND,
    NOT_FOLDER,
    UNREADABLE,
    NOT_TEXT,
    NO_FILES,
    NOT_WRITTEN,
    UNKNOWN_NAME,
];

/// One refusal of the command: the mistake, the path it is about (empty
/// for the command line), and what it says of this case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Said {
    mistake: &'static Mistake,
    path: String,
    message: String,
}

impl Said {
    /// A refusal about a path.
    pub(crate) fn about(mistake: &'static Mistake, path: String, message: String) -> Self {
        Self { mistake, path, message }
    }

    /// A refusal about the command line.
    pub(crate) fn about_line(mistake: &'static Mistake, message: String) -> Self {
        Self { mistake, path: String::new(), message }
    }

    /// The path it is about, which orders refusals.
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    /// Human-readable diagnostic message.
    pub(crate) fn message(&self) -> &str {
        &self.message
    }

    /// Canonical command refusal id (e.g. `"command.not_found"`).
    pub(crate) fn mistake_id(&self) -> &'static str {
        self.mistake.id
    }
}

/// Says `said` to `out`, as JSON when `json`, and gives the exit code of a
/// command that was wrong.
pub(crate) fn say(out: &mut dyn Write, json: bool, said: &[Said]) -> i32 {
    let written = if json { json_form(said) } else { text(said) };
    let _ = out.write_all(written.as_bytes());
    WRONG
}

/// The text form: each refusal's place and id, its message and its fix,
/// then an empty line; the rule of each id once, in the order first
/// named, then an empty line; and a last line that counts them.
fn text(said: &[Said]) -> String {
    let mut out = String::new();
    for one in said {
        if one.path.is_empty() {
            out.push_str(one.mistake.id);
        } else {
            out.push_str(&format!("{}:1:1 {}", printed(&one.path), one.mistake.id));
        }
        out.push_str(&format!("\n  {}\n  fix: {}\n\n", printed(&one.message), one.mistake.fix));
    }
    let mut named: Vec<&str> = Vec::new();
    for one in said {
        if !named.contains(&one.mistake.id) {
            named.push(one.mistake.id);
            out.push_str(&format!("{}: {}\n", one.mistake.id, one.mistake.rule()));
        }
    }
    if !named.is_empty() {
        out.push('\n');
    }
    let (count, these) = if said.len() == 1 { ("1 refusal".to_string(), "this is") } else { (format!("{} refusals", said.len()), "these are") };
    out.push_str(&format!("{count}. Nothing was done; the command runs once {these} fixed.\n"));
    out
}

/// The JSON form: one value with the fields of the compiler's, `stage`
/// `command`, followed by a line break.
fn json_form(said: &[Said]) -> String {
    let refusals: Vec<String> = said
        .iter()
        .map(|one| {
            format!(
                "{{\"id\":{},\"file\":{},\"start\":{{\"line\":1,\"column\":1}},\"end\":{{\"line\":1,\"column\":1}},\"message\":{},\"write\":null,\"fix\":{},\"also\":[],\"repeats\":0,\"rule\":{}}}",
                json_string(one.mistake.id),
                json_string(&one.path),
                json_string(&one.message),
                json_string(one.mistake.fix),
                json_string(&one.mistake.rule())
            )
        })
        .collect();
    format!("{{\"stage\":\"command\",\"ran_out\":false,\"more\":0,\"refusals\":[{}],\"faults\":[]}}\n", refusals.join(","))
}
