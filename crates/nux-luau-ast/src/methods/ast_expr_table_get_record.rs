//! `AstExprTable::getRecord` (`Ast/src/Ast.cpp:396`).
//!
//! Returns the value expr of the `Record` item whose key string equals `key`.

use crate::arena::{AstArena, ExprId};
use crate::records::ast_expr::AstExprKind;
use crate::records::ast_expr_table::{AstExprTable, ItemKind};

impl AstExprTable {
    pub fn get_record(&self, arena: &AstArena, key: &[u8]) -> Option<ExprId> {
        for item in arena.table_items(self.items) {
            if item.kind == ItemKind::Record {
                if let Some(AstExprKind::ConstantString(string_expr)) =
                    arena.expr(item.key).map(|node| node.kind)
                {
                    if arena.bytes(string_expr.value) == key {
                        return Some(item.value);
                    }
                }
            }
        }
        None
    }
}
