//! Neutral, closed, bounded step-machine IR and bundle metadata for Primer's
//! `export operation` declarations (`nux.operations.v1`).
//!
//! Designed to stay 100% product-neutral and runtime-independent:
//! - Deterministic execution bounds ([`OperationLimits`]) preventing unbounded
//!   loops, memory exhaustion, or deep nesting.
//! - Deterministic canonical JSON output for `operations.json`
//!   ([`CompiledOperations::to_operations_json`]).
//! - Deterministic Markdown discovery guide for `SKILL.md`
//!   ([`CompiledOperations::render_skill_md`]).

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Canonical format identifier written into `operations.json`.
pub const OPERATIONS_FORMAT: &str = "nux.operations.v1";

/// Maximum number of exported operations admitted in a single bundle.
pub const MAX_OPERATIONS_PER_BUNDLE: usize = 128;

/// Maximum byte length of an operation identifier.
pub const MAX_OPERATION_NAME_BYTES: usize = 64;

/// Maximum byte length of an operation's extracted doc description.
pub const MAX_OPERATION_DESCRIPTION_BYTES: usize = 1024;

/// Maximum serialized JSON byte size for a single operation input or output schema (`64 KiB`).
pub const MAX_OPERATION_SCHEMA_BYTES: usize = 65_536;

/// Maximum JSON Schema object nodes allowed in a single operation input or output schema.
pub const MAX_OPERATION_SCHEMA_NODES: usize = 2_048;

/// Maximum values allowed in a single JSON Schema `enum` array (including `null` for optionals).
pub const MAX_OPERATION_SCHEMA_ENUM_VALUES: usize = 256;

/// Maximum cumulative IR byte budget admitted for one compiled operation program (`256 KiB`).
pub const MAX_OPERATION_IR_BYTES: usize = 262_144;

/// Maximum number of items in an array literal expression (`{"op":"array","items":[...]}`).
pub const MAX_OPERATION_ARRAY_LITERAL_ITEMS: usize = 128;

/// Maximum number of distinct required capabilities on a single exported operation.
pub const MAX_OPERATION_CAPABILITIES: usize = 64;

/// Maximum number of steps executed by a single operation invocation.
pub const MAX_OPERATION_STEPS: usize = 64;

/// Maximum number of host extern calls performed by a single operation invocation.
pub const MAX_OPERATION_HOST_CALLS: usize = 16;

/// Maximum number of pure expression instructions evaluated by a single invocation.
pub const MAX_OPERATION_INSTRUCTIONS: usize = 2_048;

/// Maximum serialized canonical JSON output size in bytes (`64 KiB`).
pub const MAX_OPERATION_OUTPUT_BYTES: usize = 65_536;

/// Maximum cumulative allocated value bytes during one operation invocation (`256 KiB`).
pub const MAX_OPERATION_ALLOCATED_BYTES: usize = 262_144;

/// Maximum cumulative value nodes traversed or constructed during one invocation.
pub const MAX_OPERATION_VALUE_NODES: usize = 4_096;

/// Maximum expression or value nesting depth.
pub const MAX_OPERATION_DEPTH: usize = 16;

/// Maximum collection length admitted by list operators (`filter`, `project`,
/// `sum`, `count_where`, `sort_by`).
pub const MAX_OPERATION_COLLECTION_ITEMS: usize = 512;

/// Forbidden JavaScript / JSON prototype-pollution keys rejected everywhere in
/// operation paths, object keys, and schemas.
pub const FORBIDDEN_OPERATION_KEYS: [&str; 10] = [
    "__proto__",
    "prototype",
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
    "toString",
    "valueOf",
    "hasOwnProperty",
];

/// Returns `true` if `key` is a forbidden prototype-pollution property name.
pub fn is_forbidden_operation_key(key: &str) -> bool {
    FORBIDDEN_OPERATION_KEYS.contains(&key)
}

/// Validates an exported operation identifier (`^[a-z][a-z0-9_]{0,63}$`).
pub fn is_valid_operation_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if bytes.len() > MAX_OPERATION_NAME_BYTES || !first.is_ascii_lowercase() {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Validates a dotted property path used in [`OperationExpr`] (`a.b.c`),
/// rejecting empty segments, segments > 64 bytes, > 16 segments, and
/// [`FORBIDDEN_OPERATION_KEYS`].
pub fn is_valid_operation_path(path: &str) -> bool {
    if path.is_empty() || path.len() > 256 {
        return false;
    }
    let mut segments = 0usize;
    for seg in path.split('.') {
        segments = segments.saturating_add(1);
        if segments > 16
            || seg.is_empty()
            || seg.len() > MAX_OPERATION_NAME_BYTES
            || is_forbidden_operation_key(seg)
        {
            return false;
        }
        let bytes = seg.as_bytes();
        let all_digits = bytes.iter().all(u8::is_ascii_digit);
        let valid_ident = bytes
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
            && bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'_');
        if !all_digits && !valid_ident {
            return false;
        }
    }
    true
}

/// Deterministic execution bounds enforced by [`nux_machine::operation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationLimits {
    pub max_steps: usize,
    pub max_host_calls: usize,
    pub max_instructions: usize,
    pub max_output_bytes: usize,
    pub max_allocated_bytes: usize,
    pub max_value_nodes: usize,
    pub max_depth: usize,
    pub max_collection_items: usize,
}

impl OperationLimits {
    /// Standard deterministic bounds matching `PlanLimits::workspace_tool()`.
    pub const fn default_bounds() -> Self {
        Self {
            max_steps: MAX_OPERATION_STEPS,
            max_host_calls: MAX_OPERATION_HOST_CALLS,
            max_instructions: MAX_OPERATION_INSTRUCTIONS,
            max_output_bytes: MAX_OPERATION_OUTPUT_BYTES,
            max_allocated_bytes: MAX_OPERATION_ALLOCATED_BYTES,
            max_value_nodes: MAX_OPERATION_VALUE_NODES,
            max_depth: MAX_OPERATION_DEPTH,
            max_collection_items: MAX_OPERATION_COLLECTION_ITEMS,
        }
    }
}

impl Default for OperationLimits {
    fn default() -> Self {
        Self::default_bounds()
    }
}

/// Statically derived side-effect mode of an exported operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OperationMode {
    /// Side-effect-free read of host state.
    Read,
    /// Stages mutations inside a host draft without mutating live state directly.
    StageDraft,
}

impl OperationMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::StageDraft => "stage_draft",
        }
    }
}

/// Host call dispatch kind recorded on [`OperationStep::Call`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OperationCallKind {
    Read,
    Send,
}

impl OperationCallKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Send => "send",
        }
    }
}

/// Binary comparison or arithmetic operator in [`OperationExpr::Binary`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OperationBinOp {
    Eq,
    Neq,
    Gt,
    Gte,
    Lt,
    Lte,
    Add,
    Sub,
    Mul,
    Div,
}

impl OperationBinOp {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Neq => "neq",
            Self::Gt => "gt",
            Self::Gte => "gte",
            Self::Lt => "lt",
            Self::Lte => "lte",
            Self::Add => "add",
            Self::Sub => "sub",
            Self::Mul => "mul",
            Self::Div => "div",
        }
    }
}

/// N-ary short-circuit boolean operator in [`OperationExpr::Logic`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OperationLogicOp {
    And,
    Or,
}

impl OperationLogicOp {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::And => "and",
            Self::Or => "or",
        }
    }
}

/// Deterministic sort direction for [`OperationExpr::SortBy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OperationSortDir {
    Asc,
    Desc,
}

impl OperationSortDir {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Asc => "asc",
            Self::Desc => "desc",
        }
    }
}

/// Closed pure expression tree evaluated inside bounded operation steps.
#[derive(Debug, Clone, PartialEq)]
pub enum OperationExpr {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Input {
        path: Option<String>,
    },
    Var {
        name: String,
        path: Option<String>,
    },
    Item {
        path: Option<String>,
    },
    Coalesce(Vec<OperationExpr>),
    If {
        cond: Box<OperationExpr>,
        then_expr: Box<OperationExpr>,
        else_expr: Box<OperationExpr>,
    },
    Binary {
        op: OperationBinOp,
        left: Box<OperationExpr>,
        right: Box<OperationExpr>,
    },
    Logic {
        op: OperationLogicOp,
        args: Vec<OperationExpr>,
    },
    Not(Box<OperationExpr>),
    Round {
        arg: Box<OperationExpr>,
        digits: Option<u8>,
    },
    Len(Box<OperationExpr>),
    Sum {
        items: Box<OperationExpr>,
        field: Option<String>,
    },
    CountWhere {
        items: Box<OperationExpr>,
        field: String,
        equals: Box<OperationExpr>,
    },
    Filter {
        items: Box<OperationExpr>,
        where_expr: Box<OperationExpr>,
    },
    Project {
        items: Box<OperationExpr>,
        fields: Vec<(String, OperationExpr)>,
    },
    SortBy {
        items: Box<OperationExpr>,
        field: String,
        dir: Option<OperationSortDir>,
    },
    Array(Vec<OperationExpr>),
    Object(Vec<(String, OperationExpr)>),
}

/// One step in a bounded [`OperationProgram`].
#[derive(Debug, Clone, PartialEq)]
pub enum OperationStep {
    Call {
        bind: String,
        library: String,
        name: String,
        call_kind: OperationCallKind,
        args: Vec<OperationExpr>,
    },
    Let {
        bind: String,
        value: OperationExpr,
    },
    If {
        cond: OperationExpr,
        then_steps: Vec<OperationStep>,
        else_steps: Option<Vec<OperationStep>>,
    },
    Return {
        value: OperationExpr,
    },
}

/// Static descriptor emitted into both `manifest.json` (`exportedOperations[]`)
/// and `operations.json` (`descriptors[]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationDescriptor {
    pub name: String,
    pub description: String,
    pub mode: OperationMode,
    pub required_capabilities: Vec<String>,
    pub input_schema_json: String,
    pub output_schema_json: String,
    pub entrypoint: String,
}

impl OperationDescriptor {
    /// Emits deterministic compact JSON with sorted keys matching the
    /// `nux.bundle.v2` manifest convention.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    pub fn write_json(&self, out: &mut String) {
        out.push('{');
        let mut first = true;
        if !self.description.is_empty() {
            out.push_str("\"description\":");
            write_json_string(out, &self.description);
            first = false;
        }
        if !first {
            out.push(',');
        }
        out.push_str("\"entrypoint\":");
        write_json_string(out, &self.entrypoint);
        out.push_str(",\"inputSchema\":");
        out.push_str(&self.input_schema_json);
        out.push_str(",\"mode\":");
        write_json_string(out, self.mode.as_str());
        out.push_str(",\"name\":");
        write_json_string(out, &self.name);
        out.push_str(",\"outputSchema\":");
        out.push_str(&self.output_schema_json);
        out.push_str(",\"requiredCapabilities\":[");
        for (idx, cap) in self.required_capabilities.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            write_json_string(out, cap);
        }
        out.push_str("]}");
    }
}

/// Compiled bounded step program for a single exported operation.
#[derive(Debug, Clone, PartialEq)]
pub struct OperationProgram {
    pub version: u32,
    pub entrypoint: String,
    pub steps: Vec<OperationStep>,
}

impl OperationProgram {
    pub fn write_json(&self, out: &mut String) {
        out.push_str("{\"entrypoint\":");
        write_json_string(out, &self.entrypoint);
        out.push_str(",\"steps\":[");
        for (idx, step) in self.steps.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            write_step_json(out, step);
        }
        let _ = write!(out, "],\"version\":{}}}", self.version);
    }
}

/// Complete set of compiled exported operations for a Primer program.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CompiledOperations {
    pub descriptors: Vec<OperationDescriptor>,
    pub programs: Vec<OperationProgram>,
}

impl CompiledOperations {
    pub fn is_empty(&self) -> bool {
        self.descriptors.is_empty()
    }

    pub fn len(&self) -> usize {
        self.descriptors.len()
    }

    /// Emits deterministic canonical JSON for `operations.json`
    /// (`format: "nux.operations.v1"`).
    pub fn to_operations_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"descriptors\":[");
        for (idx, desc) in self.descriptors.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            desc.write_json(&mut out);
        }
        out.push_str("],\"format\":");
        write_json_string(&mut out, OPERATIONS_FORMAT);
        out.push_str(",\"programs\":{");
        let mut sorted: Vec<&OperationProgram> = self.programs.iter().collect();
        sorted.sort_by(|a, b| a.entrypoint.cmp(&b.entrypoint));
        for (idx, prog) in sorted.into_iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            write_json_string(&mut out, &prog.entrypoint);
            out.push(':');
            prog.write_json(&mut out);
        }
        out.push_str("}}");
        out
    }

    /// Renders a deterministic, product-neutral Markdown discovery document
    /// (`SKILL.md`) summarizing capabilities and exported operations.
    pub fn render_skill_md(
        &self,
        package_name: Option<&str>,
        required_capabilities: &[String],
    ) -> String {
        let mut out = String::new();
        match package_name.filter(|name| !name.is_empty()) {
            Some(name) => {
                let _ = writeln!(out, "# {name}");
            }
            None => {
                let _ = writeln!(out, "# Exported Operations");
            }
        }
        out.push('\n');

        if !required_capabilities.is_empty() {
            let _ = writeln!(out, "## Required Capabilities");
            out.push('\n');
            for cap in required_capabilities {
                let _ = writeln!(out, "- `{cap}`");
            }
            out.push('\n');
        }

        let _ = writeln!(out, "## Exported Operations");
        for desc in &self.descriptors {
            out.push('\n');
            let _ = writeln!(out, "### `{}` (mode: `{}`)", desc.name, desc.mode.as_str());
            if !desc.description.is_empty() {
                out.push('\n');
                let _ = writeln!(out, "{}", desc.description);
            }
            out.push('\n');
            let _ = writeln!(out, "- Entrypoint: `{}`", desc.entrypoint);
            if desc.required_capabilities.is_empty() {
                let _ = writeln!(out, "- Capabilities: none");
            } else {
                let caps: Vec<String> = desc
                    .required_capabilities
                    .iter()
                    .map(|c| format!("`{c}`"))
                    .collect();
                let _ = writeln!(out, "- Capabilities: {}", caps.join(", "));
            }
            out.push('\n');
            let _ = writeln!(out, "Input schema:");
            out.push('\n');
            let _ = writeln!(out, "```json");
            let _ = writeln!(out, "{}", desc.input_schema_json);
            let _ = writeln!(out, "```");
            out.push('\n');
            let _ = writeln!(out, "Output schema:");
            out.push('\n');
            let _ = writeln!(out, "```json");
            let _ = writeln!(out, "{}", desc.output_schema_json);
            let _ = writeln!(out, "```");
        }
        out
    }
}

/// Escapes and quotes `value` as a valid RFC 8259 JSON string.
pub fn write_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Formats a finite `f64` as canonical JSON (normalizing `-0.0` to `0` and
/// omitting `.0` for exact safe integers).
pub fn write_json_number(out: &mut String, value: f64) {
    if !value.is_finite() || value == 0.0 {
        out.push('0');
        return;
    }
    if value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0 {
        let _ = write!(out, "{}", value as i64);
    } else {
        let _ = write!(out, "{value}");
    }
}

fn write_step_json(out: &mut String, step: &OperationStep) {
    match step {
        OperationStep::Call {
            bind,
            library,
            name,
            call_kind,
            args,
        } => {
            out.push_str("{\"args\":[");
            for (idx, arg) in args.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_expr_json(out, arg);
            }
            out.push_str("],\"bind\":");
            write_json_string(out, bind);
            out.push_str(",\"callKind\":");
            write_json_string(out, call_kind.as_str());
            out.push_str(",\"kind\":\"call\",\"library\":");
            write_json_string(out, library);
            out.push_str(",\"name\":");
            write_json_string(out, name);
            out.push('}');
        }
        OperationStep::Let { bind, value } => {
            out.push_str("{\"bind\":");
            write_json_string(out, bind);
            out.push_str(",\"kind\":\"let\",\"value\":");
            write_expr_json(out, value);
            out.push('}');
        }
        OperationStep::If {
            cond,
            then_steps,
            else_steps,
        } => {
            out.push_str("{\"cond\":");
            write_expr_json(out, cond);
            if let Some(other) = else_steps {
                out.push_str(",\"else\":[");
                for (idx, s) in other.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    write_step_json(out, s);
                }
                out.push(']');
            }
            out.push_str(",\"kind\":\"if\",\"then\":[");
            for (idx, s) in then_steps.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_step_json(out, s);
            }
            out.push_str("]}");
        }
        OperationStep::Return { value } => {
            out.push_str("{\"kind\":\"return\",\"value\":");
            write_expr_json(out, value);
            out.push('}');
        }
    }
}

fn write_fields_map(out: &mut String, fields: &[(String, OperationExpr)]) {
    let mut sorted: BTreeMap<&str, &OperationExpr> = BTreeMap::new();
    for (k, v) in fields {
        sorted.insert(k.as_str(), v);
    }
    out.push('{');
    for (idx, (k, v)) in sorted.into_iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        write_json_string(out, k);
        out.push(':');
        write_expr_json(out, v);
    }
    out.push('}');
}

fn write_expr_json(out: &mut String, expr: &OperationExpr) {
    match expr {
        OperationExpr::Null => out.push_str("null"),
        OperationExpr::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        OperationExpr::Number(n) => write_json_number(out, *n),
        OperationExpr::String(s) => write_json_string(out, s),
        OperationExpr::Input { path } => match path {
            Some(p) => {
                out.push_str("{\"op\":\"input\",\"path\":");
                write_json_string(out, p);
                out.push('}');
            }
            None => out.push_str("{\"op\":\"input\"}"),
        },
        OperationExpr::Var { name, path } => {
            out.push_str("{\"name\":");
            write_json_string(out, name);
            out.push_str(",\"op\":\"var\"");
            if let Some(p) = path {
                out.push_str(",\"path\":");
                write_json_string(out, p);
            }
            out.push('}');
        }
        OperationExpr::Item { path } => match path {
            Some(p) => {
                out.push_str("{\"op\":\"item\",\"path\":");
                write_json_string(out, p);
                out.push('}');
            }
            None => out.push_str("{\"op\":\"item\"}"),
        },
        OperationExpr::Coalesce(args) => {
            out.push_str("{\"args\":[");
            for (idx, a) in args.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_expr_json(out, a);
            }
            out.push_str("],\"op\":\"coalesce\"}");
        }
        OperationExpr::If {
            cond,
            then_expr,
            else_expr,
        } => {
            out.push_str("{\"cond\":");
            write_expr_json(out, cond);
            out.push_str(",\"else\":");
            write_expr_json(out, else_expr);
            out.push_str(",\"op\":\"if\",\"then\":");
            write_expr_json(out, then_expr);
            out.push('}');
        }
        OperationExpr::Binary { op, left, right } => {
            out.push_str("{\"left\":");
            write_expr_json(out, left);
            out.push_str(",\"op\":");
            write_json_string(out, op.as_str());
            out.push_str(",\"right\":");
            write_expr_json(out, right);
            out.push('}');
        }
        OperationExpr::Logic { op, args } => {
            out.push_str("{\"args\":[");
            for (idx, a) in args.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_expr_json(out, a);
            }
            out.push_str("],\"op\":");
            write_json_string(out, op.as_str());
            out.push('}');
        }
        OperationExpr::Not(arg) => {
            out.push_str("{\"arg\":");
            write_expr_json(out, arg);
            out.push_str(",\"op\":\"not\"}");
        }
        OperationExpr::Round { arg, digits } => {
            out.push_str("{\"arg\":");
            write_expr_json(out, arg);
            if let Some(d) = digits {
                let _ = write!(out, ",\"digits\":{d}");
            }
            out.push_str(",\"op\":\"round\"}");
        }
        OperationExpr::Len(arg) => {
            out.push_str("{\"arg\":");
            write_expr_json(out, arg);
            out.push_str(",\"op\":\"len\"}");
        }
        OperationExpr::Sum { items, field } => {
            out.push('{');
            if let Some(f) = field {
                out.push_str("\"field\":");
                write_json_string(out, f);
                out.push(',');
            }
            out.push_str("\"items\":");
            write_expr_json(out, items);
            out.push_str(",\"op\":\"sum\"}");
        }
        OperationExpr::CountWhere {
            items,
            field,
            equals,
        } => {
            out.push_str("{\"equals\":");
            write_expr_json(out, equals);
            out.push_str(",\"field\":");
            write_json_string(out, field);
            out.push_str(",\"items\":");
            write_expr_json(out, items);
            out.push_str(",\"op\":\"count_where\"}");
        }
        OperationExpr::Filter { items, where_expr } => {
            out.push_str("{\"items\":");
            write_expr_json(out, items);
            out.push_str(",\"op\":\"filter\",\"where\":");
            write_expr_json(out, where_expr);
            out.push('}');
        }
        OperationExpr::Project { items, fields } => {
            out.push_str("{\"fields\":");
            write_fields_map(out, fields);
            out.push_str(",\"items\":");
            write_expr_json(out, items);
            out.push_str(",\"op\":\"project\"}");
        }
        OperationExpr::SortBy { items, field, dir } => {
            out.push('{');
            if let Some(d) = dir {
                out.push_str("\"dir\":");
                write_json_string(out, d.as_str());
                out.push(',');
            }
            out.push_str("\"field\":");
            write_json_string(out, field);
            out.push_str(",\"items\":");
            write_expr_json(out, items);
            out.push_str(",\"op\":\"sort_by\"}");
        }
        OperationExpr::Array(items) => {
            out.push_str("{\"items\":[");
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_expr_json(out, item);
            }
            out.push_str("],\"op\":\"array\"}");
        }
        OperationExpr::Object(fields) => {
            out.push_str("{\"fields\":");
            write_fields_map(out, fields);
            out.push_str(",\"op\":\"object\"}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_operation_names_and_paths() {
        assert!(is_valid_operation_name("summarize_variant_splits"));
        assert!(is_valid_operation_name("a"));
        assert!(!is_valid_operation_name(""));
        assert!(!is_valid_operation_name("BadName"));
        assert!(!is_valid_operation_name("1op"));
        assert!(!is_valid_operation_name("a-b"));

        assert!(is_valid_operation_path("scope.draft_head"));
        assert!(!is_valid_operation_path(""));
        assert!(!is_valid_operation_path("a..b"));
        assert!(!is_valid_operation_path("a.__proto__.b"));
        assert!(!is_valid_operation_path("constructor"));
        assert!(!is_valid_operation_path("prototype"));
    }

    #[test]
    fn emits_canonical_operations_json_and_skill_md() {
        let compiled = CompiledOperations {
            descriptors: vec![OperationDescriptor {
                name: "summarize".to_owned(),
                description: "Summarize experiment splits.".to_owned(),
                mode: OperationMode::Read,
                required_capabilities: vec!["drafts.read".to_owned(), "experiments.read".to_owned()],
                input_schema_json: "{\"additionalProperties\":false,\"properties\":{\"id\":{\"type\":\"string\"}},\"required\":[\"id\"],\"type\":\"object\"}".to_owned(),
                output_schema_json: "{\"additionalProperties\":false,\"properties\":{\"found\":{\"type\":\"boolean\"}},\"required\":[\"found\"],\"type\":\"object\"}".to_owned(),
                entrypoint: "ops/summarize".to_owned(),
            }],
            programs: vec![OperationProgram {
                version: 1,
                entrypoint: "ops/summarize".to_owned(),
                steps: vec![
                    OperationStep::Call {
                        bind: "detail".to_owned(),
                        library: "acme/experiments".to_owned(),
                        name: "get".to_owned(),
                        call_kind: OperationCallKind::Read,
                        args: vec![OperationExpr::Input { path: Some("id".to_owned()) }],
                    },
                    OperationStep::Return {
                        value: OperationExpr::Object(vec![(
                            "found".to_owned(),
                            OperationExpr::Binary {
                                op: OperationBinOp::Neq,
                                left: Box::new(OperationExpr::Var {
                                    name: "detail".to_owned(),
                                    path: None,
                                }),
                                right: Box::new(OperationExpr::Null),
                            },
                        )]),
                    },
                ],
            }],
        };
        let json = compiled.to_operations_json();
        assert!(json.contains("\"format\":\"nux.operations.v1\""));
        assert!(json.contains("\"entrypoint\":\"ops/summarize\""));
        assert!(json.contains("\"callKind\":\"read\""));
        let md = compiled.render_skill_md(
            Some("offer-review"),
            &["drafts.read".to_owned(), "experiments.read".to_owned()],
        );
        assert!(md.contains("# offer-review"));
        assert!(md.contains("### `summarize` (mode: `read`)"));
        assert!(md.contains("Summarize experiment splits."));
    }
}
