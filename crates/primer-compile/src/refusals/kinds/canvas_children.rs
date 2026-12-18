#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `canvas` with lines beneath it. Refused at its tag.
pub const CANVAS_CHILDREN: Kind = Kind {
    id: "canvas.children",
    unit: Unit::Place,
    rule: "A `canvas` holds nothing beneath it: its script draws its box.",
    fix: "To lay something over a canvas, put the `canvas` and it in a `stack`.",
    wrong: wrong(MAIN_CANVAS_HOLDS, "canvas", 1, Stage::Checking),
    right: MAIN_CANVAS_STACKED,
};

const SCRIPT_AURORA: &str = "\
type Inputs = {}

local function draw(self: Inputs, renderer: Renderer)
end

return function(): Node<Inputs>
  return {
    draw = draw,
  }
end
";

const MAIN_CANVAS_HOLDS: &[File] = &[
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
        text \"Good evening\"
",
    },
    File { path: "scripts/aurora.luau", text: SCRIPT_AURORA },
];

const MAIN_CANVAS_STACKED: &[File] = &[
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
      stack
        canvas \"scripts/aurora.luau\" width=320 height=180
        text \"Good evening\"
",
    },
    File { path: "scripts/aurora.luau", text: SCRIPT_AURORA },
];
