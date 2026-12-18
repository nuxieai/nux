//! Pure-Rust compilation of authored scripted-resource source into the exact
//! payloads stored in production `.riv` artifacts.

#![forbid(unsafe_code)]

use base64::{Engine as _, engine::general_purpose::STANDARD};
use nux_luau_ast::arena::{AstArena, ExprId, FuncId, LocalId, StatId};
use nux_luau_ast::records::ast_expr::{AstExprKind, AstExprNode};
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_constant_string::AstExprConstantString;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_expr_index_expr::AstExprIndexExpr;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_expr_table::{AstExprTable, ItemKind};
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_stat::{AstStatKind, AstStatNode};
use nux_luau_ast::records::ast_stat_assign::AstStatAssign;
use nux_luau_ast::records::ast_stat_for::AstStatFor;
use nux_luau_ast::records::ast_stat_for_in::AstStatForIn;
use nux_luau_ast::records::ast_stat_function::AstStatFunction;
use nux_luau_ast::records::ast_stat_if::AstStatIf;
use nux_luau_ast::records::ast_stat_local::AstStatLocal;
use nux_luau_ast::records::ast_stat_local_function::AstStatLocalFunction;
use nux_luau_ast::records::ast_stat_repeat::AstStatRepeat;
use nux_luau_ast::records::ast_stat_return::AstStatReturn;
use nux_luau_ast::records::ast_stat_while::AstStatWhile;
use nux_luau_ast::records::ast_visitor::AstVisitor;
use nux_luau_ast::records::location::Location;
use nux_luau_ast::records::parse_options::ParseOptions;
use nux_luau_ast::records::parser::Parser;
use nux_luau_ast::records::position::Position;
use nux_luau_ast::visit::{ast_stat_block_visit, ast_stat_visit};
use nux_luau_compiler::{SafeCompileOptions, compile_source};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

mod data_reads;
pub use data_reads::{ScriptFieldRead, script_field_read, script_path_read};
mod script_inputs;
mod shader;
mod component_scope;

pub use component_scope::{
    ComponentScopeProblem, RESPONSE_SET_WITHOUT_CONTEXT, ScriptArgumentProblem, ScriptEmit,
    ScriptField, ScriptLiteral, ScriptPayload, ScriptRequire,
    ScriptSendMisuse, ScriptSendMisuseKind, ScriptSends, ScriptShape, component_scope_problems,
    component_scope_problems_with_modules, script_argument_problems, script_requires,
    script_save_callback_problems,
    script_save_callback_problems_with_modules, script_sends, script_shape,
};

pub use script_inputs::{
    NumberPresentation, ScriptInputAnalysis, ScriptInputDefinition, ScriptInputDiagnostic,
    ScriptInputProtocol, analyze_script_inputs, analyze_script_inputs_for_protocol,
};
pub use shader::assemble::{HookBrowserShaderArtifacts, HookPublishShaderArtifact};
pub use shader::hooks::{InputFieldAnnotation, ShaderGeometryKind, ShaderHookKind};
pub use shader::nxif::{
    MAX_NXIF_PASS_READS, MAX_NXIF_PASSES, Material3dFlags, MultiPassPlan, NUX_PASS_INPUT_LAYER,
    NUX_PASS_INPUT_PREV, NUX_PASS_PREV_SUFFIX, SECTION_NUX_INTERFACE, ShaderInterface,
    ShaderPassSpec, ShaderReadFlags, TextureSlot, UniformField, UniformFieldKind,
    decode_shader_interface, parse_pass_prev_read,
};
pub use shader::rstb::RstbTargetProfile;
/// Maximum byte length admitted for a compiled RSTB v4 shader container or envelope.
pub const MAX_RSTB_BYTES: usize = shader::rstb::MAX_RSTB_BYTES;
pub use shader::spatial::{
    GpuCanvasSpatialAnalysis, GpuCanvasTransformBinding, analyze_gpu_canvas_spatial,
};

// Bytecode structural validation is owned directly by `nux-luau-vm`.

// Authored scripts keep the product vocabulary while published bytecode only
// depends on the generic, caller-named runtime module. Keep this expansion on
// one line so Luau compiler diagnostics retain their authored line numbers.
//
// `emit` is the one way an authored script sends its screen's event: a name
// in quotes the checker confirms against the screen's declared emits (spec
// decision 22).
macro_rules! emit_fragment {
    () => { r#"local function emit(name, payload) if type(name) ~= "string" or name == "" then error("nuxie.emit name must be a non-empty string") end; if string.sub(name, 1, 1) == "$" then error("nuxie.emit reserved $ event") end; local properties = payload; if payload == nil then properties = {} elseif type(payload) ~= "table" or #payload > 0 then properties = { value = payload } end; module.command(name, properties) end; "# };
}

macro_rules! responses_set_fragment {
    () => { r#"responses.set = function(context, field, value) local kind = type(context); if kind ~= "table" and kind ~= "userdata" then error("nuxie.responses.set takes the script context first: nuxie.responses.set(context, 'form.field', value)") end; local screen = context:viewModel(); if screen == nil then error("nuxie.responses.set context has no Screen view model") end; if type(field) ~= "string" or #field > 4096 then error("nuxie.responses.set field must be a form.field string of at most 4096 UTF-8 bytes") end; local form, name = string.match(field, "^([^.]+)%.([^.]+)$"); if not form or string.find(field, "[/%z]") then error("nuxie.responses.set field must name a form and field") end; local answer = "experience/responses:" .. form .. "/" .. name; if value == nil or type(value) == "table" then local options = module.listValues(screen, answer, "value"); if options == nil then if value ~= nil then error("nuxie.responses.set choices need a several-choice answer") end; return module.set(screen, answer, nil) end; local chosen = {}; if value ~= nil then local count = 0; for key, option in pairs(value) do if type(option) ~= "string" then error("nuxie.responses.set choices must be option names") end; count = count + 1; chosen[option] = true end; for key in pairs(value) do if type(key) ~= "number" or key % 1 ~= 0 or key < 1 or key > count then error("nuxie.responses.set choices must be a list of option names") end end end; local writes = {}; for index, option in ipairs(options) do local hex = string.gsub(option, ".", function(byte) return string.format("%02x", string.byte(byte)) end); writes[index] = {root = screen, path = "experience/responses:" .. form .. "/option:" .. name .. ":" .. hex .. "/picked", value = chosen[option] == true}; chosen[option] = nil end; if next(chosen) ~= nil then error("nuxie.responses.set choices must name options of this answer") end; return module.setAll(writes) end; return module.set(screen, answer, value) end"# };
}

const GENERIC_NUXIE_REQUIRE: &str = concat!(r#"(function(module) "#, emit_fragment!(), r#"local responses = {}; "#, responses_set_fragment!(), r#"; responses.save = function(form, callback) if type(form) ~= "string" or form == "" then error("nuxie.responses.save form must be a non-empty string") end; if callback ~= nil then error("nuxie.responses.save callback confirmation is not available in this host") end; module.command("$nuxie.response.save", { form = form }) end; return { responses = responses, emit = emit, command = module.command, trigger = function(name, payload) local properties = payload; if payload == nil then properties = {} elseif type(payload) ~= "table" or #payload > 0 then properties = { value = payload } end; module.command(name, properties) end } end)(require("nuxie"))"#);

const SCREEN_EMISSION_NUXIE_REQUIRE: &str = concat!(r#"(function(module) "#, emit_fragment!(), r#"local responses = {}; "#, responses_set_fragment!(), r#"; responses.save = function(form, callback) if type(form) ~= "string" or form == "" then error("nuxie.responses.save form must be a non-empty string") end; if callback ~= nil then error("nuxie.responses.save callback confirmation is not available in this host") end; module.command("$nuxie.response.save", { form = form }) end; return { responses = responses, emit = emit } end)(require("nuxie"))"#);

struct DeviceLuauFlagsGuard {
    _flags: nux_luau_common::ScopedAllFlags,
}

impl DeviceLuauFlagsGuard {
    fn enter() -> Self {
        Self {
            _flags: nux_luau_common::ScopedAllFlags::enter(false),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptedResourceCompileError {
    Luau(String),
    Wgsl(String),
}

impl std::fmt::Display for ScriptedResourceCompileError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Luau(message) | Self::Wgsl(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for ScriptedResourceCompileError {}

/// Closed ProductHost request surface for production scripted-resource
/// compilation. Unknown request kinds and fields are rejected before any
/// compiler is entered.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ScriptedResourceCompileRequest {
    CompileLuauBytecode { source: String },
    ValidateScreenActionSource { source: String },
    CompileScreenActionBytecode { source: String, action_id: String },
    AssembleWgslShaderRstb { source: String },
    CompileBrowserShaderArtifacts { source: String },
    CompilePublishShaderArtifact { source: String },
    AnalyzeScriptInputs {
        source: String,
        #[serde(default)]
        protocol: ScriptInputProtocol,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ScriptedResourceCompileResponse {
    CompileLuauBytecode(Result<Vec<u8>, String>),
    ValidateScreenActionSource(Result<ScreenActionSourceAnalysis, String>),
    CompileScreenActionBytecode(Result<Vec<u8>, String>),
    AssembleWgslShaderRstb(Result<Vec<u8>, String>),
    CompileBrowserShaderArtifacts(Result<BrowserShaderArtifacts, String>),
    CompilePublishShaderArtifact(Result<Vec<u8>, String>),
    AnalyzeScriptInputs(ScriptInputAnalysis),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptedResourceProtocolError {
    InvalidRequest(String),
    ResponseEncode(String),
}

impl std::fmt::Display for ScriptedResourceProtocolError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRequest(message) => write!(formatter, "invalid request: {message}"),
            Self::ResponseEncode(message) => write!(formatter, "response encode failed: {message}"),
        }
    }
}

impl std::error::Error for ScriptedResourceProtocolError {}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompileLuauBytecodeSuccess {
    #[serde(rename = "type")]
    response_type: &'static str,
    ok: bool,
    bytecode_base64: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompileLuauBytecodeFailure<'message> {
    #[serde(rename = "type")]
    response_type: &'static str,
    ok: bool,
    script_error: &'message str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompileScreenActionBytecodeSuccess {
    #[serde(rename = "type")]
    response_type: &'static str,
    ok: bool,
    bytecode_base64: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompileScreenActionBytecodeFailure<'message> {
    #[serde(rename = "type")]
    response_type: &'static str,
    ok: bool,
    script_error: &'message str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ValidateScreenActionSourceSuccess<'actions> {
    #[serde(rename = "type")]
    response_type: &'static str,
    ok: bool,
    action_ids: &'actions [String],
    response_captures: &'actions [String],
    has_dynamic_response_fields: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScreenActionSourceAnalysis {
    pub action_ids: Vec<String>,
    pub response_captures: Vec<String>,
    pub has_dynamic_response_fields: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ValidateScreenActionSourceFailure<'message> {
    #[serde(rename = "type")]
    response_type: &'static str,
    ok: bool,
    script_error: &'message str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AssembleWgslShaderRstbSuccess {
    #[serde(rename = "type")]
    response_type: &'static str,
    ok: bool,
    rstb_base64: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AssembleWgslShaderRstbFailure<'message> {
    #[serde(rename = "type")]
    response_type: &'static str,
    ok: bool,
    shader_error: &'message str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompileBrowserShaderArtifactsSuccess {
    #[serde(rename = "type")]
    response_type: &'static str,
    ok: bool,
    web_gpu_rstb_base64: String,
    web_gl2_rstb_base64: String,
    spatial_analysis: GpuCanvasSpatialAnalysis,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompileBrowserShaderArtifactsFailure<'message> {
    #[serde(rename = "type")]
    response_type: &'static str,
    ok: bool,
    shader_error: &'message str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompilePublishShaderArtifactSuccess {
    #[serde(rename = "type")]
    response_type: &'static str,
    ok: bool,
    rstb_base64: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompilePublishShaderArtifactFailure<'message> {
    #[serde(rename = "type")]
    response_type: &'static str,
    ok: bool,
    shader_error: &'message str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AnalyzeScriptInputsResponse<'analysis> {
    #[serde(rename = "type")]
    response_type: &'static str,
    ok: bool,
    definitions: &'analysis [ScriptInputDefinition],
    diagnostics: &'analysis [ScriptInputDiagnostic],
}

pub fn compile_scripted_resource(
    request: ScriptedResourceCompileRequest,
) -> ScriptedResourceCompileResponse {
    match request {
        ScriptedResourceCompileRequest::CompileLuauBytecode { source } => {
            ScriptedResourceCompileResponse::CompileLuauBytecode(
                compile_luau_bytecode(&source).map_err(|error| error.to_string()),
            )
        }
        ScriptedResourceCompileRequest::ValidateScreenActionSource { source } => {
            ScriptedResourceCompileResponse::ValidateScreenActionSource(
                analyze_screen_action_contract(&source).map_err(|error| error.to_string()),
            )
        }
        ScriptedResourceCompileRequest::CompileScreenActionBytecode { source, action_id } => {
            ScriptedResourceCompileResponse::CompileScreenActionBytecode(
                compile_screen_action_bytecode(&source, &action_id)
                    .map_err(|error| error.to_string()),
            )
        }
        ScriptedResourceCompileRequest::AssembleWgslShaderRstb { source } => {
            ScriptedResourceCompileResponse::AssembleWgslShaderRstb(
                assemble_wgsl_shader_rstb(&source).map_err(|error| error.to_string()),
            )
        }
        ScriptedResourceCompileRequest::CompileBrowserShaderArtifacts { source } => {
            ScriptedResourceCompileResponse::CompileBrowserShaderArtifacts(
                assemble_wgsl_browser_shader_artifacts(&source).map_err(|error| error.to_string()),
            )
        }
        ScriptedResourceCompileRequest::CompilePublishShaderArtifact { source } => {
            ScriptedResourceCompileResponse::CompilePublishShaderArtifact(
                assemble_wgsl_publish_shader_artifact(&source).map_err(|error| error.to_string()),
            )
        }
        ScriptedResourceCompileRequest::AnalyzeScriptInputs { source, protocol } => {
            ScriptedResourceCompileResponse::AnalyzeScriptInputs(analyze_script_inputs_for_protocol(
                &source, protocol,
            ))
        }
    }
}

/// Parse one closed request and encode the exact JSON response consumed by
/// TypeScript. Compiler diagnostics are values in a successful protocol
/// response; only malformed requests or impossible JSON encoding fail here.
pub fn compile_scripted_resource_json(
    request_json: &str,
) -> Result<String, ScriptedResourceProtocolError> {
    let request = serde_json::from_str(request_json)
        .map_err(|error| ScriptedResourceProtocolError::InvalidRequest(error.to_string()))?;
    encode_scripted_resource_response(&compile_scripted_resource(request))
}

pub fn encode_scripted_resource_response(
    response: &ScriptedResourceCompileResponse,
) -> Result<String, ScriptedResourceProtocolError> {
    let encoded = match response {
        ScriptedResourceCompileResponse::CompileLuauBytecode(Ok(bytecode)) => {
            serde_json::to_string(&CompileLuauBytecodeSuccess {
                response_type: "compileLuauBytecode",
                ok: true,
                bytecode_base64: STANDARD.encode(bytecode),
            })
        }
        ScriptedResourceCompileResponse::CompileLuauBytecode(Err(script_error)) => {
            serde_json::to_string(&CompileLuauBytecodeFailure {
                response_type: "compileLuauBytecode",
                ok: false,
                script_error,
            })
        }
        ScriptedResourceCompileResponse::ValidateScreenActionSource(Ok(analysis)) => {
            serde_json::to_string(&ValidateScreenActionSourceSuccess {
                response_type: "validateScreenActionSource",
                ok: true,
                action_ids: &analysis.action_ids,
                response_captures: &analysis.response_captures,
                has_dynamic_response_fields: analysis.has_dynamic_response_fields,
            })
        }
        ScriptedResourceCompileResponse::ValidateScreenActionSource(Err(script_error)) => {
            serde_json::to_string(&ValidateScreenActionSourceFailure {
                response_type: "validateScreenActionSource",
                ok: false,
                script_error,
            })
        }
        ScriptedResourceCompileResponse::CompileScreenActionBytecode(Ok(bytecode)) => {
            serde_json::to_string(&CompileScreenActionBytecodeSuccess {
                response_type: "compileScreenActionBytecode",
                ok: true,
                bytecode_base64: STANDARD.encode(bytecode),
            })
        }
        ScriptedResourceCompileResponse::CompileScreenActionBytecode(Err(script_error)) => {
            serde_json::to_string(&CompileScreenActionBytecodeFailure {
                response_type: "compileScreenActionBytecode",
                ok: false,
                script_error,
            })
        }
        ScriptedResourceCompileResponse::AssembleWgslShaderRstb(Ok(rstb)) => {
            serde_json::to_string(&AssembleWgslShaderRstbSuccess {
                response_type: "assembleWgslShaderRstb",
                ok: true,
                rstb_base64: STANDARD.encode(rstb),
            })
        }
        ScriptedResourceCompileResponse::AssembleWgslShaderRstb(Err(shader_error)) => {
            serde_json::to_string(&AssembleWgslShaderRstbFailure {
                response_type: "assembleWgslShaderRstb",
                ok: false,
                shader_error,
            })
        }
        ScriptedResourceCompileResponse::CompileBrowserShaderArtifacts(Ok(artifacts)) => {
            serde_json::to_string(&CompileBrowserShaderArtifactsSuccess {
                response_type: "compileBrowserShaderArtifacts",
                ok: true,
                web_gpu_rstb_base64: STANDARD.encode(&artifacts.web_gpu_rstb),
                web_gl2_rstb_base64: STANDARD.encode(&artifacts.web_gl2_rstb),
                spatial_analysis: artifacts.spatial_analysis.clone(),
            })
        }
        ScriptedResourceCompileResponse::CompileBrowserShaderArtifacts(Err(shader_error)) => {
            serde_json::to_string(&CompileBrowserShaderArtifactsFailure {
                response_type: "compileBrowserShaderArtifacts",
                ok: false,
                shader_error,
            })
        }
        ScriptedResourceCompileResponse::CompilePublishShaderArtifact(Ok(rstb)) => {
            serde_json::to_string(&CompilePublishShaderArtifactSuccess {
                response_type: "compilePublishShaderArtifact",
                ok: true,
                rstb_base64: STANDARD.encode(rstb),
            })
        }
        ScriptedResourceCompileResponse::CompilePublishShaderArtifact(Err(shader_error)) => {
            serde_json::to_string(&CompilePublishShaderArtifactFailure {
                response_type: "compilePublishShaderArtifact",
                ok: false,
                shader_error,
            })
        }
        ScriptedResourceCompileResponse::AnalyzeScriptInputs(analysis) => {
            serde_json::to_string(&AnalyzeScriptInputsResponse {
                response_type: "analyzeScriptInputs",
                ok: analysis.ok,
                definitions: &analysis.definitions,
                diagnostics: &analysis.diagnostics,
            })
        }
    };
    encoded.map_err(|error| ScriptedResourceProtocolError::ResponseEncode(error.to_string()))
}

/// Supported Luau bytecode version range admitted by the Nux device VM.
pub const LUAU_BYTECODE_VERSION_BOUNDS: (u8, u8) = (
    nux_luau_vm::BYTECODE_VERSION_MIN,
    nux_luau_vm::BYTECODE_VERSION_MAX,
);

fn validate_luau_bytecode_version_against_range(
    bytecode: &[u8],
    min: u8,
    max: u8,
) -> Result<u8, ScriptedResourceCompileError> {
    let Some(&version) = bytecode.first() else {
        return Err(ScriptedResourceCompileError::Luau(
            "compiled Luau bytecode is empty".into(),
        ));
    };
    if version < min || version > max {
        return Err(ScriptedResourceCompileError::Luau(format!(
            "compiled Luau bytecode version {version} is outside the pinned device VM compatibility range {min}..={max}"
        )));
    }
    Ok(version)
}

fn validate_emitted_luau_bytecode_version(
    bytecode: &[u8],
) -> Result<u8, ScriptedResourceCompileError> {
    let (min, max) = LUAU_BYTECODE_VERSION_BOUNDS;
    validate_luau_bytecode_version_against_range(bytecode, min, max)
}

pub fn compile_luau_bytecode(source: &str) -> Result<Vec<u8>, ScriptedResourceCompileError> {
    compile_lowered_luau_bytecode(&lower_nuxie_author_api(source)?)
}

fn compile_lowered_luau_bytecode(source: &str) -> Result<Vec<u8>, ScriptedResourceCompileError> {
    if source.is_empty() {
        return Err(ScriptedResourceCompileError::Luau(
            "empty Luau source".into(),
        ));
    }

    // Publish targets the device VM's pinned acceptance window in
    // `nux_luau_vm::{BYTECODE_VERSION_MIN, BYTECODE_VERSION_MAX}` at the
    // fork's flags-off floor (v7 since nux 8029c994, luau-fork rung2).
    // Feature flags can raise the emitted version as high as v11, so compile
    // with the upstream default flag set (all false). Restore Nux's runtime
    // defaults immediately afterward because ProductHost VM execution
    // intentionally enables the current feature set.
    let _device_flags = DeviceLuauFlagsGuard::enter();

    let bytecode = compile_source(source, &SafeCompileOptions::default())
        .map_err(ScriptedResourceCompileError::Luau)?;

    validate_emitted_luau_bytecode_version(&bytecode)?;
    Ok(bytecode)
}

/// Compile one replacement-protocol Screen Script action. The authored module
/// exports an `actions` table, while the pinned runtime still invokes one
/// ScriptedListenerAction callback. This compiler-owned wrapper selects the
/// exact authored action and deliberately provides no anonymous fallback.
pub fn compile_screen_action_bytecode(
    source: &str,
    action_id: &str,
) -> Result<Vec<u8>, ScriptedResourceCompileError> {
    let action_ids = analyze_screen_action_source(source)?;
    if !action_ids.iter().any(|candidate| candidate == action_id) {
        return Err(ScriptedResourceCompileError::Luau(format!(
            "screen script does not export actionId {action_id:?}",
        )));
    }
    let lowered = lower_screen_action_author_api(source, action_id)?;
    compile_lowered_luau_bytecode(&lowered)
}

fn ungroup_expr(arena: &AstArena, mut expression: ExprId) -> ExprId {
    while let Some(AstExprKind::Group(group)) = arena.expr(expression).map(|node| node.kind) {
        expression = group.expr;
    }
    expression
}

fn expr_call(arena: &AstArena, expression: ExprId) -> Option<&AstExprCall> {
    let AstExprKind::Call(call_id) = arena.expr(expression)?.kind else {
        return None;
    };
    arena.expr_call(call_id)
}

fn expr_constant_string(arena: &AstArena, expression: ExprId) -> Option<String> {
    let AstExprKind::ConstantString(value) = arena.expr(expression)?.kind else {
        return None;
    };
    ast_string(arena, &value)
}

fn constant_string(arena: &AstArena, expression: ExprId) -> Option<String> {
    expr_constant_string(arena, ungroup_expr(arena, expression))
}

#[derive(Default)]
struct ModuleScopeReturnFinder {
    found: bool,
}

impl AstVisitor for ModuleScopeReturnFinder {
    fn visit_stat_return(&mut self, _node: &AstStatNode, _stat: &AstStatReturn) -> bool {
        self.found = true;
        false
    }

    // Returns inside nested functions do not alter the surrounding module or
    // factory control flow.
    fn visit_expr_function(
        &mut self,
        _id: ExprId,
        _func_id: FuncId,
        _node: &AstExprNode,
        _func: &AstExprFunction,
    ) -> bool {
        false
    }

    fn visit_stat_function(&mut self, _node: &AstStatNode, _stat: &AstStatFunction) -> bool {
        false
    }

    fn visit_stat_local_function(
        &mut self,
        _node: &AstStatNode,
        _stat: &AstStatLocalFunction,
    ) -> bool {
        false
    }
}

fn sole_terminal_return_expression(
    arena: &AstArena,
    statements: &[StatId],
    scope: &str,
) -> Result<ExprId, ScriptedResourceCompileError> {
    let Some((&terminal, preceding)) = statements.split_last() else {
        return Err(ScriptedResourceCompileError::Luau(format!(
            "Screen Script {scope} must end with exactly one return",
        )));
    };
    let Some(AstStatKind::Return(returned)) = arena.stat(terminal).map(|node| node.kind) else {
        return Err(ScriptedResourceCompileError::Luau(format!(
            "Screen Script {scope} must end with exactly one return",
        )));
    };
    let [expression] = arena.exprs(returned.list) else {
        return Err(ScriptedResourceCompileError::Luau(format!(
            "Screen Script {scope} must return exactly one value",
        )));
    };
    let mut finder = ModuleScopeReturnFinder::default();
    for &statement in preceding {
        ast_stat_visit(arena, statement, &mut finder);
    }
    if finder.found {
        return Err(ScriptedResourceCompileError::Luau(format!(
            "Screen Script {scope} cannot contain conditional or early returns",
        )));
    }
    Ok(*expression)
}

/// Parse the canonical Screen Script module shape and return its exact named
/// actions. This is the authoring/publish admission authority; text searches
/// cannot distinguish executable Luau from comments, strings, or unrelated
/// locals.
pub fn analyze_screen_action_source(
    source: &str,
) -> Result<Vec<String>, ScriptedResourceCompileError> {
    analyze_screen_action_contract(source).map(|analysis| analysis.action_ids)
}

fn analyze_screen_action_contract(
    source: &str,
) -> Result<ScreenActionSourceAnalysis, ScriptedResourceCompileError> {
    if source.is_empty() {
        return Err(ScriptedResourceCompileError::Luau(
            "empty Screen Script source".into(),
        ));
    }
    let _device_flags = DeviceLuauFlagsGuard::enter();
    let mut names = AstNameTable::new();
    let parsed = Parser::parse(source, &mut names, ParseOptions::default());
    if let Some(error) = parsed.errors.iter().next() {
        return Err(ScriptedResourceCompileError::Luau(format!(
            ":{}: {}",
            error.get_location().begin.line + 1,
            error
        )));
    }
    let arena = &parsed.arena;
    let root = arena.block(parsed.root).ok_or_else(|| {
        ScriptedResourceCompileError::Luau("Luau parser returned no syntax tree".into())
    })?;
    let factory_expression =
        sole_terminal_return_expression(arena, arena.stats(root.body), "module")?;
    let factory = match arena
        .expr(ungroup_expr(arena, factory_expression))
        .map(|node| node.kind)
    {
        Some(AstExprKind::Function(func_id)) => arena.func(func_id),
        _ => None,
    }
    .ok_or_else(|| {
        ScriptedResourceCompileError::Luau(
            "Screen Script module must return one function(context) factory".into(),
        )
    })?;
    let body = arena.block(factory.body).ok_or_else(|| {
        ScriptedResourceCompileError::Luau("Screen Script factory has no body".into())
    })?;
    let instance_expression =
        sole_terminal_return_expression(arena, arena.stats(body.body), "factory")?;
    let instance = match arena
        .expr(ungroup_expr(arena, instance_expression))
        .map(|node| node.kind)
    {
        Some(AstExprKind::Table(table)) => Some(table),
        _ => None,
    }
    .ok_or_else(|| {
        ScriptedResourceCompileError::Luau(
            "Screen Script factory must return exactly one table".into(),
        )
    })?;
    let action_members = arena
        .table_items(instance.items)
        .iter()
        .filter(|item| matches!(item.kind, ItemKind::Record | ItemKind::General))
        .filter(|item| constant_string(arena, item.key).as_deref() == Some("actions"))
        .collect::<Vec<_>>();
    let [action_member] = action_members.as_slice() else {
        return Err(ScriptedResourceCompileError::Luau(
            "Screen Script factory result must contain exactly one inline actions table".into(),
        ));
    };
    let actions = match arena
        .expr(ungroup_expr(arena, action_member.value))
        .map(|node| node.kind)
    {
        Some(AstExprKind::Table(table)) => Some(table),
        _ => None,
    }
    .ok_or_else(|| {
        ScriptedResourceCompileError::Luau(
            "Screen Script factory result must contain exactly one inline actions table".into(),
        )
    })?;
    let mut action_ids = BTreeSet::new();
    for item in arena.table_items(actions.items) {
        if !matches!(item.kind, ItemKind::Record | ItemKind::General) {
            return Err(ScriptedResourceCompileError::Luau(
                "Screen Script action keys must be static names or string literals".into(),
            ));
        }
        let action_id = constant_string(arena, item.key)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                ScriptedResourceCompileError::Luau(
                    "Screen Script action keys must be non-empty static names or string literals"
                        .into(),
                )
            })?;
        if action_id.len() > 256 {
            return Err(ScriptedResourceCompileError::Luau(
                "Screen Script actionId exceeds 256 UTF-8 bytes".into(),
            ));
        }
        if !matches!(
            arena
                .expr(ungroup_expr(arena, item.value))
                .map(|node| node.kind),
            Some(AstExprKind::Function(func_id)) if arena.func(func_id).is_some()
        ) {
            return Err(ScriptedResourceCompileError::Luau(format!(
                "Screen Script action {action_id:?} must be an inline function",
            )));
        }
        if !action_ids.insert(action_id.clone()) {
            return Err(ScriptedResourceCompileError::Luau(format!(
                "Screen Script actionId {action_id:?} is duplicated",
            )));
        }
        if action_ids.len() > 2_048 {
            return Err(ScriptedResourceCompileError::Luau(
                "Screen Script actions table exceeds 2048 entries".into(),
            ));
        }
    }
    if action_ids.is_empty() {
        return Err(ScriptedResourceCompileError::Luau(
            "Screen Script actions table must contain at least one named action".into(),
        ));
    }
    let response_fields = analyze_screen_action_author_api(source)?;
    Ok(ScreenActionSourceAnalysis {
        action_ids: action_ids.into_iter().collect(),
        response_captures: response_fields.fields.into_iter().collect(),
        has_dynamic_response_fields: response_fields.dynamic,
    })
}

fn lower_screen_action_author_api(
    source: &str,
    action_id: &str,
) -> Result<String, ScriptedResourceCompileError> {
    if source.is_empty() {
        return Err(ScriptedResourceCompileError::Luau(
            "empty Screen Script source".into(),
        ));
    }
    if action_id.is_empty() || action_id.len() > 256 {
        return Err(ScriptedResourceCompileError::Luau(
            "Screen Script actionId must be 1..=256 UTF-8 bytes".into(),
        ));
    }
    let author_api = analyze_screen_action_author_api(source)?;
    let lowered_module =
        lower_nuxie_require_ranges(source, &author_api.imports, SCREEN_EMISSION_NUXIE_REQUIRE)?;
    let action_literal = luau_string_literal(action_id);
    let missing_action_literal =
        luau_string_literal(&format!("screen_script_action_missing:{action_id}"));
    // Native listeners receive runtime userdata; host dispatch already supplies
    // the authored invocation table. Normalize only the native entry here.
    Ok(format!(
        r#"local __nuxie_factory = (function()
{lowered_module}
end)()
return function(context)
    local __nuxie_instance = __nuxie_factory(context)
    if type(__nuxie_instance) ~= "table" or type(__nuxie_instance.actions) ~= "table" then error("screen_script_actions_missing") end
    local __nuxie_action = __nuxie_instance.actions[{action_literal}]
    if type(__nuxie_action) ~= "function" then error({missing_action_literal}) end
    return {{
        __nuxie_controlId = "",
        performAction = function(self, invocation)
            local input = {{ actionId = {action_literal} }}
            if self.__nuxie_controlId ~= "" then input.componentId = self.__nuxie_controlId end
            if invocation:isTextInput() then
                input.value = invocation:asTextInput().text
            elseif invocation:isViewModelChange() then
                local controls = context:viewModel():getViewModel("controls").value
                local control = controls:getViewModel(self.__nuxie_controlId).value
                input.value = control:getString("value").value
            end
            return __nuxie_action(input)
        end,
        perform = function(_self)
            return __nuxie_action(require("nuxie.screen-action").invocation())
        end
    }}
end"#
    ))
}

#[cfg(test)]
fn validate_screen_action_author_api(source: &str) -> Result<(), ScriptedResourceCompileError> {
    analyze_screen_action_author_api(source).map(|_| ())
}

#[derive(Default)]
struct ScreenResponseFields {
    fields: BTreeSet<String>,
    dynamic: bool,
    imports: Vec<Location>,
}

fn analyze_screen_action_author_api(
    source: &str,
) -> Result<ScreenResponseFields, ScriptedResourceCompileError> {
    let _device_flags = DeviceLuauFlagsGuard::enter();
    let mut names = AstNameTable::new();
    let parsed = Parser::parse(source, &mut names, ParseOptions::default());
    if let Some(error) = parsed.errors.iter().next() {
        return Err(ScriptedResourceCompileError::Luau(format!(
            ":{}: {}",
            error.get_location().begin.line + 1,
            error
        )));
    }
    if parsed.root.is_none() {
        return Err(ScriptedResourceCompileError::Luau(
            "Luau parser returned no syntax tree".into(),
        ));
    }

    let arena = &parsed.arena;
    let mut conditional_ranges = ConditionalRangeCollector::default();
    ast_stat_block_visit(arena, parsed.root, &mut conditional_ranges);
    let mut bindings = NuxieBindingCollector::new(
        arena,
        &names,
        conditional_ranges.ranges,
        conditional_ranges.function_ranges,
    );
    ast_stat_block_visit(arena, parsed.root, &mut bindings);
    let mut validator =
        ScreenActionApiValidator::new(arena, &names, bindings.states, bindings.function_ranges);
    ast_stat_block_visit(arena, parsed.root, &mut validator);
    validator.finish()
}

fn ast_name(names: &AstNameTable, name: AstName) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    names.as_str(name).map(str::to_owned)
}

fn ast_string(arena: &AstArena, value: &AstExprConstantString) -> Option<String> {
    std::str::from_utf8(arena.bytes(value.value))
        .ok()
        .map(str::to_owned)
}

fn is_nuxie_require(arena: &AstArena, names: &AstNameTable, expr: ExprId) -> bool {
    let expr = ungroup_expr(arena, expr);
    let Some(call) = expr_call(arena, expr) else {
        return false;
    };
    let Some(AstExprKind::Global(function)) = arena.expr(call.func).map(|node| node.kind) else {
        return false;
    };
    if !names.eq_str(function.name, "require") {
        return false;
    }
    let [argument] = arena.exprs(call.args) else {
        return false;
    };
    constant_string(arena, *argument).as_deref() == Some("nuxie")
}

#[derive(Default)]
struct ConditionalRangeCollector {
    ranges: Vec<Location>,
    function_ranges: Vec<Location>,
}

impl ConditionalRangeCollector {
    fn push(&mut self, location: Location) {
        self.ranges.push(location);
    }
}

impl AstVisitor for ConditionalRangeCollector {
    fn visit_expr_function(
        &mut self,
        _id: ExprId,
        _func_id: FuncId,
        node: &AstExprNode,
        _func: &AstExprFunction,
    ) -> bool {
        self.function_ranges.push(node.location);
        true
    }

    fn visit_stat_if(&mut self, node: &AstStatNode, _stat: &AstStatIf) -> bool {
        self.push(node.location);
        true
    }

    fn visit_stat_while(&mut self, node: &AstStatNode, _stat: &AstStatWhile) -> bool {
        self.push(node.location);
        true
    }

    fn visit_stat_repeat(&mut self, node: &AstStatNode, _stat: &AstStatRepeat) -> bool {
        self.push(node.location);
        true
    }

    fn visit_stat_for(&mut self, node: &AstStatNode, _stat: &AstStatFor) -> bool {
        self.push(node.location);
        true
    }

    fn visit_stat_for_in(&mut self, node: &AstStatNode, _stat: &AstStatForIn) -> bool {
        self.push(node.location);
        true
    }
}

struct NuxieBindingCollector<'a> {
    arena: &'a AstArena,
    names: &'a AstNameTable,
    states: HashMap<LocalId, Vec<(Position, bool, Option<Position>)>>,
    conditional_ranges: Vec<Location>,
    function_ranges: Vec<Location>,
}

impl<'a> NuxieBindingCollector<'a> {
    fn new(
        arena: &'a AstArena,
        names: &'a AstNameTable,
        conditional_ranges: Vec<Location>,
        function_ranges: Vec<Location>,
    ) -> Self {
        Self {
            arena,
            names,
            states: HashMap::new(),
            conditional_ranges,
            function_ranges,
        }
    }

    fn record(
        &mut self,
        local: LocalId,
        position: Position,
        is_nuxie: bool,
        function_scope: Option<Position>,
    ) {
        self.states
            .entry(local)
            .or_default()
            .push((position, is_nuxie, function_scope));
    }

    fn function_scope_at(&self, position: Position) -> Option<Position> {
        self.function_ranges
            .iter()
            .filter(|range| range.begin <= position && position < range.end)
            .max_by_key(|range| range.begin)
            .map(|range| range.begin)
    }

    fn state_at(&self, local: LocalId, position: Position) -> bool {
        let function_scope = self.function_scope_at(position);
        self.states
            .get(&local)
            .and_then(|states| {
                states
                    .iter()
                    .filter(|(state_position, _, state_scope)| {
                        *state_position <= position
                            && self.scope_visible(*state_scope, function_scope)
                    })
                    .max_by_key(|(state_position, _, _)| *state_position)
            })
            .is_some_and(|(_, is_nuxie, _)| *is_nuxie)
    }

    fn scope_visible(
        &self,
        state_scope: Option<Position>,
        current_scope: Option<Position>,
    ) -> bool {
        match (state_scope, current_scope) {
            (None, Some(_)) => true,
            (Some(state), Some(current)) if state == current => true,
            (Some(state), Some(current)) => self
                .function_ranges
                .iter()
                .any(|range| range.begin == state && range.begin <= current && current < range.end),
            _ => state_scope == current_scope,
        }
    }

    fn value_is_nuxie(&self, value: ExprId, position: Position) -> bool {
        if is_nuxie_require(self.arena, self.names, value) {
            return true;
        }
        let Some(node) = self.arena.expr(value) else {
            return false;
        };
        match node.kind {
            AstExprKind::Group(group) => self.value_is_nuxie(group.expr, position),
            AstExprKind::IfElse(if_else) => {
                (if_else.has_then && self.value_is_nuxie(if_else.true_expr, position))
                    || (if_else.has_else && self.value_is_nuxie(if_else.false_expr, position))
            }
            AstExprKind::Local(local) => self.state_at(local.local, position),
            _ => false,
        }
    }

    fn is_conditional(&self, position: Position) -> bool {
        self.conditional_ranges
            .iter()
            .any(|range| range.begin <= position && position < range.end)
    }
}

impl AstVisitor for NuxieBindingCollector<'_> {
    fn visit_stat_local(&mut self, _node: &AstStatNode, local: &AstStatLocal) -> bool {
        let vars = self.arena.locals(local.vars);
        let values = self.arena.exprs(local.values);
        for (index, &binding_id) in vars.iter().enumerate() {
            let Some(binding) = self.arena.local(binding_id) else {
                continue;
            };
            let position = binding.location.begin;
            self.record(
                binding_id,
                position,
                values
                    .get(index)
                    .is_some_and(|&value| self.value_is_nuxie(value, position)),
                self.function_scope_at(position),
            );
        }
        true
    }

    fn visit_stat_assign(&mut self, node: &AstStatNode, assignment: &AstStatAssign) -> bool {
        let vars = self.arena.exprs(assignment.vars);
        let values = self.arena.exprs(assignment.values);
        for (index, &binding) in vars.iter().enumerate() {
            let Some(AstExprKind::Local(local)) = self.arena.expr(binding).map(|expr| expr.kind)
            else {
                continue;
            };
            let position = node.location.begin;
            let is_nuxie = values
                .get(index)
                .is_some_and(|&value| self.value_is_nuxie(value, position));
            if is_nuxie || !self.is_conditional(position) {
                self.record(
                    local.local,
                    // The right-hand side reads the binding before this write.
                    node.location.end,
                    is_nuxie,
                    self.function_scope_at(position),
                );
            }
        }
        true
    }
}

const SCREEN_NUXIE_IMPORT_USAGE: &str = "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.";
const SCREEN_NUXIE_FUNCTION_USAGE: &str =
    "Call Nuxie functions directly, using dots, like Nuxie.responses.save(\"form\").";

struct ScreenActionApiValidator<'a> {
    arena: &'a AstArena,
    names: &'a AstNameTable,
    local_import_functions: HashSet<ExprId>,
    module_uses: HashSet<ExprId>,
    binding_states: HashMap<LocalId, Vec<(Position, bool, Option<Position>)>>,
    function_ranges: Vec<Location>,
    response_bases: HashSet<ExprId>,
    response_uses: HashSet<ExprId>,
    function_calls: HashSet<ExprId>,
    response_fields: ScreenResponseFields,
    error: Option<ScriptedResourceCompileError>,
}

impl<'a> ScreenActionApiValidator<'a> {
    fn new(
        arena: &'a AstArena,
        names: &'a AstNameTable,
        binding_states: HashMap<LocalId, Vec<(Position, bool, Option<Position>)>>,
        function_ranges: Vec<Location>,
    ) -> Self {
        Self {
            arena,
            names,
            local_import_functions: HashSet::new(),
            module_uses: HashSet::new(),
            binding_states,
            function_ranges,
            response_bases: HashSet::new(),
            response_uses: HashSet::new(),
            function_calls: HashSet::new(),
            response_fields: ScreenResponseFields::default(),
            error: None,
        }
    }

    fn value_is_nuxie(&self, value: ExprId, position: Position) -> bool {
        let value = ungroup_expr(self.arena, value);
        let function_scope = self
            .function_ranges
            .iter()
            .filter(|range| range.begin <= position && position < range.end)
            .max_by_key(|range| range.begin)
            .map(|range| range.begin);
        if let Some(AstExprKind::Local(local)) = self.arena.expr(value).map(|expr| expr.kind) {
            self.binding_states
                .get(&local.local)
                .and_then(|states| {
                    states
                        .iter()
                        .filter(|(state_position, _, state_scope)| {
                            *state_position <= position
                                && self.scope_visible(*state_scope, function_scope)
                        })
                        .max_by_key(|(state_position, _, _)| *state_position)
                })
                .is_some_and(|(_, is_nuxie, _)| *is_nuxie)
        } else {
            false
        }
    }

    fn scope_visible(
        &self,
        state_scope: Option<Position>,
        current_scope: Option<Position>,
    ) -> bool {
        match (state_scope, current_scope) {
            (None, Some(_)) => true,
            (Some(state), Some(current)) if state == current => true,
            (Some(state), Some(current)) => self
                .function_ranges
                .iter()
                .any(|range| range.begin == state && range.begin <= current && current < range.end),
            _ => state_scope == current_scope,
        }
    }

    fn direct_member(&self, expr: ExprId) -> Option<(ExprId, String)> {
        let (base, member, position, key) = self.member_access(expr)?;
        self.value_is_nuxie(base, position).then_some((key, member))
    }

    fn member_access(&self, expr: ExprId) -> Option<(ExprId, String, Position, ExprId)> {
        let expr = ungroup_expr(self.arena, expr);
        let node = self.arena.expr(expr)?;
        match node.kind {
            AstExprKind::IndexName(idx_id) => {
                let index = self.arena.expr_index_name(idx_id)?;
                if index.op == b':' as std::ffi::c_char {
                    return None;
                }
                Some((
                    index.expr,
                    ast_name(self.names, index.index)?,
                    node.location.begin,
                    expr,
                ))
            }
            AstExprKind::IndexExpr(index) => Some((
                index.expr,
                expr_constant_string(self.arena, index.index)?,
                node.location.begin,
                expr,
            )),
            _ => None,
        }
    }

    fn fail(&mut self, message: impl Into<String>) {
        self.error
            .get_or_insert_with(|| ScriptedResourceCompileError::Luau(message.into()));
    }

    fn finish(self) -> Result<ScreenResponseFields, ScriptedResourceCompileError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        if self
            .response_bases
            .iter()
            .any(|base| !self.response_uses.contains(base))
        {
            return Err(ScriptedResourceCompileError::Luau(
                "nuxie.responses must call set or save".into(),
            ));
        }
        Ok(self.response_fields)
    }
}

impl AstVisitor for ScreenActionApiValidator<'_> {
    fn visit_stat_local(&mut self, _node: &AstStatNode, local: &AstStatLocal) -> bool {
        for (_, &value) in self
            .arena
            .locals(local.vars)
            .iter()
            .zip(self.arena.exprs(local.values))
        {
            if self.value_is_nuxie(value, self.arena.expr_location(value).begin) {
                self.module_uses.insert(ungroup_expr(self.arena, value));
            }
            if let Some(call) = expr_call(self.arena, value)
                && is_nuxie_require(self.arena, self.names, value)
            {
                self.local_import_functions.insert(call.func);
                self.response_fields
                    .imports
                    .push(self.arena.expr_location(value));
            }
        }
        true
    }

    fn visit_stat_assign(&mut self, _node: &AstStatNode, assignment: &AstStatAssign) -> bool {
        for &binding in self.arena.exprs(assignment.vars) {
            let binding = ungroup_expr(self.arena, binding);
            if matches!(
                self.arena.expr(binding).map(|expr| expr.kind),
                Some(AstExprKind::Local(_))
            ) {
                // Assignment targets write a local; they do not expose its value.
                self.module_uses.insert(binding);
            }
        }
        true
    }

    fn visit_expr_local(
        &mut self,
        id: ExprId,
        node: &AstExprNode,
        _local: &AstExprLocal,
    ) -> bool {
        if self.value_is_nuxie(id, node.location.begin) && !self.module_uses.contains(&id) {
            self.fail(SCREEN_NUXIE_IMPORT_USAGE);
        }
        false
    }

    fn visit_expr_global(
        &mut self,
        id: ExprId,
        _node: &AstExprNode,
        global: &AstExprGlobal,
    ) -> bool {
        match ast_name(self.names, global.name).as_deref() {
            Some("Nuxie") => self.fail(
                "Import Nuxie first with local Nuxie = require(\"nuxie\"). Screens have no global Nuxie.",
            ),
            Some("require") if !self.local_import_functions.contains(&id) => {
                self.fail(SCREEN_NUXIE_IMPORT_USAGE)
            }
            _ => {}
        }
        false
    }

    fn visit_expr_index_name(
        &mut self,
        id: ExprId,
        _node: &AstExprNode,
        _expr: &AstExprIndexName,
    ) -> bool {
        self.visit_member(id)
    }

    fn visit_expr_index_expr(
        &mut self,
        id: ExprId,
        _node: &AstExprNode,
        _expr: &AstExprIndexExpr,
    ) -> bool {
        self.visit_member(id)
    }

    fn visit_expr_call(&mut self, _id: ExprId, _node: &AstExprNode, call: &AstExprCall) -> bool {
        if self.error.is_some() {
            return false;
        }
        let args = self.arena.exprs(call.args);
        if let Some(AstExprKind::Global(function)) = self
            .arena
            .expr(ungroup_expr(self.arena, call.func))
            .map(|expr| expr.kind)
            && self.names.eq_str(function.name, "require")
            && args
                .first()
                .and_then(|&argument| constant_string(self.arena, argument))
                .as_deref()
                != Some("nuxie")
        {
            self.fail(
                "Screens can only require(\"nuxie\"), written as local Nuxie = require(\"nuxie\").",
            );
            return false;
        }
        if let Some((base, verb, _, _)) = self.member_access(call.func)
            && verb == "save"
            && self
                .direct_member(base)
                .is_some_and(|(_, member)| member == "responses")
            && args.len() > 1
        {
            self.fail("Nuxie.responses.save takes only a form name; callbacks are not supported.");
            return false;
        }
        if let Some((base, verb, _, method)) = self.member_access(call.func)
            && matches!(verb.as_str(), "set" | "save")
            && self
                .direct_member(base)
                .is_some_and(|(_, member)| member == "responses")
        {
            self.function_calls.insert(method);
            if verb == "set" {
                // The context comes first and names the Screen; the field follows.
                if args
                    .first()
                    .is_some_and(|&argument| component_scope::names_no_screen(self.arena, argument))
                {
                    self.fail(component_scope::RESPONSE_SET_WITHOUT_CONTEXT);
                    return false;
                }
                match args
                    .get(1)
                    .and_then(|&argument| component_scope::bare_string(self.arena, argument))
                {
                    Some(field) => {
                        self.response_fields.fields.insert(field);
                    }
                    None => {
                        self.response_fields.dynamic = true;
                    }
                }
            }
        }
        if let Some((function, member)) = self.direct_member(call.func)
            && member == "emit"
        {
            self.function_calls.insert(function);
            if let Some(&argument) = args.first()
                && expr_constant_string(self.arena, argument)
                    .is_some_and(|name| name.starts_with('$'))
            {
                self.fail("Nuxie.emit cannot emit a reserved $ event");
                return false;
            }
        }
        true
    }
}

impl ScreenActionApiValidator<'_> {
    fn visit_member(&mut self, expression: ExprId) -> bool {
        if self.error.is_some() {
            return false;
        }
        let Some(node) = self.arena.expr(expression) else {
            return true;
        };
        let base = match node.kind {
            AstExprKind::IndexName(idx_id) => {
                let Some(index) = self.arena.expr_index_name(idx_id) else {
                    return true;
                };
                if index.op == b':' as std::ffi::c_char
                    && (self.value_is_nuxie(index.expr, node.location.begin)
                        || self
                            .direct_member(index.expr)
                            .is_some_and(|(_, member)| member == "responses"))
                {
                    self.fail(SCREEN_NUXIE_FUNCTION_USAGE);
                    return false;
                }
                index.expr
            }
            AstExprKind::IndexExpr(index) => index.expr,
            _ => return true,
        };
        if let Some((response, member)) = self.direct_member(base)
            && member == "responses"
        {
            let (verb, method) = self
                .member_access(expression)
                .map(|(_, verb, _, method)| (verb, method))
                .unwrap_or_default();
            if verb != "set" && verb != "save" {
                self.fail(format!("unknown nuxie.responses member '{verb}'"));
                return false;
            }
            if !self.function_calls.contains(&method) {
                self.fail(SCREEN_NUXIE_FUNCTION_USAGE);
                return false;
            }
            self.response_uses.insert(response);
        }
        if let Some((key, member)) = self.direct_member(expression) {
            match member.as_str() {
                "emit" => {
                    if !self.function_calls.contains(&key) {
                        self.fail(SCREEN_NUXIE_FUNCTION_USAGE);
                        return false;
                    }
                    self.module_uses.insert(ungroup_expr(self.arena, base));
                }
                "responses" => {
                    self.module_uses.insert(ungroup_expr(self.arena, base));
                    self.response_bases.insert(key);
                }
                "trigger" => self.fail("Nuxie.trigger is not available; use Nuxie.emit"),
                "command" => self.fail("Nuxie.command is not available to authored Screen Scripts"),
                member => self.fail(format!("unknown nuxie module member '{member}'")),
            }
        }
        self.error.is_none()
    }
}

fn luau_string_literal(value: &str) -> String {
    let mut literal = String::with_capacity(value.len() + 2);
    literal.push('"');
    for character in value.chars() {
        match character {
            '"' => literal.push_str("\\\""),
            '\\' => literal.push_str("\\\\"),
            '\n' => literal.push_str("\\n"),
            '\r' => literal.push_str("\\r"),
            '\t' => literal.push_str("\\t"),
            character if character.is_ascii_control() || character == '\u{7f}' => {
                literal.push_str(&format!("\\x{:02X}", character as u32));
            }
            character if character.is_control() => {
                literal.push_str(&format!("\\u{{{:X}}}", character as u32));
            }
            character => literal.push(character),
        }
    }
    literal.push('"');
    literal
}

/// Validate raw device Luau bytecode without executing it.
///
/// This shares the compiler's flags-off critical section because the pinned
/// bytecode format depends on Luau feature flags. Callers can safely run
/// compilation and validation concurrently without observing mixed formats.
pub fn validate_compiled_luau_bytecode(
    bytecode: &[u8],
) -> Result<(), ScriptedResourceCompileError> {
    use nux_luau_common::enums::luau_bytecode_tag::{
        LBC_TYPE_VERSION_MAX, LBC_TYPE_VERSION_MIN, LBC_VERSION_MAX, LBC_VERSION_MIN,
    };

    let _flags = DeviceLuauFlagsGuard::enter();
    let version = bytecode
        .first()
        .copied()
        .ok_or_else(|| ScriptedResourceCompileError::Luau("bytecode is empty".to_string()))?;
    let min_version = LBC_VERSION_MIN.0 as u8;
    let max_version = LBC_VERSION_MAX.0 as u8;
    if !(min_version..=max_version).contains(&version) {
        return Err(ScriptedResourceCompileError::Luau(format!(
            "bytecode version {version} is outside supported range {min_version}..={max_version}"
        )));
    }
    if version >= 4 {
        let types_version = bytecode.get(1).copied().ok_or_else(|| {
            ScriptedResourceCompileError::Luau("bytecode type version is missing".to_string())
        })?;
        let min_type_version = LBC_TYPE_VERSION_MIN.0 as u8;
        let max_type_version = LBC_TYPE_VERSION_MAX.0 as u8;
        if !(min_type_version..=max_type_version).contains(&types_version) {
            return Err(ScriptedResourceCompileError::Luau(format!(
                "bytecode type version {types_version} is outside supported range {min_type_version}..={max_type_version}"
            )));
        }
    }
    nux_luau_vm::validate_bytecode(bytecode)
        .map_err(|error| ScriptedResourceCompileError::Luau(error.to_string()))
}

/// Replace parsed author-module calls with the product-owned compatibility table.
fn lower_nuxie_author_api(source: &str) -> Result<String, ScriptedResourceCompileError> {
    let _device_flags = DeviceLuauFlagsGuard::enter();
    let mut names = AstNameTable::new();
    let parsed = Parser::parse(source, &mut names, ParseOptions::default());
    if parsed.errors.iter().next().is_some() || parsed.root.is_none() {
        // nux_luau_compiler::compile_source owns syntax diagnostics, including their source line.
        return Ok(source.to_owned());
    }
    let mut imports = NuxieImportCollector {
        arena: &parsed.arena,
        names: &names,
        locations: Vec::new(),
    };
    ast_stat_block_visit(&parsed.arena, parsed.root, &mut imports);
    lower_nuxie_require_ranges(source, &imports.locations, GENERIC_NUXIE_REQUIRE)
}

struct NuxieImportCollector<'a> {
    arena: &'a AstArena,
    names: &'a AstNameTable,
    locations: Vec<Location>,
}

impl AstVisitor for NuxieImportCollector<'_> {
    fn visit_expr_call(&mut self, id: ExprId, node: &AstExprNode, _call: &AstExprCall) -> bool {
        if is_nuxie_require(self.arena, self.names, id) {
            self.locations.push(node.location);
        }
        true
    }
}

// Luau locations use zero-based lines and byte columns. Screen imports come
// from the very AST walk that admits the local binding and checks its API uses.
fn lower_nuxie_require_ranges(
    source: &str,
    locations: &[Location],
    replacement_source: &str,
) -> Result<String, ScriptedResourceCompileError> {
    let line_starts = std::iter::once(0)
        .chain(
            source
                .bytes()
                .enumerate()
                .filter_map(|(offset, byte)| (byte == b'\n').then_some(offset + 1)),
        )
        .collect::<Vec<_>>();
    let byte_offset = |position: Position| {
        line_starts
            .get(position.line as usize)
            .and_then(|start| start.checked_add(position.column as usize))
    };
    let invalid_location =
        || ScriptedResourceCompileError::Luau("Luau import location is outside the source".into());
    let mut replacements = locations
        .iter()
        .map(|location| {
            let start = byte_offset(location.begin).ok_or_else(invalid_location)?;
            let end = byte_offset(location.end).ok_or_else(invalid_location)?;
            source.get(start..end).ok_or_else(invalid_location)?;
            Ok(start..end)
        })
        .collect::<Result<Vec<_>, ScriptedResourceCompileError>>()?;
    replacements.sort_by_key(|range| range.start);

    let mut lowered = String::with_capacity(source.len());
    let mut copied_through = 0usize;
    for replacement in replacements {
        if replacement.start < copied_through {
            return Err(invalid_location());
        }
        lowered.push_str(&source[copied_through..replacement.start]);
        lowered.push_str(replacement_source);
        lowered.extend(
            source[replacement.clone()]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .map(char::from),
        );
        copied_through = replacement.end;
    }
    lowered.push_str(&source[copied_through..]);
    Ok(lowered)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserShaderArtifacts {
    pub web_gpu_rstb: Vec<u8>,
    pub web_gl2_rstb: Vec<u8>,
    pub spatial_analysis: GpuCanvasSpatialAnalysis,
}

/// The agent-facing WGSL failure: naga's own diagnostic, with the line,
/// column, and offending span, rather than a fixed summary.
fn wgsl_failure(error: &shader::ShaderAssemblyError) -> String {
    format!("WGSL shader assembly failed:\n{}", error.0.trim_end())
}

pub fn assemble_wgsl_shader_rstb(source: &str) -> Result<Vec<u8>, ScriptedResourceCompileError> {
    if source.is_empty() {
        return Err(ScriptedResourceCompileError::Wgsl(
            "empty WGSL source".into(),
        ));
    }
    shader::assemble::assemble_shader_asset(source)
        .map_err(|error| ScriptedResourceCompileError::Wgsl(wgsl_failure(&error)))
}

pub fn assemble_wgsl_browser_shader_artifacts(
    source: &str,
) -> Result<BrowserShaderArtifacts, ScriptedResourceCompileError> {
    if source.is_empty() {
        return Err(ScriptedResourceCompileError::Wgsl(
            "empty WGSL source".into(),
        ));
    }
    let artifacts = shader::assemble::assemble_browser_shader_artifacts(source)
        .map_err(|error| ScriptedResourceCompileError::Wgsl(wgsl_failure(&error)))?;
    Ok(BrowserShaderArtifacts {
        web_gpu_rstb: artifacts.web_gpu_rstb,
        web_gl2_rstb: artifacts.web_gl2_rstb,
        spatial_analysis: analyze_gpu_canvas_spatial(source),
    })
}

/// Compile authored WGSL into the one canonical multi-target RSTB embedded in
/// published artifacts. Unlike the browser edit path, this performs the
/// trusted WGSL-to-MSL and WGSL-to-SPIR-V translations needed by native
/// runtimes.
pub fn assemble_wgsl_publish_shader_artifact(
    source: &str,
) -> Result<Vec<u8>, ScriptedResourceCompileError> {
    if source.is_empty() {
        return Err(ScriptedResourceCompileError::Wgsl(
            "empty WGSL source".into(),
        ));
    }
    shader::assemble::assemble_publish_shader_asset(source)
        .map_err(|error| ScriptedResourceCompileError::Wgsl(error.to_string()))
}

/// Why publish refuses authored WGSL, when it does: what
/// [`assemble_wgsl_publish_shader_artifact`] says of it, in the author's
/// words. A shader the editor's browsers draw can still be one a published
/// platform cannot, so a check that passes a shader asks this first.
pub fn wgsl_publish_refusal(source: &str) -> Option<String> {
    shader::assemble::assemble_publish_shader_asset(source)
        .err()
        .map(|error| error.0.trim_end().to_string())
}

fn validates_as_standalone_raw_wgsl(source: &str) -> bool {
    let Ok(module) = naga::front::wgsl::parse_str(source) else {
        return false;
    };
    if module.entry_points.is_empty() {
        return false;
    }
    let has_vertex = module
        .entry_points
        .iter()
        .any(|ep| ep.stage == naga::ShaderStage::Vertex);
    let has_fragment = module
        .entry_points
        .iter()
        .any(|ep| ep.stage == naga::ShaderStage::Fragment);
    let has_compute = module
        .entry_points
        .iter()
        .any(|ep| ep.stage == naga::ShaderStage::Compute);
    let has_fs_main = module
        .entry_points
        .iter()
        .any(|ep| ep.stage == naga::ShaderStage::Fragment && ep.name == "fs_main");
    if !(has_compute
        || (has_vertex && has_fragment)
        || (has_fragment && !has_fs_main)
        || (has_vertex && !has_fragment))
    {
        return false;
    }
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    validator.validate(&module).is_ok()
}

fn detect_auto_hook_geometry(source: &str, hook: ShaderHookKind) -> ShaderGeometryKind {
    if hook == ShaderHookKind::Paint {
        return ShaderGeometryKind::Quad;
    }
    if hook == ShaderHookKind::Material3d {
        return ShaderGeometryKind::Custom;
    }
    let code = shader::hooks::strip_wgsl_comments(source);
    if shader::hooks::has_vertex_entry(&code) {
        ShaderGeometryKind::Custom
    } else {
        ShaderGeometryKind::Quad
    }
}

/// Detects whether `source` is a Primer declarative shader hook (`Surface`,
/// `LayerEffect`, `Paint`, or `Material3d`) rather than a raw low-level `canvas` WGSL module.
///
/// Any WGSL module that parses and validates standalone with complete entry
/// points (`@vertex` + `@fragment`, or `@compute`) stays on the raw canvas
/// compiler path regardless of comments or helper function names.
pub fn detect_declarative_hook_kind(source: &str) -> Option<ShaderHookKind> {
    let has_passes = shader::hooks::has_pass_directives(source);
    let has_material3d_directive = shader::hooks::has_material3d_hook_directive(source);
    if !has_passes && !has_material3d_directive && validates_as_standalone_raw_wgsl(source) {
        return None;
    }

    let code = shader::hooks::strip_wgsl_comments(source);
    if shader::hooks::has_compute_entry(&code) {
        return None;
    }

    if has_material3d_directive {
        return Some(ShaderHookKind::Material3d);
    }

    if has_passes {
        return if shader::hooks::contains_ident(&code, "nux_layer") {
            Some(ShaderHookKind::LayerEffect)
        } else {
            Some(ShaderHookKind::Surface)
        };
    }

    let has_vertex = shader::hooks::has_vertex_entry(&code);
    let has_fragment = shader::hooks::has_fragment_entry(&code);
    let has_paint_fn = shader::hooks::has_fn_decl(&code, "paint");
    let has_material_fn = shader::hooks::has_fn_decl(&code, "fs_material");

    if !has_vertex && !has_fragment {
        if has_material_fn {
            return Some(ShaderHookKind::Material3d);
        }
        if has_paint_fn {
            return Some(ShaderHookKind::Paint);
        }
        return None;
    }

    if !has_fragment {
        return None;
    }

    if shader::hooks::contains_ident(&code, "nux_layer") {
        return Some(ShaderHookKind::LayerEffect);
    }

    if !has_vertex {
        return Some(ShaderHookKind::Surface);
    }

    // Both `@vertex` and `@fragment` are present, yet standalone validation failed:
    // treat as a custom-vertex hook only if it explicitly relies on undeclared
    // Primer hook prelude symbols.
    let uses_prelude_symbol = shader::hooks::contains_ident(&code, "nux_prev")
        || shader::hooks::contains_ident(&code, "nux")
        || (shader::hooks::contains_ident(&code, "NuxVert")
            && !shader::hooks::has_struct_named(&code, "NuxVert"))
        || (shader::hooks::contains_ident(&code, "NuxFrame")
            && !shader::hooks::has_struct_named(&code, "NuxFrame"))
        || (shader::hooks::has_struct_inputs(&code)
            && !shader::hooks::has_explicit_input_uniform(&code))
        || [
            "NUX_PI",
            "NUX_TAU",
            "nux_rotl",
            "nux_hash",
            "nux_random",
            "nux_random3",
            "nux_grad3",
            "nux_noise3d",
            "nux_noise2d",
            "nux_fbm2d",
            "nux_voronoi2d",
            "nux_srgb_channel_to_linear",
            "nux_srgb_to_linear",
            "nux_linear_channel_to_srgb",
            "nux_linear_to_srgb",
        ]
        .iter()
        .any(|ident| shader::hooks::contains_ident(&code, ident));

    uses_prelude_symbol.then_some(ShaderHookKind::Surface)
}

/// Auto-detects declarative Primer hook WGSL vs raw `canvas` WGSL and compiles
/// to browser WebGPU + WebGL2 RSTB artifacts.
pub fn assemble_auto_wgsl_browser_shader_artifacts(
    source: &str,
) -> Result<BrowserShaderArtifacts, ScriptedResourceCompileError> {
    if let Some(hook) = detect_declarative_hook_kind(source) {
        let geometry = detect_auto_hook_geometry(source, hook);
        let artifacts = assemble_hook_wgsl_browser_artifacts(source, hook, geometry)?;
        return Ok(BrowserShaderArtifacts {
            web_gpu_rstb: artifacts.web_gpu_rstb,
            web_gl2_rstb: artifacts.web_gl2_rstb,
            spatial_analysis: analyze_gpu_canvas_spatial(source),
        });
    }
    assemble_wgsl_browser_shader_artifacts(source)
}

/// Auto-detects declarative Primer hook WGSL vs raw `canvas` WGSL and compiles
/// to canonical WebGPU RSTB bytes for editor sessions.
pub fn assemble_auto_wgsl_shader_rstb(
    source: &str,
) -> Result<Vec<u8>, ScriptedResourceCompileError> {
    if let Some(hook) = detect_declarative_hook_kind(source) {
        let geometry = detect_auto_hook_geometry(source, hook);
        let artifacts = assemble_hook_wgsl_browser_artifacts(source, hook, geometry)?;
        return Ok(artifacts.web_gpu_rstb);
    }
    assemble_wgsl_shader_rstb(source)
}

/// Auto-detects declarative Primer hook WGSL vs raw `canvas` WGSL and compiles
/// to canonical 4-backend publish RSTB bytes (WebGPU, WebGL2, Metal, Vulkan).
pub fn assemble_auto_wgsl_publish_shader_artifact(
    source: &str,
) -> Result<Vec<u8>, ScriptedResourceCompileError> {
    if let Some(hook) = detect_declarative_hook_kind(source) {
        let geometry = detect_auto_hook_geometry(source, hook);
        let artifact = assemble_hook_wgsl_publish_artifact(source, hook, geometry)?;
        return Ok(artifact.rstb);
    }
    assemble_wgsl_publish_shader_artifact(source)
}

/// Publish refusal message for either a declarative hook shader or raw `canvas` shader.
pub fn auto_wgsl_publish_refusal(source: &str) -> Option<String> {
    if let Some(hook) = detect_declarative_hook_kind(source) {
        let geometry = detect_auto_hook_geometry(source, hook);
        return shader::assemble::assemble_hook_publish_artifact(source, hook, geometry)
            .err()
            .map(|error| error.0.trim_end().to_string());
    }
    wgsl_publish_refusal(source)
}

/// Encode `ShaderInterface` into canonical little-endian `NXIF` bytes for RSTB v4 section `129`.
pub fn encode_shader_interface(
    interface: &ShaderInterface,
) -> Result<Vec<u8>, ScriptedResourceCompileError> {
    shader::nxif::encode_shader_interface(interface)
        .map_err(|error| ScriptedResourceCompileError::Wgsl(error.to_string()))
}

/// Extract and decode the canonical `NXIF` (`tag = 129`) `ShaderInterface` from
/// an assembled RSTB v4 container, if present and valid.
pub fn extract_shader_interface_from_rstb(rstb: &[u8]) -> Option<ShaderInterface> {
    let decoded = shader::rstb::decode_rstb_container(rstb)?;
    let section = decoded
        .sections
        .iter()
        .find(|section| section.tag == SECTION_NUX_INTERFACE)?;
    decode_shader_interface(&section.payload)
}

/// Reflect a Primer declarative hook WGSL module (`shader`, `shader-effect`,
/// `shader-paint`) without running native backend code generation.
pub fn reflect_hook_wgsl(
    source: &str,
    hook: ShaderHookKind,
    geometry: ShaderGeometryKind,
) -> Result<ShaderInterface, ScriptedResourceCompileError> {
    if source.is_empty() {
        return Err(ScriptedResourceCompileError::Wgsl(
            "empty WGSL source".into(),
        ));
    }
    shader::assemble::reflect_hook_shader_interface(source, hook, geometry)
        .map_err(|error| ScriptedResourceCompileError::Wgsl(error.to_string()))
}

/// Assemble WebGPU and WebGL2 RSTB v4 artifacts plus `NXIF` reflection for a
/// Primer declarative hook shader.
pub fn assemble_hook_wgsl_browser_artifacts(
    source: &str,
    hook: ShaderHookKind,
    geometry: ShaderGeometryKind,
) -> Result<HookBrowserShaderArtifacts, ScriptedResourceCompileError> {
    if source.is_empty() {
        return Err(ScriptedResourceCompileError::Wgsl(
            "empty WGSL source".into(),
        ));
    }
    shader::assemble::assemble_hook_browser_artifacts(source, hook, geometry)
        .map_err(|error| ScriptedResourceCompileError::Wgsl(error.to_string()))
}

/// Assemble the canonical 10-target publish RSTB v4 artifact (WebGPU, WebGL2,
/// Apple Metal MSL, Vulkan SPIR-V) plus `NXIF` reflection for a Primer hook shader.
pub fn assemble_hook_wgsl_publish_artifact(
    source: &str,
    hook: ShaderHookKind,
    geometry: ShaderGeometryKind,
) -> Result<HookPublishShaderArtifact, ScriptedResourceCompileError> {
    if source.is_empty() {
        return Err(ScriptedResourceCompileError::Wgsl(
            "empty WGSL source".into(),
        ));
    }
    shader::assemble::assemble_hook_publish_artifact(source, hook, geometry)
        .map_err(|error| ScriptedResourceCompileError::Wgsl(error.to_string()))
}

/// Compile one of the editor's own WGSL shaders for Apple Metal alone: its
/// MSL, binding map and reflection, as a published shader's Metal targets
/// are built. Published shaders stay on
/// `assemble_wgsl_publish_shader_artifact`, which writes every target.
pub fn assemble_wgsl_built_in_metal_shader_artifact(
    source: &str,
) -> Result<Vec<u8>, ScriptedResourceCompileError> {
    if source.is_empty() {
        return Err(ScriptedResourceCompileError::Wgsl(
            "empty WGSL source".into(),
        ));
    }
    shader::assemble::assemble_built_in_metal_shader_asset(source)
        .map_err(|error| ScriptedResourceCompileError::Wgsl(error.to_string()))
}

/// Compile one of the editor's own WGSL shaders, which bind straight through
/// ORE, for Vulkan: its SPIR-V and binding map, with sampled textures and
/// samplers allowed beside uniform buffers.
pub fn assemble_wgsl_built_in_vulkan_shader_artifact(
    source: &str,
) -> Result<Vec<u8>, ScriptedResourceCompileError> {
    if source.is_empty() {
        return Err(ScriptedResourceCompileError::Wgsl(
            "empty WGSL source".into(),
        ));
    }
    shader::assemble::assemble_built_in_vulkan_shader_asset(source)
        .map_err(|error| ScriptedResourceCompileError::Wgsl(error.to_string()))
}

/// Validate one bare RSTB payload against the complete canonical container and
/// WebGPU whole-module source / identity-map formats emitted by this compiler.
pub fn validate_wgsl_shader_rstb(rstb: &[u8]) -> Result<(), ScriptedResourceCompileError> {
    shader::validate_compiled_or_publish_rstb(rstb).map_err(ScriptedResourceCompileError::Wgsl)
}

/// Slice a bare canonical RSTB v4 shader payload to the backend variants and
/// metadata sections required by `profile`.
pub fn slice_rstb(
    rstb_bytes: &[u8],
    profile: RstbTargetProfile,
) -> Result<Vec<u8>, ScriptedResourceCompileError> {
    shader::rstb::slice_rstb_container(rstb_bytes, profile)
        .map_err(|error| ScriptedResourceCompileError::Wgsl(error.to_string()))
}

/// Slice an unsigned `[0u8]`-enveloped RSTB v4 shader payload to the backend
/// variants and metadata sections required by `profile`.
pub fn slice_enveloped_rstb(
    enveloped_bytes: &[u8],
    profile: RstbTargetProfile,
) -> Result<Vec<u8>, ScriptedResourceCompileError> {
    shader::rstb::slice_enveloped_rstb_container(enveloped_bytes, profile)
        .map_err(|error| ScriptedResourceCompileError::Wgsl(error.to_string()))
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use sha2::{Digest as _, Sha256};

    use super::*;

    const LOC_009_UBO_WGSL: &str = include_str!("../fixtures/ubo_triangle.wgsl");

    const TRIANGLE_WGSL: &str = r#"
@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(idx) - 1);
    let y = f32(i32(idx & 1u) * 2 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}
"#;

    fn rstb_variants(rstb: &[u8]) -> Vec<(u8, &[u8])> {
        let variant_count = rstb[6] as usize;
        let section_count = rstb[7] as usize;
        let descriptors_start = 8usize;
        let mut sections_end = descriptors_start + variant_count * 9;
        for _ in 0..section_count {
            let section_size =
                u16::from_le_bytes([rstb[sections_end + 1], rstb[sections_end + 2]]) as usize;
            sections_end += 3 + section_size;
        }

        (0..variant_count)
            .map(|index| {
                let descriptor = descriptors_start + index * 9;
                let offset = u32::from_le_bytes(
                    rstb[descriptor + 1..descriptor + 5]
                        .try_into()
                        .expect("variant offset"),
                ) as usize;
                let size = u32::from_le_bytes(
                    rstb[descriptor + 5..descriptor + 9]
                        .try_into()
                        .expect("variant size"),
                ) as usize;
                (
                    rstb[descriptor],
                    &rstb[sections_end + offset..sections_end + offset + size],
                )
            })
            .collect()
    }

    fn rstb_variant_range(rstb: &[u8], target: u8) -> Range<usize> {
        let variant_count = rstb[6] as usize;
        let section_count = rstb[7] as usize;
        let descriptors_start = 8usize;
        let mut blob_data_start = descriptors_start + variant_count * 9;
        for _ in 0..section_count {
            let section_size =
                u16::from_le_bytes([rstb[blob_data_start + 1], rstb[blob_data_start + 2]]) as usize;
            blob_data_start += 3 + section_size;
        }

        for index in 0..variant_count {
            let descriptor = descriptors_start + index * 9;
            if rstb[descriptor] != target {
                continue;
            }
            let offset = u32::from_le_bytes(
                rstb[descriptor + 1..descriptor + 5]
                    .try_into()
                    .expect("variant offset"),
            ) as usize;
            let size = u32::from_le_bytes(
                rstb[descriptor + 5..descriptor + 9]
                    .try_into()
                    .expect("variant size"),
            ) as usize;
            return blob_data_start + offset..blob_data_start + offset + size;
        }
        panic!("missing RSTB target {target}");
    }

    #[test]
    fn luau_output_targets_the_device_bytecode_bounds() {
        let source = include_str!("../fixtures/scripted-vector.luau");
        let bytecode = compile_luau_bytecode(source).expect("valid Luau compiles");
        let (min, max) = LUAU_BYTECODE_VERSION_BOUNDS;
        let version = *bytecode.first().expect("non-empty Luau bytecode");

        assert!(
            (min..=max).contains(&version),
            "compiled Luau bytecode version {version} is outside nux_luau_vm::bytecode range {min}..={max}",
        );

        // The fork advances the flags-off bytecode target to v7
        // (nux-runtime 8029c994, luau-fork rung2); device VMs accept
        // the range exported by `nux_luau_vm::bytecode`.
        assert_eq!(version, 7);
        assert_eq!(
            format!("{:x}", Sha256::digest(&bytecode)),
            "50d69e465eb4413f342a38b1c6c3dbb71531559c98d0a0514a0d2b782ed477bd",
        );
    }

    #[test]
    fn emitted_bytecode_version_gate_enforces_device_vm_bounds() {
        let (min, max) = LUAU_BYTECODE_VERSION_BOUNDS;
        assert!(validate_emitted_luau_bytecode_version(&[]).is_err());
        assert!(validate_emitted_luau_bytecode_version(&[0]).is_err());
        assert!(validate_emitted_luau_bytecode_version(&[min - 1]).is_err());
        assert_eq!(validate_emitted_luau_bytecode_version(&[min]), Ok(min));
        assert_eq!(validate_emitted_luau_bytecode_version(&[max]), Ok(max));
        if max < u8::MAX {
            assert!(validate_emitted_luau_bytecode_version(&[max + 1]).is_err());
        }
        assert!(validate_luau_bytecode_version_against_range(&[12], 3, 11).is_err());
        assert_eq!(
            validate_luau_bytecode_version_against_range(&[7], 3, 11),
            Ok(7)
        );
    }

    #[test]
    fn luau_compilation_and_structural_validation_share_one_flag_state() {
        let source = "return function() return 42 end";
        nux_luau_common::set_all_flags(true);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..4 {
                        let bytecode = compile_luau_bytecode(source).expect("Luau compiles");
                        validate_compiled_luau_bytecode(&bytecode)
                            .expect("compiled bytecode validates deterministically");
                    }
                });
            }
            scope.spawn(|| {
                for _ in 0..1_000 {
                    assert!(
                        nux_luau_common::FFlag::LuauCallFeedback.get(),
                        "device compilation must not lower parallel runtime flags",
                    );
                    std::thread::yield_now();
                }
            });
        });
    }

    #[test]
    fn luau_compile_errors_preserve_the_compiler_diagnostic() {
        assert!(
            compile_luau_bytecode("return function(")
                .expect_err("invalid Luau fails")
                .to_string()
                .starts_with(":1: Expected identifier"),
        );
    }

    #[test]
    fn authored_nuxie_helpers_lower_to_the_generic_command_transport() {
        let source = r#"local Nuxie = require("nuxie")
return function(context)
    return { performAction = function(self, invocation)
        Nuxie.trigger("continue_tapped", { count = 2 })
        Nuxie.responses.set(context, "goal", "lose_weight")
        Nuxie.command("custom.analytics", { cohort = "a" })
    end }
end"#;

        let lowered = lower_nuxie_author_api(source).expect("valid author source");

        assert_eq!(lowered.matches(GENERIC_NUXIE_REQUIRE).count(), 1);
        assert!(lowered.contains("module.command(name, properties)"));
        assert!(lowered.contains(r#"return module.set(screen, answer, value)"#));
        assert!(lowered.contains("command = module.command"));
        assert!(lowered.contains(r#"Nuxie.command("custom.analytics""#));
        assert_eq!(lowered.lines().count(), source.lines().count());
        compile_luau_bytecode(source).expect("lowered author helpers compile");
    }

    #[test]
    fn screen_action_protocol_exposes_only_emit_and_response_mutation() {
        let source = r#"local Nuxie = require("nuxie")
return function(context)
    return { actions = {
        submit = function(invocation)
            Nuxie.responses.set(context, "signup.plan", invocation.value)
            Nuxie.responses.set(context, "signup.coupon", nil)
            Nuxie.responses.save("signup")
            Nuxie.emit("submit", { source = invocation.componentId })
        end,
    } }
end"#;

        let lowered = lower_screen_action_author_api(source, "submit")
            .expect("replacement screen action lowers");

        assert!(lowered.contains(r#"return module.set(screen, answer, value)"#));
        assert!(!lowered.contains("$response_unset"));
        assert!(lowered.contains("return { responses = responses, emit = emit }"));
        assert!(lowered.contains(r#"__nuxie_instance.actions["submit"]"#));
        assert!(lowered.contains("screen_script_action_missing:submit"));
        assert!(!lowered.contains("command = module.command"));
        assert!(!lowered.contains("trigger ="));
        compile_screen_action_bytecode(source, "submit")
            .expect("replacement screen action compiles");
    }

    #[test]
    fn screen_action_protocol_validates_form_save_members() {
        for source in [
            r#"local SDK = require("nuxie"); SDK.responses.save("feedback")"#,
            r#"local SDK = require("nuxie"); SDK["responses"]["save"]("feedback")"#,
            r#"local SDK = require("nuxie"); local API = SDK; API.responses.save("feedback")"#,
        ] {
            validate_screen_action_author_api(source).expect("form saves are supported");
        }
        for source in [
            r#"local SDK = require("nuxie"); SDK.responses.commit("feedback")"#,
            r#"local SDK = require("nuxie"); SDK["responses"]["commit"]("feedback")"#,
        ] {
            let error = validate_screen_action_author_api(source)
                .expect_err("unknown form-save members must stay closed")
                .to_string();
            assert!(error.contains("unknown nuxie.responses member 'commit'"), "{error}");
        }
    }

    #[test]
    fn screen_action_responses_reject_unknown_members_and_table_values() {
        for (body, diagnostic) in [
            (
                r#"Nuxie.responses.commit("feedback")"#,
                "unknown nuxie.responses member 'commit'",
            ),
            (
                r#"local r = Nuxie.responses; r.commit("feedback")"#,
                "nuxie.responses must call set or save",
            ),
            (
                r#"Nuxie.responses("feedback")"#,
                "nuxie.responses must call set or save",
            ),
            (
                r#"local function consume(value) end; consume(Nuxie.responses)"#,
                "nuxie.responses must call set or save",
            ),
            (
                r#"return Nuxie.responses"#,
                "nuxie.responses must call set or save",
            ),
        ] {
            let source = format!(
                r#"local Nuxie = require("nuxie")
return function(context)
    return {{ actions = {{ submit = function(invocation) {body} end }} }}
end"#
            );
            let error = compile_screen_action_bytecode(&source, "submit")
                .expect_err("responses table must not escape its supported call surface")
                .to_string();
            assert!(error.contains(diagnostic), "{body}: {error}");
        }
    }

    fn assert_screen_refusal(source: &str, sentence: &str) {
        let error = validate_screen_action_author_api(source)
            .expect_err("invalid screen module must be refused");
        match error {
            ScriptedResourceCompileError::Luau(message) => {
                assert_eq!(message, sentence, "{source}")
            }
            other => panic!("wrong refusal for {source}: {other}"),
        }
    }

    fn assert_screen_function_refusal(body: &str) {
        let source = format!(
            r#"local Nuxie = require("nuxie")
return function(context)
    return {{ actions = {{ submit = function(invocation) {body} end }} }}
end"#
        );
        let sentence =
            "Call Nuxie functions directly, using dots, like Nuxie.responses.save(\"form\").";
        assert_screen_refusal(&source, sentence);
        let error = compile_screen_action_bytecode(&source, "submit")
            .expect_err("unsupported Nuxie function use must not produce device bytecode");
        assert!(error.to_string().contains(sentence), "{body}: {error}");
    }

    #[test]
    fn screen_action_refuses_colon_emit() {
        assert_screen_function_refusal(r#"Nuxie:emit("next")"#);
    }

    #[test]
    fn screen_action_refuses_colon_response_set() {
        assert_screen_function_refusal(r#"Nuxie.responses:set("form.field", invocation.value)"#);
    }

    #[test]
    fn screen_action_refuses_colon_response_save() {
        assert_screen_function_refusal(r#"Nuxie.responses:save("form")"#);
    }

    #[test]
    fn screen_action_refuses_response_save_function_values() {
        for body in [
            r#"local save = Nuxie.responses.save; save("f", function() end)"#,
            r#"local save = Nuxie.responses["save"]; save("f")"#,
            "return Nuxie.responses.save",
            "helper(Nuxie.responses.save)",
        ] {
            assert_screen_function_refusal(body);
        }
    }

    #[test]
    fn screen_action_refuses_emit_function_values() {
        for body in [
            r#"local emit = Nuxie.emit; emit("$x")"#,
            r#"local emit = Nuxie["emit"]; emit("$x")"#,
            "return { emit = Nuxie.emit }",
            "helper(Nuxie.emit)",
        ] {
            assert_screen_function_refusal(body);
        }
    }

    #[test]
    fn screen_action_refuses_response_set_function_values() {
        assert_screen_function_refusal(
            r#"local set = Nuxie.responses.set; set(context, "form.field", "x")"#,
        );
    }

    #[test]
    fn screen_action_direct_function_calls_accept_groups_and_bracket_access() {
        let source = r#"local SDK = require("nuxie")
return function(context)
    return { actions = { submit = function(invocation)
        (SDK["responses"]["set"])(context, "form.field", invocation.value);
        (SDK.responses.save)("form");
        (SDK["emit"])("next");
        context:viewModel()
    end } }
end"#;
        let analysis = analyze_screen_action_contract(source).expect("direct calls are supported");
        assert_eq!(analysis.response_captures, vec!["form.field".to_owned()]);
        assert!(!analysis.has_dynamic_response_fields);
        compile_screen_action_bytecode(source, "submit")
            .expect("supported calls lower to bytecode");
    }

    #[test]
    fn screen_action_syntax_errors_keep_the_authored_line() {
        let source =
            "local Nuxie = require(\"nuxie\")\nreturn function(context)\n    local value = )\nend";
        for result in [
            analyze_screen_action_source(source).map(|_| ()),
            validate_screen_action_author_api(source),
            compile_screen_action_bytecode(source, "submit").map(|_| ()),
        ] {
            let error = result
                .expect_err("invalid screen syntax must fail")
                .to_string();
            assert!(
                error.contains(":3:"),
                "syntax diagnostic lost its line: {error}"
            );
            assert!(
                error.contains("Expected"),
                "syntax diagnostic lost its reason: {error}"
            );
        }
    }

    #[test]
    fn screen_action_imports_lower_from_ast_after_keywords_and_backticks() {
        // The lowerer handles every parsed call position. Screen validation below
        // separately restricts imports to a direct local value.
        for source in [
            r#"local function load() return require("nuxie") end"#,
            r#"local SDK = if ok then require("nuxie") else nil"#,
            r#"local SDK = if ok then nil else require("nuxie")"#,
            r#"local SDK = ok and require("nuxie")"#,
            r#"local SDK = ok or require("nuxie")"#,
            r#"local absent = not require("nuxie")"#,
            r#"for key in require("nuxie") do break end"#,
            r#"do require("nuxie") end"#,
            r#"local note = `don't`; local SDK = require("nuxie")"#,
            r#"local note = `require("nuxie")`; local SDK = require("nuxie")"#,
        ] {
            let lowered = lower_nuxie_author_api(source).expect("valid author source");
            assert_eq!(
                lowered.matches(GENERIC_NUXIE_REQUIRE).count(),
                1,
                "{source}"
            );
        }
    }

    #[test]
    fn screen_action_accepts_ast_import_spellings_and_retains_capture_gate() {
        for import in [
            r#"require("nuxie")"#,
            "require ( 'nuxie' )",
            "require(\n\"nuxie\"\n)",
            r#"require "nuxie""#,
            r#"require("\110uxie")"#,
            r#"require [[nuxie]]"#,
            r#"require(("nuxie"))"#,
            r#"require(--[[comment]]"nuxie")"#,
        ] {
            let source = format!(
                "local note = `don't ☃`; do local SDK = {import}\nSDK.responses.set(context, \"feedback.answer\", note) end\nreturn function(context) return {{ actions = {{ submit = function(invocation) end }} }} end"
            );
            let analysis =
                analyze_screen_action_contract(&source).expect("direct local import is checked");
            assert_eq!(
                analysis.response_captures,
                vec!["feedback.answer".to_string()]
            );
            let bytecode =
                compile_screen_action_bytecode(&source, "submit").expect("AST import lowers");
            assert!(
                bytecode
                    .windows(b"field must name a form and field".len())
                    .any(|part| part == b"field must name a form and field"),
                "replacement missing: {import}"
            );
        }
    }

    #[test]
    fn screen_action_direct_local_import_keeps_multi_local_capture_checks() {
        let source = r#"local SDK, number = require("nuxie"), 1
return function(context) return { actions = { submit = function(invocation)
    SDK.responses.set(context, "feedback.answer", number)
end } } end"#;
        let analysis = analyze_screen_action_contract(source).expect("the import binds directly to SDK");
        assert_eq!(analysis.response_captures, vec!["feedback.answer".to_string()]);
        compile_screen_action_bytecode(source, "submit").expect("direct binding lowers");
    }

    #[test]
    fn screen_action_refuses_imports_outside_a_direct_local_value() {
        let sentence = "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.";
        for source in [
            r#"require("nuxie").responses.unset("feedback.answer")"#,
            r#"require("nuxie").responses.set(context, "nosuch.field", "x")"#,
            r#"require("nuxie").emit("$journey_completed")"#,
            r#"local SDK = require("nuxie") :: any"#,
            r#"local SDK = require("nuxie") or {}"#,
            r#"local M = { sdk = require("nuxie") }"#,
            r#"local SDK = (require)("nuxie")"#,
            r#"local SDK = require("nuxie", 1)"#,
            r#"local r = require; local SDK = r("nuxie")"#,
            r#"return require("nuxie")"#,
            r#"local SDK = if ok then require("nuxie") else nil"#,
            r#"local SDK = ok and require("nuxie")"#,
            r#"local other = 1, require("nuxie")"#,
        ] {
            assert_screen_refusal(source, sentence);
        }
    }

    #[test]
    fn screen_action_refuses_the_undefined_global_nuxie() {
        for source in [
            r#"Nuxie.emit("next")"#,
            r#"Nuxie.responses.set(context, "feedback.answer", "x")"#,
            "local SDK = Nuxie",
        ] {
            assert_screen_refusal(
                source,
                "Import Nuxie first with local Nuxie = require(\"nuxie\"). Screens have no global Nuxie.",
            );
        }
    }

    #[test]
    fn screen_action_ast_lowering_leaves_shadowed_require_alone() {
        let source = r#"local require = function(name) return name end
local SDK = require("nuxie")"#;
        assert_eq!(lower_nuxie_author_api(source).unwrap(), source);
    }

    #[test]
    fn screen_action_ast_lowering_leaves_backtick_text_alone() {
        let source = r#"local note = `don't replace require("nuxie")`
local SDK = require("nuxie")"#;
        let lowered = lower_nuxie_author_api(source).unwrap();
        assert!(lowered.starts_with(r#"local note = `don't replace require("nuxie")`"#));
        assert_eq!(lowered.matches(GENERIC_NUXIE_REQUIRE).count(), 1);
    }

    #[test]
    fn screen_action_refuses_other_and_dynamic_required_modules() {
        for source in [
            r#"local SDK = require("other")"#,
            r#"local SDK = require(name)"#,
            r#"local SDK = require("nux" .. "ie")"#,
        ] {
            assert_screen_refusal(
                source,
                "Screens can only require(\"nuxie\"), written as local Nuxie = require(\"nuxie\").",
            );
        }
    }

    #[test]
    fn screen_action_refuses_module_escape_cast() {
        assert_screen_refusal(
            "local Nuxie = require(\"nuxie\"); local API = Nuxie :: any",
            "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.",
        );
    }

    #[test]
    fn screen_action_refuses_module_escape_or() {
        assert_screen_refusal(
            "local Nuxie = require(\"nuxie\"); local API = Nuxie or {}",
            "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.",
        );
    }

    #[test]
    fn screen_action_refuses_module_escape_table() {
        assert_screen_refusal(
            "local Nuxie = require(\"nuxie\"); local options = { sdk = Nuxie }",
            "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.",
        );
    }

    #[test]
    fn screen_action_refuses_module_escape_argument() {
        assert_screen_refusal(
            "local Nuxie = require(\"nuxie\"); helper(Nuxie)",
            "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.",
        );
    }

    #[test]
    fn screen_action_refuses_module_escape_return() {
        assert_screen_refusal(
            "local Nuxie = require(\"nuxie\"); return Nuxie",
            "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.",
        );
    }

    #[test]
    fn screen_action_refuses_module_escape_assigned_alias() {
        assert_screen_refusal(
            "local Nuxie = require(\"nuxie\"); local API; API = Nuxie; API.trigger(\"submit\")",
            "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.",
        );
    }

    #[test]
    fn screen_action_refuses_module_escape_self_cast() {
        assert_screen_refusal(
            "local Nuxie = require(\"nuxie\"); Nuxie = Nuxie :: any",
            "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.",
        );
    }

    #[test]
    fn screen_action_refuses_module_escape_self_or() {
        assert_screen_refusal(
            "local Nuxie = require(\"nuxie\"); Nuxie = Nuxie or {}",
            "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.",
        );
    }

    #[test]
    fn screen_action_refuses_module_escape_self_argument() {
        assert_screen_refusal(
            "local Nuxie = require(\"nuxie\"); Nuxie = helper(Nuxie)",
            "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.",
        );
    }

    #[test]
    fn screen_action_accepts_direct_local_alias_and_keeps_capture_gate() {
        let source = r#"local Nuxie = require("nuxie")
local SDK = Nuxie
return function(context) return { actions = { submit = function(invocation)
    SDK.responses.set(context, "feedback.answer", "yes")
end } } end"#;
        assert_eq!(
            analyze_screen_action_contract(source)
                .unwrap()
                .response_captures,
            vec!["feedback.answer".to_owned()]
        );
        compile_screen_action_bytecode(source, "submit").expect("direct local alias compiles");
    }

    #[test]
    fn screen_action_refuses_response_save_callbacks() {
        for call in [
            r#"Nuxie.responses.save("feedback", function() end)"#,
            r#"Nuxie.responses["save"]("feedback", callback)"#,
            r#"(Nuxie.responses.save)("feedback", function() end)"#,
            r#"(Nuxie.responses["save"])("feedback", callback)"#,
        ] {
            assert_screen_refusal(
                &format!("local Nuxie = require(\"nuxie\"); {call}"),
                "Nuxie.responses.save takes only a form name; callbacks are not supported.",
            );
        }
    }

    #[test]
    fn screen_action_protocol_rejects_removed_and_reserved_verbs() {
        for (source, expected) in [
            (
                r#"local Nuxie = require("nuxie"); Nuxie.trigger("submit")"#,
                "Nuxie.trigger is not available",
            ),
            (
                r#"local Nuxie = require("nuxie"); Nuxie.command("navigate")"#,
                "Nuxie.command is not available",
            ),
            (
                r#"local Nuxie = require("nuxie"); Nuxie.navigate("thanks")"#,
                "unknown nuxie module member 'navigate'",
            ),
            (
                r#"local Nuxie = require("nuxie"); Nuxie.emit("$response_set")"#,
                "reserved $ event",
            ),
            (
                r#"local Nuxie = require("nuxie"); (Nuxie["emit"])("$response_set")"#,
                "reserved $ event",
            ),
        ] {
            let error = validate_screen_action_author_api(source)
                .expect_err("removed protocol surface must fail validation")
                .to_string();
            assert!(error.contains(expected), "unexpected diagnostic: {error}");
        }
    }

    #[test]
    fn screen_action_protocol_validates_aliased_nuxie_bindings() {
        for (source, sentence) in [
            (
                r#"local SDK = require("nuxie"); SDK.trigger("submit")"#,
                "Nuxie.trigger is not available; use Nuxie.emit",
            ),
            (
                r#"local Host = require("nuxie"); Host.command("navigate")"#,
                "Nuxie.command is not available to authored Screen Scripts",
            ),
            (
                r#"local API = require("nuxie"); API.navigate("thanks")"#,
                "unknown nuxie module member 'navigate'",
            ),
            (
                r#"local Events = require("nuxie"); Events.emit("$response_set")"#,
                "Nuxie.emit cannot emit a reserved $ event",
            ),
        ] {
            assert_screen_refusal(source, sentence);
        }
    }

    #[test]
    fn screen_action_refuses_nuxie_import_assigned_after_declaration() {
        let source = r#"local SDK
SDK = require("nuxie")
SDK.trigger("submit")"#;

        assert_screen_refusal(
            source,
            "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.",
        );
    }

    #[test]
    fn screen_action_protocol_validates_captured_nuxie_bindings() {
        let source = r#"local Nuxie = require("nuxie")
return function()
    return { actions = { submit = function() Nuxie.trigger("submit") end } }
end"#;

        compile_screen_action_bytecode(source, "submit")
            .expect_err("captured Nuxie bindings must retain protocol validation");
    }

    #[test]
    fn screen_action_alias_validation_follows_reassignment() {
        let source = r#"local SDK = require("nuxie")
SDK.emit("before_reassignment")
SDK = context.SDK
SDK.navigate()"#;

        validate_screen_action_author_api(source)
            .expect("a reassigned local is no longer the imported binding");
    }

    #[test]
    fn screen_action_alias_validation_checks_copies_and_refuses_grouped_imports() {
        assert_screen_refusal(
            r#"local SDK = (require("nuxie")); SDK.trigger("submit")"#,
            "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.",
        );
        assert_screen_refusal(
            r#"local SDK = require("nuxie"); local API = SDK; API.trigger("submit")"#,
            "Nuxie.trigger is not available; use Nuxie.emit",
        );
    }

    #[test]
    fn screen_action_protocol_validates_bracket_indexed_members() {
        assert_screen_refusal(
            r#"local SDK = require("nuxie"); SDK["trigger"]("submit")"#,
            "Nuxie.trigger is not available; use Nuxie.emit",
        );
        assert_screen_refusal(
            r#"local SDK = require("nuxie"); SDK["emit"]("$response_set")"#,
            "Nuxie.emit cannot emit a reserved $ event",
        );
    }

    #[test]
    fn screen_action_alias_validation_preserves_conditional_nuxie_paths() {
        let source = r#"local SDK = require("nuxie")
if flag then SDK = context.SDK end
SDK.navigate()"#;

        assert_screen_refusal(source, "unknown nuxie module member 'navigate'");
    }

    #[test]
    fn screen_action_alias_validation_preserves_conditional_expression_nuxie_paths() {
        let source = r#"local SDK = if flag then context.SDK else require("nuxie")
SDK.trigger("submit")"#;

        assert_screen_refusal(
            source,
            "Import Nuxie only as local Nuxie = require(\"nuxie\"), then call Nuxie.emit or Nuxie.responses through that name.",
        );
    }

    #[test]
    fn screen_action_alias_validation_preserves_closure_nuxie_paths() {
        let source = r#"local SDK = require("nuxie")
local change = function() SDK = context.SDK end
SDK.navigate()"#;

        assert_screen_refusal(source, "unknown nuxie module member 'navigate'");
    }

    #[test]
    fn screen_action_alias_validation_applies_same_function_reassignment() {
        let source = r#"local SDK = require("nuxie")
return function(context)
    SDK = context.SDK
    SDK.navigate()
end"#;

        validate_screen_action_author_api(source)
            .expect("a same-function reassignment replaces the imported binding");
    }

    #[test]
    fn screen_action_alias_validation_ignores_qualified_properties() {
        let source = r#"local SDK = require("nuxie")
return function(context)
    return { actions = { submit = function() context.SDK.navigate() end } }
end"#;

        compile_screen_action_bytecode(source, "submit")
            .expect("an unrelated qualified SDK property is not the imported binding");
    }

    #[test]
    fn screen_action_alias_validation_respects_shadowed_locals() {
        let source = r#"local SDK = require("nuxie")
return function(context)
    return { actions = { submit = function()
        SDK.emit("before_shadow")
        do
            local SDK = context.SDK
            SDK.navigate()
        end
        SDK.emit("after_shadow")
    end } }
end"#;

        compile_screen_action_bytecode(source, "submit")
            .expect("a nested local with the same name is not the imported binding");
    }

    #[test]
    fn screen_action_validation_reports_unterminated_multibyte_strings() {
        let error = compile_screen_action_bytecode(
            "local SDK = require(\"nuxie\"); SDK.emit(\"☃",
            "submit",
        )
        .expect_err("unterminated source must fail without panicking")
        .to_string();

        assert!(!error.is_empty(), "the parser should return a diagnostic");
    }

    #[test]
    fn screen_action_validation_does_not_slice_inside_invalid_unicode_tokens() {
        let error = compile_screen_action_bytecode("local ☃ = 10", "submit")
            .expect_err("Luau rejects non-ASCII identifiers")
            .to_string();

        assert!(
            error.contains("Unicode character"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn screen_action_action_id_is_escaped_in_lookup_and_diagnostic() {
        let source = r#"local SDK = require("nuxie")
return function() return { actions = {} } end"#;
        let action_id = "missing\"\\\n\0\u{85}end --";
        let lowered =
            lower_screen_action_author_api(source, action_id).expect("escaped action id lowers");

        assert!(lowered.contains(&luau_string_literal(action_id)));
        assert!(lowered.contains(&luau_string_literal(&format!(
            "screen_script_action_missing:{action_id}"
        ))));
        compile_luau_bytecode(&lowered).expect("escaped diagnostic remains valid Luau");
    }

    #[test]
    fn nuxie_lowering_preserves_comments_and_accepts_supported_require_spelling() {
        let source = r#"-- require("nuxie")
--[=[ require("nuxie") ]=]
local quoted = 'require("nuxie")'
local long = [[require("nuxie")]]
local long_with_equals = [=[require("nuxie")]=]
local first = require ( 'nuxie' )
local second = require(
    "nuxie"
)
object.require("nuxie")"#;

        let lowered = lower_nuxie_author_api(source).expect("valid author source");

        assert_eq!(lowered.matches(GENERIC_NUXIE_REQUIRE).count(), 2);
        assert!(lowered.contains(r#"-- require("nuxie")"#));
        assert!(lowered.contains(r#"--[=[ require("nuxie") ]=]"#));
        assert!(lowered.contains(r#"'require("nuxie")'"#));
        assert!(lowered.contains(r#"[[require("nuxie")]]"#));
        assert!(lowered.contains(r#"[=[require("nuxie")]=]"#));
        assert!(lowered.contains(r#"object.require("nuxie")"#));
        assert_eq!(lowered.lines().count(), source.lines().count());
    }

    #[test]
    fn authored_helper_wire_shape_matches_the_shipping_product_contract() {
        let lowered = lower_nuxie_author_api(r#"local Host = require("nuxie")"#).unwrap();

        assert!(lowered.contains("module.command(name, properties)"));
        assert!(lowered.contains("properties = {}"));
        assert!(lowered.contains("properties = { value = payload }"));
        assert!(lowered.contains("field must name a form and field"));
        assert!(
            lowered
                .contains(r#"return module.set(screen, answer, value)"#,)
        );
        assert!(lowered.contains("command = module.command"));
        assert!(!lowered.contains("nuxie.trigger"));
        assert!(!lowered.contains(r#"module.command("nuxie.response.set""#));
    }

    #[test]
    fn authored_nuxie_generic_command_bytecode_matches_the_publish_golden() {
        let bytecode = compile_luau_bytecode(include_str!(
            "../fixtures/nuxie-generic-command-lowering.luau"
        ))
        .expect("the migration fixture compiles");

        assert_eq!(
            format!("{:x}", Sha256::digest(bytecode)),
            "c96367e97c18c939523d7549a1cd8dcba2349f0acbc7319b742e027bdf4c588c",
        );
    }

    #[test]
    fn shader_output_is_bare_rstb_and_invalid_wgsl_fails_closed() {
        let rstb = assemble_wgsl_shader_rstb(TRIANGLE_WGSL).expect("valid WGSL assembles");
        assert_eq!(&rstb[..4], &[0x42, 0x54, 0x53, 0x52]);
        let error = assemble_wgsl_shader_rstb("this is not wgsl")
            .expect_err("invalid WGSL fails")
            .to_string();
        assert!(error.starts_with("WGSL shader assembly failed:\n"), "{error}");
        assert!(error.contains("wgsl:1:1"), "names the location: {error}");
    }

    #[test]
    fn browser_wgsl_errors_carry_naga_line_column_and_span() {
        let source = "@fragment\nfn fs_main() -> @location(0) vec4<f32> {\n    let x = 1.0\n    return vec4<f32>(x);\n}\n";
        let error = assemble_wgsl_browser_shader_artifacts(source)
            .err()
            .expect("the missing semicolon fails")
            .to_string();
        assert!(error.contains("expected `;`"), "{error}");
        assert!(error.contains("wgsl:4:5"), "points at the next token: {error}");
        assert!(error.contains("return vec4<f32>(x);"), "quotes the line: {error}");

        let invalid = "@fragment\nfn fs_main() -> @location(0) vec4<f32> {\n    return vec3<f32>(1.0);\n}\n";
        let error = assemble_wgsl_browser_shader_artifacts(invalid)
            .err()
            .expect("the wrong return type fails validation")
            .to_string();
        assert!(error.starts_with("WGSL shader assembly failed:\n"), "{error}");
        assert!(error.contains("wgsl:"), "validation errors also carry a location: {error}");
    }

    #[test]
    fn loc_009_ubo_emits_only_webgpu_source_and_identity_binding_map() {
        let rstb = assemble_wgsl_shader_rstb(LOC_009_UBO_WGSL)
            .expect("the minimized UBO shader assembles");
        let variants = rstb_variants(&rstb);

        assert_eq!(
            variants
                .iter()
                .map(|(target, _)| *target)
                .collect::<Vec<_>>(),
            vec![0, 16],
            "WebGPU selects whole-module WGSL target 0 and its mandatory identity map target 16",
        );
    }

    #[test]
    fn browser_shader_compilation_emits_exact_backend_artifacts() {
        let artifacts = assemble_wgsl_browser_shader_artifacts(LOC_009_UBO_WGSL)
            .expect("the minimized UBO shader assembles for both browser backends");

        assert_eq!(
            rstb_variants(&artifacts.web_gpu_rstb)
                .iter()
                .map(|(target, _)| *target)
                .collect::<Vec<_>>(),
            vec![0, 16],
        );
        assert_eq!(
            rstb_variants(&artifacts.web_gl2_rstb)
                .iter()
                .map(|(target, _)| *target)
                .collect::<Vec<_>>(),
            vec![1, 11, 14, 15],
        );
        assert!(artifacts.web_gpu_rstb.len() < artifacts.web_gl2_rstb.len());
    }

    #[test]
    fn publish_shader_compilation_adds_exact_native_targets_and_reflection() {
        let rstb = assemble_wgsl_publish_shader_artifact(LOC_009_UBO_WGSL)
            .expect("the minimized UBO shader assembles for publish");
        let decoded = shader::rstb::decode_rstb_container(&rstb).expect("publish RSTB decodes");

        assert_eq!(
            decoded
                .variants
                .iter()
                .map(|variant| variant.target)
                .collect::<Vec<_>>(),
            vec![0, 16, 1, 11, 14, 15, 2, 10, 5, 13],
        );
        assert_eq!(
            decoded
                .sections
                .iter()
                .map(|section| section.tag)
                .collect::<Vec<_>>(),
            vec![2, 128],
        );
        validate_wgsl_shader_rstb(&rstb).expect("canonical publish artifact validates");
    }

    #[test]
    fn browser_shader_protocol_is_additive_and_returns_both_artifacts() {
        let response = compile_scripted_resource_json(
            &serde_json::json!({
                "type": "compileBrowserShaderArtifacts",
                "source": LOC_009_UBO_WGSL,
            })
            .to_string(),
        )
        .expect("the additive browser-shader request compiles");
        let response: serde_json::Value =
            serde_json::from_str(&response).expect("response is valid JSON");
        let expected =
            assemble_wgsl_browser_shader_artifacts(LOC_009_UBO_WGSL).expect("fixture assembles");

        assert_eq!(response["type"], "compileBrowserShaderArtifacts");
        assert_eq!(response["ok"], true);
        assert_eq!(
            response["webGpuRstbBase64"],
            STANDARD.encode(expected.web_gpu_rstb),
        );
        assert_eq!(
            response["webGl2RstbBase64"],
            STANDARD.encode(expected.web_gl2_rstb),
        );
    }

    #[test]
    fn publish_shader_protocol_is_additive_and_returns_the_universal_artifact() {
        let response = compile_scripted_resource_json(
            &serde_json::json!({
                "type": "compilePublishShaderArtifact",
                "source": LOC_009_UBO_WGSL,
            })
            .to_string(),
        )
        .expect("the additive publish-shader request compiles");
        let response: serde_json::Value =
            serde_json::from_str(&response).expect("response is valid JSON");
        let expected =
            assemble_wgsl_publish_shader_artifact(LOC_009_UBO_WGSL).expect("fixture assembles");

        assert_eq!(response["type"], "compilePublishShaderArtifact");
        assert_eq!(response["ok"], true);
        assert_eq!(response["rstbBase64"], STANDARD.encode(expected));
    }

    #[test]
    fn converter_input_analysis_uses_the_explicit_protocol() {
        let source = "type Settings = { scale: Input<number> }\nreturn function(): Converter<Settings, DataValueNumber, DataValueNumber> return { scale = 2 } end";
        let response = compile_scripted_resource_json(&serde_json::json!({
            "type": "analyzeScriptInputs", "protocol": "converter", "source": source,
        }).to_string()).expect("converter analysis responds");
        let response: serde_json::Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["ok"], true);
        assert_eq!(response["definitions"], serde_json::json!([
            { "key": "scale", "type": "number", "defaultValue": 2.0 }
        ]));
        assert!(compile_luau_bytecode(source).is_ok());
        assert!(compile_scripted_resource_json(&serde_json::json!({
            "type": "analyzeScriptInputs", "protocol": "unknown", "source": source,
        }).to_string()).is_err());
    }

    #[test]
    fn script_input_analysis_is_available_through_the_closed_protocol() {
        let response = compile_scripted_resource_json(
            &serde_json::json!({
                "type": "analyzeScriptInputs",
                "source": "type Inputs = { amount: Input<number> }\nreturn function(): Node<Inputs> return { amount = 0.5 } end",
            })
            .to_string(),
        )
        .expect("script input analysis responds");
        let response: serde_json::Value =
            serde_json::from_str(&response).expect("response is valid JSON");

        assert_eq!(response["type"], "analyzeScriptInputs");
        assert_eq!(response["ok"], true);
        assert_eq!(response["definitions"][0]["key"], "amount");
        assert_eq!(response["definitions"][0]["type"], "number");
        assert_eq!(response["diagnostics"], serde_json::json!([]));
    }

    #[test]
    fn shader_validation_requires_the_exact_complete_canonical_container() {
        let rstb = assemble_wgsl_shader_rstb(TRIANGLE_WGSL).expect("valid WGSL assembles");
        validate_wgsl_shader_rstb(&rstb).expect("compiler output validates");
        assert!(
            validate_wgsl_shader_rstb(&[0x42, 0x54, 0x53, 0x52]).is_err(),
            "the RSTB magic alone is not a container"
        );

        let mut trailing = rstb;
        trailing.push(0);
        assert!(
            validate_wgsl_shader_rstb(&trailing).is_err(),
            "a parsed prefix with trailing bytes is not canonical"
        );
    }

    #[test]
    fn shader_validation_rejects_legacy_targets_and_malformed_webgpu_sidecars() {
        let rstb = assemble_wgsl_shader_rstb(LOC_009_UBO_WGSL).expect("valid WGSL assembles");

        let mut legacy = rstb.clone();
        legacy[8] = 1;
        legacy[17] = 11;
        assert!(
            validate_wgsl_shader_rstb(&legacy)
                .expect_err("legacy WebGL targets fail closed")
                .to_string()
                .contains("canonical WebGPU RSTB target set"),
        );

        let source_range = rstb_variant_range(&rstb, 0);
        let mut malformed_source = rstb.clone();
        malformed_source[source_range.start] = u8::MAX;
        assert!(
            validate_wgsl_shader_rstb(&malformed_source)
                .expect_err("malformed whole-module entry table fails closed")
                .to_string()
                .contains("invalid whole-module WGSL target"),
        );

        let binding_map_range = rstb_variant_range(&rstb, 16);
        let mut malformed_binding_map = rstb;
        malformed_binding_map[binding_map_range.start] = u8::MAX;
        assert!(
            validate_wgsl_shader_rstb(&malformed_binding_map)
                .expect_err("malformed identity map fails closed")
                .to_string()
                .contains("invalid WGSL identity binding map"),
        );
    }

    #[test]
    fn shader_validation_takes_a_textured_webgpu_rstb_only_with_its_texture_sampler_pairs() {
        const TEXTURED: &str = r#"
@group(1) @binding(4) var image: texture_2d<f32>;
@group(1) @binding(5) var image_sampler: sampler;

@vertex
fn vs_main() -> @builtin(position) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return textureSample(image, image_sampler, vec2<f32>(0.5));
}
"#;
        let rstb = assemble_wgsl_shader_rstb(TEXTURED).expect("textured WGSL assembles");
        validate_wgsl_shader_rstb(&rstb).expect("compiler output validates");

        // Without its pairs, WebGPU would lay the texture out unfilterable
        // and refuse the pipeline that samples it.
        let decoded = crate::shader::rstb::decode_rstb_container(&rstb).expect("RSTB decodes");
        let without_pairs = decoded.sections.into_iter()
            .filter(|section| section.tag != 1)
            .collect::<Vec<_>>();
        let unpaired = crate::shader::rstb::encode_rstb_container(&decoded.variants, &without_pairs);
        assert!(
            validate_wgsl_shader_rstb(&unpaired)
                .expect_err("a textured shader without its pairs fails closed")
                .to_string()
                .contains("does not match the authored WGSL"),
        );
    }

    /// The check's question has publish's own answer: a shader the editor
    /// compiles and publish refuses is refused in the same words, and one
    /// publish builds is not refused.
    #[test]
    fn the_publish_refusal_is_what_publish_says() {
        // Apple platforms bind 30 uniform buffers in a stage; the editor's
        // browsers take this shader's 31.
        let mut crowded = String::new();
        let mut sum = String::from("vec4<f32>(0.0)");
        for index in 0..31 {
            crowded += &format!("@group({}) @binding({}) var<uniform> u{index}: vec4<f32>;\n", index / 8, index % 8);
            sum += &format!(" + u{index}");
        }
        crowded += &format!(
            "@vertex fn vs_main() -> @builtin(position) vec4<f32> {{ return vec4<f32>(0.0, 0.0, 0.0, 1.0); }}\n\
             @fragment fn fs_main() -> @location(0) vec4<f32> {{ return {sum}; }}\n"
        );
        assemble_wgsl_shader_rstb(&crowded).expect("the editor compiles a shader with 31 uniform buffers");
        let published = assemble_wgsl_publish_shader_artifact(&crowded)
            .expect_err("publish refuses it")
            .to_string();
        let refusal = wgsl_publish_refusal(&crowded).expect("so the check refuses it");
        assert_eq!(published, format!("shader assembly error: {refusal}"));
        assert_eq!(
            refusal,
            "Apple platforms cannot draw this shader: its fragment stage reads more than 30 uniform buffers. \
             Put values that go together in one `var<uniform>` struct"
        );

        const TEXTURED: &str = r#"
@group(1) @binding(4) var image: texture_2d<f32>;
@group(1) @binding(5) var image_sampler: sampler;
@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
@fragment fn fs_main() -> @location(0) vec4<f32> {
    return textureSample(image, image_sampler, vec2<f32>(0.5));
}
"#;
        for built in [LOC_009_UBO_WGSL, TEXTURED] {
            assemble_wgsl_publish_shader_artifact(built).expect("publish builds it");
            assert_eq!(wgsl_publish_refusal(built), None);
        }
    }

    #[test]
    fn product_host_protocol_is_closed_and_preserves_exact_compiler_outputs() {
        let source = include_str!("../fixtures/scripted-vector.luau");
        let response = compile_scripted_resource_json(
            &serde_json::json!({
                "type": "compileLuauBytecode",
                "source": source,
            })
            .to_string(),
        )
        .expect("closed request compiles");
        let response: serde_json::Value =
            serde_json::from_str(&response).expect("response is valid JSON");
        assert_eq!(
            response,
            serde_json::json!({
                "type": "compileLuauBytecode",
                "ok": true,
                "bytecodeBase64": STANDARD.encode(
                    compile_luau_bytecode(source).expect("fixture compiles")
                ),
            }),
        );

        let error_response = compile_scripted_resource_json(
            r#"{"type":"compileLuauBytecode","source":"return function("}"#,
        )
        .expect("compiler diagnostics are protocol values");
        let error_response: serde_json::Value =
            serde_json::from_str(&error_response).expect("response is valid JSON");
        assert_eq!(error_response["type"], "compileLuauBytecode");
        assert_eq!(error_response["ok"], false);
        assert!(
            error_response["scriptError"]
                .as_str()
                .expect("diagnostic is a string")
                .starts_with(":1: Expected identifier"),
        );

        assert!(
            compile_scripted_resource_json(
                r#"{"type":"compileLuauBytecode","source":"return 1","extra":true}"#,
            )
            .expect_err("unknown fields fail closed")
            .to_string()
            .contains("unknown field"),
        );

        let screen_source = r#"local Nuxie = require("nuxie")
return function() return { actions = { submit = function() Nuxie.emit("submit") end } } end"#;
        let screen_response = compile_scripted_resource_json(
            &serde_json::json!({
                "type": "compileScreenActionBytecode",
                "source": screen_source,
                "actionId": "submit",
            })
            .to_string(),
        )
        .expect("screen action request compiles");
        let screen_response: serde_json::Value =
            serde_json::from_str(&screen_response).expect("response is valid JSON");
        assert_eq!(screen_response["type"], "compileScreenActionBytecode");
        assert_eq!(screen_response["ok"], true);
    }

    #[test]
    fn screen_action_response_fields_follow_real_module_calls() {
        let source = r#"local bridge = require("nuxie")
-- bridge.responses.set("comment", 1)
local note = 'bridge.responses.set("string", 1)'
return function(context)
    return { actions = { save = function()
        bridge.responses.set(context, "signup.weeklyMinutes", 20)
        bridge["responses"]["set"](context, "signup.planName", nil)
        bridge.responses.set(context, "signup.weeklyMinutes", 30)
        do
            local bridge = { responses = { set = function() end } }
            bridge.responses.set("unrelated", 1)
        end
    end } }
end"#;
        let response = compile_scripted_resource_json(
            &serde_json::json!({ "type": "validateScreenActionSource", "source": source })
                .to_string(),
        )
        .expect("analysis response");
        let response: serde_json::Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["ok"], true);
        assert_eq!(
            response["responseCaptures"],
            serde_json::json!(["signup.planName", "signup.weeklyMinutes"])
        );
        assert_eq!(response["hasDynamicResponseFields"], false);
    }

    #[test]
    fn screen_action_response_fields_report_dynamic_names() {
        let source = r#"local Nuxie = require("nuxie")
return function(context)
    return { actions = { save = function(invocation)
        Nuxie.responses.set(context, invocation.value, 20)
        Nuxie.responses.set(context, "signup.oldPlan", nil)
    end } }
end"#;
        let response = compile_scripted_resource_json(
            &serde_json::json!({ "type": "validateScreenActionSource", "source": source })
                .to_string(),
        )
        .expect("analysis response");
        let response: serde_json::Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["ok"], true);
        assert_eq!(response["responseCaptures"], serde_json::json!(["signup.oldPlan"]));
        assert_eq!(response["hasDynamicResponseFields"], true);
    }

    #[test]
    fn screen_action_refuses_a_response_write_that_names_no_screen() {
        for call in [
            r#"Nuxie.responses.set("signup.plan", "daily")"#,
            r#"Nuxie["responses"]["set"]("signup.plan", nil)"#,
            r#"Nuxie.responses.set(("signup.plan"), "signup.plan", "daily")"#,
            r#"Nuxie.responses.set("signup.plan" :: string, "signup.plan", "daily")"#,
            r#"Nuxie.responses.set(nil, "signup.plan", "daily")"#,
        ] {
            assert_screen_refusal(
                &format!(
                    "local Nuxie = require(\"nuxie\")\nreturn function(context) return {{ actions = {{ save = function() {call} end }} }} end"
                ),
                component_scope::RESPONSE_SET_WITHOUT_CONTEXT,
            );
        }
    }

    #[test]
    fn screen_action_captures_a_parenthesized_response_field() {
        let source = r#"local Nuxie = require("nuxie")
return function(context)
    return { actions = { save = function() Nuxie.responses.set(context, ("signup.plan"), "daily") end } }
end"#;
        let response = compile_scripted_resource_json(
            &serde_json::json!({ "type": "validateScreenActionSource", "source": source })
                .to_string(),
        )
        .expect("analysis response");
        let response: serde_json::Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["ok"], true);
        assert_eq!(response["responseCaptures"], serde_json::json!(["signup.plan"]));
        assert_eq!(response["hasDynamicResponseFields"], false);
    }

    #[test]
    fn screen_action_refuses_response_method_alias_before_reporting_captures() {
        let source = r#"local Nuxie = require("nuxie")
local write = Nuxie.responses.set
return function()
    return { actions = { save = function() write("plan", "daily") end } }
end"#;
        let response = compile_scripted_resource_json(
            &serde_json::json!({ "type": "validateScreenActionSource", "source": source })
                .to_string(),
        )
        .expect("analysis response");
        let response: serde_json::Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["ok"], false, "{response}");
        assert!(
            response["scriptError"]
                .as_str()
                .unwrap()
                .contains("Call Nuxie functions directly"),
            "{response}"
        );
        assert!(response.get("responseCaptures").is_none(), "{response}");
        assert!(
            response.get("hasDynamicResponseFields").is_none(),
            "{response}"
        );
    }

    #[test]
    fn screen_action_shape_is_derived_from_the_luau_ast() {
        let valid = r#"return function()
    return { ["actions"] = {
        ["continue"] = function() end,
        submit = function() end,
    } }
end"#;
        assert_eq!(
            analyze_screen_action_source(valid).expect("bracket and record actions validate"),
            vec!["continue", "submit"],
        );

        for invalid in [
            r#"-- actions = { fake = function() end }
return function() return {} end"#,
            r#"local note = "actions = { fake = function() end }"
return function() return {} end"#,
            r#"local actions = { fake = function() end }
return function() return {} end"#,
        ] {
            assert!(
                analyze_screen_action_source(invalid)
                    .expect_err("non-exported text is not an actions table")
                    .to_string()
                    .contains("inline actions table"),
            );
        }

        for invalid in [
            r#"if flag then return {} end
return function() return { actions = { submit = function() end } } end"#,
            r#"return function()
    if flag then return {} end
    return { actions = { submit = function() end } }
end"#,
        ] {
            assert!(
                analyze_screen_action_source(invalid)
                    .expect_err("conditional returns must fail closed")
                    .to_string()
                    .contains("conditional or early returns"),
            );
        }

        let duplicate_actions = r#"return function()
    return {
        actions = { submit = function() end },
        actions = false,
    }
end"#;
        assert!(
            analyze_screen_action_source(duplicate_actions)
                .expect_err("duplicate actions members must fail closed")
                .to_string()
                .contains("exactly one inline actions table"),
        );
    }
}
