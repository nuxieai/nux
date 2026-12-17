use crate::enums::kind::Kind;
use crate::records::compiler::Compiler;
use crate::records::l_value::{LValue, LValueName};
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_l_value(
        &mut self,
        node_id: ExprId,
    ) -> Result<LValue, crate::records::compiler::CompileAbort> {
        let Some(&node) = self.arena.expr(node_id) else {
            LUAU_ASSERT!(false);
            return Ok(LValue {
                kind: Kind::Kind_Local,
                reg: 0,
                upval: 0,
                index: 0,
                number: 0,
                name: Default::default(),
                location: Default::default(),
            });
        };
        let node_loc = node.location;
        self.set_debug_line_location(&node_loc);

        match node.kind {
            AstExprKind::Local(expr) => {
                let expr_local_id = expr.local;
                let expr_local_info = self.arena.local(expr_local_id);
                if nux_luau_common::FFlag::LuauExportValueSyntax.get()
                    && expr_local_info.is_some_and(|local| local.is_exported)
                    && (!nux_luau_common::FFlag::LuauOptimizeExportTable.get()
                        || !self.exports.exported_functions.contains(&expr_local_id))
                {
                    if let Some(local) = expr_local_info {
                        let local_name = local.name;
                        return Ok(LValue {
                            kind: Kind::Kind_IndexName,
                            reg: self.get_export_table_reg(node_loc)?,
                            upval: 0,
                            index: 0,
                            number: 0,
                            name: LValueName::AstName(local_name),
                            location: node_loc,
                        });
                    }
                }
                let reg = self.get_expr_local_reg(node_id);
                if reg >= 0 {
                    Ok(LValue {
                        kind: Kind::Kind_Local,
                        reg: reg as u8,
                        upval: 0,
                        index: 0,
                        number: 0,
                        name: Default::default(),
                        location: node_loc,
                    })
                } else {
                    LUAU_ASSERT!(expr.upvalue);
                    Ok(LValue {
                        kind: Kind::Kind_Upvalue,
                        reg: 0,
                        upval: self.get_upval(expr_local_id)?,
                        index: 0,
                        number: 0,
                        name: Default::default(),
                        location: node_loc,
                    })
                }
            }
            AstExprKind::Global(expr) => {
                if nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get() {
                    if let Some(&class_local) = self.class_locals.find(&expr.name) {
                        let class_name = self.names.as_str_lossy(expr.name).into_owned();
                        let def_line = self
                            .arena
                            .local(class_local)
                            .map_or(0, |local| local.location.begin.line.saturating_add(1));
                        return Err(self.abort_compile(
                            node_loc,
                            format_args!(
                                "'{}' refers to a class and cannot be used as a variable name (defined on line {})",
                                class_name, def_line
                            ),
                        ));
                    }
                }
                Ok(LValue {
                    kind: Kind::Kind_Global,
                    reg: 0,
                    upval: 0,
                    index: 0,
                    number: 0,
                    name: LValueName::AstName(expr.name),
                    location: node_loc,
                })
            }
            AstExprKind::IndexName(idx_id) => {
                let Some(&expr) = self.arena.expr_index_name(idx_id) else {
                    LUAU_ASSERT!(false);
                    return Ok(LValue {
                        kind: Kind::Kind_Local,
                        reg: 0,
                        upval: 0,
                        index: 0,
                        number: 0,
                        name: Default::default(),
                        location: node_loc,
                    });
                };
                Ok(LValue {
                    kind: Kind::Kind_IndexName,
                    reg: self.compile_expr_auto(expr.expr)?,
                    upval: 0,
                    index: 0,
                    number: 0,
                    name: LValueName::AstName(expr.index),
                    location: node_loc,
                })
            }
            AstExprKind::IndexExpr(expr) => {
                let reg = self.compile_expr_auto(expr.expr)?;
                self.compile_l_value_index(reg, expr.index)
            }
            _ => {
                LUAU_ASSERT!(false);
                Ok(LValue {
                    kind: Kind::Kind_Local,
                    reg: 0,
                    upval: 0,
                    index: 0,
                    number: 0,
                    name: Default::default(),
                    location: node_loc,
                })
            }
        }
    }
}
