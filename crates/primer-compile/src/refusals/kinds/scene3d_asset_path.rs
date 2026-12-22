#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `scene:model(...)`, `scene:material(...)`, `scene:image(...)`, or
/// `scene:audio(...)` call in a `scene3d` script whose path is computed at
/// runtime instead of written as a plain quoted string literal.
pub const SCENE3D_ASSET_PATH: Kind = Kind {
    id: "scene3d.asset_path",
    unit: Unit::Place,
    rule: "Every `scene:model(...)`, `scene:material(...)`, `scene:image(...)`, and `scene:audio(...)` call must pass a plain quoted path so the compiler can verify and bundle the asset.",
    fix: "Write the asset path in plain quotes, such as `scene:model(\"models/hero.glb\")`.",
    wrong: Example {
        files: MAIN_COMPUTED_ASSET,
        root: "main",
        at: Mark { file: "scripts/arena.luau", text: "path", nth: 1 },
        stage: Stage::Checking,
        padding: 0,
        assets: ASSETS,
        drawings: &[],
        libraries: &[],
        standalone: false,
        catalog: None,
        declared_capabilities: None,
    },
    right: MAIN_LITERAL_ASSET,
};

const ASSETS: &[crate::Asset<'static>] = &[crate::Asset {
    path: "models/hero.glb",
    kind: crate::AssetKind::Model3d,
    bytes: 2_048,
}];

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

const MAIN_COMPUTED_ASSET: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/arena.luau",
        text: "\
return function(scene: Scene3D<{}>)
  local path = \"models/hero.glb\"
  local m = scene:model(path)
  return {}
end
",
    },
];

const MAIN_LITERAL_ASSET: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/arena.luau",
        text: "\
return function(scene: Scene3D<{}>)
  local m = scene:model(\"models/hero.glb\")
  return {}
end
",
    },
];
