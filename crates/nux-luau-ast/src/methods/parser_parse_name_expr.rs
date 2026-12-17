use crate::arena::{AstSlice, ExprId};
use crate::records::name::Name;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn parse_name_expr(
        &mut self,
        context: &str,
    ) -> Result<ExprId, crate::records::parser::ParseAbort> {
        let Some(name): Option<Name> = self.parse_name_opt(context)? else {
            let location = self.lexer.current().location;
            let message_index = (self.parse_errors.len() as u32).saturating_sub(1);

            return Ok(self
                .arena
                .alloc_expr_error(location, AstSlice::EMPTY, message_index));
        };

        let value = self.local_map.find(&name.name);

        if let Some(local) = value.copied().filter(|id| id.is_some()) {
            if let Some((local_fn_depth, local_name_id)) =
                self.arena.local(local).map(|l| (l.function_depth, l.name))
            {
                if local_fn_depth < self.type_function_depth {
                    let local_name = self.lexer.names().as_str_lossy(local_name_id).into_owned();
                    return self.report_expr_error(
                        self.lexer.current().location,
                        AstSlice::EMPTY,
                        format_args!(
                            "Type function cannot reference outer local '{}'",
                            local_name
                        ),
                    );
                }

                let upvalue = local_fn_depth != self.function_stack.len().saturating_sub(1);

                return Ok(self.arena.alloc_expr_local(name.location, local, upvalue));
            }
        }

        Ok(self.arena.alloc_expr_global(name.location, name.name))
    }
}
