use crate::enums::table_constant_kind::TableConstantKind;
use crate::enums::type_constant_folding::Type;
use crate::functions::unwrap_expr_of_type::{unwrap_expr_local, unwrap_expr_table};
use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::item_ast::ItemKind;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn try_index_constant_table(&self, expr: &AstExprIndexName) -> ExprId {
        let Some((_, table_local)) = unwrap_expr_local(self.arena, expr.expr) else {
            return ExprId::NONE;
        };

        let Some(&lv) = self.variables.find(&table_local.local) else {
            return ExprId::NONE;
        };
        let Some(init_expr) = lv.init.as_expr() else {
            return ExprId::NONE;
        };
        if lv.written {
            return ExprId::NONE;
        }

        let Some(&table_kind) = self.table_constants.find(&table_local.local) else {
            return ExprId::NONE;
        };
        if table_kind != TableConstantKind::ConstantTable {
            return ExprId::NONE;
        }

        let Some((_, table)) = unwrap_expr_table(self.arena, init_expr) else {
            return ExprId::NONE;
        };

        let mut match_value = ExprId::NONE;

        for item in self.arena.table_items(table.items) {
            if item.kind == ItemKind::Record || item.kind == ItemKind::General {
                if let Some(&key_constant) = self.constants.find(&item.key) {
                    if key_constant.r#type == Type::Type_String {
                        let key_bytes = self.const_strings.get(key_constant.as_const_str());
                        if !key_bytes.is_empty() && self.names.eq_bytes(expr.index, key_bytes) {
                            match_value = item.value;
                        }
                    }
                } else {
                    match_value = ExprId::NONE;
                }
            }
        }

        match_value
    }
}
