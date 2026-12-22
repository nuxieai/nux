//! `keyframes.quantize_alone`: `quantize=true` on a block with no
//! `fps=` ([`crate::checked::KeyframesDecl::quantize_alone`]). Such a
//! block is written a frame a millisecond, so holding each drawing to a
//! whole frame changes nothing anyone could see. The edit takes it off,
//! which plays as the program plays now.

use std::borrow::Cow;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::Checked;
use crate::refusals::{Edit, File, Mark};
use crate::words;

/// The program the row's example gets the warning in: a sticker that
/// wobbles, `quantize=true` on its block and no frame rate.
const WARNED: &str = "\
routes nav
  home \"/\"

event client started()

keyframes wobble quantize=true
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

/// The same program with `quantize=true` taken off.
const QUIET: &str = "\
routes nav
  home \"/\"

event client started()

keyframes wobble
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
    id: "keyframes.quantize_alone",
    rule: "`quantize=true` holds each drawing of a block until its next whole frame of the block's `fps=`. A block with no `fps=` has a frame each millisecond, so it changes nothing.",
    fix: "Write the frame rate beside it, such as `fps=12 quantize=true`, or take `quantize=true` off.",
    warned: Example { files: &[File { path: "main.pr", text: WARNED }], root: "main", at: Mark { file: "main", text: "quantize=true", nth: 0 }, assets: &[], targets: &[] },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

/// Each block with `quantize=true` and no `fps=`, warned at its
/// `quantize=true`; the edit takes it off the line.
pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let mut warned = Vec::new();
    for block in meter.each(&program.keyframes) {
        // The warning covers `quantize=true`; the edit also takes the
        // space before it.
        let Some((at, cut)) = block.quantize_alone else { continue };
        warned.push(Warned {
            file: block.file.0,
            at,
            kind: KIND,
            message: format!("`{}=true` on a block with no `{}=` holds each drawing for a millisecond, which changes nothing", words::QUANTIZE, words::FPS),
            fix: Cow::Borrowed(KIND.fix),
            write: Some(Edit { at: cut, text: String::new() }),
            also: Vec::new(),
        });
    }
    warned
}
