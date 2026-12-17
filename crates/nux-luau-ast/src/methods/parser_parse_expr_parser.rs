use crate::arena::ExprId;
use crate::records::ast_name_table::AstNameTable;
use crate::records::parse_node_result::ParseNodeResult;
use crate::records::parse_options::ParseOptions;
use crate::records::parser::Parser;

impl Parser<'static, 'static> {
    pub fn parse_expr(
        buffer: &str,
        names: &mut AstNameTable,
        options: ParseOptions,
    ) -> ParseNodeResult<ExprId> {
        Parser::run_parse(buffer, names, options, |parser| parser.parse_expr_i32(0))
    }
}
