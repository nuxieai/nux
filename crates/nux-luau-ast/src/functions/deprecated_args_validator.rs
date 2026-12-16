use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_constant_string::AstExprConstantString;
use crate::records::ast_expr_table::{AstExprTable, ItemKind};
use crate::records::location::Location;
use alloc::string::String;
use alloc::vec::Vec;
use nux_luau_common::functions::format::format;

pub fn deprecated_args_validator(
    attr_loc: Location,
    args: AstArray<*mut AstExpr>,
) -> Vec<(Location, String)> {
    if args.is_empty() {
        return Vec::new();
    }

    if args.len() > 1 {
        return vec![(
            attr_loc,
            String::from("@deprecated can be parametrized only by 1 argument"),
        )];
    }

    let Some(&first_arg) = args.as_slice().first() else {
        return Vec::new();
    };
    let Some(first_expr) = (unsafe { first_arg.as_ref() }) else {
        return Vec::new();
    };

    if !crate::rtti::ast_node_is::<AstExprTable>(&first_expr.base) {
        return vec![(
            first_expr.base.location,
            String::from("Unknown argument type for @deprecated"),
        )];
    }

    let Some(table) = (unsafe {
        crate::rtti::ast_node_as::<AstExprTable>(
            first_arg as *mut crate::records::ast_node::AstNode,
        )
        .as_ref()
    }) else {
        return Vec::new();
    };
    let mut errors = Vec::new();

    for item in table.items.iter() {
        if item.kind == ItemKind::Record {
            let Some(key_expr) = (unsafe {
                crate::rtti::ast_node_as::<AstExprConstantString>(
                    item.key as *mut crate::records::ast_node::AstNode,
                )
                .as_ref()
            }) else {
                continue;
            };
            let key = String::from_iter(key_expr.value.iter().map(|&c| c as u8 as char));

            if key != "use" && key != "reason" {
                errors.push((
                    key_expr.base.base.location,
                    format(format_args!(
                        "Unknown argument '{}' for @deprecated. Only string constants for 'use' and 'reason' are allowed",
                        key
                    )),
                ));
            } else if let Some(val_expr) = unsafe { item.value.as_ref() } {
                if !crate::rtti::ast_node_is::<AstExprConstantString>(&val_expr.base) {
                    errors.push((
                        val_expr.base.location,
                        format(format_args!(
                            "Only constant string allowed as value for '{}'",
                            key
                        )),
                    ));
                }
            }
        } else if let Some(val_expr) = unsafe { item.value.as_ref() } {
            errors.push((
                val_expr.base.location,
                String::from(
                    "Only constants keys 'use' and 'reason' are allowed for @deprecated attribute",
                ),
            ));
        }
    }

    errors
}
