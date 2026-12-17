use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_error::AstExprError;
use crate::records::ast_expr_global::AstExprGlobal;
use crate::records::ast_expr_local::AstExprLocal;
use crate::records::ast_node::AstNode;
use crate::records::name::Name;
use crate::records::parser::Parser;
use crate::rtti::AstNodeClass;

impl Parser<'_, '_> {
    pub fn parse_name_expr(
        &mut self,
        context: &str,
    ) -> Result<*mut AstExpr, crate::records::parser::ParseAbort> {
        let Some(name): Option<Name> = self.parse_name_opt(context)? else {
            let location = self.lexer.current().location;
            let expressions = self.copy_initializer_list_t::<*mut AstExpr>(&[]);
            let message_index = (self.parse_errors.len() as u32).saturating_sub(1);

            return Ok(self.alloc(AstExprError {
                base: AstExpr {
                    base: AstNode {
                        class_index: <AstExprError as AstNodeClass>::CLASS_INDEX,
                        location,
                    },
                },
                expressions,
                message_index,
            }) as *mut AstExpr);
        };

        let value = self.local_map.find(&name.name);

        if let Some(local) = value.copied().filter(|id| id.is_some()) {
            if let Some((local_fn_depth, local_name_id)) =
                self.arena.local(local).map(|l| (l.function_depth, l.name))
            {
                if local_fn_depth < self.type_function_depth {
                    let local_name = self.lexer.names().as_str_lossy(local_name_id).into_owned();
                    return Ok(self.report_expr_error(
                        self.lexer.current().location,
                        AstArray::default(),
                        format_args!(
                            "Type function cannot reference outer local '{}'",
                            local_name
                        ),
                    )? as *mut AstExpr);
                }

                let upvalue = local_fn_depth != self.function_stack.len().saturating_sub(1);

                return Ok(self.alloc(AstExprLocal {
                    base: AstExpr {
                        base: AstNode {
                            class_index: <AstExprLocal as AstNodeClass>::CLASS_INDEX,
                            location: name.location,
                        },
                    },
                    local,
                    upvalue,
                }) as *mut AstExpr);
            }
        }

        Ok(self.alloc(AstExprGlobal {
            base: AstExpr {
                base: AstNode {
                    class_index: <AstExprGlobal as AstNodeClass>::CLASS_INDEX,
                    location: name.location,
                },
            },
            name: name.name,
        }) as *mut AstExpr)
    }
}
