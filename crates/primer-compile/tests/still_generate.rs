//! Writes the accept fixture (`fixtures/still_compiles/accepted.txt`):
//! the programs of `still` the compiler this is built with accepts, each
//! with the work its check spent. Run once against the compiler on
//! `main`; the fixture is its output, and `still_compiles` holds the
//! compiler to it. Ignored, since its output is the fixture itself.
//!
//! The lines go to `accepted.txt` in the test's undeclared outputs, and
//! to the log between `STILL-BEGIN` and `STILL-END`, since a build run
//! elsewhere brings back only the log; the counts go to the log too.

mod still;

use std::io::Write;

#[test]
#[ignore = "writes the fixture; run against the compiler on main"]
fn generate_the_accept_fixture() {
    let generated = still::generate();
    let mut text = String::new();
    for accepted in &generated.accepted {
        text.push_str(&accepted.line());
        text.push('\n');
    }
    let dir = std::env::var("TEST_UNDECLARED_OUTPUTS_DIR").unwrap_or_else(|_| ".".to_string());
    std::fs::write(std::path::Path::new(&dir).join("accepted.txt"), &text).expect("the fixture is written");
    let mut by_place = std::collections::BTreeMap::new();
    for accepted in &generated.accepted {
        *by_place.entry(accepted.place.name()).or_insert(0usize) += 1;
    }
    let mut log = std::io::stderr();
    let _ = write!(log, "STILL-BEGIN\n{text}STILL-END\n");
    let _ = writeln!(
        log,
        "STILL programs={} one_deep={} two_deep={} accepted={} by_place={by_place:?}",
        generated.programs,
        generated.one_deep,
        generated.two_deep,
        generated.accepted.len()
    );
}
