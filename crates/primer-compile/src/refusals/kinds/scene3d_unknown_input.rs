#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// An attribute on a `scene3d` that matches neither `scene3d`'s built-in
/// attributes nor any declared `Input<...>` or `Event<...>` in its script.
pub const SCENE3D_UNKNOWN_INPUT: Kind = Kind {
    id: "scene3d.unknown_input",
    unit: Unit::Place,
    rule: "Every attribute on a `scene3d` other than layout, style, events, and `scene3d` settings must match an `Input<...>` or `Event<...>` declared by its script.",
    fix: "Write an input or event declared by the script, or remove this attribute.",
    wrong: wrong(MAIN_UNKNOWN, "sped", 0, Stage::Checking),
    right: MAIN_KNOWN,
};

const SCRIPT_ARENA: &str = "\
type Inputs = {
  speed: Input<number>,
}

return function(scene: Scene3D<Inputs>)
  return {}
end
";

const MAIN_UNKNOWN: &[File] = &[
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
      scene3d \"scripts/arena.luau\" width=320 height=200 sped=0.6
",
    },
    File { path: "scripts/arena.luau", text: SCRIPT_ARENA },
];

const MAIN_KNOWN: &[File] = &[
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
