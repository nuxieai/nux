#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `canvas` script input whose name collides with one of `canvas`'s own
/// attributes (such as `width`, `height`, `id`, or `press`) or is declared
/// twice. Refused on the script's line.
pub const CANVAS_INPUT_NAME: Kind = Kind {
    id: "canvas.input_name",
    unit: Unit::Place,
    rule: "A `canvas` script's input names are unique and cannot match a `canvas` layout, style, or event attribute such as `width`, `height`, `id`, or `press`.",
    fix: "Rename the script input so it is unique and does not collide with `canvas`'s own attributes.",
    wrong: wrong_in(MAIN_COLLIDES, "scripts/aurora.luau", "width", 0, Stage::Checking),
    right: MAIN_RENAMED,
};

const MAIN: &str = "\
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
";

const MAIN_COLLIDES: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/aurora.luau",
        text: "\
type Inputs = {
  width: Input<number>,
}

local function draw(self: Inputs, renderer: Renderer)
end

return function(): Node<Inputs>
  return {
    width = 2,
    draw = draw,
  }
end
",
    },
];

const MAIN_RENAMED: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/aurora.luau",
        text: "\
type Inputs = {
  stroke: Input<number>,
}

local function draw(self: Inputs, renderer: Renderer)
end

return function(): Node<Inputs>
  return {
    stroke = 2,
    draw = draw,
  }
end
",
    },
];
