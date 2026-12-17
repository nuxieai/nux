//! Source: `Compiler/src/TableShape.cpp:27-149`

use crate::records::hasher::Hasher;
use crate::records::table_shape::TableShape;
use nux_luau_ast::arena::{AstArena, ExprId, LocalId};
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_stat::AstStatNode;
use nux_luau_ast::records::ast_stat_assign::AstStatAssign;
use nux_luau_ast::records::ast_stat_for::AstStatFor;
use nux_luau_ast::records::ast_stat_function::AstStatFunction;
use nux_luau_ast::records::ast_stat_local::AstStatLocal;
use nux_luau_ast::records::ast_visitor::AstVisitor;
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

#[allow(non_camel_case_types)]
#[derive(Debug)]
pub struct ShapeVisitor<'a> {
    pub(crate) arena: &'a AstArena,
    pub(crate) shapes: &'a mut DenseHashMap<ExprId, TableShape>,
    pub(crate) names: &'a AstNameTable,
    pub(crate) tables: DenseHashMap<LocalId, ExprId>,
    pub(crate) fields: DenseHashSet<(ExprId, AstName), Hasher>,
    pub(crate) loops: DenseHashMap<LocalId, core::ffi::c_uint>,
}

impl<'a> ShapeVisitor<'a> {
    pub fn new(
        arena: &'a AstArena,
        shapes: &'a mut DenseHashMap<ExprId, TableShape>,
        names: &'a AstNameTable,
    ) -> Self {
        ShapeVisitor {
            arena,
            shapes,
            names,
            tables: DenseHashMap::new(LocalId::NONE),
            fields: DenseHashSet::new((ExprId::NONE, AstName::new())),
            loops: DenseHashMap::new(LocalId::NONE),
        }
    }

    fn assign_field_name(&mut self, expr: ExprId, index: AstName) {
        let Some(AstExprKind::Local(lv)) = self.arena.expr(expr).map(|n| n.kind) else {
            return;
        };

        if let Some(&table) = self.tables.find(&lv.local) {
            let field = (table, index);

            if !self.fields.contains(&field) {
                self.fields.insert(field);
                if let Some(shape) = self.shapes.get_or_insert(table) {
                    shape.hash_size = shape.hash_size.saturating_add(1);
                }
            }
        }
    }

    fn assign_field_expr(&mut self, expr: ExprId, index: ExprId) {
        let Some(AstExprKind::Local(lv)) = self.arena.expr(expr).map(|n| n.kind) else {
            return;
        };

        let Some(&table) = self.tables.find(&lv.local) else {
            return;
        };

        match self.arena.expr(index).map(|n| n.kind) {
            Some(AstExprKind::ConstantNumber(number)) => {
                if let Some(shape) = self.shapes.get_or_insert(table) {
                    if number.value == (shape.array_size as f64 + 1.0) {
                        shape.array_size = shape.array_size.saturating_add(1);
                    }
                }
            }
            Some(AstExprKind::Local(iter)) => {
                if let Some(&bound) = self.loops.find(&iter.local) {
                    if let Some(shape) = self.shapes.get_or_insert(table) {
                        if shape.array_size == 0 {
                            shape.array_size = bound;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn assign(&mut self, var: ExprId) {
        match self.arena.expr(var).map(|n| n.kind) {
            Some(AstExprKind::IndexName(idx_id)) => {
                if let Some(index_name) = self.arena.expr_index_name(idx_id) {
                    self.assign_field_name(index_name.expr, index_name.index);
                }
            }
            Some(AstExprKind::IndexExpr(index_expr)) => {
                self.assign_field_expr(index_expr.expr, index_expr.index);
            }
            _ => {}
        }
    }
}

impl<'a> AstVisitor for ShapeVisitor<'a> {
    fn visit_stat_local(&mut self, _node: &AstStatNode, node: &AstStatLocal) -> bool {
        if let ([var], [value]) = (self.arena.locals(node.vars), self.arena.exprs(node.values)) {
            let table_id =
                crate::functions::get_table_hint::get_table_hint(self.arena, *value, self.names);
            if let Some(AstExprKind::Table(table_ref)) = self.arena.expr(table_id).map(|n| n.kind) {
                if table_ref.items.is_empty() {
                    self.tables.try_insert(*var, table_id);
                }
            }
        }

        true
    }

    fn visit_stat_assign(&mut self, _node: &AstStatNode, node: &AstStatAssign) -> bool {
        let arena = self.arena;
        for &var in arena.exprs(node.vars) {
            self.assign(var);
        }

        for &value in arena.exprs(node.values) {
            nux_luau_ast::visit::ast_expr_visit(arena, value, self as &mut dyn AstVisitor);
        }

        false
    }

    fn visit_stat_function(&mut self, _node: &AstStatNode, node: &AstStatFunction) -> bool {
        self.assign(node.name);

        let arena = self.arena;
        nux_luau_ast::visit::ast_func_visit(arena, node.func, self as &mut dyn AstVisitor);

        false
    }

    fn visit_stat_for(&mut self, _node: &AstStatNode, node: &AstStatFor) -> bool {
        if let (
            Some(AstExprKind::ConstantNumber(from_ref)),
            Some(AstExprKind::ConstantNumber(to_ref)),
        ) = (
            self.arena.expr(node.from).map(|n| n.kind),
            self.arena.expr(node.to).map(|n| n.kind),
        ) {
            let from_val = from_ref.value;
            let to_val = to_ref.value;

            if from_val == 1.0 && (1.0..=16.0).contains(&to_val) && node.step.is_none() {
                self.loops.try_insert(node.var, to_val as core::ffi::c_uint);
            }
        }

        true
    }
}
