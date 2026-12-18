use std::collections::{BTreeMap, BTreeSet};

use nux_luau_ast::arena::{AstArena, ExprId, StatId, TypeId};
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_expr_table::{AstExprTable, ItemKind};
use nux_luau_ast::records::ast_expr_unary::AstExprUnaryOp;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_stat::AstStatKind;
use nux_luau_ast::records::ast_stat_block::AstStatBlock;
use nux_luau_ast::records::ast_stat_return::AstStatReturn;
use nux_luau_ast::records::ast_stat_type_alias::AstStatTypeAlias;
use nux_luau_ast::records::ast_type::AstTypeKind;
use nux_luau_ast::records::ast_type_pack::AstTypePackKind;
use nux_luau_ast::records::ast_type_reference::AstTypeReference;
use nux_luau_ast::records::ast_type_table::AstTypeTable;
use nux_luau_ast::records::parse_options::ParseOptions;
use nux_luau_ast::records::parser::Parser;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_FIXED_DECIMALS: usize = 100;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScriptInputProtocol {
    #[default]
    Node,
    Converter,
}

impl ScriptInputProtocol {
    fn name(self) -> &'static str {
        match self {
            Self::Node => "Node",
            Self::Converter => "Converter",
        }
    }

    fn parameter_count(self) -> usize {
        match self {
            Self::Node => 1,
            Self::Converter => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptInputAnalysis {
    pub ok: bool,
    pub definitions: Vec<ScriptInputDefinition>,
    pub diagnostics: Vec<ScriptInputDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptInputDiagnostic {
    pub code: String,
    pub message: String,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ScriptInputDefinition {
    Number {
        key: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(rename = "defaultValue")]
        default_value: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        presentation: Option<NumberPresentation>,
    },
    Boolean {
        key: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(rename = "defaultValue")]
        default_value: bool,
    },
    Color {
        key: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(rename = "defaultValue")]
        default_value: String,
    },
    String {
        key: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(rename = "defaultValue")]
        default_value: String,
    },
    /// An artboard the host binds, such as a component the script draws into
    /// a canvas. It has no literal default; Rive writes the field as `late()`.
    Artboard {
        key: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "control", rename_all = "lowercase")]
pub enum NumberPresentation {
    Field {
        #[serde(skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    Slider {
        min: f64,
        max: f64,
        step: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InputKind {
    Number,
    Boolean,
    Color,
    String,
    Artboard,
}

struct DeclaredInput {
    key: String,
    kind: InputKind,
    line: u32,
    label: Option<String>,
    presentation: Option<NumberPresentation>,
}

fn name(names: &AstNameTable, value: AstName) -> Option<String> {
    (!value.is_empty()).then(|| names.as_str_lossy(value).into_owned())
}

fn stat_type_alias(arena: &AstArena, stat: StatId) -> Option<&AstStatTypeAlias> {
    let AstStatKind::TypeAlias(alias_id) = arena.stat(stat)?.kind else {
        return None;
    };
    arena.stat_type_alias(alias_id)
}

fn stat_return(arena: &AstArena, stat: StatId) -> Option<AstStatReturn> {
    let AstStatKind::Return(returned) = arena.stat(stat)?.kind else {
        return None;
    };
    Some(returned)
}

fn expr_function(arena: &AstArena, expr: ExprId) -> Option<&AstExprFunction> {
    let AstExprKind::Function(func_id) = arena.expr(expr)?.kind else {
        return None;
    };
    arena.func(func_id)
}

fn expr_table(arena: &AstArena, expr: ExprId) -> Option<AstExprTable> {
    let AstExprKind::Table(table) = arena.expr(expr)?.kind else {
        return None;
    };
    Some(table)
}

fn type_table(arena: &AstArena, node: TypeId) -> Option<AstTypeTable> {
    let AstTypeKind::Table(table) = arena.type_node(node)?.kind else {
        return None;
    };
    Some(table)
}

fn type_reference(arena: &AstArena, node: TypeId) -> Option<&AstTypeReference> {
    let AstTypeKind::Reference(ref_id) = arena.type_node(node)?.kind else {
        return None;
    };
    arena.type_reference(ref_id)
}

fn referenced_type(names: &AstNameTable, reference: &AstTypeReference) -> Option<String> {
    name(names, reference.name)
}

fn single_type_parameter<'arena>(
    arena: &'arena AstArena,
    reference: &AstTypeReference,
) -> Option<&'arena AstTypeReference> {
    let parameter = arena.type_or_packs(reference.parameters).first()?;
    type_reference(arena, parameter.as_type()?)
}

fn factory_alias(
    arena: &AstArena,
    names: &AstNameTable,
    function: &AstExprFunction,
    protocol: ScriptInputProtocol,
) -> Option<String> {
    let AstTypePackKind::Explicit(pack) = arena.type_pack(function.return_annotation)?.kind else {
        return None;
    };
    let node = type_reference(arena, *arena.types(pack.type_list.types).first()?)?;
    if referenced_type(names, node).as_deref() != Some(protocol.name())
        || arena.type_or_packs(node.parameters).len() != protocol.parameter_count()
    {
        return None;
    }
    referenced_type(names, single_type_parameter(arena, node)?)
}

fn constant_string(arena: &AstArena, expr: ExprId) -> Option<String> {
    let AstExprKind::ConstantString(value) = arena.expr(expr)?.kind else {
        return None;
    };
    std::str::from_utf8(arena.bytes(value.value))
        .ok()
        .map(str::to_owned)
}

fn constant_number(arena: &AstArena, expr: ExprId) -> Option<f64> {
    match arena.expr(expr)?.kind {
        AstExprKind::ConstantNumber(value) => Some(value.value),
        AstExprKind::ConstantInteger(value) => Some(value.value as f64),
        AstExprKind::Unary(unary) if unary.op == AstExprUnaryOp::Minus => {
            constant_number(arena, unary.expr).map(|value| -value)
        }
        _ => None,
    }
}

fn constant_integer(arena: &AstArena, expr: ExprId) -> Option<u32> {
    let value = constant_number(arena, expr)?;
    (value.is_finite() && value.fract() == 0.0 && (0.0..=u32::MAX as f64).contains(&value))
        .then_some(value as u32)
}

fn constant_bool(arena: &AstArena, expr: ExprId) -> Option<bool> {
    let AstExprKind::ConstantBool(value) = arena.expr(expr)?.kind else {
        return None;
    };
    Some(value.value)
}

fn annotation_for(source: &str, zero_based_line: u32) -> Result<Option<Value>, String> {
    if zero_based_line == 0 {
        return Ok(None);
    }
    let previous = source
        .lines()
        .nth(zero_based_line as usize - 1)
        .unwrap_or("")
        .trim();
    let Some(json) = previous.strip_prefix("-- @nuxie-control") else {
        return Ok(None);
    };
    serde_json::from_str(json.trim())
        .map(Some)
        .map_err(|error| format!("@nuxie-control must contain valid JSON: {error}"))
}

fn optional_string_metadata(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<String>, String> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn fixed_decimals(value: f64) -> usize {
    let rendered = value.abs().to_string().to_lowercase();
    let (coefficient, exponent) = rendered
        .split_once('e')
        .map_or((rendered.as_str(), 0), |(coefficient, exponent)| {
            (coefficient, exponent.parse::<i32>().unwrap_or(0))
        });
    let fraction_digits = coefficient
        .split_once('.')
        .map_or(0, |(_, fraction)| fraction.len());
    if exponent >= 0 {
        fraction_digits.saturating_sub(exponent as usize)
    } else {
        fraction_digits.saturating_add(exponent.unsigned_abs() as usize)
    }
}

fn presentation(
    source: &str,
    line: u32,
    kind: InputKind,
) -> Result<(Option<String>, Option<NumberPresentation>), String> {
    let Some(annotation) = annotation_for(source, line)? else {
        return Ok((None, None));
    };
    let object = annotation
        .as_object()
        .ok_or_else(|| "@nuxie-control must be a JSON object".to_string())?;
    let label = optional_string_metadata(object, "label")?;
    let has_number_fields = ["control", "min", "max", "step", "unit"]
        .iter()
        .any(|key| object.contains_key(*key));
    if kind != InputKind::Number {
        return (!has_number_fields)
            .then_some((label, None))
            .ok_or_else(|| "only number inputs accept control/range metadata".to_string());
    }
    if !has_number_fields {
        return Ok((label, None));
    }
    let unit = optional_string_metadata(object, "unit")?;
    let control = match object.get("control") {
        None => "field",
        Some(Value::String(value)) => value.as_str(),
        Some(_) => return Err("control must be a string".to_string()),
    };
    match control {
        "field" => Ok((label, Some(NumberPresentation::Field { unit }))),
        "slider" => {
            let min = object
                .get("min")
                .and_then(Value::as_f64)
                .ok_or("slider min is required")?;
            let max = object
                .get("max")
                .and_then(Value::as_f64)
                .ok_or("slider max is required")?;
            let step = object
                .get("step")
                .and_then(Value::as_f64)
                .ok_or("slider step is required")?;
            let narrowed_min = min as f32;
            let narrowed_max = max as f32;
            let narrowed_step = step as f32;
            if !min.is_finite()
                || min.abs() > f32::MAX as f64
                || !max.is_finite()
                || max.abs() > f32::MAX as f64
                || !step.is_finite()
                || step > f32::MAX as f64
                || min >= max
                || step <= 0.0
                || !narrowed_min.is_finite()
                || !narrowed_max.is_finite()
                || !narrowed_step.is_finite()
                || narrowed_min >= narrowed_max
                || narrowed_step <= 0.0
                || fixed_decimals(min) > MAX_FIXED_DECIMALS
                || fixed_decimals(step) > MAX_FIXED_DECIMALS
            {
                return Err(
                    "slider requires finite f32 min < max, an f32 step > 0, and at most 100 fixed decimals"
                        .to_string(),
                );
            }
            Ok((
                label,
                Some(NumberPresentation::Slider {
                    min,
                    max,
                    step,
                    unit,
                }),
            ))
        }
        _ => Err("control must be field or slider".to_string()),
    }
}

fn declarations(
    source: &str,
    arena: &AstArena,
    names: &AstNameTable,
    root: &AstStatBlock,
    alias_name: &str,
    protocol: ScriptInputProtocol,
) -> Result<Vec<DeclaredInput>, ScriptInputDiagnostic> {
    let alias = arena
        .stats(root.body)
        .iter()
        .filter_map(|&stat| stat_type_alias(arena, stat))
        .find(|alias| name(names, alias.name).as_deref() == Some(alias_name))
        .ok_or_else(|| ScriptInputDiagnostic {
            code: "missing_input_alias".into(),
            message: format!(
                "{} state alias {alias_name} does not reference a type table",
                protocol.name()
            ),
            line: 1,
        })?;
    let table = type_table(arena, alias.type_ptr).ok_or_else(|| ScriptInputDiagnostic {
        code: "invalid_input_alias".into(),
        message: format!("type {alias_name} must be a table"),
        line: alias.name_location.begin.line + 1,
    })?;
    let mut inputs = Vec::new();
    for property in arena.table_props(table.props) {
        let Some(reference) = type_reference(arena, property.r#type) else {
            continue;
        };
        if referenced_type(names, reference).as_deref() != Some("Input") {
            continue;
        }
        let kind = match single_type_parameter(arena, reference)
            .and_then(|param| referenced_type(names, param))
            .as_deref()
        {
            Some("number") => InputKind::Number,
            Some("boolean") => InputKind::Boolean,
            Some("Color") => InputKind::Color,
            Some("string") => InputKind::String,
            Some("Artboard") if protocol == ScriptInputProtocol::Node => InputKind::Artboard,
            other => {
                return Err(ScriptInputDiagnostic {
                    code: "unsupported_input".into(),
                    message: format!("Input<{}> is not supported", other.unwrap_or("unknown")),
                    line: property.location.begin.line + 1,
                });
            }
        };
        let key = name(names, property.name).ok_or_else(|| ScriptInputDiagnostic {
            code: "invalid_input".into(),
            message: "input name is invalid".into(),
            line: property.location.begin.line + 1,
        })?;
        let (label, presentation) = presentation(source, property.location.begin.line, kind)
            .map_err(|message| ScriptInputDiagnostic {
                code: "invalid_presentation".into(),
                message,
                line: property.location.begin.line + 1,
            })?;
        inputs.push(DeclaredInput {
            key,
            kind,
            line: property.location.begin.line + 1,
            label,
            presentation,
        });
    }
    Ok(inputs)
}

fn factory<'arena>(
    arena: &'arena AstArena,
    names: &AstNameTable,
    root: &AstStatBlock,
    protocol: ScriptInputProtocol,
) -> Result<(&'arena AstExprFunction, String), ScriptInputDiagnostic> {
    let factories = arena
        .stats(root.body)
        .iter()
        .filter_map(|&stat| stat_return(arena, stat))
        .filter_map(|returned| arena.exprs(returned.list).first().copied())
        .filter_map(|expr| expr_function(arena, expr))
        .filter_map(|function| {
            factory_alias(arena, names, function, protocol).map(|alias| (function, alias))
        })
        .collect::<Vec<_>>();
    match factories.as_slice() {
        [(function, alias)] => Ok((*function, alias.clone())),
        _ => Err(ScriptInputDiagnostic {
            code: "ambiguous_factory".into(),
            message: format!(
                "script inputs require exactly one {} factory with {} type parameters",
                protocol.name(),
                protocol.parameter_count()
            ),
            line: 1,
        }),
    }
}

fn factory_defaults(
    arena: &AstArena,
    function: &AstExprFunction,
) -> Result<BTreeMap<String, ExprId>, ScriptInputDiagnostic> {
    let body = arena.block(function.body).ok_or_else(|| ScriptInputDiagnostic {
        code: "missing_factory".into(),
        message: "typed factory has no body".into(),
        line: 1,
    })?;
    let tables = arena
        .stats(body.body)
        .iter()
        .filter_map(|&stat| stat_return(arena, stat))
        .filter_map(|returned| arena.exprs(returned.list).first().copied())
        .filter_map(|expr| expr_table(arena, expr))
        .collect::<Vec<_>>();
    let [table] = tables.as_slice() else {
        return Err(ScriptInputDiagnostic {
            code: "ambiguous_factory".into(),
            message: "typed factory must have exactly one top-level return table".into(),
            line: 1,
        });
    };
    Ok(arena
        .table_items(table.items)
        .iter()
        .filter(|item| item.kind == ItemKind::Record)
        .filter_map(|item| constant_string(arena, item.key).map(|key| (key, item.value)))
        .collect())
}

pub fn analyze_script_inputs(source: &str) -> ScriptInputAnalysis {
    analyze_script_inputs_for_protocol(source, ScriptInputProtocol::Node)
}

pub fn analyze_script_inputs_for_protocol(
    source: &str,
    protocol: ScriptInputProtocol,
) -> ScriptInputAnalysis {
    // The translated Luaur frontend shares process-global feature flags with
    // the compiler. Use the same lock/flag policy so concurrent validation is
    // deterministic in native ProductHost builds.
    let _device_flags = super::DeviceLuauFlagsGuard::enter();
    let mut names = AstNameTable::new();
    let parsed = Parser::parse(source, &mut names, ParseOptions::default());
    let arena = &parsed.arena;
    let root = if parsed.errors.is_empty() {
        arena.block(parsed.root)
    } else {
        None
    };
    let Some(root) = root else {
        return ScriptInputAnalysis {
            ok: false,
            definitions: Vec::new(),
            diagnostics: parsed
                .errors
                .iter()
                .map(|error| ScriptInputDiagnostic {
                    code: "parse_error".into(),
                    message: error.to_string(),
                    line: 1,
                })
                .collect(),
        };
    };
    let (function, alias) = match factory(arena, &names, root, protocol) {
        Ok(factory) => factory,
        Err(diagnostic) => {
            let has_input = arena
                .stats(root.body)
                .iter()
                .filter_map(|&stat| stat_type_alias(arena, stat))
                .filter_map(|alias| type_table(arena, alias.type_ptr))
                .any(|table| {
                    arena.table_props(table.props).iter().any(|prop| {
                        type_reference(arena, prop.r#type)
                            .and_then(|reference| referenced_type(&names, reference))
                            .as_deref()
                            == Some("Input")
                    })
                });
            return ScriptInputAnalysis {
                ok: !has_input,
                definitions: Vec::new(),
                diagnostics: has_input.then_some(diagnostic).into_iter().collect(),
            };
        }
    };
    let inputs = match declarations(source, arena, &names, root, &alias, protocol) {
        Ok(inputs) => inputs,
        Err(diagnostic) => {
            return ScriptInputAnalysis {
                ok: false,
                definitions: Vec::new(),
                diagnostics: vec![diagnostic],
            };
        }
    };
    if inputs.is_empty() {
        return ScriptInputAnalysis {
            ok: true,
            definitions: Vec::new(),
            diagnostics: Vec::new(),
        };
    }
    let defaults = match factory_defaults(arena, function) {
        Ok(defaults) => defaults,
        Err(diagnostic) => {
            return ScriptInputAnalysis {
                ok: false,
                definitions: Vec::new(),
                diagnostics: vec![diagnostic],
            };
        }
    };
    let mut seen = BTreeSet::new();
    let mut definitions = Vec::new();
    let mut diagnostics = Vec::new();
    if inputs.len() > 64 {
        diagnostics.push(ScriptInputDiagnostic {
            code: "too_many_inputs".into(),
            message: "script input contracts support at most 64 inputs".into(),
            line: 1,
        });
    }
    for input in inputs.into_iter().take(64) {
        if !seen.insert(input.key.clone()) {
            diagnostics.push(ScriptInputDiagnostic {
                code: "duplicate_input".into(),
                message: format!("script input '{}' is declared more than once", input.key),
                line: input.line,
            });
            continue;
        }
        if input.kind == InputKind::Artboard {
            // The host binds an artboard input; its factory field (`late()`,
            // `nil`, or none at all) carries no value to extract.
            if input
                .label
                .as_ref()
                .is_some_and(|label| label.is_empty() || label.encode_utf16().count() > 80)
            {
                diagnostics.push(ScriptInputDiagnostic {
                    code: "invalid_label".into(),
                    message: format!(
                        "script input '{}' label must contain 1 to 80 characters",
                        input.key
                    ),
                    line: input.line,
                });
                continue;
            }
            definitions.push(ScriptInputDefinition::Artboard {
                key: input.key.clone(),
                label: input.label,
            });
            continue;
        }
        let Some(value) = defaults.get(&input.key).copied() else {
            diagnostics.push(ScriptInputDiagnostic {
                code: "missing_default".into(),
                message: format!(
                    "script input '{0}' needs a starting value written in the table the script returns, such as {0} = 0",
                    input.key
                ),
                line: input.line,
            });
            continue;
        };
        if input
            .label
            .as_ref()
            .is_some_and(|label| label.is_empty() || label.encode_utf16().count() > 80)
        {
            diagnostics.push(ScriptInputDiagnostic {
                code: "invalid_label".into(),
                message: format!(
                    "script input '{}' label must contain 1 to 80 characters",
                    input.key
                ),
                line: input.line,
            });
            continue;
        }
        let presentation_valid = match input.presentation.as_ref() {
            Some(NumberPresentation::Field { unit })
            | Some(NumberPresentation::Slider { unit, .. }) => unit
                .as_ref()
                .is_none_or(|unit| unit.encode_utf16().count() <= 16),
            None => true,
        };
        if !presentation_valid {
            diagnostics.push(ScriptInputDiagnostic {
                code: "invalid_unit".into(),
                message: format!(
                    "script input '{}' unit must be at most 16 characters",
                    input.key
                ),
                line: input.line,
            });
            continue;
        }
        let definition = match input.kind {
            InputKind::Number => constant_number(arena, value)
                .filter(|value| value.is_finite() && value.abs() <= f32::MAX as f64)
                .and_then(|default_value| {
                    let in_range = match input.presentation.as_ref() {
                        Some(NumberPresentation::Slider { min, max, .. }) => {
                            (*min..=*max).contains(&default_value)
                        }
                        _ => true,
                    };
                    in_range.then(|| ScriptInputDefinition::Number {
                        key: input.key.clone(),
                        label: input.label,
                        default_value,
                        presentation: input.presentation,
                    })
                }),
            InputKind::Boolean => {
                constant_bool(arena, value).map(|default_value| ScriptInputDefinition::Boolean {
                    key: input.key.clone(),
                    label: input.label,
                    default_value,
                })
            }
            InputKind::Color => constant_integer(arena, value).map(|packed| {
                let alpha = packed >> 24;
                let rgb = packed & 0x00ff_ffff;
                ScriptInputDefinition::Color {
                    key: input.key.clone(),
                    label: input.label,
                    default_value: if alpha == 0xff {
                        format!("#{rgb:06x}")
                    } else {
                        format!("#{rgb:06x}{alpha:02x}")
                    },
                }
            }),
            InputKind::Artboard => unreachable!("artboard inputs are handled above"),
            InputKind::String => constant_string(arena, value)
                .filter(|value| value.len() <= 4096)
                .map(|default_value| ScriptInputDefinition::String {
                    key: input.key.clone(),
                    label: input.label,
                    default_value,
                }),
        };
        if let Some(definition) = definition {
            definitions.push(definition);
        } else {
            diagnostics.push(ScriptInputDiagnostic {
                code: "invalid_default".into(),
                message: format!(
                    "script input '{}' has an unsupported default literal",
                    input.key
                ),
                line: input.line,
            });
        }
    }
    ScriptInputAnalysis {
        ok: diagnostics.is_empty(),
        definitions,
        diagnostics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artboard_inputs_are_host_bound_without_a_literal_default() {
        let source = r#"
type Inputs = {
    -- @nuxie-control {"label":"Card"}
    card: Input<Artboard<Data.Card>>,
    plate: Input<Artboard>,
    speed: Input<number>,
}
return function(context): Node<Inputs>
    return { card = late(), speed = 1 }
end
"#;
        let result = analyze_script_inputs(source);
        assert!(result.ok, "{:?}", result.diagnostics);
        assert_eq!(
            result.definitions[..2],
            [
                ScriptInputDefinition::Artboard {
                    key: "card".into(),
                    label: Some("Card".into()),
                },
                ScriptInputDefinition::Artboard {
                    key: "plate".into(),
                    label: None,
                },
            ]
        );
        assert_eq!(
            serde_json::to_value(&result.definitions[1]).unwrap(),
            serde_json::json!({ "type": "artboard", "key": "plate" })
        );
    }

    #[test]
    fn extracts_converter_inputs_from_state_not_value_types() {
        let source = r#"
type Settings = { scale: Input<number>, enabled: Input<boolean>, prefix: Input<string>, tint: Input<Color> }
type Incoming = { ignored: Input<number> }
return function(): Converter<Settings, Incoming, DataValueString>
  return { scale = 2, enabled = true, prefix = "Price: ", tint = 0xFF123456 }
end
"#;
        let result = analyze_script_inputs_for_protocol(source, ScriptInputProtocol::Converter);
        assert!(result.ok, "{:?}", result.diagnostics);
        assert_eq!(result.definitions.len(), 4);
        assert!(
            matches!(&result.definitions[0], ScriptInputDefinition::Number { key, default_value, .. } if key == "scale" && *default_value == 2.0)
        );
        assert!(matches!(
            &result.definitions[1],
            ScriptInputDefinition::Boolean {
                default_value: true,
                ..
            }
        ));
        assert!(
            matches!(&result.definitions[2], ScriptInputDefinition::String { default_value, .. } if default_value == "Price: ")
        );
        assert!(matches!(
            &result.definitions[3],
            ScriptInputDefinition::Color { .. }
        ));
        assert!(
            !analyze_script_inputs(source).ok,
            "a converter is not a Node input contract"
        );
        assert!(
            !analyze_script_inputs_for_protocol(
                &source.replace(
                    "Converter<Settings, Incoming, DataValueString>",
                    "Node<Settings>"
                ),
                ScriptInputProtocol::Converter
            )
            .ok
        );
        assert!(
            !analyze_script_inputs_for_protocol(
                &source.replace(
                    "Converter<Settings, Incoming, DataValueString>",
                    "Converter<Settings>"
                ),
                ScriptInputProtocol::Converter
            )
            .ok
        );
    }

    #[test]
    fn extracts_only_the_typed_factory_contract() {
        let result = analyze_script_inputs(
            r#"
type Inputs = {
  -- @nuxie-control {"label":"Intensity","control":"slider","min":0,"max":1,"step":0.1}
  intensity: Input<number>,
  enabled: Input<boolean>,
  tint: Input<Color>,
  caption: Input<string>,
}
local function helper() return { intensity = 999, extra = true } end
return function(): Node<Inputs>
  return { intensity = 0.6, enabled = true, tint = 0xff112233, caption = "Aurora" }
end
"#,
        );
        assert!(result.ok, "{:?}", result.diagnostics);
        assert_eq!(result.definitions.len(), 4);
        assert!(
            matches!(&result.definitions[0], ScriptInputDefinition::Number { default_value, presentation: Some(NumberPresentation::Slider { .. }), .. } if *default_value == 0.6)
        );
    }

    #[test]
    fn gpu_canvas_script_exposes_semantic_inspector_inputs() {
        let source = r#"
type Inputs = {
  -- @nuxie-control {"label":"Rotation speed","control":"slider","min":0,"max":4,"step":0.05}
  rotationSpeed: Input<number>,
  -- @nuxie-control {"label":"Scale","control":"slider","min":0.25,"max":2,"step":0.05}
  scale: Input<number>,
  -- @nuxie-control {"label":"Animate"}
  animate: Input<boolean>,
}
return function(): Node<Inputs>
  return { rotationSpeed = 0.8, scale = 1.0, animate = true }
end
"#;
        let mesh = analyze_script_inputs(source);
        assert!(mesh.ok, "{:?}", mesh.diagnostics);
        assert_eq!(mesh.definitions.len(), 3, "{:?}", mesh.definitions);
        assert!(mesh.definitions.iter().any(|definition| matches!(
            definition,
            ScriptInputDefinition::Number { key, label, presentation: Some(NumberPresentation::Slider { .. }), .. }
                if key == "rotationSpeed" && label.as_deref() == Some("Rotation speed")
        )));
        assert!(mesh.definitions.iter().any(|definition| matches!(
            definition,
            ScriptInputDefinition::Boolean { key, label, .. }
                if key == "animate" && label.as_deref() == Some("Animate")
        )));
    }

    #[test]
    fn rejects_a_slider_default_outside_its_authored_range() {
        let result = analyze_script_inputs(
            r#"
type Inputs = {
  -- @nuxie-control {"control":"slider","min":0,"max":1,"step":0.1}
  intensity: Input<number>,
}
return function(): Node<Inputs>
  return { intensity = 2 }
end
"#,
        );

        assert!(!result.ok);
        assert_eq!(result.definitions, Vec::new());
        assert_eq!(result.diagnostics[0].code, "invalid_default");
    }

    #[test]
    fn rejects_slider_metadata_that_collapses_when_narrowed_to_f32() {
        for annotation in [
            r#"{"control":"slider","min":1,"max":1.00000001,"step":0.00000001}"#,
            r#"{"control":"slider","min":0,"max":1,"step":1e-50}"#,
        ] {
            let source = format!(
                r#"
type Inputs = {{
  -- @nuxie-control {annotation}
  intensity: Input<number>,
}}
return function(): Node<Inputs>
  return {{ intensity = 1 }}
end
"#,
            );
            let result = analyze_script_inputs(&source);

            assert!(!result.ok, "{annotation}");
            assert_eq!(result.diagnostics[0].code, "invalid_presentation");
        }
    }

    #[test]
    fn rejects_slider_metadata_beyond_the_editor_fixed_decimal_limit() {
        let result = analyze_script_inputs(
            r#"
type Inputs = {
  -- @nuxie-control {"control":"slider","min":1e-101,"max":1,"step":0.1}
  intensity: Input<number>,
}
return function(): Node<Inputs>
  return { intensity = 1 }
end
"#,
        );

        assert!(!result.ok);
        assert_eq!(result.diagnostics[0].code, "invalid_presentation");
    }

    #[test]
    fn rejects_present_metadata_fields_with_the_wrong_json_type() {
        for (annotation, declaration, default_value) in [
            (
                r#"{"label":12}"#,
                "enabled: Input<boolean>,",
                "enabled = true",
            ),
            (
                r#"{"control":12}"#,
                "intensity: Input<number>,",
                "intensity = 1",
            ),
            (
                r#"{"unit":12}"#,
                "intensity: Input<number>,",
                "intensity = 1",
            ),
        ] {
            let source = format!(
                r#"
type Inputs = {{
  -- @nuxie-control {annotation}
  {declaration}
}}
return function(): Node<Inputs>
  return {{ {default_value} }}
end
"#,
            );
            let result = analyze_script_inputs(&source);

            assert!(!result.ok, "{annotation}");
            assert_eq!(result.diagnostics[0].code, "invalid_presentation");
        }
    }

    #[test]
    fn counts_label_and_unit_limits_as_utf16_code_units() {
        let accepted_label = "🚀".repeat(40);
        let rejected_label = "🚀".repeat(41);
        let accepted_unit = "🚀".repeat(8);
        let rejected_unit = "🚀".repeat(9);
        for (label, unit, expected_ok) in [
            (accepted_label.as_str(), accepted_unit.as_str(), true),
            (rejected_label.as_str(), accepted_unit.as_str(), false),
            (accepted_label.as_str(), rejected_unit.as_str(), false),
        ] {
            let annotation = serde_json::json!({ "label": label, "unit": unit });
            let source = format!(
                r#"
type Inputs = {{
  -- @nuxie-control {annotation}
  intensity: Input<number>,
}}
return function(): Node<Inputs>
  return {{ intensity = 1 }}
end
"#,
            );
            let result = analyze_script_inputs(&source);

            assert_eq!(result.ok, expected_ok, "{annotation}");
        }
    }
}
