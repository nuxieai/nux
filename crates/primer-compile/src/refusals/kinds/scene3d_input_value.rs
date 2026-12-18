#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `scene3d` attribute whose value does not match the expected built-in
/// type/range or the script's declared `Input<...>` kind.
pub const SCENE3D_INPUT_VALUE: Kind = Kind {
    id: "scene3d.input_value",
    unit: Unit::Place,
    rule: "Each setting and input attribute on a `scene3d` must match its expected type, allowed words, and numeric bounds.",
    fix: "Give a value matching the attribute's or script input's declared type and bounds.",
    wrong: wrong(MAIN_WRONG_VALUE, "\"fast\"", 0, Stage::Checking),
    right: MAIN_RIGHT_VALUE,
};

const SCRIPT_ARENA: &str = "\
type Inputs = {
  speed: Input<number>,
}

return function(scene: Scene3D<Inputs>)
  return {}
end
";

const MAIN_WRONG_VALUE: &[File] = &[
    File {
        path: "main.pr",
        text: "\
use scene3d from \"nux/graphics\"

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
      scene3d \"scripts/arena.luau\" width=320 height=200 speed=\"fast\"
",
    },
    File { path: "scripts/arena.luau", text: SCRIPT_ARENA },
];

const MAIN_RIGHT_VALUE: &[File] = &[
    File {
        path: "main.pr",
        text: "\
use scene3d from \"nux/graphics\"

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
      scene3d \"scripts/arena.luau\" width=320 height=200 speed=0.6
",
    },
    File { path: "scripts/arena.luau", text: SCRIPT_ARENA },
];
