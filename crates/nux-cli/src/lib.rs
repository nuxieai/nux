//! `nux`, the command that compiles a folder of `.pr` files, runs its
//! tests, and prints what the compiler and the tests say; that writes
//! what a phone runs a folder from; and that writes a friction note with
//! what they said attached.
//!
//! Its subcommands are one table, [`COMMANDS`]: `check`, `build`, which
//! writes the plan and the files it draws, `explain`, which
//! says what a name means in Nux, and `note`, which writes a friction note.
//! What the command itself refuses (a folder that is not there, a flag it
//! does not take) is said in the form a refusal is, with an id under
//! `command.` from a table of its own ([`MISTAKES`]).
//!
//! [`run`] is the whole command: it takes the arguments after the
//! program's name and the standard output, writes to that, and gives the
//! exit code: [`CLEAN`] for a program that compiles and whose tests pass,
//! a note written, or help asked for, [`REFUSED`] for a program the
//! compiler refuses or a test that fails, and [`WRONG`] when the command
//! itself was wrong.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

mod ask;
mod ask_eval;
mod build;
mod callers;
mod check;
mod diff;
mod explain;
mod fix;
mod fmt;
mod glb_budget;
mod init;
mod manifest_config;
mod migrate;
mod note;
mod rename;
mod report;
mod said;
mod signing;
mod svg;
mod symbols;
mod tested;

use std::ffi::{OsStr, OsString};
use std::io::Write;

pub use check::{HEADER, STUCK};
pub use explain::{
    Declared, RECIPE_WORDS, RECIPES, REFUSAL_ROW_LIMIT, REFUSALS_FILE, REGENERATE, Recipe, SKILL_FOLDER, TERMS, Term, WORD_ROW_LIMIT, WORDS_FILE, declarations,
    explain_command, known_words, near_names, references, refusals_reference, words_reference,
};
pub use note::utc_day;
pub use said::{MISTAKES, Mistake};
pub use symbols::{SYMBOL_SETS, symbol_drawings, symbol_files};

/// The exit code of a program that compiles and whose tests pass, of a
/// note written, and of help asked for.
pub const CLEAN: i32 = 0;
/// The exit code of a program the compiler refuses, or one of whose tests
/// fails.
pub const REFUSED: i32 = 1;
/// The exit code when the command itself was wrong.
pub const WRONG: i32 = 2;

/// A subcommand: its name, its line of the usage text, and what runs it
/// with the arguments after its name.
pub struct Command {
    pub name: &'static str,
    pub usage: &'static str,
    pub run: fn(&[OsString], &mut dyn Write) -> i32,
}

/// Every subcommand of `nux`.
pub const COMMANDS: &[Command] =
    &[
        Command { name: "init", usage: init::USAGE, run: init::run },
        Command { name: "check", usage: check::USAGE, run: check::run },
        Command { name: "diff", usage: diff::USAGE, run: diff::run },
        Command { name: "callers", usage: callers::USAGE, run: callers::run },
        Command { name: "rename", usage: rename::USAGE, run: rename::run },
        Command { name: "test", usage: check::TEST_USAGE, run: check::run_test },
        Command { name: "fmt", usage: fmt::USAGE, run: fmt::run },
        Command { name: "fix", usage: fix::USAGE, run: fix::run },
        Command { name: "migrate", usage: migrate::USAGE, run: migrate::run },
        Command { name: "build", usage: build::USAGE, run: build::run },
        Command { name: "keygen", usage: signing::KEYGEN_USAGE, run: signing::run_keygen },
        Command { name: "sign", usage: signing::SIGN_USAGE, run: signing::run_sign },
        Command { name: "verify", usage: signing::VERIFY_USAGE, run: signing::run_verify },
        Command { name: "verify-envelope", usage: signing::VERIFY_ENVELOPE_USAGE, run: signing::run_verify_envelope },
        Command { name: "explain", usage: explain::USAGE, run: explain::run },
        Command { name: "note", usage: note::USAGE, run: note::run },
        Command { name: "svg", usage: svg::USAGE, run: svg::run },
        Command { name: "ask", usage: ask::USAGE, run: ask::run },
    ];

/// The flags that ask for the usage text, wherever they are written.
const HELP: [&str; 2] = ["--help", "-h"];

/// The word that asks for the usage text in place of a command.
const HELP_COMMAND: &str = "help";

/// The flag that asks for what is said as JSON.
pub(crate) const JSON: &str = "--json";

/// Runs `nux` with `args`, the arguments after the program's name, writing
/// to `out`, and gives the exit code, executing `.test.pr` and `take` blocks
/// through the open-core standalone test runner (`nux-standalone-harness`).
/// Nothing goes to standard error. A write to `out` that fails is not retried,
/// and the exit code is the same.
pub fn run(args: &[OsString], out: &mut dyn Write) -> i32 {
    run_with_runner(args, out, &nux_standalone_harness::StandaloneTestRunner)
}

/// Like [`run`], running `.test.pr` and `take` blocks in `check`, `test`,
/// and `note` through `runner` instead of the default standalone runner.
pub fn run_with_runner(args: &[OsString], out: &mut dyn Write, runner: &dyn primer_folder::TestRunner) -> i32 {
    // No command: nothing is written, or only the flag that asks for JSON.
    if args.iter().all(|arg| arg == JSON) {
        let message = format!("`nux` is written with no command, and its commands are {} and `{HELP_COMMAND}`", command_names());
        return said::say(out, json_asked(args), &[said::Said::about_line(&said::NO_COMMAND, message)]);
    }
    let Some((first, rest)) = args.split_first() else {
        return WRONG;
    };
    if first == HELP_COMMAND || asks_help(std::slice::from_ref(first)) {
        usage(out);
        return CLEAN;
    }
    if first == "check" {
        return check::run_with_runner(rest, out, runner);
    }
    if first == "test" {
        return check::run_test_with_runner(rest, out, runner);
    }
    if first == "note" {
        return note::run_with_runner(rest, out, runner);
    }
    match COMMANDS.iter().find(|command| first == command.name) {
        Some(command) => (command.run)(rest, out),
        None => {
            let message = format!("`{}` is not a command of `nux`, whose commands are {} and `{HELP_COMMAND}`", lossy(first), command_names());
            said::say(out, json_asked(args), &[said::Said::about_line(&said::UNKNOWN_COMMAND, message)])
        }
    }
}

/// The names of the subcommands, as a message lists them.
fn command_names() -> String {
    let names: Vec<String> = COMMANDS.iter().map(|command| format!("`{}`", command.name)).collect();
    names.join(", ")
}

/// Whether any of `args` asks for the usage text.
pub(crate) fn asks_help(args: &[OsString]) -> bool {
    args.iter().any(|arg| HELP.iter().any(|help| arg == help))
}

/// Whether any of `args` asks for JSON: then whatever is said is said in
/// the JSON form, even when the arguments are wrong in another way.
pub(crate) fn json_asked(args: &[OsString]) -> bool {
    args.iter().any(|arg| arg == JSON)
}

/// The usage text.
pub(crate) fn usage(out: &mut dyn Write) {
    let mut text = String::from("Usage: nux <command>\n\nCommands:\n");
    for command in COMMANDS {
        text.push_str(command.usage);
    }
    text.push_str("  nux help                    Print this text.\n");
    let _ = out.write_all(text.as_bytes());
}

/// An argument as text, any part of it that is not UTF-8 replaced.
pub(crate) fn lossy(arg: &OsStr) -> String {
    arg.to_string_lossy().into_owned()
}
