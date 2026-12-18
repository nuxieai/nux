//! Every folder the identity check builds compiles to the same plan and
//! views bytes it compiled to when the golden file was generated
//! (`builds/golden.tsv`, written by `identity_generate`): a change to
//! how the compiler writes them that should leave every byte as it was is
//! held to that. The folders and the lines are [`builds`]'s.
//!
//! Oracle: the golden file, generated on the commit before the change and
//! not written since.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod builds;

use std::fs;

#[test]
fn every_folder_builds_the_bytes_of_the_golden_file() {
    let path = builds::crate_dir().join(builds::GOLDEN);
    let golden = fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let golden: Vec<&str> = golden.lines().collect();
    let built = builds::lines();
    for line in &built {
        eprintln!("{line}");
    }
    let changed: Vec<String> = built.iter().filter(|line| !golden.contains(&line.as_str())).cloned().collect();
    let gone: Vec<&str> = golden.iter().filter(|line| !built.contains(&line.to_string())).copied().collect();
    assert!(changed.is_empty() && gone.is_empty(), "built now but not in the golden file:\n{}\nin the golden file but not built now:\n{}", changed.join("\n"), gone.join("\n"));
    assert_eq!(built, golden, "the same lines, in the same order");
}
