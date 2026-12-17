//! AST visitor dispatch — the faithful Rust form of Luau's virtual
//! `AstNode::visit(AstVisitor*)` traversal (`Ast/src/Ast.cpp`).
//!
//! In C++ each concrete node overrides `visit(AstVisitor*)`: it calls the typed
//! `visitor->visit(this)` (compile-time overload on `this`'s static type) and,
//! if that returns `true`, recurses into its children with `child->visit(v)` —
//! a *virtual* call dispatched on the child's dynamic type.
//!
//! Rust has no vtable here (legacy nodes are thin `*mut AstExpr` etc. while
//! migrated nodes live in [`AstArena`]), so the per-node override becomes
//! `impl AstVisitable for X`, and virtual recursion passes `&AstArena` through
//! the `*_visit` dispatch functions below.

use crate::arena::{AstArena, AttrId, GenericTypeId, GenericTypePackId, TypeId, TypePackId};
use crate::functions::visit_type_or_pack_array::visit_type_or_pack_array;
use crate::records::ast_attr::AstAttr;
use crate::records::ast_class_method::AstClassMethod;
use crate::records::ast_class_property::AstClassProperty;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_binary::AstExprBinary;
use crate::records::ast_expr_call::AstExprCall;
use crate::records::ast_expr_constant_bool::AstExprConstantBool;
use crate::records::ast_expr_constant_integer::AstExprConstantInteger;
use crate::records::ast_expr_constant_nil::AstExprConstantNil;
use crate::records::ast_expr_constant_number::AstExprConstantNumber;
use crate::records::ast_expr_constant_string::AstExprConstantString;
use crate::records::ast_expr_error::AstExprError;
use crate::records::ast_expr_function::AstExprFunction;
use crate::records::ast_expr_global::AstExprGlobal;
use crate::records::ast_expr_group::AstExprGroup;
use crate::records::ast_expr_if_else::AstExprIfElse;
use crate::records::ast_expr_index_expr::AstExprIndexExpr;
use crate::records::ast_expr_index_name::AstExprIndexName;
use crate::records::ast_expr_instantiate::AstExprInstantiate;
use crate::records::ast_expr_interp_string::AstExprInterpString;
use crate::records::ast_expr_local::AstExprLocal;
use crate::records::ast_expr_table::AstExprTable;
use crate::records::ast_expr_type_assertion::AstExprTypeAssertion;
use crate::records::ast_expr_unary::AstExprUnary;
use crate::records::ast_expr_varargs::AstExprVarargs;
use crate::records::ast_generic_type::AstGenericType;
use crate::records::ast_generic_type_pack::AstGenericTypePack;
use crate::records::ast_stat_assign::AstStatAssign;
use crate::records::ast_stat_block::AstStatBlock;
use crate::records::ast_stat_break::AstStatBreak;
use crate::records::ast_stat_class::AstStatClass;
use crate::records::ast_stat_compound_assign::AstStatCompoundAssign;
use crate::records::ast_stat_continue::AstStatContinue;
use crate::records::ast_stat_declare_extern_type::AstStatDeclareExternType;
use crate::records::ast_stat_declare_function::AstStatDeclareFunction;
use crate::records::ast_stat_declare_global::AstStatDeclareGlobal;
use crate::records::ast_stat_error::AstStatError;
use crate::records::ast_stat_expr::AstStatExpr;
use crate::records::ast_stat_for::AstStatFor;
use crate::records::ast_stat_for_in::AstStatForIn;
use crate::records::ast_stat_function::AstStatFunction;
use crate::records::ast_stat_if::AstStatIf;
use crate::records::ast_stat_local::AstStatLocal;
use crate::records::ast_stat_local_function::AstStatLocalFunction;
use crate::records::ast_stat_repeat::AstStatRepeat;
use crate::records::ast_stat_return::AstStatReturn;
use crate::records::ast_stat_type_alias::AstStatTypeAlias;
use crate::records::ast_stat_type_function::AstStatTypeFunction;
use crate::records::ast_stat_while::AstStatWhile;
use crate::records::ast_type::AstTypeKind;
use crate::records::ast_type_pack::AstTypePackKind;
use crate::records::ast_visitor::AstVisitor;
use nux_luau_common::records::variant::Variant2;

// `block->visit(visitor)` where the static type is already `AstStatBlock` —
// C++ calls the override directly (no virtual dispatch needed), so route to
// the node's own `visit` impl rather than the class-index dispatcher.
//
// `arena` must be the `AstArena` produced by the same parse as `this` (with
// its legacy `Allocator` still live while raw-pointer AST fields remain).
#[allow(non_snake_case)]
pub fn ast_stat_block_visit(arena: &AstArena, this: &AstStatBlock, visitor: &mut dyn AstVisitor) {
    this.visit(arena, visitor);
}

/// Safe attribute visit dispatch through [`AstArena`].
pub fn ast_attr_visit(arena: &AstArena, attr: AttrId, visitor: &mut dyn AstVisitor) {
    if let Some(attr_node) = arena.attr(attr) {
        attr_node.visit(arena, visitor);
    }
}

/// Safe generic type parameter visit dispatch through [`AstArena`].
pub fn ast_generic_type_visit(
    arena: &AstArena,
    generic: GenericTypeId,
    visitor: &mut dyn AstVisitor,
) {
    if let Some(generic_node) = arena.generic_type(generic) {
        generic_node.visit(arena, visitor);
    }
}

/// Safe generic type pack parameter visit dispatch through [`AstArena`].
pub fn ast_generic_type_pack_visit(
    arena: &AstArena,
    generic: GenericTypePackId,
    visitor: &mut dyn AstVisitor,
) {
    if let Some(generic_node) = arena.generic_type_pack(generic) {
        generic_node.visit(arena, visitor);
    }
}

/// C++ `AstX::visit(AstVisitor*)` override. Implemented once per concrete node
/// by that node's `visit` method item. `&self` is enough — `visit` never mutates
/// the node (it only feeds `self` to the visitor and recurses).
///
/// Callers must pass the [`AstArena`] produced by the same parse as `self`.
pub trait AstVisitable {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor);
}

/// `expr->visit(visitor)` where `expr` is a base `*mut AstExpr` — dispatch to the
/// concrete override by RTTI class index.
///
/// # Safety
/// `expr` must be null or point to a live `AstExpr`-prefixed node from the same
/// parse as `arena`, and that parse's legacy `Allocator` must remain live.
pub unsafe fn ast_expr_visit(
    arena: &AstArena,
    expr: *mut crate::records::ast_expr::AstExpr,
    visitor: &mut dyn AstVisitor,
) {
    dispatch_node(
        arena,
        expr as *mut crate::records::ast_node::AstNode,
        visitor,
    );
}

/// `stat->visit(visitor)` for a base `*mut AstStat`.
///
/// # Safety
/// `stat` must be null or point to a live `AstStat`-prefixed node.
pub unsafe fn ast_stat_visit(
    arena: &AstArena,
    stat: *mut crate::records::ast_stat::AstStat,
    visitor: &mut dyn AstVisitor,
) {
    dispatch_node(
        arena,
        stat as *mut crate::records::ast_node::AstNode,
        visitor,
    );
}

/// Exhaustive type visit dispatch through [`AstArena`].
///
/// Callers must pass the [`AstArena`] produced by the same parse (with its
/// legacy `Allocator` still live while `AstTypeTypeof::expr` remains a raw
/// pointer).
pub fn ast_type_visit(arena: &AstArena, ty: TypeId, visitor: &mut dyn AstVisitor) {
    let Some(node) = arena.type_node(ty) else {
        return;
    };
    match &node.kind {
        AstTypeKind::Reference(ref_id) => {
            if let Some(ref_node) = arena.type_reference(*ref_id) {
                if visitor.visit_type_reference(node, ref_node) {
                    visit_type_or_pack_array(arena, visitor, ref_node.parameters);
                }
            }
        }
        AstTypeKind::Table(table_node) => {
            if visitor.visit_type_table(node, table_node) {
                for prop in arena.table_props(table_node.props) {
                    ast_type_visit(arena, prop.r#type, visitor);
                }
                if let Some(indexer) = arena.table_indexer(table_node.indexer) {
                    ast_type_visit(arena, indexer.index_type, visitor);
                    ast_type_visit(arena, indexer.result_type, visitor);
                }
            }
        }
        AstTypeKind::Function(fn_id) => {
            if let Some(fn_node) = arena.type_function(*fn_id) {
                if visitor.visit_type_function(node, fn_node) {
                    crate::functions::visit_type_list::visit_type_list(
                        arena,
                        visitor,
                        &fn_node.arg_types,
                    );
                    if fn_node.return_types.is_some() {
                        ast_type_pack_visit(arena, fn_node.return_types, visitor);
                    }
                }
            }
        }
        AstTypeKind::Typeof(typeof_node) => {
            if visitor.visit_type_typeof(node, typeof_node) {
                unsafe {
                    ast_expr_visit(arena, typeof_node.expr, visitor);
                }
            }
        }
        AstTypeKind::Optional(opt_node) => {
            if visitor.visit_type_optional(node, opt_node) {
                ast_type_visit(arena, opt_node.type_, visitor);
            }
        }
        AstTypeKind::Union(union_node) => {
            if visitor.visit_type_union(node, union_node) {
                for &type_id in arena.types(union_node.types) {
                    ast_type_visit(arena, type_id, visitor);
                }
            }
        }
        AstTypeKind::Intersection(inter_node) => {
            if visitor.visit_type_intersection(node, inter_node) {
                for &type_id in arena.types(inter_node.types) {
                    ast_type_visit(arena, type_id, visitor);
                }
            }
        }
        AstTypeKind::SingletonBool(bool_node) => {
            visitor.visit_type_singleton_bool(node, bool_node);
        }
        AstTypeKind::SingletonString(str_node) => {
            visitor.visit_type_singleton_string(node, str_node);
        }
        AstTypeKind::Group(group_node) => {
            if visitor.visit_type_group(node, group_node) {
                ast_type_visit(arena, group_node.type_, visitor);
            }
        }
        AstTypeKind::Error(err_node) => {
            if visitor.visit_type_error(node, err_node) {
                for &type_id in arena.types(err_node.types) {
                    ast_type_visit(arena, type_id, visitor);
                }
            }
        }
    }
}

/// Safe exhaustive type-pack visit dispatch through [`AstArena`].
pub fn ast_type_pack_visit(arena: &AstArena, pack: TypePackId, visitor: &mut dyn AstVisitor) {
    let Some(node) = arena.type_pack(pack) else {
        return;
    };
    match &node.kind {
        AstTypePackKind::Explicit(explicit) => {
            if visitor.visit_type_pack_explicit(node, explicit) {
                for &type_id in arena.types(explicit.type_list.types) {
                    ast_type_visit(arena, type_id, visitor);
                }
                if explicit.type_list.tail_type.is_some() {
                    ast_type_pack_visit(arena, explicit.type_list.tail_type, visitor);
                }
            }
        }
        AstTypePackKind::Variadic(variadic) => {
            if visitor.visit_type_pack_variadic(node, variadic) {
                ast_type_visit(arena, variadic.variadic_type, visitor);
            }
        }
        AstTypePackKind::Generic(generic) => {
            visitor.visit_type_pack_generic(node, generic);
        }
    }
}

/// `node->visit(visitor)` for any base `*mut AstNode`.
///
/// # Safety
/// `node` must be null or point to a live AST node.
pub unsafe fn ast_node_visit(
    arena: &AstArena,
    node: *mut crate::records::ast_node::AstNode,
    visitor: &mut dyn AstVisitor,
) {
    dispatch_node(arena, node, visitor);
}

// The central class-index dispatcher — the analog of the C++ vtable. One arm
// per concrete node type; each downcast is sound for the same reason as
// `ast_node_as` (standard-layout, base at offset 0).
//
/// # Safety
/// `node` must be null or point to a live AST node.
pub unsafe fn dispatch_node(
    arena: &AstArena,
    node: *mut crate::records::ast_node::AstNode,
    visitor: &mut dyn AstVisitor,
) {
    use crate::rtti::AstNodeClass;
    use crate::visit::AstVisitable;
    if node.is_null() {
        return;
    }
    match (*node).class_index {
        x if x == crate::records::ast_expr_binary::AstExprBinary::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_binary::AstExprBinary))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_call::AstExprCall::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_call::AstExprCall)).visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_constant_bool::AstExprConstantBool::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_constant_bool::AstExprConstantBool))
                .visit(arena, visitor)
        }
        x if x
            == crate::records::ast_expr_constant_integer::AstExprConstantInteger::CLASS_INDEX =>
        {
            (&*(node as *const crate::records::ast_expr_constant_integer::AstExprConstantInteger))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_constant_nil::AstExprConstantNil::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_constant_nil::AstExprConstantNil))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_constant_number::AstExprConstantNumber::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_constant_number::AstExprConstantNumber))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_constant_string::AstExprConstantString::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_constant_string::AstExprConstantString))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_error::AstExprError::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_error::AstExprError)).visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_function::AstExprFunction::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_function::AstExprFunction))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_global::AstExprGlobal::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_global::AstExprGlobal))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_group::AstExprGroup::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_group::AstExprGroup)).visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_if_else::AstExprIfElse::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_if_else::AstExprIfElse))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_index_expr::AstExprIndexExpr::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_index_expr::AstExprIndexExpr))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_index_name::AstExprIndexName::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_index_name::AstExprIndexName))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_instantiate::AstExprInstantiate::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_instantiate::AstExprInstantiate))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_interp_string::AstExprInterpString::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_interp_string::AstExprInterpString))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_local::AstExprLocal::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_local::AstExprLocal)).visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_table::AstExprTable::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_table::AstExprTable)).visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_type_assertion::AstExprTypeAssertion::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_type_assertion::AstExprTypeAssertion))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_unary::AstExprUnary::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_unary::AstExprUnary)).visit(arena, visitor)
        }
        x if x == crate::records::ast_expr_varargs::AstExprVarargs::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_varargs::AstExprVarargs))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_assign::AstStatAssign::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_assign::AstStatAssign))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_block::AstStatBlock::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_block::AstStatBlock)).visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_break::AstStatBreak::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_break::AstStatBreak)).visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_class::AstStatClass::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_class::AstStatClass)).visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_compound_assign::AstStatCompoundAssign::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_compound_assign::AstStatCompoundAssign))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_continue::AstStatContinue::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_continue::AstStatContinue))
                .visit(arena, visitor)
        }
        x if x
            == crate::records::ast_stat_declare_extern_type::AstStatDeclareExternType::CLASS_INDEX =>
        {
            (&*(node
                as *const crate::records::ast_stat_declare_extern_type::AstStatDeclareExternType))
                .visit(arena, visitor)
        }
        x if x
            == crate::records::ast_stat_declare_function::AstStatDeclareFunction::CLASS_INDEX =>
        {
            (&*(node as *const crate::records::ast_stat_declare_function::AstStatDeclareFunction))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_declare_global::AstStatDeclareGlobal::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_declare_global::AstStatDeclareGlobal))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_error::AstStatError::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_error::AstStatError)).visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_expr::AstStatExpr::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_expr::AstStatExpr)).visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_for::AstStatFor::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_for::AstStatFor)).visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_for_in::AstStatForIn::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_for_in::AstStatForIn)).visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_function::AstStatFunction::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_function::AstStatFunction))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_if::AstStatIf::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_if::AstStatIf)).visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_local::AstStatLocal::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_local::AstStatLocal)).visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_local_function::AstStatLocalFunction::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_local_function::AstStatLocalFunction))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_repeat::AstStatRepeat::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_repeat::AstStatRepeat))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_return::AstStatReturn::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_return::AstStatReturn))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_type_alias::AstStatTypeAlias::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_type_alias::AstStatTypeAlias))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_type_function::AstStatTypeFunction::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_type_function::AstStatTypeFunction))
                .visit(arena, visitor)
        }
        x if x == crate::records::ast_stat_while::AstStatWhile::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_while::AstStatWhile)).visit(arena, visitor)
        }
        _ => {
            // C++ cannot reach here: every concrete AstNode subclass overrides
            // visit. An unknown class index means arena corruption.
            nux_luau_common::LUAU_ASSERT!(false, "dispatch_node: unknown AST class index");
        }
    }
}

impl AstVisitable for AstAttr {
    fn visit(&self, _arena: &AstArena, visitor: &mut dyn AstVisitor) {
        visitor.visit_attr(self);
    }
}

impl AstVisitable for AstExprBinary {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_binary(self) {
            unsafe {
                ast_expr_visit(arena, self.left, visitor);
                ast_expr_visit(arena, self.right, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprCall {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_call(self) {
            unsafe {
                ast_expr_visit(arena, self.func, visitor);

                for &arg in self.args.iter() {
                    ast_expr_visit(arena, arg, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstExprConstantBool {
    fn visit(&self, _arena: &AstArena, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_constant_bool(self);
    }
}

impl AstVisitable for AstExprConstantInteger {
    fn visit(&self, _arena: &AstArena, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_constant_integer(self);
    }
}

impl AstVisitable for AstExprConstantNil {
    fn visit(&self, _arena: &AstArena, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_constant_nil(self);
    }
}

impl AstVisitable for AstExprConstantNumber {
    fn visit(&self, _arena: &AstArena, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_constant_number(self);
    }
}

impl AstVisitable for AstExprConstantString {
    fn visit(&self, _arena: &AstArena, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_constant_string(self);
    }
}

impl AstVisitable for AstExprError {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_error(self) {
            for &expression in self.expressions.as_slice() {
                unsafe {
                    ast_expr_visit(arena, expression, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstExprFunction {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_function(self) {
            for &arg_id in arena.locals(self.args) {
                if let Some(arg) = arena.local(arg_id) {
                    if arg.annotation.is_some() {
                        ast_type_visit(arena, arg.annotation, visitor);
                    }
                }
            }

            if self.vararg_annotation.is_some() {
                ast_type_pack_visit(arena, self.vararg_annotation, visitor);
            }

            if self.return_annotation.is_some() {
                ast_type_pack_visit(arena, self.return_annotation, visitor);
            }

            unsafe {
                ast_stat_visit(arena, self.body as *mut _, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprGlobal {
    fn visit(&self, _arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_global(self) {
            // AstExprGlobal has no children to recurse into (it only contains an AstName which is a value type).
        }
    }
}

impl AstVisitable for AstExprGroup {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_group(self) {
            unsafe {
                ast_expr_visit(arena, self.expr, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprIfElse {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_if_else(self) {
            unsafe {
                ast_expr_visit(arena, self.condition, visitor);
                ast_expr_visit(arena, self.true_expr, visitor);
                ast_expr_visit(arena, self.false_expr, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprIndexExpr {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_index_expr(self) {
            unsafe {
                ast_expr_visit(arena, self.expr, visitor);
                ast_expr_visit(arena, self.index, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprIndexName {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_index_name(self) {
            unsafe {
                ast_expr_visit(arena, self.expr, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprInstantiate {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_instantiate(self) {
            unsafe {
                ast_expr_visit(arena, self.expr, visitor);
            }
            crate::functions::visit_type_or_pack_array::visit_type_or_pack_array(
                arena,
                visitor,
                self.type_arguments,
            );
        }
    }
}

impl AstVisitable for AstExprInterpString {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_interp_string(self) {
            for &expr in self.expressions.iter() {
                unsafe {
                    ast_expr_visit(arena, expr, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstExprLocal {
    fn visit(&self, _arena: &AstArena, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_local(self);
    }
}

impl AstVisitable for AstExprTable {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_table(self) {
            for item in self.items.iter() {
                if !item.key.is_null() {
                    unsafe {
                        ast_expr_visit(arena, item.key, visitor);
                    }
                }

                unsafe {
                    ast_expr_visit(arena, item.value, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstExprTypeAssertion {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_type_assertion(self) {
            unsafe {
                ast_expr_visit(arena, self.expr, visitor);
            }
            ast_type_visit(arena, self.annotation, visitor);
        }
    }
}

impl AstVisitable for AstExprUnary {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_unary(self) {
            unsafe {
                ast_expr_visit(arena, self.expr, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprVarargs {
    fn visit(&self, _arena: &AstArena, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_varargs(self);
    }
}

impl AstVisitable for AstGenericTypePack {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_generic_type_pack(self) && self.default_value.is_some() {
            ast_type_pack_visit(arena, self.default_value, visitor);
        }
    }
}

impl AstVisitable for AstGenericType {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_generic_type(self) && self.default_value.is_some() {
            ast_type_visit(arena, self.default_value, visitor);
        }
    }
}

impl AstVisitable for AstStatAssign {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_assign(self) {
            for &lvalue in self.vars.iter() {
                unsafe {
                    ast_expr_visit(arena, lvalue, visitor);
                }
            }

            for &expr in self.values.iter() {
                unsafe {
                    ast_expr_visit(arena, expr, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatBlock {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_block(self) {
            for stat_ptr in self.body.iter() {
                unsafe {
                    ast_stat_visit(arena, *stat_ptr, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatBreak {
    fn visit(&self, _arena: &AstArena, visitor: &mut dyn AstVisitor) {
        visitor.visit_stat_break(self);
    }
}

impl AstVisitable for AstStatClass {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        nux_luau_common::LUAU_ASSERT!(nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get());

        if visitor.visit_stat_class(self) {
            if !self.super_.is_null() {
                unsafe {
                    ast_expr_visit(arena, self.super_, visitor);
                }
            }

            for member in self.members.iter() {
                match member {
                    Variant2::V0(prop) => {
                        let prop: &AstClassProperty = prop;
                        if prop.ty.is_some() {
                            ast_type_visit(arena, prop.ty, visitor);
                        }
                    }
                    Variant2::V1(method) => {
                        let method: &AstClassMethod = method;
                        unsafe {
                            ast_expr_visit(arena, method.function as *mut _, visitor);
                        }
                    }
                }
            }
        }
    }
}

impl AstVisitable for AstStatCompoundAssign {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_compound_assign(self) {
            unsafe {
                ast_expr_visit(arena, self.var, visitor);
                ast_expr_visit(arena, self.value, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatContinue {
    fn visit(&self, _arena: &AstArena, visitor: &mut dyn AstVisitor) {
        visitor.visit_stat_continue(self);
    }
}

impl AstVisitable for AstStatDeclareExternType {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_declare_extern_type(self) {
            for prop in self.props.iter() {
                ast_type_visit(arena, prop.ty, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatDeclareFunction {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_declare_function(self) {
            crate::functions::visit_type_list::visit_type_list(arena, visitor, &self.params);

            if self.ret_types.is_some() {
                ast_type_pack_visit(arena, self.ret_types, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatDeclareGlobal {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_declare_global(self) {
            ast_type_visit(arena, self.type_, visitor);
        }
    }
}

impl AstVisitable for AstStatError {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_error(self) {
            for &expression in self.expressions.iter() {
                unsafe {
                    ast_expr_visit(arena, expression, visitor);
                }
            }

            for &statement in self.statements.iter() {
                unsafe {
                    ast_stat_visit(arena, statement, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatExpr {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_expr(self) {
            unsafe {
                ast_expr_visit(arena, self.expr, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatForIn {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_for_in(self) {
            for &var_id in arena.locals(self.vars) {
                if let Some(var) = arena.local(var_id) {
                    if var.annotation.is_some() {
                        ast_type_visit(arena, var.annotation, visitor);
                    }
                }
            }

            for &expr in self.values.as_slice() {
                unsafe {
                    ast_expr_visit(arena, expr, visitor);
                }
            }

            unsafe {
                ast_stat_visit(arena, self.body as *mut _, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatFor {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_for(self) {
            if let Some(var) = arena.local(self.var) {
                if var.annotation.is_some() {
                    ast_type_visit(arena, var.annotation, visitor);
                }
            }

            unsafe {
                ast_expr_visit(arena, self.from, visitor);
                ast_expr_visit(arena, self.to, visitor);

                if !self.step.is_null() {
                    ast_expr_visit(arena, self.step, visitor);
                }

                ast_stat_visit(arena, self.body as *mut _, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatFunction {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_function(self) {
            unsafe {
                ast_expr_visit(arena, self.name, visitor);
                ast_expr_visit(
                    arena,
                    self.func as *mut crate::records::ast_expr::AstExpr,
                    visitor,
                );
            }
        }
    }
}

impl AstVisitable for AstStatIf {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_if(self) {
            unsafe {
                ast_expr_visit(arena, self.condition, visitor);
                ast_stat_visit(arena, self.thenbody as *mut _, visitor);

                if !self.elsebody.is_null() {
                    ast_stat_visit(arena, self.elsebody, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatLocalFunction {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_local_function(self) {
            unsafe {
                ast_expr_visit(
                    arena,
                    self.func as *mut crate::records::ast_expr::AstExpr,
                    visitor,
                );
            }
        }
    }
}

impl AstVisitable for AstStatLocal {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_local(self) {
            for &var_id in arena.locals(self.vars) {
                if let Some(var) = arena.local(var_id) {
                    if var.annotation.is_some() {
                        ast_type_visit(arena, var.annotation, visitor);
                    }
                }
            }

            for expr_ptr in self.values.iter() {
                unsafe {
                    ast_expr_visit(arena, *expr_ptr, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatRepeat {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_repeat(self) {
            unsafe {
                ast_stat_visit(arena, self.body as *mut _, visitor);
                ast_expr_visit(arena, self.condition, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatReturn {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_return(self) {
            for &expr in self.list.iter() {
                unsafe {
                    ast_expr_visit(arena, expr, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatTypeAlias {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_type_alias(self) {
            for &el in arena.generic_types(self.generics) {
                ast_generic_type_visit(arena, el, visitor);
            }

            for &el in arena.generic_type_packs(self.generic_packs) {
                ast_generic_type_pack_visit(arena, el, visitor);
            }

            ast_type_visit(arena, self.type_ptr, visitor);
        }
    }
}

impl AstVisitable for AstStatTypeFunction {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_type_function(self) {
            unsafe {
                ast_expr_visit(
                    arena,
                    self.body as *mut crate::records::ast_expr::AstExpr,
                    visitor,
                );
            }
        }
    }
}

impl AstVisitable for AstStatWhile {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_while(self) {
            unsafe {
                ast_expr_visit(arena, self.condition, visitor);
                ast_stat_visit(arena, self.body as *mut _, visitor);
            }
        }
    }
}
