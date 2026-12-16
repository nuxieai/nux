use crate::records::allocator::Allocator;
use crate::records::ast_name_table::AstNameTable;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parse_error::ParseError;
use crate::records::parse_node_result::ParseNodeResult;
use crate::records::parse_options::ParseOptions;
use crate::records::parser::Parser;
use nux_luau_common::macros::luau_timetrace_scope::LUAU_TIMETRACE_SCOPE;

impl Parser<'static, 'static> {
    pub fn run_parse<'src, 'names, Node, F>(
        buffer: &'src str,
        buffer_size: usize,
        names: &'names mut AstNameTable,
        allocator: &mut Allocator,
        options: ParseOptions,
        f: F,
    ) -> ParseNodeResult<Node>
    where
        F: FnOnce(
            &mut Parser<'src, 'names>,
        ) -> Result<*mut Node, crate::records::parser::ParseAbort>,
    {
        LUAU_TIMETRACE_SCOPE!("Parser::parse", "Parser");

        if u32::try_from(buffer.len()).is_err() {
            return ParseNodeResult {
                root: core::ptr::null_mut(),
                lines: 0,
                hotcomments: Vec::new(),
                errors: alloc::vec![ParseError::new(
                    Location::default(),
                    alloc::string::String::from("Source size exceeds maximum supported length"),
                )],
                comment_locations: Vec::new(),
                cst_node_map: nux_luau_common::records::dense_hash_map::DenseHashMap::new(
                    core::ptr::null_mut(),
                ),
            };
        }

        let mut p = Parser::new(buffer, names, allocator as *mut Allocator, options);

        match f(&mut p) {
            Ok(expr) => {
                let current_lexeme = p.lexer.current();

                let mut lines = current_lexeme.location.end.line;
                if buffer_size > 0
                    && buffer
                        .as_bytes()
                        .get(buffer_size.saturating_sub(1))
                        .is_some_and(|&b| b != b'\n')
                {
                    lines = lines.saturating_add(1);
                }

                let eof = p.lexer.next();
                let mut root = expr;

                if eof.r#type != Type::Eof {
                    root = core::ptr::null_mut();
                    p.parse_errors.push(ParseError::new(
                        eof.location,
                        "Expected end of file".to_string(),
                    ));
                }

                ParseNodeResult {
                    root,
                    lines: lines as usize,
                    hotcomments: std::mem::take(&mut p.hotcomments),
                    errors: std::mem::take(&mut p.parse_errors),
                    comment_locations: std::mem::take(&mut p.comment_locations),
                    cst_node_map: core::mem::replace(
                        &mut p.cst_node_map,
                        nux_luau_common::records::dense_hash_map::DenseHashMap::new(
                            core::ptr::null_mut(),
                        ),
                    ),
                }
            }
            Err(crate::records::parser::ParseAbort) => ParseNodeResult {
                root: core::ptr::null_mut(),
                lines: 0,
                hotcomments: Vec::new(),
                errors: std::mem::take(&mut p.parse_errors),
                comment_locations: Vec::new(),
                cst_node_map: core::mem::replace(
                    &mut p.cst_node_map,
                    nux_luau_common::records::dense_hash_map::DenseHashMap::new(
                        core::ptr::null_mut(),
                    ),
                ),
            },
        }
    }
}
