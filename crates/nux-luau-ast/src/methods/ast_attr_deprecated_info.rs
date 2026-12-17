//! `AstAttr::deprecatedInfo` (`Ast/src/Ast.cpp`).
//!
//! When the attribute is `@deprecated` and its first arg is a table literal,
//! pulls the `use`/`reason` string fields out of that table.

use alloc::string::String;

use crate::arena::AstArena;
use crate::records::ast_attr::{AstAttr, AstAttrType};
use crate::records::ast_expr::AstExprKind;
use crate::records::ast_expr_table::AstExprTable;
use crate::records::deprecated_info::DeprecatedInfo;

impl AstAttr {
    pub fn deprecated_info(&self, arena: &AstArena) -> DeprecatedInfo {
        let mut info = DeprecatedInfo {
            deprecated: self.r#type == AstAttrType::Deprecated,
            ..Default::default()
        };

        if info.deprecated && !self.args.is_empty() {
            let Some(&arg0) = arena.exprs(self.args).first() else {
                return DeprecatedInfo::default();
            };
            if let Some(AstExprKind::Table(table)) = arena.expr(arg0).map(|node| node.kind) {
                info.use_ = string_field(arena, &table, b"use");
                info.reason = string_field(arena, &table, b"reason");
            }
        }

        info
    }
}

/// Looks up `key` in the table and, when its value is a string literal, returns
/// it as a `String`.
fn string_field(arena: &AstArena, table: &AstExprTable, key: &[u8]) -> Option<String> {
    let value = table.get_record(arena, key)?;
    let AstExprKind::ConstantString(s) = arena.expr(value)?.kind else {
        return None;
    };
    Some(arena.bytes(s.value).iter().map(|&b| b as char).collect())
}
