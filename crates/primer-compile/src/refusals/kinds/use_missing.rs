#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 280;
pub(crate) const WRITTEN: &[&str] = &["UseWhereFound"];

/// PROPOSED: a name another file of the Experience, or a library the
/// compiler ships, declares at its top, read in a file that does not bring
/// it in. One refusal for each word a file lacks, at its first read in
/// that file: of its reads there where it can mean a declaration of
/// another file, the one earliest in the file's text. Every other such
/// read of the word in that file is held back, keyed by the file and the
/// word's spelling, so the first read decides what the word is for the
/// file, and the next compile reports any other. When exactly one
/// declaration at the top of another file can be what that read means,
/// the edit is the
/// one `use` line that brings it in, after the file's last `use` line or
/// at its top; with two or more there is no edit, and the message names
/// them, up to [`crate::limits::MAX_LISTED`], in the order of the files'
/// paths. The edit removes this refusal and promises nothing about any
/// other read, refusal or edit of the same compile. What stands beneath a
/// refused head is not read.
pub const USE_MISSING: Kind = Kind {
    id: "use.missing",
    unit: Unit::Place,
    rule: "A file reads what it declares and what its `use` lines bring in; a name another file declares at its top is brought in with `use Name from \"path\"`, the path without `.pr`.",
    fix: "Bring it in with a `use` line, after the file's other `use` lines.",
    wrong: wrong(&[File { path: "main.pr", text: "\
routes nav
  done \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"done\"))
  action finish
    exit
  view
    for e in stack(nav) key=e.id
      Done(close=finish)
" }, File { path: "done.pr", text: "\
component Done
  props
    close: action
" }], "Done", 0, Stage::Checking),
    right: &[File { path: "main.pr", text: "\
use Done from \"done\"
routes nav
  done \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"done\"))
  action finish
    exit
  view
    for e in stack(nav) key=e.id
      Done(close=finish)
" }, File { path: "done.pr", text: "\
component Done
  props
    close: action
" }],
};
