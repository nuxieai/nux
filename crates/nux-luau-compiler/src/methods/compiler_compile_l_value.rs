use crate::enums::kind::Kind;
use crate::records::compiler::Compiler;
use crate::records::l_value::{LValue, LValueName};
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_expr_index_expr::AstExprIndexExpr;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::rtti;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_l_value(
        &mut self,
        node: *mut AstExpr,
    ) -> Result<LValue, crate::records::compiler::CompileAbort> {
        self.set_debug_line_ast_node(node as *mut _);
        Ok(unsafe {
            let expr = rtti::ast_node_as::<AstExprLocal>(node as *mut _);
            if !expr.is_null() {
                let expr_local_id = (*expr).local;
                let expr_local_info = self.arena.local(expr_local_id);
                if nux_luau_common::FFlag::LuauExportValueSyntax.get()
                    && expr_local_info.is_some_and(|local| local.is_exported)
                    && (!nux_luau_common::FFlag::LuauOptimizeExportTable.get()
                        || !self.exports.exported_functions.contains(&expr_local_id))
                {
                    if let Some(local) = expr_local_info {
                        let node_loc = (*node).base.location;
                        return Ok(LValue {
                            kind: Kind::Kind_IndexName,
                            reg: self.get_export_table_reg(node_loc)?,
                            upval: 0,
                            index: 0,
                            number: 0,
                            name: LValueName::AstName(local.name),
                            location: node_loc,
                        });
                    }
                }
                let reg = self.get_expr_local_reg(node);
                if reg >= 0 {
                    LValue {
                        kind: Kind::Kind_Local,
                        reg: reg as u8,
                        upval: 0,
                        index: 0,
                        number: 0,
                        name: Default::default(),
                        location: (*node).base.location,
                    }
                } else {
                    LUAU_ASSERT!((*expr).upvalue);
                    LValue {
                        kind: Kind::Kind_Upvalue,
                        reg: 0,
                        upval: self.get_upval((*expr).local)?,
                        index: 0,
                        number: 0,
                        name: Default::default(),
                        location: (*node).base.location,
                    }
                }
            } else {
                let expr = rtti::ast_node_as::<AstExprGlobal>(node as *mut _);
                if !expr.is_null() {
                    if nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get() {
                        if let Some(&class_local) = self.class_locals.find(&(*expr).name) {
                            let class_name = self.names.as_str_lossy((*expr).name).into_owned();
                            let def_line = self
                                .arena
                                .local(class_local)
                                .map_or(0, |local| local.location.begin.line.saturating_add(1));
                            return Err(self.abort_compile(
                                (*expr).base.base.location,
                                format_args!(
                                    "'{}' refers to a class and cannot be used as a variable name (defined on line {})",
                                    class_name, def_line
                                ),
                            ));
                        }
                    }
                    LValue {
                        kind: Kind::Kind_Global,
                        reg: 0,
                        upval: 0,
                        index: 0,
                        number: 0,
                        name: LValueName::AstName((*expr).name),
                        location: (*node).base.location,
                    }
                } else {
                    let expr = rtti::ast_node_as::<AstExprIndexName>(node as *mut _);
                    if !expr.is_null() {
                        LValue {
                            kind: Kind::Kind_IndexName,
                            reg: self.compile_expr_auto((*expr).expr)?,
                            upval: 0,
                            index: 0,
                            number: 0,
                            name: LValueName::AstName((*expr).index),
                            location: (*node).base.location,
                        }
                    } else {
                        let expr = rtti::ast_node_as::<AstExprIndexExpr>(node as *mut _);
                        if !expr.is_null() {
                            let reg = self.compile_expr_auto((*expr).expr)?;
                            self.compile_l_value_index(reg, (*expr).index)?
                        } else {
                            LUAU_ASSERT!(false);
                            LValue {
                                kind: Kind::Kind_Local,
                                reg: 0,
                                upval: 0,
                                index: 0,
                                number: 0,
                                name: Default::default(),
                                location: (*node).base.location,
                            }
                        }
                    }
                }
            }
        })
    }
}
