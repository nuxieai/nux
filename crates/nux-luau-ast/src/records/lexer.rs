use crate::enums::brace_type::BraceType;
use crate::records::ast_name_table::AstNameTable;
use crate::records::lexeme::Lexeme;
use crate::records::location::Location;

#[derive(Debug)]
pub struct Lexer<'src, 'names> {
    pub(crate) buffer: &'src [u8],

    pub(crate) offset: u32,

    pub(crate) line: u32,
    pub(crate) line_offset: u32,

    pub(crate) lexeme: Lexeme,

    pub(crate) prev_location: Location,

    pub(crate) names: &'names mut AstNameTable,

    pub(crate) skip_comments: bool,
    pub(crate) read_names: bool,

    pub(crate) brace_stack: alloc::vec::Vec<BraceType>,
}

impl<'src, 'names> Lexer<'src, 'names> {
    pub const BRACE_TYPE_INTERPOLATED_STRING: BraceType = BraceType::InterpolatedString;
    pub const BRACE_TYPE_NORMAL: BraceType = BraceType::Normal;

    /// Returns the source byte slice being tokenized.
    #[inline]
    pub fn source(&self) -> &'src [u8] {
        self.buffer
    }

    /// Returns the interned identifier table used by this lexer.
    #[inline]
    pub fn names(&self) -> &AstNameTable {
        self.names
    }
}
