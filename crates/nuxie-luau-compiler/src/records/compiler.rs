use crate::enums::global::Global;
use crate::enums::table_constant_kind::TableConstantKind;
use crate::records::builtin_ast_types::BuiltinAstTypes;
use crate::records::capture::Capture;
use crate::records::constant::Constant;
use crate::records::exports::Exports;
use crate::records::function::Function;
use crate::records::inline_frame::InlineFrame;
use crate::records::local::Local;
use crate::records::loop_jump::LoopJump;
use crate::records::r#loop::Loop;
use crate::records::table_shape::TableShape;
use crate::records::variable::Variable;
use alloc::string::String;
use alloc::vec::Vec;
use nuxie_luau_ast::records::ast_expr::AstExpr;
use nuxie_luau_ast::records::ast_expr_call::AstExprCall;
use nuxie_luau_ast::records::ast_expr_function::AstExprFunction;
use nuxie_luau_ast::records::ast_expr_table::AstExprTable;
use nuxie_luau_ast::records::ast_local::AstLocal;
use nuxie_luau_ast::records::ast_name::AstName;
use nuxie_luau_ast::records::ast_name_table::AstNameTable;
use nuxie_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nuxie_luau_common::enums::luau_bytecode_type::LuauBytecodeType;
use nuxie_luau_common::records::dense_hash_map::DenseHashMap;

#[derive(Debug)]
pub struct Compiler {
    pub bytecode: *mut BytecodeBuilder,
    pub options: crate::records::compile_options::CompileOptions,
    pub functions: DenseHashMap<*mut AstExprFunction, Function>,
    pub locals: DenseHashMap<*mut AstLocal, Local>,
    pub globals: DenseHashMap<AstName, Global>,
    pub variables: DenseHashMap<*mut AstLocal, Variable>,
    pub constants: DenseHashMap<*mut AstExpr, Constant>,
    pub locstants: DenseHashMap<*mut AstLocal, Constant>,
    pub table_constants: DenseHashMap<*mut AstLocal, TableConstantKind>,
    pub table_shapes: DenseHashMap<*mut AstExprTable, TableShape>,
    pub builtins: DenseHashMap<*mut AstExprCall, i32>,
    pub userdata_types: DenseHashMap<AstName, u8>,
    pub function_types: DenseHashMap<*mut AstExprFunction, String>,
    pub local_types: DenseHashMap<*mut AstLocal, LuauBytecodeType>,
    pub expr_types: DenseHashMap<*mut AstExpr, LuauBytecodeType>,
    pub class_locals: DenseHashMap<AstName, *mut AstLocal>,
    pub inline_builtins: DenseHashMap<*mut AstExprCall, i32>,
    pub inline_builtins_backup: DenseHashMap<*mut AstExprCall, i32>,
    pub expr_changes: Vec<crate::records::expr_constant_change::ExprConstantChange>,
    pub local_changes: Vec<crate::records::local_constant_change::LocalConstantChange>,
    pub builtin_types: BuiltinAstTypes,
    pub names: *mut AstNameTable,
    pub exports: Exports,
    pub builtins_fold: *const DenseHashMap<*mut AstExprCall, i32>,
    pub builtins_fold_library_k: bool,
    pub reg_top: u32,
    pub stack_size: u32,
    pub arg_count: usize,
    pub has_loops: bool,
    pub has_multi_ret: bool,
    pub current_function: *mut AstExprFunction,
    pub block_depth: usize,
    pub getfenv_used: bool,
    pub setfenv_used: bool,
    pub local_stack: Vec<*mut AstLocal>,
    pub upvals: Vec<*mut AstLocal>,
    pub loop_jumps: Vec<LoopJump>,
    pub loops: Vec<Loop>,
    pub inline_frames: Vec<InlineFrame>,
    pub captures: Vec<Capture>,
}
