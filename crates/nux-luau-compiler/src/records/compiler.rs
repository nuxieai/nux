use crate::enums::global::Global;
use crate::enums::table_constant_kind::TableConstantKind;
use crate::records::builtin_ast_types::BuiltinAstTypes;
use crate::records::capture::Capture;
use crate::records::compile_options::ResolvedCompileOptions;
use crate::records::constant::{ConstStringPool, Constant};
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
use nux_luau_ast::arena::{AstArena, LocalId};
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_expr_table::AstExprTable;
use nux_luau_ast::records::ast_local::AstLocal;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_bytecode_type::LuauBytecodeType;
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

/// Zero-sized sentinel returned on fatal compile error.
///
/// The actual `CompileError` is stored in `Compiler::error` so recursive
/// compiler frames return a compact, `Copy`, `Drop`-free `Result<T, CompileAbort>`
/// instead of carrying a 56-byte `CompileError` on every stack frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompileAbort;

#[derive(Debug)]
pub struct Compiler<'a, 'enc> {
    pub(crate) error: Option<crate::records::compile_error::CompileError>,
    pub bytecode: &'a mut BytecodeBuilder<'enc>,
    pub(crate) options: &'a ResolvedCompileOptions<'a>,
    pub(crate) arena: &'a AstArena,
    pub functions: DenseHashMap<*mut AstExprFunction, Function>,
    pub locals: DenseHashMap<LocalId, Local>,
    pub globals: DenseHashMap<AstName, Global>,
    pub variables: DenseHashMap<LocalId, Variable>,
    pub constants: DenseHashMap<*mut AstExpr, Constant>,
    pub locstants: DenseHashMap<LocalId, Constant>,
    pub(crate) const_strings: ConstStringPool<'a>,
    pub table_constants: DenseHashMap<LocalId, TableConstantKind>,
    pub table_shapes: DenseHashMap<*mut AstExprTable, TableShape>,
    pub builtins: DenseHashMap<*mut AstExprCall, i32>,
    pub userdata_types: DenseHashMap<AstName, u8>,
    pub function_types: DenseHashMap<*mut AstExprFunction, Vec<u8>>,
    pub local_types: DenseHashMap<LocalId, LuauBytecodeType>,
    pub expr_types: DenseHashMap<*mut AstExpr, LuauBytecodeType>,
    pub class_locals: DenseHashMap<AstName, LocalId>,
    pub inline_builtins: DenseHashMap<*mut AstExprCall, i32>,
    pub inline_builtins_backup: DenseHashMap<*mut AstExprCall, i32>,
    pub expr_changes: Vec<crate::records::expr_constant_change::ExprConstantChange>,
    pub local_changes: Vec<crate::records::local_constant_change::LocalConstantChange>,
    pub builtin_types: BuiltinAstTypes,
    pub names: &'a mut AstNameTable,
    pub exports: Exports,
    pub builtins_fold: bool,
    pub builtins_fold_library_k: DenseHashSet<AstName>,
    pub reg_top: u32,
    pub stack_size: u32,
    pub arg_count: usize,
    pub has_loops: bool,
    pub has_multi_ret: bool,
    pub current_function: *mut AstExprFunction,
    pub block_depth: usize,
    pub getfenv_used: bool,
    pub setfenv_used: bool,
    pub local_stack: Vec<LocalId>,
    pub upvals: Vec<LocalId>,
    pub loop_jumps: Vec<LoopJump>,
    pub loops: Vec<Loop>,
    pub inline_frames: Vec<InlineFrame>,
    pub captures: Vec<Capture>,
}

impl Compiler<'_, '_> {
    #[inline]
    pub(crate) fn local(&self, id: LocalId) -> Option<&AstLocal> {
        if id == self.exports.export_table_local_id {
            Some(&self.exports.export_table_local)
        } else {
            self.arena.local(id)
        }
    }

    #[inline(always)]
    pub(crate) fn push_reg_scope_top(&mut self, top: u32) -> u32 {
        assert!(top <= self.reg_top);
        let old_top = self.reg_top;
        self.reg_top = top;
        old_top
    }

    #[cold]
    pub(crate) fn abort_compile(
        &mut self,
        location: nux_luau_ast::records::location::Location,
        args: core::fmt::Arguments<'_>,
    ) -> CompileAbort {
        self.error.get_or_insert_with(|| {
            crate::records::compile_error::CompileError::from_args(location, args)
        });
        CompileAbort
    }

    #[cold]
    pub(crate) fn abort_with_error(
        &mut self,
        error: crate::records::compile_error::CompileError,
    ) -> CompileAbort {
        self.error.get_or_insert(error);
        CompileAbort
    }

    #[cold]
    pub(crate) fn take_error(&mut self) -> crate::records::compile_error::CompileError {
        self.error.take().unwrap_or_else(|| {
            crate::records::compile_error::CompileError::new(
                nux_luau_ast::records::location::Location::default(),
                String::from("compilation failed"),
            )
        })
    }
}
