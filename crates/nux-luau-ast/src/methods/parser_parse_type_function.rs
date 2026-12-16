use crate::records::ast_array::AstArray;
use crate::records::ast_attr::AstAttr;
use crate::records::ast_expr_function::AstExprFunction;
use crate::records::ast_stat::AstStat;
use crate::records::ast_stat_type_function::AstStatTypeFunction;
use crate::records::cst_stat_type_function::CstStatTypeFunction;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::name::Name;
use crate::records::parser::Parser;
use crate::records::position::Position;

impl Parser {
    pub fn parse_type_function(
        &mut self,
        start: &Location,
        exported: bool,
        type_keyword_position: Position,
    ) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        let match_fn = *self.lexer.current();
        self.next_lexeme();

        let errors_at_start = self.parse_errors.len();

        let fn_name = self.parse_name_opt("type function name")?;
        let fn_name =
            fn_name.unwrap_or_else(|| Name::new(self.name_error, self.lexer.current().location));

        self.push_match_recovery_stop(Type::ReservedEnd.0 as usize);

        let old_type_function_depth = self.type_function_depth;
        self.type_function_depth = self.function_stack.len();

        let body = self
            .parse_function_body(
                false,
                &match_fn,
                &fn_name.name,
                None,
                &AstArray {
                    data: std::ptr::null_mut(),
                    size: 0,
                },
                false,
                core::ptr::null_mut(),
            )?
            .0;

        self.type_function_depth = old_type_function_depth;

        self.pop_match_recovery_stop(Type::ReservedEnd.0 as usize);

        let has_errors = self.parse_errors.len() > errors_at_start;

        let body_end = unsafe { (*body).base.base.location.end };
        let node = self.alloc(AstStatTypeFunction::new(
            Location::new(start.begin, body_end),
            fn_name.name,
            fn_name.location,
            body,
            exported,
            has_errors,
        ));

        if self.options.store_cst_data {
            let cst_node = self.alloc(CstStatTypeFunction::new(
                type_keyword_position,
                match_fn.location.begin,
            ));
            self.cst_node_map.try_insert(
                node as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }

        Ok(node as *mut AstStat)
    }
}
