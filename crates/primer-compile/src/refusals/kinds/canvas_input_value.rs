#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const WRITTEN: &[&str] = &[
    "CanvasInputValue",
    "CanvasInputPicture",
    "CanvasInputMultiImage",
    "CanvasInputImage",
    "CanvasInputVideo",
    "CanvasInputComponent",
    "CanvasInputComponentAnimated",
];

/// A `canvas` input attribute whose value does not match the type declared by
/// its script's `Input<...>` field. Refused at the attribute's value.
pub const CANVAS_INPUT_VALUE: Kind = Kind {
    id: "canvas.input_value",
    unit: Unit::Place,
    rule: "Each input attribute on a `canvas` must match the type declared by its script's `Input<...>` field.",
    fix: "Give a value matching the script input's declared type.",
    wrong: wrong(MAIN_WRONG_VALUE, "\"fast\"", 0, Stage::Checking),
    right: MAIN_RIGHT_VALUE,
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

const MAIN_WRONG_VALUE: &[File] = &[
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
      canvas \"scripts/aurora.luau\" width=320 height=180 speed=\"fast\"
",
    },
    File { path: "scripts/aurora.luau", text: SCRIPT_AURORA },
];

const MAIN_RIGHT_VALUE: &[File] = &[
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
