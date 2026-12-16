//! Node: `cxx:Method:Luau.Ast:Ast/src/Parser.cpp:1405:parseTypeAlias`
//!
//! Faithful port of `Parser::parseTypeAlias` — `type Name<generics> = Type`
//! (delegating to `parse_type_function` for `type function`). The `type` keyword
//! is already consumed by the caller. A missing name falls back to the parser's
//! error name. Generic comma positions are gathered in a scratch arena and
//! copied into the CST node only under `store_cst_data`.

use crate::records::ast_node::AstNode;
use crate::records::ast_stat::AstStat;
use crate::records::ast_stat_type_alias::AstStatTypeAlias;
use crate::records::cst_node::CstNode;
use crate::records::cst_stat_type_alias::CstStatTypeAlias;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::name::Name;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::ScratchPosition;

impl Parser<'_, '_> {
    pub fn parse_type_alias(
        &mut self,
        start: &Location,
        exported: bool,
        type_keyword_position: Position,
    ) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        // parsing a type function
        if self.lexer.current().r#type == Type::ReservedFunction {
            return self.parse_type_function(start, exported, type_keyword_position);
        }

        // note: `type` token is already parsed for us, so we just parse the rest
        let name = match self.parse_name_opt("type name")? {
            Some(name) => name,
            // Use error name if the name is missing
            None => Name {
                name: self.name_error,
                location: self.lexer.current().location,
            },
        };

        let mut generics_open_position = Position::missing();
        let mut generics_close_position = Position::missing();
        let mut guard = self.scratch_guard::<ScratchPosition>();
        let generics_comma_positions = guard.mark();
        let p = guard.parser();
        let (generics, generic_packs) = if p.options.store_cst_data {
            p.parse_generic_type_list(
                true,
                Some(&mut generics_open_position),
                Some(generics_comma_positions),
                Some(&mut generics_close_position),
            )?
        } else {
            p.parse_generic_type_list(true, None, None, None)?
        };

        let equals_found = p.expect_and_consume_char('=', "type alias")?;
        let equals_position = if equals_found {
            p.lexer.previous_location().begin
        } else {
            Position::missing()
        };

        let type_ = p.parse_type_bool(false)?;

        let type_end = unsafe { (*type_).base.location.end };
        let node = p.alloc(AstStatTypeAlias::new_simple(
            Location::new(start.begin, type_end),
            name.name,
            name.location,
            generics,
            generic_packs,
            type_,
            exported,
        ));

        if p.options.store_cst_data {
            let generics_comma = p.copy_scratch(generics_comma_positions);
            let cst_node = p.alloc(CstStatTypeAlias::new(
                type_keyword_position,
                generics_open_position,
                generics_comma,
                generics_close_position,
                equals_position,
            ));
            p.cst_node_map
                .try_insert(node as *mut AstNode, cst_node as *mut CstNode);
        }

        Ok(node as *mut AstStat)
    }
}
