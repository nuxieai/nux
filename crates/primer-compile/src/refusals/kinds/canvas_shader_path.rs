#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `context:shader(...)` call in a `canvas` script whose argument is not a
/// plain quoted string literal. Refused on the script's line.
pub const CANVAS_SHADER_PATH: Kind = Kind {
    id: "canvas.shader_path",
    unit: Unit::Place,
    rule: "Every `context:shader(...)` call in a `canvas` script must pass a plain quoted `.wgsl` file path so the compiler can bundle the shader.",
    fix: "Write the shader path as a plain quoted string literal, such as `context:shader(\"shaders/glow.wgsl\")`.",
    wrong: Example {
        files: MAIN_COMPUTED_SHADER,
        root: "main",
        at: Mark { file: "scripts/aurora.luau", text: "shader_path", nth: 1 },
        stage: Stage::Checking,
        padding: 0,
        assets: SHADERS,
        drawings: &[],
        libraries: &[],
        standalone: false,
        catalog: None,
        declared_capabilities: None,
    },
    right: MAIN_LITERAL_SHADER,
};

const SHADERS: &[crate::Asset<'static>] = &[crate::Asset {
    path: "shaders/glow.wgsl",
    kind: crate::AssetKind::Shader,
    bytes: 64,
}];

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

const MAIN_COMPUTED_SHADER: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/aurora.luau",
        text: "\
type Inputs = {}

local function init(self: Inputs, context: Context): boolean
  local shader_path = \"shaders/glow.wgsl\"
  local _s = context:shader(shader_path)
  return true
end

local function draw(self: Inputs, renderer: Renderer)
end

return function(): Node<Inputs>
  return {
    init = init,
    draw = draw,
  }
end
",
    },
];

const MAIN_LITERAL_SHADER: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/aurora.luau",
        text: "\
type Inputs = {}

local function init(self: Inputs, context: Context): boolean
  local _s = context:shader(\"shaders/glow.wgsl\")
  return true
end

local function draw(self: Inputs, renderer: Renderer)
end

return function(): Node<Inputs>
  return {
    init = init,
    draw = draw,
  }
end
",
    },
];
