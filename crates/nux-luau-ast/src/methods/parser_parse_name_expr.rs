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

        if let Some(local) = value.copied().filter(|p| !p.is_null()) {
            let local_ref = unsafe { &*local };
            if local_ref.function_depth < self.type_function_depth {
                let local_name =
                    unsafe { core::ffi::CStr::from_ptr(local_ref.name.value).to_string_lossy() };
                return Ok(self.report_expr_error(
                    self.lexer.current().location,
                    AstArray::default(),
                    format_args!(
                        "Type function cannot reference outer local '{}'",
                        local_name
                    ),
                )? as *mut AstExpr);
            }

            let upvalue = local_ref.function_depth != self.function_stack.len().saturating_sub(1);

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
