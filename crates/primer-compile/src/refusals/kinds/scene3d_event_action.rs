#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `scene3d` outbound event attribute wired to a Primer action whose
/// trailing parameter does not match the script's declared `Event<T>` type.
pub const SCENE3D_EVENT_ACTION: Kind = Kind {
    id: "scene3d.event_action",
    unit: Unit::Place,
    rule: "An action wired to a `scene3d` `Event<T>` must accept a matching trailing parameter (`number`, `boolean`, or `string`); a unit `Event` passes no payload.",
    fix: "Name an action whose last parameter matches the declared `Event<T>` payload type.",
    wrong: wrong(MAIN_WRONG_ACTION, "done", 1, Stage::Checking),
    right: MAIN_RIGHT_ACTION,
};

const SCRIPT_ARENA: &str = "\
type Inputs = {}
type Events = {
  scored: Event<number>,
}

return function(scene: Scene3D<Inputs, Events>)
  scene:emit(\"scored\", 10)
  return {}
end
";

const MAIN_WRONG_ACTION: &[File] = &[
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
  state score = 0
  action add_score(points: number)
    score = score + points
  action done
    score = score + 1
  view
    column
      scene3d \"scripts/arena.luau\" width=320 height=200 scored=done
",
    },
    File { path: "scripts/arena.luau", text: SCRIPT_ARENA },
];

const MAIN_RIGHT_ACTION: &[File] = &[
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
  state score = 0
  action add_score(points: number)
    score = score + points
  action done
    score = score + 1
  view
    column
      scene3d \"scripts/arena.luau\" width=320 height=200 scored=add_score
",
    },
    File { path: "scripts/arena.luau", text: SCRIPT_ARENA },
];
