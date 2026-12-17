//! Node: `cxx:Method:Luau.Ast:Ast/src/Parser.cpp:1683:parseDeclaredExternTypeMethod`
//!
//! Faithful port of `Parser::parseDeclaredExternTypeMethod` — parse one method
//! signature inside a `declare class`: `name(self, args...): ret`. The first
//! parameter must be an unannotated `self`; every other must be annotated. The
//! result is an `AstTypeFunction` wrapped in an `AstDeclaredExternTypeProperty`
//! (generic method declarations are not yet supported, matching the C++ TODO).

use crate::arena::{AstSlice, AttrId, TypePackId};
use crate::enums::ast_table_access::AstTableAccess;
use crate::records::ast_declared_extern_type_property::AstDeclaredExternTypeProperty;
use crate::records::ast_type_list::AstTypeList;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;
use crate::scratch::{ScratchBinding, ScratchOptArgName, ScratchType};

impl Parser<'_, '_> {
    pub fn parse_declared_extern_type_method(
        &mut self,
        attributes: AstSlice<AttrId>,
    ) -> Result<AstDeclaredExternTypeProperty, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location;

        self.next_lexeme();

        let fn_name = self.parse_name("function name")?;

        // TODO: generic method declarations CLI-39909
        let generics = AstSlice::EMPTY;
        let generic_packs = AstSlice::EMPTY;

        let match_paren = *self.lexer.current();
        self.expect_and_consume_char('(', "function parameter list start")?;

        let mut args_guard = self.scratch_guard::<ScratchBinding>();
        let args = args_guard.mark();
        let p = args_guard.parser();

        let mut vararg = false;
        let mut vararg_annotation = TypePackId::NONE;
        if p.lexer.current().r#type != Type(b')' as i32) {
            let (v, _vl, va) = p.parse_binding_list(args, true, None, None, None, false)?;
            vararg = v;
            vararg_annotation = va;
        }

        p.expect_match_and_consume(')', &MatchLexeme::new(&match_paren), false)?;

        let mut ret_types = p.parse_optional_return_type(None)?;
        if ret_types.is_none() {
            let loc = p.lexer.current().location;
            ret_types = p
                .arena
                .alloc_type_pack_explicit(loc, AstTypeList::default());
        }
        let end = *p.lexer.previous_location();

        let mut vars_guard = p.scratch_guard2::<ScratchType, ScratchOptArgName>();
        let (vars, var_names) = vars_guard.marks();
        let p = vars_guard.parser();

        let invalid_first_param = match p.scratch_first(args) {
            None => true,
            Some(first) => {
                !p.lexer.names().eq_str(first.name.name, "self") || first.annotation.is_some()
            }
        };
        if invalid_first_param {
            let err = p.report_type_error(
                Location::new(start.begin, end.end),
                AstSlice::EMPTY,
                format_args!("'self' must be present as the unannotated first parameter"),
            )?;
            return Ok(AstDeclaredExternTypeProperty {
                name: fn_name.name,
                name_location: fn_name.location,
                ty: err,
                is_method: true,
                location: Location::default(),
                access: AstTableAccess::ReadWrite,
            });
        }

        // Skip the first index ('self').
        let args_len = p.scratch_len(args);
        for i in 1..args_len {
            let Some((arg_name, annotation)) = p
                .scratch_get(args, i)
                .map(|b| ((b.name.name, b.name.location), b.annotation))
            else {
                continue;
            };
            p.scratch_push(var_names, Some(arg_name));

            if annotation.is_some() {
                p.scratch_push(vars, annotation);
            } else {
                let err = p.report_type_error(
                    Location::new(start.begin, end.end),
                    AstSlice::EMPTY,
                    format_args!("All declaration parameters aside from 'self' must be annotated"),
                )?;
                p.scratch_push(vars, err);
            }
        }

        if vararg && vararg_annotation.is_none() {
            p.report(
                start,
                format_args!("All declaration parameters aside from 'self' must be annotated"),
            )?;
        }

        let arg_types = AstTypeList {
            types: p.copy_scratch_types(vars),
            tail_type: vararg_annotation,
        };
        let arg_names = p.copy_scratch_opt_arg_names(var_names);

        let fn_type = p.arena.alloc_type_function(
            Location::new(start.begin, end.end),
            attributes,
            generics,
            generic_packs,
            arg_types,
            arg_names,
            ret_types,
        );

        Ok(AstDeclaredExternTypeProperty {
            name: fn_name.name,
            name_location: fn_name.location,
            ty: fn_type,
            is_method: true,
            location: Location::new(start.begin, end.end),
            access: AstTableAccess::ReadWrite,
        })
    }
}
