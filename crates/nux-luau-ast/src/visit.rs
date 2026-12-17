//! Safe AST visitor dispatch — exhaustive arena-backed traversal matching
//! Luau's `AstNode::visit(AstVisitor*)` (`Ast/src/Ast.cpp`).

use crate::arena::{
    AstArena, AttrId, BlockId, ExprId, FuncId, GenericTypeId, GenericTypePackId, StatId, TypeId,
    TypePackId,
};
use crate::functions::visit_type_or_pack_array::visit_type_or_pack_array;
use crate::records::ast_attr::AstAttr;
use crate::records::ast_class_method::AstClassMethod;
use crate::records::ast_class_property::AstClassProperty;
use crate::records::ast_expr::{AstExprKind, AstExprNode};
use crate::records::ast_generic_type::AstGenericType;
use crate::records::ast_generic_type_pack::AstGenericTypePack;
use crate::records::ast_stat::{AstStatKind, AstStatNode};
use crate::records::ast_type::AstTypeKind;
use crate::records::ast_type_pack::AstTypePackKind;
use crate::records::ast_visitor::AstVisitor;
use nux_luau_common::records::variant::Variant2;

/// Exhaustive block visit dispatch through [`AstArena`].
pub fn ast_stat_block_visit(arena: &AstArena, block_id: BlockId, visitor: &mut dyn AstVisitor) {
    let Some(block) = arena.block(block_id) else {
        return;
    };
    let node = AstStatNode::with_semicolon(
        block.location,
        block.has_semicolon,
        AstStatKind::Block(block_id),
    );
    if visitor.visit_stat_block(&node, block) {
        for &stat_id in arena.stats(block.body) {
            ast_stat_visit(arena, stat_id, visitor);
        }
    }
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

/// Per-node visit helper for standalone arena-stored records (`AstAttr`,
/// `AstGenericType`, `AstGenericTypePack`).
pub trait AstVisitable {
    fn visit(&self, arena: &AstArena, visitor: &mut dyn AstVisitor);
}

fn ast_func_visit_inner(
    arena: &AstArena,
    expr_id: ExprId,
    func_id: FuncId,
    node: &AstExprNode,
    visitor: &mut dyn AstVisitor,
) {
    let Some(func) = arena.func(func_id) else {
        return;
    };
    if visitor.visit_expr_function(expr_id, func_id, node, func) {
        for &arg_id in arena.locals(func.args) {
            if let Some(arg) = arena.local(arg_id) {
                if arg.annotation.is_some() {
                    ast_type_visit(arena, arg.annotation, visitor);
                }
            }
        }

        if func.vararg_annotation.is_some() {
            ast_type_pack_visit(arena, func.vararg_annotation, visitor);
        }

        if func.return_annotation.is_some() {
            ast_type_pack_visit(arena, func.return_annotation, visitor);
        }

        ast_stat_block_visit(arena, func.body, visitor);
    }
}

/// Safe exhaustive function visit dispatch through [`AstArena`].
pub fn ast_func_visit(arena: &AstArena, func_id: FuncId, visitor: &mut dyn AstVisitor) {
    let Some(func) = arena.func(func_id) else {
        return;
    };
    let node = AstExprNode::new(func.location, AstExprKind::Function(func_id));
    ast_func_visit_inner(arena, ExprId::NONE, func_id, &node, visitor);
}

/// Safe exhaustive expression visit dispatch through [`AstArena`].
pub fn ast_expr_visit(arena: &AstArena, expr: ExprId, visitor: &mut dyn AstVisitor) {
    let Some(node) = arena.expr(expr) else {
        return;
    };
    match &node.kind {
        AstExprKind::Group(group) => {
            if visitor.visit_expr_group(expr, node, group) {
                ast_expr_visit(arena, group.expr, visitor);
            }
        }
        AstExprKind::ConstantNil(val) => {
            visitor.visit_expr_constant_nil(expr, node, val);
        }
        AstExprKind::ConstantBool(val) => {
            visitor.visit_expr_constant_bool(expr, node, val);
        }
        AstExprKind::ConstantNumber(val) => {
            visitor.visit_expr_constant_number(expr, node, val);
        }
        AstExprKind::ConstantInteger(val) => {
            visitor.visit_expr_constant_integer(expr, node, val);
        }
        AstExprKind::ConstantString(val) => {
            visitor.visit_expr_constant_string(expr, node, val);
        }
        AstExprKind::Local(local) => {
            visitor.visit_expr_local(expr, node, local);
        }
        AstExprKind::Global(global) => {
            visitor.visit_expr_global(expr, node, global);
        }
        AstExprKind::Varargs(varargs) => {
            visitor.visit_expr_varargs(expr, node, varargs);
        }
        AstExprKind::Call(call_id) => {
            if let Some(call) = arena.expr_call(*call_id) {
                if visitor.visit_expr_call(expr, node, call) {
                    ast_expr_visit(arena, call.func, visitor);
                    for &arg in arena.exprs(call.args) {
                        ast_expr_visit(arena, arg, visitor);
                    }
                }
            }
        }
        AstExprKind::IndexName(idx_id) => {
            if let Some(idx) = arena.expr_index_name(*idx_id) {
                if visitor.visit_expr_index_name(expr, node, idx) {
                    ast_expr_visit(arena, idx.expr, visitor);
                }
            }
        }
        AstExprKind::IndexExpr(idx) => {
            if visitor.visit_expr_index_expr(expr, node, idx) {
                ast_expr_visit(arena, idx.expr, visitor);
                ast_expr_visit(arena, idx.index, visitor);
            }
        }
        AstExprKind::Function(func_id) => {
            ast_func_visit_inner(arena, expr, *func_id, node, visitor);
        }
        AstExprKind::Table(table) => {
            if visitor.visit_expr_table(expr, node, table) {
                for item in arena.table_items(table.items) {
                    if item.key.is_some() {
                        ast_expr_visit(arena, item.key, visitor);
                    }
                    ast_expr_visit(arena, item.value, visitor);
                }
            }
        }
        AstExprKind::Unary(unary) => {
            if visitor.visit_expr_unary(expr, node, unary) {
                ast_expr_visit(arena, unary.expr, visitor);
            }
        }
        AstExprKind::Binary(binary) => {
            if visitor.visit_expr_binary(expr, node, binary) {
                ast_expr_visit(arena, binary.left, visitor);
                ast_expr_visit(arena, binary.right, visitor);
            }
        }
        AstExprKind::TypeAssertion(assertion) => {
            if visitor.visit_expr_type_assertion(expr, node, assertion) {
                ast_expr_visit(arena, assertion.expr, visitor);
                ast_type_visit(arena, assertion.annotation, visitor);
            }
        }
        AstExprKind::IfElse(if_else) => {
            if visitor.visit_expr_if_else(expr, node, if_else) {
                ast_expr_visit(arena, if_else.condition, visitor);
                ast_expr_visit(arena, if_else.true_expr, visitor);
                ast_expr_visit(arena, if_else.false_expr, visitor);
            }
        }
        AstExprKind::InterpString(interp) => {
            if visitor.visit_expr_interp_string(expr, node, interp) {
                for &inner in arena.exprs(interp.expressions) {
                    ast_expr_visit(arena, inner, visitor);
                }
            }
        }
        AstExprKind::Instantiate(inst) => {
            if visitor.visit_expr_instantiate(expr, node, inst) {
                ast_expr_visit(arena, inst.expr, visitor);
                visit_type_or_pack_array(arena, visitor, inst.type_arguments);
            }
        }
        AstExprKind::Error(err) => {
            if visitor.visit_expr_error(expr, node, err) {
                for &inner in arena.exprs(err.expressions) {
                    ast_expr_visit(arena, inner, visitor);
                }
            }
        }
    }
}

/// Safe exhaustive statement visit dispatch through [`AstArena`].
pub fn ast_stat_visit(arena: &AstArena, stat: StatId, visitor: &mut dyn AstVisitor) {
    let Some(node) = arena.stat(stat) else {
        return;
    };
    match &node.kind {
        AstStatKind::Block(block_id) => {
            if let Some(block) = arena.block(*block_id) {
                if visitor.visit_stat_block(node, block) {
                    for &child_stat in arena.stats(block.body) {
                        ast_stat_visit(arena, child_stat, visitor);
                    }
                }
            }
        }
        AstStatKind::If(if_id) => {
            if let Some(stat_if) = arena.stat_if(*if_id) {
                if visitor.visit_stat_if(node, stat_if) {
                    ast_expr_visit(arena, stat_if.condition, visitor);
                    ast_stat_block_visit(arena, stat_if.thenbody, visitor);
                    if stat_if.elsebody.is_some() {
                        ast_stat_visit(arena, stat_if.elsebody, visitor);
                    }
                }
            }
        }
        AstStatKind::While(while_id) => {
            if let Some(stat_while) = arena.stat_while(*while_id) {
                if visitor.visit_stat_while(node, stat_while) {
                    ast_expr_visit(arena, stat_while.condition, visitor);
                    ast_stat_block_visit(arena, stat_while.body, visitor);
                }
            }
        }
        AstStatKind::Repeat(stat_repeat) => {
            if visitor.visit_stat_repeat(node, stat_repeat) {
                ast_stat_block_visit(arena, stat_repeat.body, visitor);
                ast_expr_visit(arena, stat_repeat.condition, visitor);
            }
        }
        AstStatKind::Break(stat_break) => {
            visitor.visit_stat_break(node, stat_break);
        }
        AstStatKind::Continue(stat_continue) => {
            visitor.visit_stat_continue(node, stat_continue);
        }
        AstStatKind::Return(stat_return) => {
            if visitor.visit_stat_return(node, stat_return) {
                for &expr in arena.exprs(stat_return.list) {
                    ast_expr_visit(arena, expr, visitor);
                }
            }
        }
        AstStatKind::Expr(stat_expr) => {
            if visitor.visit_stat_expr(node, stat_expr) {
                ast_expr_visit(arena, stat_expr.expr, visitor);
            }
        }
        AstStatKind::Local(local_id) => {
            if let Some(stat_local) = arena.stat_local(*local_id) {
                if visitor.visit_stat_local(node, stat_local) {
                    for &var_id in arena.locals(stat_local.vars) {
                        if let Some(var) = arena.local(var_id) {
                            if var.annotation.is_some() {
                                ast_type_visit(arena, var.annotation, visitor);
                            }
                        }
                    }

                    for &expr_id in arena.exprs(stat_local.values) {
                        ast_expr_visit(arena, expr_id, visitor);
                    }
                }
            }
        }
        AstStatKind::For(for_id) => {
            if let Some(stat_for) = arena.stat_for(*for_id) {
                if visitor.visit_stat_for(node, stat_for) {
                    if let Some(var) = arena.local(stat_for.var) {
                        if var.annotation.is_some() {
                            ast_type_visit(arena, var.annotation, visitor);
                        }
                    }

                    ast_expr_visit(arena, stat_for.from, visitor);
                    ast_expr_visit(arena, stat_for.to, visitor);

                    if stat_for.step.is_some() {
                        ast_expr_visit(arena, stat_for.step, visitor);
                    }

                    ast_stat_block_visit(arena, stat_for.body, visitor);
                }
            }
        }
        AstStatKind::ForIn(for_in_id) => {
            if let Some(stat_for_in) = arena.stat_for_in(*for_in_id) {
                if visitor.visit_stat_for_in(node, stat_for_in) {
                    for &var_id in arena.locals(stat_for_in.vars) {
                        if let Some(var) = arena.local(var_id) {
                            if var.annotation.is_some() {
                                ast_type_visit(arena, var.annotation, visitor);
                            }
                        }
                    }

                    for &expr in arena.exprs(stat_for_in.values) {
                        ast_expr_visit(arena, expr, visitor);
                    }

                    ast_stat_block_visit(arena, stat_for_in.body, visitor);
                }
            }
        }
        AstStatKind::Assign(assign_id) => {
            if let Some(stat_assign) = arena.stat_assign(*assign_id) {
                if visitor.visit_stat_assign(node, stat_assign) {
                    for &lvalue in arena.exprs(stat_assign.vars) {
                        ast_expr_visit(arena, lvalue, visitor);
                    }

                    for &expr in arena.exprs(stat_assign.values) {
                        ast_expr_visit(arena, expr, visitor);
                    }
                }
            }
        }
        AstStatKind::CompoundAssign(compound_id) => {
            if let Some(stat_compound) = arena.stat_compound_assign(*compound_id) {
                if visitor.visit_stat_compound_assign(node, stat_compound) {
                    ast_expr_visit(arena, stat_compound.var, visitor);
                    ast_expr_visit(arena, stat_compound.value, visitor);
                }
            }
        }
        AstStatKind::Function(stat_fn) => {
            if visitor.visit_stat_function(node, stat_fn) {
                ast_expr_visit(arena, stat_fn.name, visitor);
                ast_func_visit(arena, stat_fn.func, visitor);
            }
        }
        AstStatKind::LocalFunction(local_fn_id) => {
            if let Some(stat_local_fn) = arena.stat_local_function(*local_fn_id) {
                if visitor.visit_stat_local_function(node, stat_local_fn) {
                    ast_func_visit(arena, stat_local_fn.func, visitor);
                }
            }
        }
        AstStatKind::TypeAlias(alias_id) => {
            if let Some(stat_alias) = arena.stat_type_alias(*alias_id) {
                if visitor.visit_stat_type_alias(node, stat_alias) {
                    for &el in arena.generic_types(stat_alias.generics) {
                        ast_generic_type_visit(arena, el, visitor);
                    }

                    for &el in arena.generic_type_packs(stat_alias.generic_packs) {
                        ast_generic_type_pack_visit(arena, el, visitor);
                    }

                    ast_type_visit(arena, stat_alias.type_ptr, visitor);
                }
            }
        }
        AstStatKind::TypeFunction(type_fn_id) => {
            if let Some(stat_type_fn) = arena.stat_type_function(*type_fn_id) {
                if visitor.visit_stat_type_function(node, stat_type_fn) {
                    ast_func_visit(arena, stat_type_fn.body, visitor);
                }
            }
        }
        AstStatKind::DeclareGlobal(decl_id) => {
            if let Some(stat_decl) = arena.stat_declare_global(*decl_id) {
                if visitor.visit_stat_declare_global(node, stat_decl) {
                    ast_type_visit(arena, stat_decl.type_, visitor);
                }
            }
        }
        AstStatKind::DeclareFunction(decl_id) => {
            if let Some(stat_decl) = arena.stat_declare_function(*decl_id) {
                if visitor.visit_stat_declare_function(node, stat_decl) {
                    crate::functions::visit_type_list::visit_type_list(
                        arena,
                        visitor,
                        &stat_decl.params,
                    );

                    if stat_decl.ret_types.is_some() {
                        ast_type_pack_visit(arena, stat_decl.ret_types, visitor);
                    }
                }
            }
        }
        AstStatKind::DeclareExternType(decl_id) => {
            if let Some(stat_decl) = arena.stat_declare_extern_type(*decl_id) {
                if visitor.visit_stat_declare_extern_type(node, stat_decl) {
                    for prop in arena.declared_extern_type_props(stat_decl.props) {
                        ast_type_visit(arena, prop.ty, visitor);
                    }
                }
            }
        }
        AstStatKind::Class(class_id) => {
            if let Some(stat_class) = arena.stat_class(*class_id) {
                nux_luau_common::LUAU_ASSERT!(
                    nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get()
                );

                if visitor.visit_stat_class(node, stat_class) {
                    if stat_class.super_.is_some() {
                        ast_expr_visit(arena, stat_class.super_, visitor);
                    }

                    for member in arena.class_members(stat_class.members) {
                        match member {
                            Variant2::V0(prop) => {
                                let prop: &AstClassProperty = prop;
                                if prop.ty.is_some() {
                                    ast_type_visit(arena, prop.ty, visitor);
                                }
                            }
                            Variant2::V1(method) => {
                                let method: &AstClassMethod = method;
                                ast_func_visit(arena, method.function, visitor);
                            }
                        }
                    }
                }
            }
        }
        AstStatKind::Error(err_id) => {
            if let Some(stat_err) = arena.stat_error(*err_id) {
                if visitor.visit_stat_error(node, stat_err) {
                    for &expression in arena.exprs(stat_err.expressions) {
                        ast_expr_visit(arena, expression, visitor);
                    }

                    for &statement in arena.stats(stat_err.statements) {
                        ast_stat_visit(arena, statement, visitor);
                    }
                }
            }
        }
    }
}

/// Safe exhaustive type visit dispatch through [`AstArena`].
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
                ast_expr_visit(arena, typeof_node.expr, visitor);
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

impl AstVisitable for AstAttr {
    fn visit(&self, _arena: &AstArena, visitor: &mut dyn AstVisitor) {
        visitor.visit_attr(self);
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
