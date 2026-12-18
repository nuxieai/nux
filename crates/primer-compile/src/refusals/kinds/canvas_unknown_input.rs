#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const WRITTEN: &[&str] = &["CanvasUnknownInput", "CanvasNoInputs"];

/// An attribute on a `canvas` that is neither one of `canvas`'s own layout,
/// style, or event attributes nor an `Input<...>` declared by its script.
/// Refused at the attribute's name, with a fix naming the script's declared
/// inputs.
pub const CANVAS_UNKNOWN_INPUT: Kind = Kind {
    id: "canvas.unknown_input",
    unit: Unit::Place,
    rule: "Every attribute on a `canvas` other than layout, style, and events must match an `Input<...>` declared by its script.",
    fix: "Write an input declared by the script, or remove this attribute.",
    wrong: wrong(MAIN_UNKNOWN, "sped", 0, Stage::Checking),
    right: MAIN_KNOWN,
};

const SCRIPT_AURORA: &str = "\
type Inputs = {
  speed: Input<number>,
}

local function draw(self: Inputs, renderer: Renderer)
end

return function(): Node<Inputs>
  return {
    speed = 1,
    draw = draw,
  }
end
";

const MAIN_UNKNOWN: &[File] = &[
    File {
        path: "main.pr",
        text: "\
use canvas from \"nux/graphics\"

routes nav
  home \"/\"

event client started()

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
      canvas \"scripts/aurora.luau\" width=320 height=180 sped=0.6
",
    },
    File { path: "scripts/aurora.luau", text: SCRIPT_AURORA },
];

const MAIN_KNOWN: &[File] = &[
    File {
        path: "main.pr",
        text: "\
use canvas from \"nux/graphics\"

routes nav
  home \"/\"

event client started()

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
      canvas \"scripts/aurora.luau\" width=320 height=180 speed=0.6
",
    },
    File { path: "scripts/aurora.luau", text: SCRIPT_AURORA },
];
