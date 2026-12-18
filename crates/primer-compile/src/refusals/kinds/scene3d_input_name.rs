#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `scene3d` script input or event whose name collides with one of
/// `scene3d`'s own attributes (such as `exposure`, `shadow`, `width`, `id`,
/// or `press`) or duplicates another input/event field.
pub const SCENE3D_INPUT_NAME: Kind = Kind {
    id: "scene3d.input_name",
    unit: Unit::Place,
    rule: "A `scene3d` script's `Inputs` and `Events` field names are unique across both tables and cannot collide with `scene3d`'s own layout, style, event, or scene attributes.",
    fix: "Rename the input or event field so it is unique and does not collide with `scene3d`'s reserved attributes.",
    wrong: wrong_in(MAIN_COLLIDES, "scripts/arena.luau", "exposure", 0, Stage::Checking),
    right: MAIN_RENAMED,
};

const MAIN: &str = "\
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
      scene3d \"scripts/arena.luau\" width=320 height=200
";

const MAIN_COLLIDES: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/arena.luau",
        text: "\
type Inputs = {
  exposure: Input<number>,
}

return function(scene: Scene3D<Inputs>)
  return {}
end
",
    },
];

const MAIN_RENAMED: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/arena.luau",
        text: "\
type Inputs = {
  intensity: Input<number>,
}

return function(scene: Scene3D<Inputs>)
  return {}
end
",
    },
];
