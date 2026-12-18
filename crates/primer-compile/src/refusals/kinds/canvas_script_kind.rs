#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `canvas` script that does not return a `Node<Inputs>` drawing factory,
/// names a missing or non-table inputs alias, or declares an unsupported
/// `Input<...>` type. Refused on the script's line.
pub const CANVAS_SCRIPT_KIND: Kind = Kind {
    id: "canvas.script_kind",
    unit: Unit::Place,
    rule: "A `canvas` script returns a `Node<Inputs>` drawing factory whose `Input<...>` fields are `number`, `boolean`, `string`, `Color`, `Trigger`, `Image`, `Video`, or `Component`.",
    fix: "Return a `Node<Inputs>` factory function whose inputs use supported value, media, or component types.",
    wrong: wrong_in(MAIN_WRONG_KIND, "scripts/aurora.luau", "Layout", 0, Stage::Checking),
    right: MAIN_RIGHT_KIND,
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

const MAIN_WRONG_KIND: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/aurora.luau",
        text: "\
type Inputs = {}

return function(): Layout<Inputs>
  return {}
end
",
    },
];

const MAIN_RIGHT_KIND: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/aurora.luau",
        text: "\
type Inputs = {}

local function draw(self: Inputs, renderer: Renderer)
end

return function(): Node<Inputs>
  return {
    draw = draw,
  }
end
",
    },
];
