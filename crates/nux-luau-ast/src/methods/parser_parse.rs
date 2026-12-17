use crate::arena::BlockId;
use crate::records::ast_name_table::AstNameTable;
use crate::records::location::Location;
use crate::records::parse_error::ParseError;
use crate::records::parse_options::ParseOptions;
use crate::records::parse_result::ParseResult;
use crate::records::parser::Parser;
use nux_luau_common::macros::luau_timetrace_scope::LUAU_TIMETRACE_SCOPE;

impl Parser<'static, 'static> {
    pub fn parse(buffer: &str, names: &mut AstNameTable, options: ParseOptions) -> ParseResult {
        Parser::parse_bytes(buffer.as_bytes(), names, options)
    }

    /// [`Parser::parse`] over raw source bytes (C++ `Parser::parse` takes
    /// `const char*` and a size), for sources that are not UTF-8.
    pub fn parse_bytes(
        buffer: &[u8],
        names: &mut AstNameTable,
        options: ParseOptions,
    ) -> ParseResult {
        LUAU_TIMETRACE_SCOPE!("Parser::parse", "Parser");

        if u32::try_from(buffer.len()).is_err() {
            return ParseResult {
                errors: alloc::vec![ParseError::new(
                    Location::default(),
                    alloc::string::String::from("Source size exceeds maximum supported length"),
                )],
                ..ParseResult::default()
            };
        }

        let mut p = Parser::new_bytes(buffer, names, options);

        match p.parse_chunk() {
            Ok(root) => {
                let current_lexeme = p.lexer.current();
                let mut line_count = current_lexeme.location.end.line;
                if buffer.last().is_some_and(|&b| b != b'\n') {
                    line_count = line_count.saturating_add(1);
                }
                let lines = line_count as usize;

                ParseResult {
                    root,
                    lines,
                    hotcomments: std::mem::take(&mut p.hotcomments),
                    errors: std::mem::take(&mut p.parse_errors),
                    comment_locations: std::mem::take(&mut p.comment_locations),
                    arena: core::mem::take(&mut p.arena),
                    cst_node_map: core::mem::take(&mut p.cst_node_map),
                    lexemes: std::mem::take(&mut p.lexemes),
                }
            }
            Err(crate::records::parser::ParseAbort) => ParseResult {
                root: BlockId::NONE,
                lines: 0,
                hotcomments: Vec::new(),
                errors: std::mem::take(&mut p.parse_errors),
                comment_locations: Vec::new(),
                arena: core::mem::take(&mut p.arena),
                cst_node_map: core::mem::take(&mut p.cst_node_map),
                lexemes: Vec::new(),
            },
        }
    }
}
