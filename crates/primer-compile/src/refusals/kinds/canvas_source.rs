#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `canvas` whose content is anything but quoted text: a value, a
/// template, or nothing. Refused at the content, or at the tag when it
/// has none.
pub const CANVAS_SOURCE: Kind = Kind {
    id: "canvas.source",
    unit: Unit::Place,
    rule: "A `canvas` runs a `.luau` drawing script in the Experience's folder, named in quotes by its path: `canvas \"scripts/aurora.luau\"`.",
    fix: "Name a `.luau` script file in the folder. To choose between scripts, write a `canvas` for each under an `if`.",
    wrong: wrong(MAIN_CANVAS_VALUE, "script_path", 1, Stage::Checking),
    right: MAIN_CANVAS,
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

const MAIN_CANVAS: &[File] = &[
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
      canvas \"scripts/aurora.luau\" width=320 height=180
",
    },
    File { path: "scripts/aurora.luau", text: SCRIPT_AURORA },
];

const MAIN_CANVAS_VALUE: &[File] = &[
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
  state script_path = \"scripts/aurora.luau\"
  view
    column
      canvas script_path width=320 height=180
",
    },
    File { path: "scripts/aurora.luau", text: SCRIPT_AURORA },
];
