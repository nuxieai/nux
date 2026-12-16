use crate::enums::table_constant_kind::TableConstantKind;
use crate::enums::type_constant_folding::Type;
use crate::functions::unwrap_expr_of_type::unwrap_expr_of_type;
use crate::records::compiler::Compiler;
use crate::records::constant::Constant;
use crate::records::variable::Variable;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_expr_table::AstExprTable;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::item_ast::ItemKind;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn try_index_constant_table(&mut self, expr: *mut AstExprIndexName) -> *mut AstExpr {
        unsafe {
            if expr.is_null() {
                return core::ptr::null_mut();
            }

            let table_expr = (*expr).expr;
            let table_local = unwrap_expr_of_type::<AstExprLocal>(table_expr);
            if table_local.is_null() {
                return core::ptr::null_mut();
            }

            let Some(&lv) = self.variables.find(&(*table_local).local) else {
                return core::ptr::null_mut();
            };
            if lv.written || lv.init.is_null() {
                return core::ptr::null_mut();
            }

            let Some(&table_kind) = self.table_constants.find(&(*table_local).local) else {
                return core::ptr::null_mut();
            };
            if table_kind != TableConstantKind::ConstantTable {
                return core::ptr::null_mut();
            }

            let table = unwrap_expr_of_type::<AstExprTable>(lv.init);
            if table.is_null() {
                return core::ptr::null_mut();
            }

            let mut match_value: *mut AstExpr = core::ptr::null_mut();

            for item in (*table).items.as_slice() {
                if item.kind == ItemKind::Record || item.kind == ItemKind::General {
                    if let Some(key_constant) = self.constants.find(&item.key) {
                        if key_constant.r#type == Type::Type_String
                            && key_constant.string_length != 0
                        {
                            let key_name = {
                                let arr = key_constant.get_string();
                                self.names.get_or_add(arr.data, arr.size)
                            };

                            if key_name.operator_eq_ast_name(&(*expr).index) {
                                match_value = item.value;
                            }
                        }
                    } else {
                        match_value = core::ptr::null_mut();
                    }
                }
            }

            match_value
        }
    }
}
