#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `scene:emit(...)` call in a `scene3d` script whose event name is computed
/// at runtime instead of written as a plain quoted string literal.
pub const SCENE3D_EVENT_NAME: Kind = Kind {
    id: "scene3d.event_name",
    unit: Unit::Place,
    rule: "A `scene:emit(...)` call must pass a plain quoted event name so the compiler can verify it against `Events`.",
    fix: "Write the event name as a plain string literal, such as `scene:emit(\"scored\", 10)`.",
    wrong: wrong_in(MAIN_COMPUTED_EMIT, "scripts/arena.luau", "name", 1, Stage::Checking),
    right: MAIN_LITERAL_EMIT,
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

const MAIN_COMPUTED_EMIT: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/arena.luau",
        text: "\
type Inputs = {}
type Events = {
  scored: Event<number>,
}

return function(scene: Scene3D<Inputs, Events>)
  local name = \"scored\"
  scene:emit(name, 10)
  return {}
end
",
    },
];

const MAIN_LITERAL_EMIT: &[File] = &[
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
