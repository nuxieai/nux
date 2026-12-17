//! Strongly typed AST visitor trait (`Ast/include/Luau/Ast.h`).
//!
//! Each concrete node method receives a typed reference (plus arena handle IDs
//! for expressions and functions) and delegates up the Luau AST hierarchy
//! (`visit_expr_* -> visit_expr`, `visit_stat_* -> visit_stat`,
//! `visit_type_* -> visit_type`, `visit_type_pack_* -> visit_type_pack`, and
//! `visit_attr`/`visit_generic_type`/`visit_generic_type_pack` -> `visit_node`).

use crate::arena::{ExprId, FuncId};
use crate::records::ast_attr::AstAttr;
use crate::records::ast_expr::AstExprNode;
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
use crate::records::ast_node::AstNode;
use crate::records::ast_stat::AstStatNode;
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
use crate::records::ast_type::AstTypeNode;
use crate::records::ast_type_error::AstTypeError;
use crate::records::ast_type_function::AstTypeFunction;
use crate::records::ast_type_group::AstTypeGroup;
use crate::records::ast_type_intersection::AstTypeIntersection;
use crate::records::ast_type_optional::AstTypeOptional;
use crate::records::ast_type_pack::AstTypePackNode;
use crate::records::ast_type_pack_explicit::AstTypePackExplicit;
use crate::records::ast_type_pack_generic::AstTypePackGeneric;
use crate::records::ast_type_pack_variadic::AstTypePackVariadic;
use crate::records::ast_type_reference::AstTypeReference;
use crate::records::ast_type_singleton_bool::AstTypeSingletonBool;
use crate::records::ast_type_singleton_string::AstTypeSingletonString;
use crate::records::ast_type_table::AstTypeTable;
use crate::records::ast_type_typeof::AstTypeTypeof;
use crate::records::ast_type_union::AstTypeUnion;

pub trait AstVisitor {
    fn visit_node(&mut self, _node: &AstNode) -> bool {
        true
    }

    fn visit_attr(&mut self, node: &AstAttr) -> bool {
        self.visit_node(&node.base)
    }

    fn visit_generic_type(&mut self, node: &AstGenericType) -> bool {
        self.visit_node(&node.base)
    }

    fn visit_generic_type_pack(&mut self, node: &AstGenericTypePack) -> bool {
        self.visit_node(&node.base)
    }

    fn visit_expr(&mut self, _id: ExprId, _node: &AstExprNode) -> bool {
        true
    }

    fn visit_expr_group(&mut self, id: ExprId, node: &AstExprNode, _expr: &AstExprGroup) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_constant_nil(
        &mut self,
        id: ExprId,
        node: &AstExprNode,
        _expr: &AstExprConstantNil,
    ) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_constant_bool(
        &mut self,
        id: ExprId,
        node: &AstExprNode,
        _expr: &AstExprConstantBool,
    ) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_constant_number(
        &mut self,
        id: ExprId,
        node: &AstExprNode,
        _expr: &AstExprConstantNumber,
    ) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_constant_integer(
        &mut self,
        id: ExprId,
        node: &AstExprNode,
        _expr: &AstExprConstantInteger,
    ) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_constant_string(
        &mut self,
        id: ExprId,
        node: &AstExprNode,
        _expr: &AstExprConstantString,
    ) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_local(&mut self, id: ExprId, node: &AstExprNode, _expr: &AstExprLocal) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_global(&mut self, id: ExprId, node: &AstExprNode, _expr: &AstExprGlobal) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_varargs(
        &mut self,
        id: ExprId,
        node: &AstExprNode,
        _expr: &AstExprVarargs,
    ) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_call(&mut self, id: ExprId, node: &AstExprNode, _expr: &AstExprCall) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_index_name(
        &mut self,
        id: ExprId,
        node: &AstExprNode,
        _expr: &AstExprIndexName,
    ) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_index_expr(
        &mut self,
        id: ExprId,
        node: &AstExprNode,
        _expr: &AstExprIndexExpr,
    ) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_function(
        &mut self,
        id: ExprId,
        _func_id: FuncId,
        node: &AstExprNode,
        _func: &AstExprFunction,
    ) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_table(&mut self, id: ExprId, node: &AstExprNode, _expr: &AstExprTable) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_unary(&mut self, id: ExprId, node: &AstExprNode, _expr: &AstExprUnary) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_binary(&mut self, id: ExprId, node: &AstExprNode, _expr: &AstExprBinary) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_type_assertion(
        &mut self,
        id: ExprId,
        node: &AstExprNode,
        _expr: &AstExprTypeAssertion,
    ) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_if_else(
        &mut self,
        id: ExprId,
        node: &AstExprNode,
        _expr: &AstExprIfElse,
    ) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_interp_string(
        &mut self,
        id: ExprId,
        node: &AstExprNode,
        _expr: &AstExprInterpString,
    ) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_instantiate(
        &mut self,
        id: ExprId,
        node: &AstExprNode,
        _expr: &AstExprInstantiate,
    ) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_expr_error(&mut self, id: ExprId, node: &AstExprNode, _expr: &AstExprError) -> bool {
        self.visit_expr(id, node)
    }

    fn visit_stat(&mut self, _node: &AstStatNode) -> bool {
        true
    }

    fn visit_stat_block(&mut self, node: &AstStatNode, _stat: &AstStatBlock) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_if(&mut self, node: &AstStatNode, _stat: &AstStatIf) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_while(&mut self, node: &AstStatNode, _stat: &AstStatWhile) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_repeat(&mut self, node: &AstStatNode, _stat: &AstStatRepeat) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_break(&mut self, node: &AstStatNode, _stat: &AstStatBreak) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_continue(&mut self, node: &AstStatNode, _stat: &AstStatContinue) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_return(&mut self, node: &AstStatNode, _stat: &AstStatReturn) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_expr(&mut self, node: &AstStatNode, _stat: &AstStatExpr) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_local(&mut self, node: &AstStatNode, _stat: &AstStatLocal) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_for(&mut self, node: &AstStatNode, _stat: &AstStatFor) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_for_in(&mut self, node: &AstStatNode, _stat: &AstStatForIn) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_assign(&mut self, node: &AstStatNode, _stat: &AstStatAssign) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_compound_assign(
        &mut self,
        node: &AstStatNode,
        _stat: &AstStatCompoundAssign,
    ) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_function(&mut self, node: &AstStatNode, _stat: &AstStatFunction) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_local_function(
        &mut self,
        node: &AstStatNode,
        _stat: &AstStatLocalFunction,
    ) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_type_alias(&mut self, node: &AstStatNode, _stat: &AstStatTypeAlias) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_type_function(
        &mut self,
        node: &AstStatNode,
        _stat: &AstStatTypeFunction,
    ) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_declare_function(
        &mut self,
        node: &AstStatNode,
        _stat: &AstStatDeclareFunction,
    ) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_declare_global(
        &mut self,
        node: &AstStatNode,
        _stat: &AstStatDeclareGlobal,
    ) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_class(&mut self, node: &AstStatNode, _stat: &AstStatClass) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_declare_extern_type(
        &mut self,
        node: &AstStatNode,
        _stat: &AstStatDeclareExternType,
    ) -> bool {
        self.visit_stat(node)
    }

    fn visit_stat_error(&mut self, node: &AstStatNode, _stat: &AstStatError) -> bool {
        self.visit_stat(node)
    }

    fn visit_type(&mut self, _node: &AstTypeNode) -> bool {
        false
    }

    fn visit_type_reference(&mut self, node: &AstTypeNode, _ty: &AstTypeReference) -> bool {
        self.visit_type(node)
    }

    fn visit_type_table(&mut self, node: &AstTypeNode, _ty: &AstTypeTable) -> bool {
        self.visit_type(node)
    }

    fn visit_type_function(&mut self, node: &AstTypeNode, _ty: &AstTypeFunction) -> bool {
        self.visit_type(node)
    }

    fn visit_type_typeof(&mut self, node: &AstTypeNode, _ty: &AstTypeTypeof) -> bool {
        self.visit_type(node)
    }

    fn visit_type_optional(&mut self, node: &AstTypeNode, _ty: &AstTypeOptional) -> bool {
        self.visit_type(node)
    }

    fn visit_type_union(&mut self, node: &AstTypeNode, _ty: &AstTypeUnion) -> bool {
        self.visit_type(node)
    }

    fn visit_type_intersection(&mut self, node: &AstTypeNode, _ty: &AstTypeIntersection) -> bool {
        self.visit_type(node)
    }

    fn visit_type_singleton_bool(
        &mut self,
        node: &AstTypeNode,
        _ty: &AstTypeSingletonBool,
    ) -> bool {
        self.visit_type(node)
    }

    fn visit_type_singleton_string(
        &mut self,
        node: &AstTypeNode,
        _ty: &AstTypeSingletonString,
    ) -> bool {
        self.visit_type(node)
    }

    fn visit_type_group(&mut self, node: &AstTypeNode, _ty: &AstTypeGroup) -> bool {
        self.visit_type(node)
    }

    fn visit_type_error(&mut self, node: &AstTypeNode, _ty: &AstTypeError) -> bool {
        self.visit_type(node)
    }

    fn visit_type_pack(&mut self, _node: &AstTypePackNode) -> bool {
        false
    }

    fn visit_type_pack_explicit(
        &mut self,
        node: &AstTypePackNode,
        _pack: &AstTypePackExplicit,
    ) -> bool {
        self.visit_type_pack(node)
    }

    fn visit_type_pack_variadic(
        &mut self,
        node: &AstTypePackNode,
        _pack: &AstTypePackVariadic,
    ) -> bool {
        self.visit_type_pack(node)
    }

    fn visit_type_pack_generic(
        &mut self,
        node: &AstTypePackNode,
        _pack: &AstTypePackGeneric,
    ) -> bool {
        self.visit_type_pack(node)
    }
}
