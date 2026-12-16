//! AST visitor dispatch — the faithful Rust form of Luau's virtual
//! `AstNode::visit(AstVisitor*)` traversal (`Ast/src/Ast.cpp`).
//!
//! In C++ each concrete node overrides `visit(AstVisitor*)`: it calls the typed
//! `visitor->visit(this)` (compile-time overload on `this`'s static type) and,
//! if that returns `true`, recurses into its children with `child->visit(v)` —
//! a *virtual* call dispatched on the child's dynamic type.
//!
//! Rust has no vtable here (nodes are thin `*mut AstExpr` etc. in the arena), so
//! the per-node override becomes `impl AstVisitable for X`, and the virtual
//! recursion becomes a `class_index` match in the `*_visit` dispatch functions
//! below — the central analog of the C++ vtable. A node's `visit` body calls
//! `crate::visit::ast_expr_visit(self.child, v)` for each child pointer (and
//! loops over `AstArray` children), never `child.visit(v)` directly, because the
//! static type of `self.child` is only the base.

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
use crate::records::ast_local::AstLocal;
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
use crate::records::ast_table_prop::AstTableProp;
use crate::records::ast_type::AstType;
use crate::records::ast_type_error::AstTypeError;
use crate::records::ast_type_function::AstTypeFunction;
use crate::records::ast_type_group::AstTypeGroup;
use crate::records::ast_type_intersection::AstTypeIntersection;
use crate::records::ast_type_optional::AstTypeOptional;
use crate::records::ast_type_pack_explicit::AstTypePackExplicit;
use crate::records::ast_type_pack_generic::AstTypePackGeneric;
use crate::records::ast_type_pack_variadic::AstTypePackVariadic;
use crate::records::ast_type_reference::AstTypeReference;
use crate::records::ast_type_singleton_bool::AstTypeSingletonBool;
use crate::records::ast_type_singleton_string::AstTypeSingletonString;
use crate::records::ast_type_table::AstTypeTable;
use crate::records::ast_type_typeof::AstTypeTypeof;
use crate::records::ast_type_union::AstTypeUnion;
use crate::records::ast_visitor::AstVisitor;
use nux_luau_common::records::variant::Variant2;

// `block->visit(visitor)` where the static type is already `AstStatBlock` —
// C++ calls the override directly (no virtual dispatch needed), so route to
// the node's own `visit` impl rather than the class-index dispatcher.
#[allow(non_snake_case)]
pub fn ast_stat_block_visit(this: &AstStatBlock, visitor: &mut dyn AstVisitor) {
    this.visit(visitor);
}

/// C++ `AstX::visit(AstVisitor*)` override. Implemented once per concrete node
/// by that node's `visit` method item. `&self` is enough — `visit` never mutates
/// the node (it only feeds `self` to the visitor and recurses).
pub trait AstVisitable {
    fn visit(&self, visitor: &mut dyn AstVisitor);
}

/// `expr->visit(visitor)` where `expr` is a base `*mut AstExpr` — dispatch to the
/// concrete override by RTTI class index.
///
/// # Safety
/// `expr` must be null or point to a live `AstExpr`-prefixed node.
pub unsafe fn ast_expr_visit(
    expr: *mut crate::records::ast_expr::AstExpr,
    visitor: &mut dyn AstVisitor,
) {
    dispatch_node((expr as *mut crate::records::ast_node::AstNode), visitor);
}

/// `stat->visit(visitor)` for a base `*mut AstStat`.
///
/// # Safety
/// `stat` must be null or point to a live `AstStat`-prefixed node.
pub unsafe fn ast_stat_visit(
    stat: *mut crate::records::ast_stat::AstStat,
    visitor: &mut dyn AstVisitor,
) {
    dispatch_node((stat as *mut crate::records::ast_node::AstNode), visitor);
}

/// `ty->visit(visitor)` for a base `*mut AstType`.
///
/// # Safety
/// `ty` must be null or point to a live `AstType`-prefixed node.
pub unsafe fn ast_type_visit(
    ty: *mut crate::records::ast_type::AstType,
    visitor: &mut dyn AstVisitor,
) {
    dispatch_node((ty as *mut crate::records::ast_node::AstNode), visitor);
}

/// `pack->visit(visitor)` for a base `*mut AstTypePack`.
///
/// # Safety
/// `pack` must be null or point to a live `AstTypePack`-prefixed node.
pub unsafe fn ast_type_pack_visit(
    pack: *mut crate::records::ast_type_pack::AstTypePack,
    visitor: &mut dyn AstVisitor,
) {
    dispatch_node((pack as *mut crate::records::ast_node::AstNode), visitor);
}

/// `node->visit(visitor)` for any base `*mut AstNode`.
///
/// # Safety
/// `node` must be null or point to a live AST node.
pub unsafe fn ast_node_visit(
    node: *mut crate::records::ast_node::AstNode,
    visitor: &mut dyn AstVisitor,
) {
    dispatch_node(node, visitor);
}

// The central class-index dispatcher — the analog of the C++ vtable. One arm
// per concrete node type; each downcast is sound for the same reason as
// `ast_node_as` (standard-layout, base at offset 0).
//
/// # Safety
/// `node` must be null or point to a live AST node.
pub unsafe fn dispatch_node(
    node: *mut crate::records::ast_node::AstNode,
    visitor: &mut dyn AstVisitor,
) {
    use crate::rtti::AstNodeClass;
    use crate::visit::AstVisitable;
    if node.is_null() {
        return;
    }
    match (*node).class_index {
        x if x == crate::records::ast_attr::AstAttr::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_attr::AstAttr)).visit(visitor)
        }
        x if x == crate::records::ast_expr_binary::AstExprBinary::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_binary::AstExprBinary)).visit(visitor)
        }
        x if x == crate::records::ast_expr_call::AstExprCall::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_call::AstExprCall)).visit(visitor)
        }
        x if x == crate::records::ast_expr_constant_bool::AstExprConstantBool::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_constant_bool::AstExprConstantBool)).visit(visitor)
        }
        x if x == crate::records::ast_expr_constant_integer::AstExprConstantInteger::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_constant_integer::AstExprConstantInteger)).visit(visitor)
        }
        x if x == crate::records::ast_expr_constant_nil::AstExprConstantNil::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_constant_nil::AstExprConstantNil)).visit(visitor)
        }
        x if x == crate::records::ast_expr_constant_number::AstExprConstantNumber::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_constant_number::AstExprConstantNumber)).visit(visitor)
        }
        x if x == crate::records::ast_expr_constant_string::AstExprConstantString::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_constant_string::AstExprConstantString)).visit(visitor)
        }
        x if x == crate::records::ast_expr_error::AstExprError::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_error::AstExprError)).visit(visitor)
        }
        x if x == crate::records::ast_expr_function::AstExprFunction::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_function::AstExprFunction)).visit(visitor)
        }
        x if x == crate::records::ast_expr_global::AstExprGlobal::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_global::AstExprGlobal)).visit(visitor)
        }
        x if x == crate::records::ast_expr_group::AstExprGroup::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_group::AstExprGroup)).visit(visitor)
        }
        x if x == crate::records::ast_expr_if_else::AstExprIfElse::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_if_else::AstExprIfElse)).visit(visitor)
        }
        x if x == crate::records::ast_expr_index_expr::AstExprIndexExpr::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_index_expr::AstExprIndexExpr)).visit(visitor)
        }
        x if x == crate::records::ast_expr_index_name::AstExprIndexName::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_index_name::AstExprIndexName)).visit(visitor)
        }
        x if x == crate::records::ast_expr_instantiate::AstExprInstantiate::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_instantiate::AstExprInstantiate)).visit(visitor)
        }
        x if x == crate::records::ast_expr_interp_string::AstExprInterpString::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_interp_string::AstExprInterpString)).visit(visitor)
        }
        x if x == crate::records::ast_expr_local::AstExprLocal::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_local::AstExprLocal)).visit(visitor)
        }
        x if x == crate::records::ast_expr_table::AstExprTable::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_table::AstExprTable)).visit(visitor)
        }
        x if x == crate::records::ast_expr_type_assertion::AstExprTypeAssertion::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_type_assertion::AstExprTypeAssertion)).visit(visitor)
        }
        x if x == crate::records::ast_expr_unary::AstExprUnary::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_unary::AstExprUnary)).visit(visitor)
        }
        x if x == crate::records::ast_expr_varargs::AstExprVarargs::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_expr_varargs::AstExprVarargs)).visit(visitor)
        }
        x if x == crate::records::ast_generic_type::AstGenericType::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_generic_type::AstGenericType)).visit(visitor)
        }
        x if x == crate::records::ast_generic_type_pack::AstGenericTypePack::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_generic_type_pack::AstGenericTypePack)).visit(visitor)
        }
        x if x == crate::records::ast_stat_assign::AstStatAssign::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_assign::AstStatAssign)).visit(visitor)
        }
        x if x == crate::records::ast_stat_block::AstStatBlock::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_block::AstStatBlock)).visit(visitor)
        }
        x if x == crate::records::ast_stat_break::AstStatBreak::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_break::AstStatBreak)).visit(visitor)
        }
        x if x == crate::records::ast_stat_class::AstStatClass::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_class::AstStatClass)).visit(visitor)
        }
        x if x == crate::records::ast_stat_compound_assign::AstStatCompoundAssign::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_compound_assign::AstStatCompoundAssign)).visit(visitor)
        }
        x if x == crate::records::ast_stat_continue::AstStatContinue::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_continue::AstStatContinue)).visit(visitor)
        }
        x if x == crate::records::ast_stat_declare_extern_type::AstStatDeclareExternType::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_declare_extern_type::AstStatDeclareExternType)).visit(visitor)
        }
        x if x == crate::records::ast_stat_declare_function::AstStatDeclareFunction::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_declare_function::AstStatDeclareFunction)).visit(visitor)
        }
        x if x == crate::records::ast_stat_declare_global::AstStatDeclareGlobal::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_declare_global::AstStatDeclareGlobal)).visit(visitor)
        }
        x if x == crate::records::ast_stat_error::AstStatError::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_error::AstStatError)).visit(visitor)
        }
        x if x == crate::records::ast_stat_expr::AstStatExpr::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_expr::AstStatExpr)).visit(visitor)
        }
        x if x == crate::records::ast_stat_for::AstStatFor::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_for::AstStatFor)).visit(visitor)
        }
        x if x == crate::records::ast_stat_for_in::AstStatForIn::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_for_in::AstStatForIn)).visit(visitor)
        }
        x if x == crate::records::ast_stat_function::AstStatFunction::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_function::AstStatFunction)).visit(visitor)
        }
        x if x == crate::records::ast_stat_if::AstStatIf::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_if::AstStatIf)).visit(visitor)
        }
        x if x == crate::records::ast_stat_local::AstStatLocal::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_local::AstStatLocal)).visit(visitor)
        }
        x if x == crate::records::ast_stat_local_function::AstStatLocalFunction::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_local_function::AstStatLocalFunction)).visit(visitor)
        }
        x if x == crate::records::ast_stat_repeat::AstStatRepeat::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_repeat::AstStatRepeat)).visit(visitor)
        }
        x if x == crate::records::ast_stat_return::AstStatReturn::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_return::AstStatReturn)).visit(visitor)
        }
        x if x == crate::records::ast_stat_type_alias::AstStatTypeAlias::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_type_alias::AstStatTypeAlias)).visit(visitor)
        }
        x if x == crate::records::ast_stat_type_function::AstStatTypeFunction::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_type_function::AstStatTypeFunction)).visit(visitor)
        }
        x if x == crate::records::ast_stat_while::AstStatWhile::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_stat_while::AstStatWhile)).visit(visitor)
        }
        x if x == crate::records::ast_type_error::AstTypeError::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_error::AstTypeError)).visit(visitor)
        }
        x if x == crate::records::ast_type_function::AstTypeFunction::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_function::AstTypeFunction)).visit(visitor)
        }
        x if x == crate::records::ast_type_group::AstTypeGroup::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_group::AstTypeGroup)).visit(visitor)
        }
        x if x == crate::records::ast_type_intersection::AstTypeIntersection::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_intersection::AstTypeIntersection)).visit(visitor)
        }
        x if x == crate::records::ast_type_optional::AstTypeOptional::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_optional::AstTypeOptional)).visit(visitor)
        }
        x if x == crate::records::ast_type_pack_explicit::AstTypePackExplicit::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_pack_explicit::AstTypePackExplicit)).visit(visitor)
        }
        x if x == crate::records::ast_type_pack_generic::AstTypePackGeneric::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_pack_generic::AstTypePackGeneric)).visit(visitor)
        }
        x if x == crate::records::ast_type_pack_variadic::AstTypePackVariadic::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_pack_variadic::AstTypePackVariadic)).visit(visitor)
        }
        x if x == crate::records::ast_type_reference::AstTypeReference::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_reference::AstTypeReference)).visit(visitor)
        }
        x if x == crate::records::ast_type_singleton_bool::AstTypeSingletonBool::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_singleton_bool::AstTypeSingletonBool)).visit(visitor)
        }
        x if x == crate::records::ast_type_singleton_string::AstTypeSingletonString::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_singleton_string::AstTypeSingletonString)).visit(visitor)
        }
        x if x == crate::records::ast_type_table::AstTypeTable::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_table::AstTypeTable)).visit(visitor)
        }
        x if x == crate::records::ast_type_typeof::AstTypeTypeof::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_typeof::AstTypeTypeof)).visit(visitor)
        }
        x if x == crate::records::ast_type_union::AstTypeUnion::CLASS_INDEX => {
            (&*(node as *const crate::records::ast_type_union::AstTypeUnion)).visit(visitor)
        }
        _ => {
            // C++ cannot reach here: every concrete AstNode subclass overrides
            // visit. An unknown class index means arena corruption.
            nux_luau_common::LUAU_ASSERT!(false, "dispatch_node: unknown AST class index");
        }
    }
}

impl AstVisitable for AstAttr {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_attr(self as *const Self as *mut core::ffi::c_void);
    }
}

impl AstVisitable for AstExprBinary {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_binary(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.left, visitor);
                ast_expr_visit(self.right, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprCall {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_call(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.func, visitor);

                for &arg in self.args.iter() {
                    ast_expr_visit(arg, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstExprConstantBool {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_constant_bool(self as *const Self as *mut core::ffi::c_void);
    }
}

impl AstVisitable for AstExprConstantInteger {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_constant_integer(self as *const Self as *mut core::ffi::c_void);
    }
}

impl AstVisitable for AstExprConstantNil {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_constant_nil(self as *const Self as *mut core::ffi::c_void);
    }
}

impl AstVisitable for AstExprConstantNumber {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_constant_number(self as *const Self as *mut core::ffi::c_void);
    }
}

impl AstVisitable for AstExprConstantString {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_constant_string(self as *const Self as *mut core::ffi::c_void);
    }
}

impl AstVisitable for AstExprError {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_error(self as *const Self as *mut core::ffi::c_void) {
            for i in 0..self.expressions.size {
                unsafe {
                    let expression = *self.expressions.data.add(i);
                    ast_expr_visit(expression, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstExprFunction {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_function(self as *const Self as *mut core::ffi::c_void) {
            for arg_ptr in self.args.iter() {
                unsafe {
                    let arg = &**arg_ptr;
                    if !arg.annotation.is_null() {
                        ast_type_visit(arg.annotation, visitor);
                    }
                }
            }

            if !self.vararg_annotation.is_null() {
                unsafe {
                    ast_type_pack_visit(self.vararg_annotation, visitor);
                }
            }

            if !self.return_annotation.is_null() {
                unsafe {
                    ast_type_pack_visit(self.return_annotation, visitor);
                }
            }

            unsafe {
                ast_stat_visit(self.body as *mut _, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprGlobal {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_global(self as *const Self as *mut core::ffi::c_void) {
            // AstExprGlobal has no children to recurse into (it only contains an AstName which is a value type).
        }
    }
}

impl AstVisitable for AstExprGroup {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_group(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.expr, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprIfElse {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_if_else(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.condition, visitor);
                ast_expr_visit(self.true_expr, visitor);
                ast_expr_visit(self.false_expr, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprIndexExpr {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_index_expr(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.expr, visitor);
                ast_expr_visit(self.index, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprIndexName {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_index_name(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.expr, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprInstantiate {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_instantiate(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.expr, visitor);
            }
            crate::functions::visit_type_or_pack_array::visit_type_or_pack_array(
                visitor,
                self.type_arguments,
            );
        }
    }
}

impl AstVisitable for AstExprInterpString {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_interp_string(self as *const Self as *mut core::ffi::c_void) {
            for &expr in self.expressions.iter() {
                unsafe {
                    ast_expr_visit(expr, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstExprLocal {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_local(self as *const Self as *mut core::ffi::c_void);
    }
}

impl AstVisitable for AstExprTable {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_table(self as *const Self as *mut core::ffi::c_void) {
            for item in self.items.iter() {
                if !item.key.is_null() {
                    unsafe {
                        ast_expr_visit(item.key, visitor);
                    }
                }

                unsafe {
                    ast_expr_visit(item.value, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstExprTypeAssertion {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_type_assertion(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.expr, visitor);
                ast_type_visit(self.annotation, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprUnary {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_unary(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.expr, visitor);
            }
        }
    }
}

impl AstVisitable for AstExprVarargs {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_expr_varargs(self as *const Self as *mut core::ffi::c_void);
    }
}

impl AstVisitable for AstGenericTypePack {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_generic_type_pack(self as *const Self as *mut core::ffi::c_void)
            && !self.default_value.is_null()
        {
            unsafe {
                ast_type_pack_visit(self.default_value, visitor);
            }
        }
    }
}

impl AstVisitable for AstGenericType {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_generic_type(self as *const Self as *mut core::ffi::c_void)
            && !self.default_value.is_null()
        {
            unsafe {
                ast_type_visit(self.default_value, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatAssign {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_assign(self as *const Self as *mut core::ffi::c_void) {
            for &lvalue in self.vars.iter() {
                unsafe {
                    ast_expr_visit(lvalue, visitor);
                }
            }

            for &expr in self.values.iter() {
                unsafe {
                    ast_expr_visit(expr, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatBlock {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_block(self as *const Self as *mut core::ffi::c_void) {
            for stat_ptr in self.body.iter() {
                unsafe {
                    ast_stat_visit(*stat_ptr, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatBreak {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_stat_break(self as *const Self as *mut core::ffi::c_void);
    }
}

impl AstVisitable for AstStatClass {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        nux_luau_common::LUAU_ASSERT!(nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get());

        if visitor.visit_stat_class(self as *const Self as *mut core::ffi::c_void) {
            if !self.super_.is_null() {
                unsafe {
                    ast_expr_visit(self.super_, visitor);
                }
            }

            for member in self.members.iter() {
                match member {
                    Variant2::V0(prop) => {
                        let prop: &AstClassProperty = prop;
                        if !prop.ty.is_null() {
                            unsafe {
                                ast_type_visit(prop.ty, visitor);
                            }
                        }
                    }
                    Variant2::V1(method) => {
                        let method: &AstClassMethod = method;
                        unsafe {
                            ast_expr_visit(method.function as *mut _, visitor);
                        }
                    }
                }
            }
        }
    }
}

impl AstVisitable for AstStatCompoundAssign {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_compound_assign(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.var, visitor);
                ast_expr_visit(self.value, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatContinue {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_stat_continue(self as *const Self as *mut core::ffi::c_void);
    }
}

impl AstVisitable for AstStatDeclareExternType {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_declare_extern_type(self as *const Self as *mut core::ffi::c_void) {
            for prop in self.props.iter() {
                unsafe {
                    ast_type_visit(prop.ty, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatDeclareFunction {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_declare_function(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                crate::functions::visit_type_list::visit_type_list(visitor, &self.params);

                if !self.ret_types.is_null() {
                    ast_type_pack_visit(self.ret_types, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatDeclareGlobal {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_declare_global(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_type_visit(self.type_, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatError {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_error(self as *const Self as *mut core::ffi::c_void) {
            for &expression in self.expressions.iter() {
                unsafe {
                    ast_expr_visit(expression, visitor);
                }
            }

            for &statement in self.statements.iter() {
                unsafe {
                    ast_stat_visit(statement, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatExpr {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_expr(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.expr, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatForIn {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_for_in(self as *const Self as *mut core::ffi::c_void) {
            for i in 0..self.vars.size {
                unsafe {
                    let var = *self.vars.data.add(i);
                    if !var.is_null() && !(*var).annotation.is_null() {
                        ast_type_visit((*var).annotation, visitor);
                    }
                }
            }

            for i in 0..self.values.size {
                unsafe {
                    let expr = *self.values.data.add(i);
                    ast_expr_visit(expr, visitor);
                }
            }

            unsafe {
                ast_stat_visit(self.body as *mut _, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatFor {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_for(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                if !(*self.var).annotation.is_null() {
                    ast_type_visit((*self.var).annotation, visitor);
                }

                ast_expr_visit(self.from, visitor);
                ast_expr_visit(self.to, visitor);

                if !self.step.is_null() {
                    ast_expr_visit(self.step, visitor);
                }

                ast_stat_visit(self.body as *mut _, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatFunction {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_function(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.name, visitor);
                ast_expr_visit(self.func as *mut crate::records::ast_expr::AstExpr, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatIf {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_if(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.condition, visitor);
                ast_stat_visit(self.thenbody as *mut _, visitor);

                if !self.elsebody.is_null() {
                    ast_stat_visit(self.elsebody, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatLocalFunction {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_local_function(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.func as *mut crate::records::ast_expr::AstExpr, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatLocal {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_local(self as *const Self as *mut core::ffi::c_void) {
            for var_ptr in self.vars.iter() {
                let var = unsafe { &**var_ptr };
                if !var.annotation.is_null() {
                    unsafe {
                        ast_type_visit(var.annotation, visitor);
                    }
                }
            }

            for expr_ptr in self.values.iter() {
                unsafe {
                    ast_expr_visit(*expr_ptr, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatRepeat {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_repeat(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_stat_visit(self.body as *mut _, visitor);
                ast_expr_visit(self.condition, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatReturn {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_return(self as *const Self as *mut core::ffi::c_void) {
            for &expr in self.list.iter() {
                unsafe {
                    ast_expr_visit(expr, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstStatTypeAlias {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_type_alias(self as *const Self as *mut core::ffi::c_void) {
            for &el in self.generics.iter() {
                unsafe {
                    ast_node_visit(el as *mut crate::records::ast_node::AstNode, visitor);
                }
            }

            for &el in self.generic_packs.iter() {
                unsafe {
                    ast_node_visit(el as *mut crate::records::ast_node::AstNode, visitor);
                }
            }

            unsafe {
                ast_type_visit(self.type_ptr, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatTypeFunction {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_type_function(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.body as *mut crate::records::ast_expr::AstExpr, visitor);
            }
        }
    }
}

impl AstVisitable for AstStatWhile {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_stat_while(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.condition, visitor);
                ast_stat_visit(self.body as *mut _, visitor);
            }
        }
    }
}

impl AstVisitable for AstTypeError {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_type_error(self as *const Self as *mut core::ffi::c_void) {
            for type_ptr in self.types.iter() {
                unsafe {
                    ast_type_visit(*type_ptr, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstTypeFunction {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_type_function(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                crate::functions::visit_type_list::visit_type_list(visitor, &self.arg_types);

                if !self.return_types.is_null() {
                    ast_type_pack_visit(self.return_types, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstTypeGroup {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_type_group(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_type_visit(self.type_, visitor);
            }
        }
    }
}

impl AstVisitable for AstTypeIntersection {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_type_intersection(self as *const Self as *mut core::ffi::c_void) {
            for &type_ptr in self.types.iter() {
                unsafe {
                    ast_type_visit(type_ptr, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstTypeOptional {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_type_optional(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_type_visit(self.type_, visitor);
            }
        }
    }
}

impl AstVisitable for AstTypePackExplicit {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_type_pack_explicit(self as *const Self as *mut core::ffi::c_void) {
            for &type_ptr in self.type_list.types.iter() {
                unsafe {
                    ast_type_visit(type_ptr, visitor);
                }
            }

            if !self.type_list.tail_type.is_null() {
                unsafe {
                    ast_type_pack_visit(self.type_list.tail_type, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstTypePackGeneric {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_type_pack_generic(self as *const Self as *mut core::ffi::c_void);
    }
}

impl AstVisitable for AstTypePackVariadic {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_type_pack_variadic(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_type_visit(self.variadic_type, visitor);
            }
        }
    }
}

impl AstVisitable for AstTypeReference {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_type_reference(self as *const Self as *mut core::ffi::c_void) {
            visit_type_or_pack_array(visitor, self.parameters);
        }
    }
}

impl AstVisitable for AstTypeSingletonBool {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_type_singleton_bool(self as *const Self as *mut core::ffi::c_void);
    }
}

impl AstVisitable for AstTypeSingletonString {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_type_singleton_string(self as *const Self as *mut core::ffi::c_void);
    }
}

impl AstVisitable for AstTypeTable {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_type_table(self as *const Self as *mut core::ffi::c_void) {
            for prop in self.props.iter() {
                unsafe {
                    ast_type_visit(prop.r#type, visitor);
                }
            }

            if !self.indexer.is_null() {
                unsafe {
                    let indexer = &*self.indexer;
                    ast_type_visit(indexer.index_type, visitor);
                    ast_type_visit(indexer.result_type, visitor);
                }
            }
        }
    }
}

impl AstVisitable for AstTypeTypeof {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_type_typeof(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.expr, visitor);
            }
        }
    }
}

impl AstVisitable for AstTypeUnion {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_type_union(self as *const Self as *mut core::ffi::c_void) {
            for &type_ptr in self.types.iter() {
                unsafe {
                    ast_type_visit(type_ptr, visitor);
                }
            }
        }
    }
}
