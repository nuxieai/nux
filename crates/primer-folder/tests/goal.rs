//! Oracle tests for `primer_folder::Built::goal()` (UNIV-7250, UNIV-7721).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use primer_compile::Header;
use primer_folder::{Compiled, Folder, Goal, ROOT, compile};

const HEADER: Header<'static> = Header { app: "app", experience: "goal", version: 1 };

fn build(main: &str) -> Compiled {
    compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &[("main.pr", main)],
        assets: &[],
        drawings: &[],
    })
}

#[test]
fn built_goal_returns_some_for_goal_line() {
    let main = "\
use app_opened from \"nux/app\"

goal \"$purchase_completed\" within 14d

component App
  on app_opened
    begin
  action begin
    exit
";
    let Compiled::Built(built) = build(main) else { panic!("expected folder to build") };
    assert_eq!(built.goal(), Some(Goal { event: "$purchase_completed", within_ms: 1_209_600_000 }));
}

#[test]
fn built_goal_returns_none_without_goal_line() {
    let main = "\
use app_opened from \"nux/app\"

component App
  on app_opened
    begin
  action begin
    exit
";
    let Compiled::Built(built) = build(main) else { panic!("expected folder to build") };
    assert_eq!(built.goal(), None);
}
