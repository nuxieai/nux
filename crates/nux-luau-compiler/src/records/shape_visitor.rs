//! Source: `Compiler/src/TableShape.cpp:27-149`

use crate::records::hasher::Hasher;
use crate::records::table_shape::TableShape;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_constant_number::AstExprConstantNumber;
use nux_luau_ast::records::ast_expr_index_expr::AstExprIndexExpr;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_expr_table::AstExprTable;
use nux_luau_ast::records::ast_local::AstLocal;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_node::AstNode;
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
    pub(crate) shapes: &'a mut DenseHashMap<*mut AstExprTable, TableShape>,
    pub(crate) tables: DenseHashMap<*mut AstLocal, *mut AstExprTable>,
    pub(crate) fields: DenseHashSet<(*mut AstExprTable, AstName), Hasher>,
    pub(crate) loops: DenseHashMap<*mut AstLocal, core::ffi::c_uint>,
}

impl<'a> ShapeVisitor<'a> {
    pub fn new(shapes: &'a mut DenseHashMap<*mut AstExprTable, TableShape>) -> Self {
        ShapeVisitor {
            shapes,
            tables: DenseHashMap::new(core::ptr::null_mut()),
            fields: DenseHashSet::new((core::ptr::null_mut(), AstName::new())),
            loops: DenseHashMap::new(core::ptr::null_mut()),
        }
    }

    fn assign_field_name(&mut self, expr: *mut AstExpr, index: AstName) {
        let Some(lv) = (unsafe {
            nux_luau_ast::rtti::ast_node_as::<AstExprLocal>(expr as *mut AstNode).as_ref()
        }) else {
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

    fn assign_field_expr(&mut self, expr: *mut AstExpr, index: *mut AstExpr) {
        let Some(lv) = (unsafe {
            nux_luau_ast::rtti::ast_node_as::<AstExprLocal>(expr as *mut AstNode).as_ref()
        }) else {
            return;
        };

        let Some(&table) = self.tables.find(&lv.local) else {
            return;
        };

        if let Some(number) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<AstExprConstantNumber>(index as *mut AstNode).as_ref()
        } {
            if let Some(shape) = self.shapes.get_or_insert(table) {
                if number.value == (shape.array_size as f64 + 1.0) {
                    shape.array_size = shape.array_size.saturating_add(1);
                }
            }
        } else if let Some(iter) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<AstExprLocal>(index as *mut AstNode).as_ref()
        } {
            if let Some(&bound) = self.loops.find(&iter.local) {
                if let Some(shape) = self.shapes.get_or_insert(table) {
                    if shape.array_size == 0 {
                        shape.array_size = bound;
                    }
                }
            }
        }
    }

    fn assign(&mut self, var: *mut AstExpr) {
        if let Some(index_name) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<AstExprIndexName>(var as *mut AstNode).as_ref()
        } {
            self.assign_field_name(index_name.expr, index_name.index);
            return;
        }

        if let Some(index_expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<AstExprIndexExpr>(var as *mut AstNode).as_ref()
        } {
            self.assign_field_expr(index_expr.expr, index_expr.index);
        }
    }
}

impl<'a> AstVisitor for ShapeVisitor<'a> {
    fn visit_stat_local(&mut self, node: *mut core::ffi::c_void) -> bool {
        let node = unsafe { &*(node as *const AstStatLocal) };

        if let ([var], [value]) = (node.vars.as_slice(), node.values.as_slice()) {
            let table = crate::functions::get_table_hint::get_table_hint(*value);
            if let Some(table_ref) = unsafe { table.as_ref() } {
                if table_ref.items.is_empty() {
                    self.tables.try_insert(*var, table);
                }
            }
        }

        true
    }

    fn visit_stat_assign(&mut self, node: *mut core::ffi::c_void) -> bool {
        let node = unsafe { &*(node as *const AstStatAssign) };

        for &var in node.vars.as_slice() {
            self.assign(var);
        }

        for &value in node.values.as_slice() {
            unsafe { nux_luau_ast::visit::ast_expr_visit(value, self as &mut dyn AstVisitor) };
        }

        false
    }

    fn visit_stat_function(&mut self, node: *mut core::ffi::c_void) -> bool {
        let node = unsafe { &*(node as *const AstStatFunction) };

        self.assign(node.name);

        unsafe {
            nux_luau_ast::visit::ast_expr_visit(
                node.func as *mut AstExpr,
                self as &mut dyn AstVisitor,
            )
        };

        false
    }

    fn visit_stat_for(&mut self, node: *mut core::ffi::c_void) -> bool {
        let node = unsafe { &*(node as *const AstStatFor) };

        let from = unsafe {
            nux_luau_ast::rtti::ast_node_as::<AstExprConstantNumber>(node.from as *mut AstNode)
                .as_ref()
        };
        let to = unsafe {
            nux_luau_ast::rtti::ast_node_as::<AstExprConstantNumber>(node.to as *mut AstNode)
                .as_ref()
        };

        if let (Some(from_ref), Some(to_ref)) = (from, to) {
            let from_val = from_ref.value;
            let to_val = to_ref.value;

            if from_val == 1.0 && (1.0..=16.0).contains(&to_val) && node.step.is_null() {
                self.loops.try_insert(node.var, to_val as core::ffi::c_uint);
            }
        }

        true
    }
}
