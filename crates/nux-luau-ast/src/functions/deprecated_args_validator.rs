use crate::arena::{AstArena, AstSlice, ExprId};
use crate::records::ast_expr::AstExprKind;
use crate::records::ast_expr_table::ItemKind;
use crate::records::location::Location;
use alloc::string::String;
use alloc::vec::Vec;
use nux_luau_common::functions::format::format;

pub fn deprecated_args_validator(
    arena: &AstArena,
    attr_loc: Location,
    args: AstSlice<ExprId>,
) -> Vec<(Location, String)> {
    let args_slice = arena.exprs(args);
    if args_slice.is_empty() {
        return Vec::new();
    }

    if args_slice.len() > 1 {
        return vec![(
            attr_loc,
            String::from("@deprecated can be parametrized only by 1 argument"),
        )];
    }

    let Some(&first_arg) = args_slice.first() else {
        return Vec::new();
    };
    let Some(first_expr) = arena.expr(first_arg) else {
        return Vec::new();
    };

    let AstExprKind::Table(table) = first_expr.kind else {
        return vec![(
            first_expr.location,
            String::from("Unknown argument type for @deprecated"),
        )];
    };

    let mut errors = Vec::new();

    for item in arena.table_items(table.items) {
        if item.kind == ItemKind::Record {
            let Some(key_node) = arena.expr(item.key) else {
                continue;
            };
            let AstExprKind::ConstantString(key_expr) = key_node.kind else {
                continue;
            };
            let key = String::from_iter(arena.bytes(key_expr.value).iter().map(|&b| b as char));

            if key != "use" && key != "reason" {
                errors.push((
                    key_node.location,
                    format(format_args!(
                        "Unknown argument '{}' for @deprecated. Only string constants for 'use' and 'reason' are allowed",
                        key
                    )),
                ));
            } else if let Some(val_node) = arena.expr(item.value) {
                if !matches!(val_node.kind, AstExprKind::ConstantString(_)) {
                    errors.push((
                        val_node.location,
                        format(format_args!(
                            "Only constant string allowed as value for '{}'",
                            key
                        )),
                    ));
                }
            }
        } else if let Some(val_node) = arena.expr(item.value) {
            errors.push((
                val_node.location,
                String::from(
                    "Only constants keys 'use' and 'reason' are allowed for @deprecated attribute",
                ),
            ));
        }
    }

    errors
}
