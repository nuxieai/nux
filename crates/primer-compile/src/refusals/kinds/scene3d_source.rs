#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `scene3d` whose content is anything but quoted text: a value, a
/// template, or nothing. Refused at the content, or at the tag when it
/// has none.
pub const SCENE3D_SOURCE: Kind = Kind {
    id: "scene3d.source",
    unit: Unit::Place,
    rule: "A `scene3d` runs a `.luau` scene script in the Experience's folder, named in quotes by its path: `scene3d \"scripts/arena.luau\"`.",
    fix: "Name a `.luau` scene script file in the folder. To choose between scenes, write a `scene3d` for each under an `if`.",
    wrong: wrong(MAIN_SCENE3D_VALUE, "script_path", 1, Stage::Checking),
    right: MAIN_SCENE3D,
};

const SCRIPT_ARENA: &str = "\
type Inputs = {
  speed: Input<number>,
}

return function(scene: Scene3D<Inputs>)
  return {}
end
";

const MAIN_SCENE3D: &[File] = &[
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
      scene3d \"scripts/arena.luau\" width=320 height=200
",
    },
    File { path: "scripts/arena.luau", text: SCRIPT_ARENA },
];

const MAIN_SCENE3D_VALUE: &[File] = &[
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
  state script_path = \"scripts/arena.luau\"
  view
    column
      scene3d script_path width=320 height=200
",
    },
    File { path: "scripts/arena.luau", text: SCRIPT_ARENA },
];
