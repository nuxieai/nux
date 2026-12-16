use crate::records::ast_stat::AstStat;
use crate::records::ast_stat_return::AstStatReturn;
use crate::records::cst_stat_return::CstStatReturn;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::scratch::{ExprScratch, PositionScratch, ScratchExpr, ScratchPosition};

impl Parser<'_, '_> {
    pub fn parse_return(&mut self) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location;
        self.next_lexeme();

        let mut guard = self.scratch_guard2::<ScratchExpr, ScratchPosition>();
        let (list, comma_positions) = guard.marks();
        let p = guard.parser();

        if !p.block_follow(p.lexer.current()) && p.lexer.current().r#type != Type::Semicolon {
            let comma_slot = if p.options.store_cst_data {
                Some(PositionScratch::Primary)
            } else {
                None
            };
            p.parse_expr_list(ExprScratch::Primary, comma_slot)?;
        }

        let end = match p.scratch_last(list).copied() {
            None => start,
            Some(last) => unsafe { (*last).base.location },
        };

        let list_array = p.copy_scratch(list);
        let node = p.alloc(AstStatReturn::new(
            Location::new(start.begin, end.end),
            list_array,
        ));

        if p.options.store_cst_data {
            let comma_positions_array = p.copy_scratch(comma_positions);
            let cst_node = p.alloc(CstStatReturn::new(comma_positions_array));
            p.cst_node_map.try_insert(
                node as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }

        if nux_luau_common::FFlag::LuauExportValueSyntax.get() && p.function_stack.len() == 1 {
            if !p.declared_export_bindings.is_empty() {
                p.report_location_c_char_item(
                    unsafe { (*node).base.base.location },
                    format_args!("Exporting values is not compatible with top-level return (export/return conflict)"),
                )?;
            }

            p.has_module_return = true;
        }

        Ok(node as *mut AstStat)
    }
}
