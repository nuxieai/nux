use crate::arena::TypeId;
use crate::records::ast_name_table::AstNameTable;
use crate::records::parse_node_result::ParseNodeResult;
use crate::records::parse_options::ParseOptions;
use crate::records::parser::Parser;
use nux_luau_common::macros::luau_timetrace_scope::LUAU_TIMETRACE_SCOPE;

impl Parser<'static, 'static> {
    pub fn parse_type(
        buffer: &str,
        names: &mut AstNameTable,
        options: ParseOptions,
    ) -> ParseNodeResult<TypeId> {
        LUAU_TIMETRACE_SCOPE!("Parser::parseType", "Parser");

        Parser::run_parse::<TypeId, _>(buffer, names, options, |parser| {
            parser.parse_type_bool(false)
        })
    }
}
