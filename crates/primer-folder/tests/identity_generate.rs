//! Writes the identity check's golden file (`builds/golden.tsv`): each
//! line [`builds::lines`] gives with the compiler this is built with.
//! Run once, on the commit before a change that should move no byte; the
//! golden file is its output, and `identity` holds the compiler to it.
//! Ignored, since its output is the golden file itself.
//!
//! The lines go to `golden.tsv` in the test's undeclared outputs, and to
//! the log between `IDENTITY-BEGIN` and `IDENTITY-END`, since a build run
//! elsewhere brings back only the log.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod builds;

use std::io::Write;

#[test]
#[ignore = "writes the golden file; run on the commit before the change"]
fn generate_the_golden_file() {
    let mut text = String::new();
    for line in builds::lines() {
        text.push_str(&line);
        text.push('\n');
    }
    let dir = std::env::var("TEST_UNDECLARED_OUTPUTS_DIR").unwrap_or_else(|_| ".".to_string());
    std::fs::write(std::path::Path::new(&dir).join("golden.tsv"), &text).expect("the golden file is written");
    let _ = write!(std::io::stderr(), "IDENTITY-FROM {}\nIDENTITY-BEGIN\n{text}IDENTITY-END\n", builds::crate_dir().display());
}
