use crate::records::ast_array::AstArray;
use crate::records::ast_attr::AstAttr;
use crate::records::ast_expr_function::AstExprFunction;
use crate::records::ast_local::AstLocal;
use crate::records::ast_name::AstName;
use crate::records::ast_node::AstNode;
use crate::records::ast_type_pack::AstTypePack;
use crate::records::binding::Binding;
use crate::records::cst_expr_function::CstExprFunction;
use crate::records::cst_node::CstNode;
use crate::records::function::Function;
use crate::records::lexeme::{Lexeme, Type};
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::name::Name;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{ScratchBinding, ScratchCstAttrList, ScratchMark, ScratchPosition};

impl Parser<'_, '_> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn parse_function_body(
        &mut self,
        hasself: bool,
        match_function: &Lexeme,
        debugname: &AstName,
        local_name: Option<&Name>,
        attributes: &AstArray<*mut AstAttr>,
        is_const: bool,
        cst_attr_lists: Option<ScratchMark<ScratchCstAttrList>>,
    ) -> Result<(*mut AstExprFunction, *mut AstLocal), crate::records::parser::ParseAbort> {
        let mut start = match_function.location;
        if let Some(&first_attr) = attributes.as_slice().first() {
            start = unsafe { (*first_attr).base.location };
        }

        let cst_node = if self.options.store_cst_data {
            self.alloc(CstExprFunction::new())
        } else {
            core::ptr::null_mut()
        };

        if !cst_node.is_null() {
            if let Some(attr_lists) = cst_attr_lists {
                let copied_attr_lists = self.copy_scratch(attr_lists);
                unsafe {
                    (*cst_node).attr_lists = copied_attr_lists;
                }
            }
        }

        let (generics, generic_packs) = if !cst_node.is_null() {
            let mut guard = self.scratch_guard::<ScratchPosition>();
            let local_comma_positions = guard.mark();
            let p = guard.parser();
            let mut open_generics_position = Position::missing();
            let mut close_generics_position = Position::missing();
            let res = p.parse_generic_type_list(
                false,
                Some(&mut open_generics_position),
                Some(local_comma_positions),
                Some(&mut close_generics_position),
            )?;
            let generics_comma_positions = p.copy_scratch(local_comma_positions);
            unsafe {
                (*cst_node).open_generics_position = open_generics_position;
                (*cst_node).close_generics_position = close_generics_position;
                (*cst_node).generics_comma_positions = generics_comma_positions;
            }
            res
        } else {
            self.parse_generic_type_list(false, None, None, None)?
        };

        let match_paren = MatchLexeme::new(self.lexer.current());
        self.expect_and_consume_char('(', "function")?;

        self.push_match_recovery_stop(')' as usize);

        let mut guard = self.scratch_guard::<ScratchBinding>();
        let args = guard.mark();
        let p = guard.parser();

        let mut vararg = false;
        let mut vararg_location = Location::default();
        let mut vararg_annotation: *mut AstTypePack = core::ptr::null_mut();

        if p.lexer.current().r#type != Type(')' as i32) {
            if !cst_node.is_null() {
                let mut args_comma_positions = AstArray::default();
                let mut vararg_annotation_colon_position = Position::missing();
                let res = p.parse_binding_list(
                    args,
                    true,
                    Some(&mut args_comma_positions),
                    None,
                    Some(&mut vararg_annotation_colon_position),
                    false,
                )?;
                unsafe {
                    (*cst_node).args_comma_positions = args_comma_positions;
                    (*cst_node).vararg_annotation_colon_position = vararg_annotation_colon_position;
                }
                vararg = res.0;
                vararg_location = res.1;
                vararg_annotation = res.2;
            } else {
                let res = p.parse_binding_list(args, true, None, None, None, false)?;
                vararg = res.0;
                vararg_location = res.1;
                vararg_annotation = res.2;
            }
        }

        let mut arg_location: Option<Location> = None;
        if match_paren.type_ == Type('(' as i32) && p.lexer.current().r#type == Type(')' as i32) {
            arg_location = Some(Location::new(
                match_paren.position,
                p.lexer.current().location.end,
            ));
        }

        p.expect_match_and_consume(')', &match_paren, true)?;

        p.pop_match_recovery_stop(')' as usize);

        let mut return_specifier_position = Position::missing();
        let typelist = p.parse_optional_return_type(if !cst_node.is_null() {
            Some(&mut return_specifier_position)
        } else {
            None
        })?;
        let mut fun_local: *mut AstLocal = core::ptr::null_mut();
        if let Some(local_name) = local_name {
            let binding = Binding::new(
                *local_name,
                core::ptr::null_mut(),
                Position::new(0, 0),
                is_const,
            );
            fun_local = p.push_local(&binding);
        }

        let locals_begin = p.save_locals();

        let mut fun = Function::new();
        fun.vararg = vararg;

        p.function_stack.push(fun);

        let (self_, vars) = p.prepare_function_arguments(&start, hasself, args);

        let body = p.parse_block()?;

        p.function_stack.pop();

        p.restore_locals(locals_begin);

        let end = p.lexer.current().location;

        let has_end =
            p.expect_match_end_and_consume(Type::ReservedEnd, &MatchLexeme::new(match_function))?;
        unsafe {
            (*body).has_end = has_end;
        }

        let function_depth = p.function_stack.len();
        let node = p.alloc(AstExprFunction::new(
            Location::new(start.begin, end.end),
            *attributes,
            generics,
            generic_packs,
            self_,
            vars,
            vararg,
            vararg_location,
            body,
            function_depth,
            *debugname,
            typelist,
            vararg_annotation,
            arg_location,
        ));

        if p.options.store_cst_data {
            let args_annotation_colon_positions = p.extract_annotation_colon_positions(args);
            unsafe {
                (*cst_node).function_keyword_position = match_function.location.begin;
                (*cst_node).args_annotation_colon_positions = args_annotation_colon_positions;
                (*cst_node).return_specifier_position = return_specifier_position;
            }
            p.cst_node_map
                .try_insert(node as *mut AstNode, cst_node as *mut CstNode);
        }

        Ok((node, fun_local))
    }
}
