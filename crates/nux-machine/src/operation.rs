//! Deterministic, resumable, host-independent step interpreter for compiled
//! Primer `export operation` programs ([`primer_plan::OperationProgram`]).
//!
//! Enforces every bound in [`OperationLimits`] without clocks, I/O, or panics:
//! - Step ceiling (`max_steps`)
//! - Host call ceiling (`max_host_calls`)
//! - Pure expression instruction ceiling (`max_instructions`)
//! - Nesting depth ceiling (`max_depth`)
//! - Collection item ceiling (`max_collection_items`)
//! - Allocation byte & value node ceilings (`max_allocated_bytes`, `max_value_nodes`)
//! - Canonical JSON output byte ceiling (`max_output_bytes`)
//! - Prototype-pollution key rejection (`__proto__`, `constructor`, `prototype`)

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;

use primer_plan::operations::{write_json_number, write_json_string};
use primer_plan::{
    OperationBinOp, OperationCallKind, OperationExpr, OperationLimits, OperationLogicOp,
    OperationProgram, OperationSortDir, OperationStep, is_forbidden_operation_key,
};

/// JSON-compatible value manipulated by [`OperationMachine`].
#[derive(Debug, Clone, PartialEq)]
pub enum OpValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<OpValue>),
    Object(BTreeMap<String, OpValue>),
}

impl OpValue {
    fn is_truthy(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(b) => *b,
            Self::Number(n) => *n != 0.0 && !n.is_nan(),
            Self::String(s) => !s.is_empty(),
            Self::Array(_) | Self::Object(_) => true,
        }
    }

    fn as_finite_number(&self, label: &str) -> Result<f64, OperationFault> {
        match self {
            Self::Number(n) if n.is_finite() => Ok(*n),
            _ => Err(OperationFault::TypeError(format!(
                "{label} expected a finite number"
            ))),
        }
    }

    /// Serializes `self` as deterministic canonical JSON with sorted object
    /// keys while enforcing byte and value-node ceilings incrementally.
    pub fn to_canonical_json_bounded(
        &self,
        max_bytes: usize,
        max_nodes: usize,
    ) -> Result<String, OperationFault> {
        let mut out = String::new();
        let mut nodes = 0usize;
        write_canonical_value(self, &mut out, &mut nodes, max_bytes, max_nodes, 0)?;
        Ok(out)
    }
}

fn check_out_budget(
    out: &str,
    nodes: usize,
    max_bytes: usize,
    max_nodes: usize,
) -> Result<(), OperationFault> {
    if out.len() > max_bytes {
        return Err(OperationFault::OutputByteLimitExceeded {
            limit: max_bytes,
            actual: out.len(),
        });
    }
    if nodes > max_nodes {
        return Err(OperationFault::ValueNodeLimitExceeded {
            limit: max_nodes,
            actual: nodes,
        });
    }
    Ok(())
}

fn write_canonical_value(
    value: &OpValue,
    out: &mut String,
    nodes: &mut usize,
    max_bytes: usize,
    max_nodes: usize,
    depth: usize,
) -> Result<(), OperationFault> {
    if depth > 64 {
        return Err(OperationFault::DepthExceeded { limit: 64 });
    }
    *nodes = nodes.saturating_add(1);
    check_out_budget(out, *nodes, max_bytes, max_nodes)?;
    match value {
        OpValue::Null => out.push_str("null"),
        OpValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        OpValue::Number(n) => {
            if !n.is_finite() {
                return Err(OperationFault::TypeError(
                    "non-finite number cannot be serialized to JSON".to_owned(),
                ));
            }
            write_json_number(out, *n);
        }
        OpValue::String(s) => write_json_string(out, s),
        OpValue::Array(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_canonical_value(
                    item,
                    out,
                    nodes,
                    max_bytes,
                    max_nodes,
                    depth.saturating_add(1),
                )?;
            }
            out.push(']');
        }
        OpValue::Object(map) => {
            out.push('{');
            let mut first = true;
            for (k, v) in map {
                if is_forbidden_operation_key(k) {
                    return Err(OperationFault::ForbiddenKey(k.clone()));
                }
                if !first {
                    out.push(',');
                }
                first = false;
                write_json_string(out, k);
                out.push(':');
                check_out_budget(out, *nodes, max_bytes, max_nodes)?;
                write_canonical_value(
                    v,
                    out,
                    nodes,
                    max_bytes,
                    max_nodes,
                    depth.saturating_add(1),
                )?;
            }
            out.push('}');
        }
    }
    check_out_budget(out, *nodes, max_bytes, max_nodes)
}

/// Deterministic fault raised when an operation exceeds a bound or hits a
/// runtime error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperationFault {
    StepBudgetExceeded { limit: usize },
    HostCallBudgetExceeded { limit: usize },
    InstructionBudgetExceeded { limit: usize },
    DepthExceeded { limit: usize },
    CollectionLimitExceeded { limit: usize, actual: usize },
    AllocationLimitExceeded { limit: usize, actual: usize },
    ValueNodeLimitExceeded { limit: usize, actual: usize },
    OutputByteLimitExceeded { limit: usize, actual: usize },
    ForbiddenKey(String),
    MissingReturn,
    TypeError(String),
    DivisionByZero,
}

impl fmt::Display for OperationFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StepBudgetExceeded { limit } => {
                write!(f, "operation exceeded step budget ({limit})")
            }
            Self::HostCallBudgetExceeded { limit } => {
                write!(f, "operation exceeded host call budget ({limit})")
            }
            Self::InstructionBudgetExceeded { limit } => {
                write!(f, "operation exceeded instruction budget ({limit})")
            }
            Self::DepthExceeded { limit } => {
                write!(f, "operation exceeded nesting depth ({limit})")
            }
            Self::CollectionLimitExceeded { limit, actual } => {
                write!(f, "collection exceeded max items ({actual} > {limit})")
            }
            Self::AllocationLimitExceeded { limit, actual } => {
                write!(f, "operation exceeded allocation budget ({actual} > {limit} bytes)")
            }
            Self::ValueNodeLimitExceeded { limit, actual } => {
                write!(f, "operation exceeded value node budget ({actual} > {limit})")
            }
            Self::OutputByteLimitExceeded { limit, actual } => {
                write!(f, "operation output exceeded max bytes ({actual} > {limit})")
            }
            Self::ForbiddenKey(key) => write!(f, "forbidden operation key `{key}`"),
            Self::MissingReturn => write!(f, "operation completed without returning a value"),
            Self::TypeError(msg) => write!(f, "operation type error: {msg}"),
            Self::DivisionByZero => write!(f, "division by zero"),
        }
    }
}

impl std::error::Error for OperationFault {}

/// Host extern invocation yielded by [`OperationMachine`] whenever it executes
/// an [`OperationStep::Call`].
#[derive(Debug, Clone, PartialEq)]
pub struct OperationHostCall {
    pub library: String,
    pub name: String,
    pub call_kind: OperationCallKind,
    pub args: Vec<OpValue>,
}

/// Outcome of starting or resuming an [`OperationMachine`].
#[derive(Debug, Clone, PartialEq)]
pub enum OperationOutcome<'p> {
    /// Paused awaiting a host extern result; resume with
    /// [`OperationMachine::resume`].
    YieldCall {
        call: OperationHostCall,
        machine: Box<OperationMachine<'p>>,
    },
    /// Completed cleanly with its structured return value and canonical JSON.
    Returned {
        value: OpValue,
        canonical_json: String,
    },
    /// Terminated with a deterministic fault.
    Fault(OperationFault),
}

struct Frame<'p> {
    steps: &'p [OperationStep],
    index: usize,
}

/// Resumable, bounded step-machine state for executing one [`OperationProgram`].
#[derive(Debug, Clone, PartialEq)]
pub struct OperationMachine<'p> {
    limits: OperationLimits,
    input: OpValue,
    vars: BTreeMap<String, OpValue>,
    frames: Vec<Frame<'p>>,
    pending_bind: Option<String>,
    steps_run: usize,
    host_calls: usize,
    instructions: usize,
    allocated_bytes: usize,
    value_nodes: usize,
}

impl fmt::Debug for Frame<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame")
            .field("len", &self.steps.len())
            .field("index", &self.index)
            .finish()
    }
}

impl PartialEq for Frame<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index && self.steps == other.steps
    }
}

impl Clone for Frame<'_> {
    fn clone(&self) -> Self {
        Self {
            steps: self.steps,
            index: self.index,
        }
    }
}

impl<'p> OperationMachine<'p> {
    /// Starts executing `program` with `input`, initial scope variables (such
    /// as `"scope"`), and deterministic `limits`.
    pub fn start(
        program: &'p OperationProgram,
        input: OpValue,
        initial_vars: BTreeMap<String, OpValue>,
        limits: OperationLimits,
    ) -> OperationOutcome<'p> {
        let mut machine = Self {
            limits,
            input,
            vars: initial_vars,
            frames: vec![Frame {
                steps: &program.steps,
                index: 0,
            }],
            pending_bind: None,
            steps_run: 0,
            host_calls: 0,
            instructions: 0,
            allocated_bytes: 0,
            value_nodes: 0,
        };
        if let Err(fault) = machine.charge_expanded_value(&machine.input.clone(), 0) {
            return OperationOutcome::Fault(fault);
        }
        let initial_values: Vec<OpValue> = machine.vars.values().cloned().collect();
        for val in &initial_values {
            if let Err(fault) = machine.charge_expanded_value(val, 0) {
                return OperationOutcome::Fault(fault);
            }
        }
        machine.run()
    }

    /// Supplies the host extern result for the previously yielded
    /// [`OperationOutcome::YieldCall`] and continues executing.
    pub fn resume(mut self, host_result: OpValue) -> OperationOutcome<'p> {
        let Some(bind) = self.pending_bind.take() else {
            return OperationOutcome::Fault(OperationFault::TypeError(
                "resume called without a pending host call".to_owned(),
            ));
        };
        if is_forbidden_operation_key(&bind) {
            return OperationOutcome::Fault(OperationFault::ForbiddenKey(bind));
        }
        if let Err(fault) = self.charge_expanded_value(&host_result, 0) {
            return OperationOutcome::Fault(fault);
        }
        self.vars.insert(bind, host_result);
        self.run()
    }

    fn run(mut self) -> OperationOutcome<'p> {
        loop {
            let next_step = match self.frames.last_mut() {
                Some(frame) => {
                    if let Some(step) = frame.steps.get(frame.index) {
                        frame.index = frame.index.saturating_add(1);
                        Some(step)
                    } else {
                        self.frames.pop();
                        continue;
                    }
                }
                None => return OperationOutcome::Fault(OperationFault::MissingReturn),
            };
            let Some(step) = next_step else {
                continue;
            };
            self.steps_run = self.steps_run.saturating_add(1);
            if self.steps_run > self.limits.max_steps {
                return OperationOutcome::Fault(OperationFault::StepBudgetExceeded {
                    limit: self.limits.max_steps,
                });
            }
            match step {
                OperationStep::Let { bind, value } => {
                    if is_forbidden_operation_key(bind) {
                        return OperationOutcome::Fault(OperationFault::ForbiddenKey(bind.clone()));
                    }
                    let evaluated = match self.eval_expr(value, None, 0) {
                        Ok(v) => v,
                        Err(fault) => return OperationOutcome::Fault(fault),
                    };
                    if let Err(fault) = self.validate_value_depth(&evaluated, 0) {
                        return OperationOutcome::Fault(fault);
                    }
                    self.vars.insert(bind.clone(), evaluated);
                }
                OperationStep::If {
                    cond,
                    then_steps,
                    else_steps,
                } => {
                    let cond_val = match self.eval_expr(cond, None, 0) {
                        Ok(v) => v,
                        Err(fault) => return OperationOutcome::Fault(fault),
                    };
                    let branch = if cond_val.is_truthy() {
                        Some(then_steps.as_slice())
                    } else {
                        else_steps.as_deref()
                    };
                    if let Some(steps) = branch {
                        if self.frames.len() >= self.limits.max_depth {
                            return OperationOutcome::Fault(OperationFault::DepthExceeded {
                                limit: self.limits.max_depth,
                            });
                        }
                        self.frames.push(Frame { steps, index: 0 });
                    }
                }
                OperationStep::Call {
                    bind,
                    library,
                    name,
                    call_kind,
                    args,
                } => {
                    if is_forbidden_operation_key(bind) {
                        return OperationOutcome::Fault(OperationFault::ForbiddenKey(bind.clone()));
                    }
                    self.host_calls = self.host_calls.saturating_add(1);
                    if self.host_calls > self.limits.max_host_calls {
                        return OperationOutcome::Fault(OperationFault::HostCallBudgetExceeded {
                            limit: self.limits.max_host_calls,
                        });
                    }
                    let mut evaluated_args = Vec::with_capacity(args.len());
                    for arg in args {
                        let val = match self.eval_expr(arg, None, 0) {
                            Ok(v) => v,
                            Err(fault) => return OperationOutcome::Fault(fault),
                        };
                        if let Err(fault) = self.validate_value_depth(&val, 0) {
                            return OperationOutcome::Fault(fault);
                        }
                        evaluated_args.push(val);
                    }
                    self.pending_bind = Some(bind.clone());
                    return OperationOutcome::YieldCall {
                        call: OperationHostCall {
                            library: library.clone(),
                            name: name.clone(),
                            call_kind: *call_kind,
                            args: evaluated_args,
                        },
                        machine: Box::new(self),
                    };
                }
                OperationStep::Return { value } => {
                    let result = match self.eval_expr(value, None, 0) {
                        Ok(v) => v,
                        Err(fault) => return OperationOutcome::Fault(fault),
                    };
                    if let Err(fault) = self.validate_value_depth(&result, 0) {
                        return OperationOutcome::Fault(fault);
                    }
                    let canonical_json = match result.to_canonical_json_bounded(
                        self.limits.max_output_bytes,
                        self.limits.max_value_nodes,
                    ) {
                        Ok(json) => json,
                        Err(fault) => return OperationOutcome::Fault(fault),
                    };
                    return OperationOutcome::Returned {
                        value: result,
                        canonical_json,
                    };
                }
            }
        }
    }

    fn charge_instruction(&mut self) -> Result<(), OperationFault> {
        self.instructions = self.instructions.saturating_add(1);
        if self.instructions > self.limits.max_instructions {
            return Err(OperationFault::InstructionBudgetExceeded {
                limit: self.limits.max_instructions,
            });
        }
        Ok(())
    }

    fn charge_allocation(&mut self, bytes: usize, nodes: usize) -> Result<(), OperationFault> {
        self.allocated_bytes = self.allocated_bytes.saturating_add(bytes);
        self.value_nodes = self.value_nodes.saturating_add(nodes);
        if self.allocated_bytes > self.limits.max_allocated_bytes {
            return Err(OperationFault::AllocationLimitExceeded {
                limit: self.limits.max_allocated_bytes,
                actual: self.allocated_bytes,
            });
        }
        if self.value_nodes > self.limits.max_value_nodes {
            return Err(OperationFault::ValueNodeLimitExceeded {
                limit: self.limits.max_value_nodes,
                actual: self.value_nodes,
            });
        }
        Ok(())
    }

    fn charge_expanded_value(&mut self, value: &OpValue, depth: usize) -> Result<(), OperationFault> {
        if depth > self.limits.max_depth {
            return Err(OperationFault::DepthExceeded {
                limit: self.limits.max_depth,
            });
        }
        match value {
            OpValue::Null => self.charge_allocation(4, 1),
            OpValue::Bool(_) => self.charge_allocation(5, 1),
            OpValue::Number(_) => self.charge_allocation(8, 1),
            OpValue::String(s) => self.charge_allocation(s.len().saturating_add(2), 1),
            OpValue::Array(items) => {
                self.charge_allocation(2, 1)?;
                for item in items {
                    self.charge_expanded_value(item, depth.saturating_add(1))?;
                }
                Ok(())
            }
            OpValue::Object(map) => {
                self.charge_allocation(2, 1)?;
                for (k, v) in map {
                    if is_forbidden_operation_key(k) {
                        return Err(OperationFault::ForbiddenKey(k.clone()));
                    }
                    self.charge_allocation(k.len().saturating_add(3), 0)?;
                    self.charge_expanded_value(v, depth.saturating_add(1))?;
                }
                Ok(())
            }
        }
    }

    fn validate_value_depth(&self, value: &OpValue, depth: usize) -> Result<(), OperationFault> {
        if depth > self.limits.max_depth {
            return Err(OperationFault::DepthExceeded {
                limit: self.limits.max_depth,
            });
        }
        match value {
            OpValue::Array(items) => {
                for item in items {
                    self.validate_value_depth(item, depth.saturating_add(1))?;
                }
            }
            OpValue::Object(map) => {
                for (k, v) in map {
                    if is_forbidden_operation_key(k) {
                        return Err(OperationFault::ForbiddenKey(k.clone()));
                    }
                    self.validate_value_depth(v, depth.saturating_add(1))?;
                }
            }
            OpValue::Null | OpValue::Bool(_) | OpValue::Number(_) | OpValue::String(_) => {}
        }
        Ok(())
    }

    fn resolve_path_charged(
        &mut self,
        root: &OpValue,
        path: Option<&str>,
    ) -> Result<OpValue, OperationFault> {
        match resolve_path_ref(root, path)? {
            Some(target) => {
                self.charge_expanded_value(target, 0)?;
                Ok(target.clone())
            }
            None => {
                self.charge_allocation(4, 1)?;
                Ok(OpValue::Null)
            }
        }
    }

    fn eval_expr(
        &mut self,
        expr: &OperationExpr,
        current_item: Option<&OpValue>,
        depth: usize,
    ) -> Result<OpValue, OperationFault> {
        if depth > self.limits.max_depth {
            return Err(OperationFault::DepthExceeded {
                limit: self.limits.max_depth,
            });
        }
        self.charge_instruction()?;
        let next_depth = depth.saturating_add(1);
        match expr {
            OperationExpr::Null => {
                self.charge_allocation(4, 1)?;
                Ok(OpValue::Null)
            }
            OperationExpr::Bool(b) => {
                self.charge_allocation(5, 1)?;
                Ok(OpValue::Bool(*b))
            }
            OperationExpr::Number(n) => {
                if !n.is_finite() {
                    return Err(OperationFault::TypeError("non-finite number literal".to_owned()));
                }
                self.charge_allocation(8, 1)?;
                Ok(OpValue::Number(*n))
            }
            OperationExpr::String(s) => {
                self.charge_allocation(s.len().saturating_add(2), 1)?;
                Ok(OpValue::String(s.clone()))
            }
            OperationExpr::Input { path } => {
                let measured = match resolve_path_ref(&self.input, path.as_deref())? {
                    Some(v) => {
                        let mut bytes = 0usize;
                        let mut nodes = 0usize;
                        measure_value_checked(v, 0, self.limits.max_depth, &mut bytes, &mut nodes)?;
                        Some((bytes, nodes))
                    }
                    None => None,
                };
                match measured {
                    Some((bytes, nodes)) => {
                        self.charge_allocation(bytes, nodes)?;
                        Ok(resolve_path_ref(&self.input, path.as_deref())?
                            .cloned()
                            .unwrap_or(OpValue::Null))
                    }
                    None => {
                        self.charge_allocation(4, 1)?;
                        Ok(OpValue::Null)
                    }
                }
            }
            OperationExpr::Var { name, path } => {
                if is_forbidden_operation_key(name) {
                    return Err(OperationFault::ForbiddenKey(name.clone()));
                }
                let measured = match self.vars.get(name) {
                    Some(val) => match resolve_path_ref(val, path.as_deref())? {
                        Some(target) => {
                            let mut bytes = 0usize;
                            let mut nodes = 0usize;
                            measure_value_checked(
                                target,
                                0,
                                self.limits.max_depth,
                                &mut bytes,
                                &mut nodes,
                            )?;
                            Some((bytes, nodes))
                        }
                        None => None,
                    },
                    None => None,
                };
                match measured {
                    Some((bytes, nodes)) => {
                        self.charge_allocation(bytes, nodes)?;
                        let Some(val) = self.vars.get(name) else {
                            return Ok(OpValue::Null);
                        };
                        Ok(resolve_path_ref(val, path.as_deref())?
                            .cloned()
                            .unwrap_or(OpValue::Null))
                    }
                    None => {
                        self.charge_allocation(4, 1)?;
                        Ok(OpValue::Null)
                    }
                }
            }
            OperationExpr::Item { path } => match current_item {
                Some(item) => self.resolve_path_charged(item, path.as_deref()),
                None => {
                    self.charge_allocation(4, 1)?;
                    Ok(OpValue::Null)
                }
            },
            OperationExpr::Coalesce(args) => {
                for candidate in args {
                    let val = self.eval_expr(candidate, current_item, next_depth)?;
                    if !matches!(val, OpValue::Null) {
                        return Ok(val);
                    }
                }
                Ok(OpValue::Null)
            }
            OperationExpr::If {
                cond,
                then_expr,
                else_expr,
            } => {
                let cond_val = self.eval_expr(cond, current_item, next_depth)?;
                if cond_val.is_truthy() {
                    self.eval_expr(then_expr, current_item, next_depth)
                } else {
                    self.eval_expr(else_expr, current_item, next_depth)
                }
            }
            OperationExpr::Binary { op, left, right } => {
                let l = self.eval_expr(left, current_item, next_depth)?;
                let r = self.eval_expr(right, current_item, next_depth)?;
                match op {
                    OperationBinOp::Eq => {
                        self.charge_allocation(5, 1)?;
                        Ok(OpValue::Bool(op_values_equal(&l, &r)))
                    }
                    OperationBinOp::Neq => {
                        self.charge_allocation(5, 1)?;
                        Ok(OpValue::Bool(!op_values_equal(&l, &r)))
                    }
                    OperationBinOp::Gt => {
                        let out = l.as_finite_number("gt.left")? > r.as_finite_number("gt.right")?;
                        self.charge_allocation(5, 1)?;
                        Ok(OpValue::Bool(out))
                    }
                    OperationBinOp::Gte => {
                        let out =
                            l.as_finite_number("gte.left")? >= r.as_finite_number("gte.right")?;
                        self.charge_allocation(5, 1)?;
                        Ok(OpValue::Bool(out))
                    }
                    OperationBinOp::Lt => {
                        let out = l.as_finite_number("lt.left")? < r.as_finite_number("lt.right")?;
                        self.charge_allocation(5, 1)?;
                        Ok(OpValue::Bool(out))
                    }
                    OperationBinOp::Lte => {
                        let out =
                            l.as_finite_number("lte.left")? <= r.as_finite_number("lte.right")?;
                        self.charge_allocation(5, 1)?;
                        Ok(OpValue::Bool(out))
                    }
                    OperationBinOp::Add => {
                        let res =
                            l.as_finite_number("add.left")? + r.as_finite_number("add.right")?;
                        self.charge_allocation(8, 1)?;
                        finite_result(res, "add")
                    }
                    OperationBinOp::Sub => {
                        let res =
                            l.as_finite_number("sub.left")? - r.as_finite_number("sub.right")?;
                        self.charge_allocation(8, 1)?;
                        finite_result(res, "sub")
                    }
                    OperationBinOp::Mul => {
                        let res =
                            l.as_finite_number("mul.left")? * r.as_finite_number("mul.right")?;
                        self.charge_allocation(8, 1)?;
                        finite_result(res, "mul")
                    }
                    OperationBinOp::Div => {
                        let lhs = l.as_finite_number("div.left")?;
                        let rhs = r.as_finite_number("div.right")?;
                        if rhs == 0.0 {
                            return Err(OperationFault::DivisionByZero);
                        }
                        self.charge_allocation(8, 1)?;
                        finite_result(lhs / rhs, "div")
                    }
                }
            }
            OperationExpr::Logic { op, args } => match op {
                OperationLogicOp::And => {
                    for arg in args {
                        if !self.eval_expr(arg, current_item, next_depth)?.is_truthy() {
                            self.charge_allocation(5, 1)?;
                            return Ok(OpValue::Bool(false));
                        }
                    }
                    self.charge_allocation(5, 1)?;
                    Ok(OpValue::Bool(true))
                }
                OperationLogicOp::Or => {
                    for arg in args {
                        if self.eval_expr(arg, current_item, next_depth)?.is_truthy() {
                            self.charge_allocation(5, 1)?;
                            return Ok(OpValue::Bool(true));
                        }
                    }
                    self.charge_allocation(5, 1)?;
                    Ok(OpValue::Bool(false))
                }
            },
            OperationExpr::Not(arg) => {
                let v = self.eval_expr(arg, current_item, next_depth)?;
                self.charge_allocation(5, 1)?;
                Ok(OpValue::Bool(!v.is_truthy()))
            }
            OperationExpr::Round { arg, digits } => {
                let n = self
                    .eval_expr(arg, current_item, next_depth)?
                    .as_finite_number("round.arg")?;
                let d = digits.unwrap_or(0);
                if d > 8 {
                    return Err(OperationFault::TypeError(
                        "round.digits must be in 0..=8".to_owned(),
                    ));
                }
                let factor = 10_f64.powi(i32::from(d));
                let scaled = n * factor;
                if !scaled.is_finite() {
                    return Err(OperationFault::TypeError("round overflowed finite number".to_owned()));
                }
                // Match JavaScript `Math.round` (round half toward +infinity).
                let rounded = (scaled + 0.5).floor() / factor;
                let normalized = if rounded == 0.0 { 0.0 } else { rounded };
                self.charge_allocation(8, 1)?;
                finite_result(normalized, "round")
            }
            OperationExpr::Len(arg) => {
                let val = self.eval_expr(arg, current_item, next_depth)?;
                self.charge_allocation(8, 1)?;
                match val {
                    OpValue::Array(items) => Ok(OpValue::Number(items.len() as f64)),
                    OpValue::String(s) => Ok(OpValue::Number(s.chars().count() as f64)),
                    OpValue::Object(map) => Ok(OpValue::Number(map.len() as f64)),
                    _ => Err(OperationFault::TypeError(
                        "len expects an array, string, or object".to_owned(),
                    )),
                }
            }
            OperationExpr::Sum { items, field } => {
                let list = self.eval_array(items, current_item, next_depth, "sum")?;
                let mut total = 0.0_f64;
                for entry in &list {
                    self.charge_instruction()?;
                    let target = match field.as_deref() {
                        Some(path) => resolve_path_ref(entry, Some(path))?,
                        None => Some(entry),
                    };
                    let val = target.unwrap_or(&OpValue::Null);
                    total += val.as_finite_number("sum item")?;
                    if !total.is_finite() {
                        return Err(OperationFault::TypeError("sum overflowed finite number".to_owned()));
                    }
                }
                self.charge_allocation(8, 1)?;
                Ok(OpValue::Number(if total == 0.0 { 0.0 } else { total }))
            }
            OperationExpr::CountWhere {
                items,
                field,
                equals,
            } => {
                let list = self.eval_array(items, current_item, next_depth, "count_where")?;
                if list.is_empty() {
                    self.charge_allocation(8, 1)?;
                    return Ok(OpValue::Number(0.0));
                }
                let expected = self.eval_expr(equals, current_item, next_depth)?;
                let mut count = 0usize;
                for entry in &list {
                    self.charge_instruction()?;
                    let actual = resolve_path_ref(entry, Some(field))?.unwrap_or(&OpValue::Null);
                    if op_values_equal(actual, &expected) {
                        count = count.saturating_add(1);
                    }
                }
                self.charge_allocation(8, 1)?;
                Ok(OpValue::Number(count as f64))
            }
            OperationExpr::Filter { items, where_expr } => {
                let list = self.eval_array(items, current_item, next_depth, "filter")?;
                self.charge_allocation(2, 1)?;
                let mut out = Vec::new();
                for entry in list {
                    self.charge_instruction()?;
                    let keep = self.eval_expr(where_expr, Some(&entry), next_depth)?;
                    if keep.is_truthy() {
                        out.push(entry);
                    }
                }
                Ok(OpValue::Array(out))
            }
            OperationExpr::Project { items, fields } => {
                let list = self.eval_array(items, current_item, next_depth, "project")?;
                self.charge_allocation(2, 1)?;
                let mut out = Vec::with_capacity(list.len());
                for entry in &list {
                    self.charge_instruction()?;
                    self.charge_allocation(2, 1)?;
                    let mut map = BTreeMap::new();
                    for (k, field_expr) in fields {
                        if is_forbidden_operation_key(k) {
                            return Err(OperationFault::ForbiddenKey(k.clone()));
                        }
                        self.charge_allocation(k.len().saturating_add(3), 0)?;
                        let val = self.eval_expr(field_expr, Some(entry), next_depth)?;
                        map.insert(k.clone(), val);
                    }
                    out.push(OpValue::Object(map));
                }
                let projected = OpValue::Array(out);
                self.validate_value_depth(&projected, 0)?;
                Ok(projected)
            }
            OperationExpr::SortBy { items, field, dir } => {
                let list = self.eval_array(items, current_item, next_depth, "sort_by")?;
                self.charge_allocation(2, 1)?;
                let mut keyed: Vec<(OpValue, OpValue)> = Vec::with_capacity(list.len());
                for entry in list {
                    self.charge_instruction()?;
                    let key = self.resolve_path_charged(&entry, Some(field))?;
                    keyed.push((key, entry));
                }
                let desc = matches!(dir, Some(OperationSortDir::Desc));
                keyed.sort_by(|(a, _), (b, _)| {
                    let ord = cmp_op_values(a, b);
                    if desc { ord.reverse() } else { ord }
                });
                Ok(OpValue::Array(
                    keyed.into_iter().map(|(_, item)| item).collect(),
                ))
            }
            OperationExpr::Array(items) => {
                if items.len() > self.limits.max_collection_items {
                    return Err(OperationFault::CollectionLimitExceeded {
                        limit: self.limits.max_collection_items,
                        actual: items.len(),
                    });
                }
                self.charge_allocation(2, 1)?;
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.eval_expr(item, current_item, next_depth)?);
                }
                let arr = OpValue::Array(out);
                self.validate_value_depth(&arr, 0)?;
                Ok(arr)
            }
            OperationExpr::Object(fields) => {
                self.charge_allocation(2, 1)?;
                let mut map = BTreeMap::new();
                for (k, field_expr) in fields {
                    if is_forbidden_operation_key(k) {
                        return Err(OperationFault::ForbiddenKey(k.clone()));
                    }
                    self.charge_allocation(k.len().saturating_add(3), 0)?;
                    let val = self.eval_expr(field_expr, current_item, next_depth)?;
                    map.insert(k.clone(), val);
                }
                let obj = OpValue::Object(map);
                self.validate_value_depth(&obj, 0)?;
                Ok(obj)
            }
        }
    }

    fn eval_array(
        &mut self,
        expr: &OperationExpr,
        current_item: Option<&OpValue>,
        depth: usize,
        label: &str,
    ) -> Result<Vec<OpValue>, OperationFault> {
        let val = self.eval_expr(expr, current_item, depth)?;
        let OpValue::Array(items) = val else {
            return Err(OperationFault::TypeError(format!(
                "{label} expects an array"
            )));
        };
        if items.len() > self.limits.max_collection_items {
            return Err(OperationFault::CollectionLimitExceeded {
                limit: self.limits.max_collection_items,
                actual: items.len(),
            });
        }
        Ok(items)
    }
}

fn finite_result(n: f64, label: &str) -> Result<OpValue, OperationFault> {
    if !n.is_finite() {
        return Err(OperationFault::TypeError(format!(
            "{label} produced non-finite number"
        )));
    }
    Ok(OpValue::Number(if n == 0.0 { 0.0 } else { n }))
}

fn measure_value_checked(
    value: &OpValue,
    depth: usize,
    max_depth: usize,
    bytes: &mut usize,
    nodes: &mut usize,
) -> Result<(), OperationFault> {
    if depth > max_depth {
        return Err(OperationFault::DepthExceeded { limit: max_depth });
    }
    match value {
        OpValue::Null => {
            *bytes = bytes.saturating_add(4);
            *nodes = nodes.saturating_add(1);
        }
        OpValue::Bool(_) => {
            *bytes = bytes.saturating_add(5);
            *nodes = nodes.saturating_add(1);
        }
        OpValue::Number(_) => {
            *bytes = bytes.saturating_add(8);
            *nodes = nodes.saturating_add(1);
        }
        OpValue::String(s) => {
            *bytes = bytes.saturating_add(s.len().saturating_add(2));
            *nodes = nodes.saturating_add(1);
        }
        OpValue::Array(items) => {
            *bytes = bytes.saturating_add(2);
            *nodes = nodes.saturating_add(1);
            for item in items {
                measure_value_checked(item, depth.saturating_add(1), max_depth, bytes, nodes)?;
            }
        }
        OpValue::Object(map) => {
            *bytes = bytes.saturating_add(2);
            *nodes = nodes.saturating_add(1);
            for (k, v) in map {
                if is_forbidden_operation_key(k) {
                    return Err(OperationFault::ForbiddenKey(k.clone()));
                }
                *bytes = bytes.saturating_add(k.len().saturating_add(3));
                measure_value_checked(v, depth.saturating_add(1), max_depth, bytes, nodes)?;
            }
        }
    }
    Ok(())
}

fn resolve_path_ref<'a>(
    root: &'a OpValue,
    path: Option<&str>,
) -> Result<Option<&'a OpValue>, OperationFault> {
    let Some(path) = path else {
        return Ok(Some(root));
    };
    let mut current = root;
    for seg in path.split('.') {
        if is_forbidden_operation_key(seg) {
            return Err(OperationFault::ForbiddenKey(seg.to_owned()));
        }
        match current {
            OpValue::Object(map) => match map.get(seg) {
                Some(next) => current = next,
                None => return Ok(None),
            },
            OpValue::Array(items) => {
                let Ok(idx) = seg.parse::<usize>() else {
                    return Ok(None);
                };
                match items.get(idx) {
                    Some(next) => current = next,
                    None => return Ok(None),
                }
            }
            _ => return Ok(None),
        }
    }
    Ok(Some(current))
}

fn op_values_equal(a: &OpValue, b: &OpValue) -> bool {
    match (a, b) {
        (OpValue::Null, OpValue::Null) => true,
        (OpValue::Bool(x), OpValue::Bool(y)) => x == y,
        (OpValue::Number(x), OpValue::Number(y)) => x == y,
        (OpValue::String(x), OpValue::String(y)) => x == y,
        (OpValue::Array(xs), OpValue::Array(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys.iter()).all(|(x, y)| op_values_equal(x, y))
        }
        (OpValue::Object(xm), OpValue::Object(ym)) => {
            xm.len() == ym.len()
                && xm
                    .iter()
                    .zip(ym.iter())
                    .all(|((kx, vx), (ky, vy))| kx == ky && op_values_equal(vx, vy))
        }
        _ => false,
    }
}

fn cmp_op_values(a: &OpValue, b: &OpValue) -> Ordering {
    match (a, b) {
        (OpValue::Null, OpValue::Null) => Ordering::Equal,
        (OpValue::Null, _) => Ordering::Less,
        (_, OpValue::Null) => Ordering::Greater,
        (OpValue::Bool(x), OpValue::Bool(y)) => x.cmp(y),
        (OpValue::Number(x), OpValue::Number(y)) => x.total_cmp(y),
        (OpValue::String(x), OpValue::String(y)) => x.cmp(y),
        _ => kind_rank(a).cmp(&kind_rank(b)),
    }
}

fn kind_rank(val: &OpValue) -> u8 {
    match val {
        OpValue::Null => 0,
        OpValue::Bool(_) => 1,
        OpValue::Number(_) => 2,
        OpValue::String(_) => 3,
        OpValue::Array(_) => 4,
        OpValue::Object(_) => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(pairs: Vec<(&str, OpValue)>) -> OpValue {
        let mut map = BTreeMap::new();
        for (k, v) in pairs {
            map.insert(k.to_owned(), v);
        }
        OpValue::Object(map)
    }

    #[test]
    fn runs_resumable_read_operation_with_sort_sum_round_and_count_where() {
        let program = OperationProgram {
            version: 1,
            entrypoint: "ops/summarize_splits".to_owned(),
            steps: vec![
                OperationStep::Call {
                    bind: "detail".to_owned(),
                    library: "acme/experiments".to_owned(),
                    name: "get".to_owned(),
                    call_kind: OperationCallKind::Read,
                    args: vec![
                        OperationExpr::Var {
                            name: "scope".to_owned(),
                            path: Some("draft_head".to_owned()),
                        },
                        OperationExpr::Input {
                            path: Some("experiment_id".to_owned()),
                        },
                    ],
                },
                OperationStep::If {
                    cond: OperationExpr::Binary {
                        op: OperationBinOp::Eq,
                        left: Box::new(OperationExpr::Var {
                            name: "detail".to_owned(),
                            path: None,
                        }),
                        right: Box::new(OperationExpr::Null),
                    },
                    then_steps: vec![OperationStep::Return {
                        value: OperationExpr::Object(vec![("found".to_owned(), OperationExpr::Bool(false))]),
                    }],
                    else_steps: None,
                },
                OperationStep::Let {
                    bind: "sorted".to_owned(),
                    value: OperationExpr::SortBy {
                        items: Box::new(OperationExpr::Var {
                            name: "detail".to_owned(),
                            path: Some("variants".to_owned()),
                        }),
                        field: "id".to_owned(),
                        dir: Some(OperationSortDir::Asc),
                    },
                },
                OperationStep::Let {
                    bind: "total".to_owned(),
                    value: OperationExpr::Round {
                        arg: Box::new(OperationExpr::Sum {
                            items: Box::new(OperationExpr::Var {
                                name: "sorted".to_owned(),
                                path: None,
                            }),
                            field: Some("percentage".to_owned()),
                        }),
                        digits: Some(2),
                    },
                },
                OperationStep::Return {
                    value: OperationExpr::Object(vec![
                        ("found".to_owned(), OperationExpr::Bool(true)),
                        (
                            "total".to_owned(),
                            OperationExpr::Var {
                                name: "total".to_owned(),
                                path: None,
                            },
                        ),
                        (
                            "holdouts".to_owned(),
                            OperationExpr::CountWhere {
                                items: Box::new(OperationExpr::Var {
                                    name: "sorted".to_owned(),
                                    path: None,
                                }),
                                field: "is_holdout".to_owned(),
                                equals: Box::new(OperationExpr::Bool(true)),
                            },
                        ),
                        (
                            "variants".to_owned(),
                            OperationExpr::Project {
                                items: Box::new(OperationExpr::Var {
                                    name: "sorted".to_owned(),
                                    path: None,
                                }),
                                fields: vec![(
                                    "id".to_owned(),
                                    OperationExpr::Item {
                                        path: Some("id".to_owned()),
                                    },
                                )],
                            },
                        ),
                    ]),
                },
            ],
        };

        let mut vars = BTreeMap::new();
        vars.insert("scope".to_owned(), obj(vec![("draft_head", OpValue::Number(3.0))]));
        let input = obj(vec![("experiment_id", OpValue::String("expt_1".to_owned()))]);

        let outcome = OperationMachine::start(&program, input, vars, OperationLimits::default());
        let (call, machine) = match outcome {
            OperationOutcome::YieldCall { call, machine } => (call, machine),
            other => panic!("expected YieldCall, got {other:?}"),
        };
        assert_eq!(call.library, "acme/experiments");
        assert_eq!(call.name, "get");
        assert_eq!(call.call_kind, OperationCallKind::Read);
        assert_eq!(
            call.args,
            vec![OpValue::Number(3.0), OpValue::String("expt_1".to_owned())]
        );

        let host_reply = obj(vec![(
            "variants",
            OpValue::Array(vec![
                obj(vec![
                    ("id", OpValue::String("v_b".to_owned())),
                    ("percentage", OpValue::Number(66.666)),
                    ("is_holdout", OpValue::Bool(false)),
                ]),
                obj(vec![
                    ("id", OpValue::String("v_a".to_owned())),
                    ("percentage", OpValue::Number(33.334)),
                    ("is_holdout", OpValue::Bool(true)),
                ]),
            ]),
        )]);
        let finished = machine.resume(host_reply);
        match finished {
            OperationOutcome::Returned { canonical_json, .. } => {
                assert_eq!(
                    canonical_json,
                    "{\"found\":true,\"holdouts\":1,\"total\":100,\"variants\":[{\"id\":\"v_a\"},{\"id\":\"v_b\"}]}"
                );
            }
            other => panic!("expected Returned, got {other:?}"),
        }
    }

    #[test]
    fn enforces_host_call_and_output_and_forbidden_key_limits() {
        let too_many_calls = OperationProgram {
            version: 1,
            entrypoint: "ops/calls".to_owned(),
            steps: vec![
                OperationStep::Call {
                    bind: "a".to_owned(),
                    library: "acme/x".to_owned(),
                    name: "get".to_owned(),
                    call_kind: OperationCallKind::Read,
                    args: vec![],
                },
                OperationStep::Call {
                    bind: "b".to_owned(),
                    library: "acme/x".to_owned(),
                    name: "get".to_owned(),
                    call_kind: OperationCallKind::Read,
                    args: vec![],
                },
                OperationStep::Return { value: OperationExpr::Null },
            ],
        };
        let limits = OperationLimits {
            max_host_calls: 1,
            ..OperationLimits::default()
        };
        let first = OperationMachine::start(&too_many_calls, obj(vec![]), BTreeMap::new(), limits);
        let machine = match first {
            OperationOutcome::YieldCall { machine, .. } => machine,
            other => panic!("expected first YieldCall, got {other:?}"),
        };
        let second = machine.resume(OpValue::Null);
        assert_eq!(
            second,
            OperationOutcome::Fault(OperationFault::HostCallBudgetExceeded { limit: 1 })
        );

        let forbidden_prog = OperationProgram {
            version: 1,
            entrypoint: "ops/bad".to_owned(),
            steps: vec![OperationStep::Return {
                value: OperationExpr::Object(vec![(
                    "__proto__".to_owned(),
                    OperationExpr::Bool(true),
                )]),
            }],
        };
        let res = OperationMachine::start(
            &forbidden_prog,
            obj(vec![]),
            BTreeMap::new(),
            OperationLimits::default(),
        );
        assert_eq!(
            res,
            OperationOutcome::Fault(OperationFault::ForbiddenKey("__proto__".to_owned()))
        );

        let big_out = OperationProgram {
            version: 1,
            entrypoint: "ops/big".to_owned(),
            steps: vec![OperationStep::Return {
                value: OperationExpr::String("x".repeat(200)),
            }],
        };
        let tiny_out_limits = OperationLimits {
            max_output_bytes: 64,
            ..OperationLimits::default()
        };
        assert!(matches!(
            OperationMachine::start(&big_out, obj(vec![]), BTreeMap::new(), tiny_out_limits),
            OperationOutcome::Fault(OperationFault::OutputByteLimitExceeded { limit: 64, .. })
        ));

        // Projecting a large input string across many rows into a host call must fail
        // incrementally with AllocationLimitExceeded before cloning past budget.
        let amplify_prog = OperationProgram {
            version: 1,
            entrypoint: "ops/amplify".to_owned(),
            steps: vec![
                OperationStep::Call {
                    bind: "res".to_owned(),
                    library: "acme/svc".to_owned(),
                    name: "send".to_owned(),
                    call_kind: OperationCallKind::Send,
                    args: vec![OperationExpr::Project {
                        items: Box::new(OperationExpr::Input {
                            path: Some("rows".to_owned()),
                        }),
                        fields: vec![(
                            "copy".to_owned(),
                            OperationExpr::Input {
                                path: Some("big".to_owned()),
                            },
                        )],
                    }],
                },
                OperationStep::Return {
                    value: OperationExpr::Var {
                        name: "res".to_owned(),
                        path: None,
                    },
                },
            ],
        };
        let rows = OpValue::Array((0..20).map(|i| OpValue::Number(i as f64)).collect());
        let amplify_input = obj(vec![
            ("rows", rows),
            ("big", OpValue::String("A".repeat(256))),
        ]);
        let tight_alloc = OperationLimits {
            max_allocated_bytes: 1_500,
            ..OperationLimits::default()
        };
        assert!(matches!(
            OperationMachine::start(&amplify_prog, amplify_input, BTreeMap::new(), tight_alloc),
            OperationOutcome::Fault(OperationFault::AllocationLimitExceeded { limit: 1_500, .. })
        ));

        // Constructing nested arrays deeper than max_depth must fail with DepthExceeded.
        let deep_prog = OperationProgram {
            version: 1,
            entrypoint: "ops/deep".to_owned(),
            steps: vec![OperationStep::Return {
                value: OperationExpr::Array(vec![OperationExpr::Array(vec![
                    OperationExpr::Array(vec![OperationExpr::Number(1.0)]),
                ])]),
            }],
        };
        let shallow_limits = OperationLimits {
            max_depth: 2,
            ..OperationLimits::default()
        };
        assert_eq!(
            OperationMachine::start(&deep_prog, obj(vec![]), BTreeMap::new(), shallow_limits),
            OperationOutcome::Fault(OperationFault::DepthExceeded { limit: 2 })
        );

        // CountWhere on an empty array must return 0 without evaluating `equals`.
        let empty_cw = OperationProgram {
            version: 1,
            entrypoint: "ops/cw".to_owned(),
            steps: vec![OperationStep::Return {
                value: OperationExpr::CountWhere {
                    items: Box::new(OperationExpr::Array(vec![])),
                    field: "n".to_owned(),
                    equals: Box::new(OperationExpr::Binary {
                        op: OperationBinOp::Div,
                        left: Box::new(OperationExpr::Number(1.0)),
                        right: Box::new(OperationExpr::Number(0.0)),
                    }),
                },
            }],
        };
        assert!(matches!(
            OperationMachine::start(&empty_cw, obj(vec![]), BTreeMap::new(), OperationLimits::default()),
            OperationOutcome::Returned { value: OpValue::Number(n), .. } if n == 0.0
        ));

        // Computed scalar results (`add`) must be charged against value-node and byte budgets.
        let add_prog = OperationProgram {
            version: 1,
            entrypoint: "ops/add".to_owned(),
            steps: vec![
                OperationStep::Let {
                    bind: "result".to_owned(),
                    value: OperationExpr::Binary {
                        op: OperationBinOp::Add,
                        left: Box::new(OperationExpr::Number(1.0)),
                        right: Box::new(OperationExpr::Number(2.0)),
                    },
                },
                OperationStep::Return {
                    value: OperationExpr::Object(vec![]),
                },
            ],
        };
        let tight_nodes = OperationLimits {
            max_value_nodes: 4,
            max_allocated_bytes: 20,
            ..OperationLimits::default()
        };
        assert!(matches!(
            OperationMachine::start(&add_prog, obj(vec![]), BTreeMap::new(), tight_nodes),
            OperationOutcome::Fault(
                OperationFault::AllocationLimitExceeded { .. }
                    | OperationFault::ValueNodeLimitExceeded { .. }
            )
        ));
    }
}
