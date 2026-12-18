//! The table of words (`words::all()`), read from outside the compiler as
//! a tool reads it, and held to the compiler's own answer:
//!
//! - each row's example compiles clean with its root, beside its folder's
//!   other files, through `compile_with_tests_in`, so its tests are
//!   checked too;
//! - no two rows share a spelling and a place;
//! - each row has a spelling and says something, a sentence that ends
//!   with a full stop, and its place has a name;
//! - each example has files, each with a path and text, and its root names
//!   one of them.
//!
//! That each word is written in its example as a word the reader reads,
//! that each place the reader reads a word in the examples has its row,
//! that the lists of the compiler's words each have their rows, and that a
//! word written as a name changes the program when it is written
//! otherwise, are held inside the crate, where the reader's tokens and the
//! lists are (`words::tests`).
//!
//! Every failure is listed at once, with what the compiler answered.

use std::collections::HashSet;

use primer_compile::refusals::File;
use primer_compile::words::{self, Program, Word};
use primer_compile::{Header, compile_with_tests_in};

const HEADER: Header<'static> = Header { app: "app", experience: "words", version: 1 };

#[test]
fn each_word_is_shown_by_a_program_that_compiles() {
    let mut failures = Vec::new();
    let mut seen = HashSet::new();
    for Word { text, place, says, example } in words::all() {
        let mut fail = |what: String| failures.push(format!("`{text}` ({}): {what}", place.name()));
        if text.is_empty() || place.name().is_empty() {
            fail("a row with no spelling, or a place with no name".to_string());
        }
        if !seen.insert((*text, *place)) {
            fail("another row has this spelling and place".to_string());
        }
        if says.trim().is_empty() || !says.ends_with('.') {
            fail(format!("what it says is empty or is no sentence: {says:?}"));
        }
        let Program { files, root, assets, drawings } = example;
        if files.is_empty() || files.iter().any(|File { path, text }| path.is_empty() || text.trim().is_empty()) {
            fail("an example with no files, or a file with no path or no text".to_string());
        }
        if !files.iter().any(|file| file.path.strip_suffix(".pr").unwrap_or(file.path) == *root) {
            fail(format!("its example's root `{root}` names none of its files"));
        }
        let handed: Vec<(&str, &str)> = files.iter().map(|File { path, text }| (*path, *text)).collect();
        if let Err(refused) = compile_with_tests_in(&handed, assets, drawings, root, &HEADER) {
            fail(format!("its example is refused:\n{}", refused.text(&handed)));
        }
    }
    assert!(failures.is_empty(), "{} of {} rows:\n{}", failures.len(), words::all().len(), failures.join("\n"));
}

/// The fix of `view.unknown_tag` names every tag the words table has, in
/// its order, so a tag added to the table cannot leave the sentence
/// behind.
#[test]
fn the_unknown_tag_fix_names_every_tag() {
    let tags: Vec<String> = words::all().iter().filter(|word| word.place == words::Place::Tag).map(|word| format!("`{}`", word.text)).collect();
    let (last, rest) = tags.split_last().expect("the table has tags");
    let fix = format!(
        "Use one of the language's tags, {} or {last}, or the name of a component in reach. A component's name starts with a capital.",
        rest.join(", ")
    );
    assert_eq!(primer_compile::refusals::VIEW_UNKNOWN_TAG.fix, fix);
}
