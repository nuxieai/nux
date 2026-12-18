#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `scene:emit("name", ...)` call in a `scene3d` script whose event name
/// is not declared in the script's `Events` table.
pub const SCENE3D_UNKNOWN_EVENT: Kind = Kind {
    id: "scene3d.unknown_event",
    unit: Unit::Place,
    rule: "Every `scene:emit(\"name\", ...)` call in a `scene3d` script must name an event declared in its `Events` table.",
    fix: "Emit an event declared in `Events`, or add the event to `Events`.",
    wrong: wrong_in(MAIN_UNKNOWN_EVENT, "scripts/arena.luau", "\"scord\"", 0, Stage::Checking),
    right: MAIN_KNOWN_EVENT,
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

const MAIN_UNKNOWN_EVENT: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/arena.luau",
        text: "\
type Inputs = {}
type Events = {
  scored: Event<number>,
}

return function(scene: Scene3D<Inputs, Events>)
  scene:emit(\"scord\", 10)
  return {}
end
",
    },
];

const MAIN_KNOWN_EVENT: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/arena.luau",
        text: "\
type Inputs = {}
type Events = {
  scored: Event<number>,
}

return function(scene: Scene3D<Inputs, Events>)
  scene:emit(\"scored\", 10)
  return {}
end
",
    },
];
