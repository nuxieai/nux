//! `keyframes.off_frame`: a time written on a block with `fps=`, a
//! frame's or its work area's, that falls between two of its frames
//! ([`crate::checked::KeyframesDecl::off_frame`]). The block is written
//! at its frame rate with its keys on whole frames, so the time is played
//! at the nearest frame, held rather than refused, and the edit writes
//! that frame's time, where writing it alone leaves a block the compiler
//! takes ([`crate::checked::OffFrame::writable`]).

use std::borrow::Cow;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::Checked;
use crate::refusals::{Edit, File, Mark};
use crate::words;

/// The program the row's example gets the warning in: a sticker that
/// wobbles at 12 frames a second, its middle frame at `260ms`, between
/// the frames at `250ms` and `333ms`.
const WARNED: &str = "\
routes nav
  home \"/\"

event client started()

keyframes wobble fps=12 quantize=true
  0ms rotate=-4
  260ms rotate=4
  500ms rotate=-4

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      text \"Nice work!\" animation=\"wobble infinite\"
      button press=close
        text \"Close\"
";

/// The same program with the middle frame on the frame it plays at.
const QUIET: &str = "\
routes nav
  home \"/\"

event client started()

keyframes wobble fps=12 quantize=true
  0ms rotate=-4
  250ms rotate=4
  500ms rotate=-4

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      text \"Nice work!\" animation=\"wobble infinite\"
      button press=close
        text \"Close\"
";

pub(crate) const KIND: Kind = Kind {
    id: "keyframes.off_frame",
    rule: "A block with `fps=` keys on whole frames of it, so a time written between two frames plays at the nearest frame.",
    fix: "Write the time of a whole frame, such as `250ms` at `fps=12`, or raise `fps=`.",
    warned: Example { files: &[File { path: "main.pr", text: WARNED }], root: "main", at: Mark { file: "main", text: "260ms", nth: 0 }, assets: &[], targets: &[] },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

/// Each time written between two frames of its block's `fps=`, warned
/// where it is written.
pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let mut warned = Vec::new();
    for block in meter.each(&program.keyframes) {
        let Some(fps) = block.fps else { continue };
        for off in meter.each(&block.off_frame) {
            let (written, lands) = (spelled(off.written), spelled(off.lands));
            meter.charge(written.len().saturating_add(lands.len()));
            warned.push(Warned {
                file: block.file.0,
                at: off.at,
                kind: KIND,
                message: format!("`{written}ms` falls between two frames of this block's `{}={fps}`, so it plays at the nearest frame, `{lands}ms`", words::FPS),
                fix: Cow::Borrowed(KIND.fix),
                // Offered only where writing it alone still compiles.
                write: off.writable.then(|| Edit { at: off.at, text: format!("{lands}ms") }),
                also: Vec::new(),
            });
        }
    }
    warned
}

/// A count of milliseconds as Nux writes it: no `.0` on a whole number.
fn spelled(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 { format!("{}", number as i64) } else { format!("{number}") }
}
