use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_call::AstExprCall;
use crate::records::ast_expr_index_name::AstExprIndexName;
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::cst_expr_call::CstExprCall;
use crate::records::cst_type_instantiation::CstTypeInstantiation;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::name::Name;
use crate::records::parser::Parser;
use crate::records::position::Position;

impl Parser<'_, '_> {
    #[inline(never)]
    fn parse_method_call_type_arguments(
        &mut self,
    ) -> Result<
        (AstArray<AstTypeOrPack>, *mut CstTypeInstantiation),
        crate::records::parser::ParseAbort,
    > {
        if self.options.store_cst_data {
            let mut instantiation = CstTypeInstantiation::default();
            let type_arguments =
                self.parse_type_instantiation_expr(Some(&mut instantiation), None)?;
            let cst_type_arguments = self.alloc(instantiation);
            Ok((type_arguments, cst_type_arguments))
        } else {
            let type_arguments = self.parse_type_instantiation_expr(None, None)?;
            Ok((type_arguments, core::ptr::null_mut()))
        }
    }

    #[inline(never)]
    fn alloc_default_cst_type_instantiation(&mut self) -> *mut CstTypeInstantiation {
        self.alloc(CstTypeInstantiation::default())
    }

    pub fn parse_method_call(
        &mut self,
        start: Position,
        mut expr: *mut AstExpr,
    ) -> Result<*mut AstExpr, crate::records::parser::ParseAbort> {
        let op_position = self.lexer.current().location.begin;
        self.next_lexeme();

        let index: Name = self.parse_index_name("method name", &op_position)?;

        let func = self.alloc(AstExprIndexName::new(
            Location::new(start, index.location.end),
            expr,
            index.name,
            index.location,
            op_position,
            ':' as core::ffi::c_char,
        ));

        let (type_arguments, cst_type_arguments) = if self.lexer.current().r#type
            == Type('<' as i32)
            && self.lexer.lookahead().r#type == Type('<' as i32)
        {
            self.parse_method_call_type_arguments()?
        } else if self.options.store_cst_data {
            (
                AstArray::default(),
                self.alloc_default_cst_type_instantiation(),
            )
        } else {
            (AstArray::default(), core::ptr::null_mut())
        };

        expr = self.parse_function_args(func as *mut AstExpr, true)?;

        if self.options.store_cst_data {
            if let Some(cst_node_ptr) = self
                .cst_node_map
                .find(&(expr as *mut crate::records::ast_node::AstNode))
            {
                let cst_node = unsafe { crate::rtti::cst_node_as::<CstExprCall>(*cst_node_ptr) };
                if !cst_node.is_null() {
                    unsafe {
                        (*cst_node).explicit_types = cst_type_arguments;
                    }
                } else {
                    nux_luau_common::LUAU_ASSERT!(false);
                }
            }
        }

        if !expr.is_null() && type_arguments.size > 0 {
            let call = unsafe {
                crate::rtti::ast_node_as::<AstExprCall>(
                    expr as *mut crate::records::ast_node::AstNode,
                )
            };
            if !call.is_null() {
                unsafe {
                    (*call).type_arguments = type_arguments;
                }
            }
        }

        Ok(expr)
    }
}
