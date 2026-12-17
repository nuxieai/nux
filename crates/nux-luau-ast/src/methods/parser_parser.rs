use crate::arena::AstArena;
use crate::cst::CstNodeMap;
use crate::records::allocator::Allocator;
use crate::records::ast_name::AstName;
use crate::records::ast_name_table::AstNameTable;
use crate::records::function::Function;
use crate::records::lexeme::{Lexeme, Type};
use crate::records::lexer::Lexer;
use crate::records::location::Location;
use crate::records::parse_options::ParseOptions;
use crate::records::parser::Parser;
use crate::records::position::Position;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

// C++ `kParseNameError = "%error-id%"` (ParseResult.h). The port used "(error)".
const K_PARSE_NAME_ERROR: &str = "%error-id%";

impl Parser<'_, '_> {
    /// Allocate a value in this parser's arena.
    ///
    /// Sound because `Parser::new` / `Parser::new_bytes` are `pub(crate)` and only
    /// constructed inside `Parser::parse_bytes` / `Parser::run_parse` with a valid
    /// `&mut Allocator` that outlives the `Parser`; the short-lived `&mut Allocator`
    /// created here never overlaps `self.lexer`'s `AstNameTable` accesses.
    #[inline]
    pub(crate) fn alloc<T>(&mut self, value: T) -> *mut T {
        unsafe { (*self.allocator).alloc(value) }
    }

    #[inline]
    pub(crate) fn allocate(&mut self, size: usize) -> *mut u8 {
        unsafe { (*self.allocator).allocate(size) }
    }

    #[inline]
    pub(crate) fn push_match_recovery_stop(&mut self, token: usize) {
        if let Some(slot) = self.match_recovery_stop_on_token.get_mut(token) {
            *slot = slot.saturating_add(1);
        }
    }

    #[inline]
    pub(crate) fn pop_match_recovery_stop(&mut self, token: usize) {
        if let Some(slot) = self.match_recovery_stop_on_token.get_mut(token) {
            *slot = slot.saturating_sub(1);
        }
    }

    #[inline]
    pub(crate) fn inc_loop_depth(&mut self) {
        if let Some(func) = self.function_stack.last_mut() {
            func.loop_depth = func.loop_depth.saturating_add(1);
        }
    }

    #[inline]
    pub(crate) fn dec_loop_depth(&mut self) {
        if let Some(func) = self.function_stack.last_mut() {
            func.loop_depth = func.loop_depth.saturating_sub(1);
        }
    }

    #[inline]
    pub(crate) fn current_loop_depth(&self) -> u32 {
        self.function_stack.last().map_or(0, |f| f.loop_depth)
    }
}

impl<'src, 'names> Parser<'src, 'names> {
    pub(crate) fn new(
        buffer: &'src str,
        names: &'names mut AstNameTable,
        allocator: *mut Allocator,
        options: ParseOptions,
    ) -> Self {
        Parser::new_bytes(buffer.as_bytes(), names, allocator, options)
    }

    /// [`Parser::new`] over raw source bytes. C++ `Parser` takes a
    /// `const char*` and a length, so a source need not be UTF-8 (string
    /// literals may hold any byte); the lexer reads the same byte slice
    /// either way.
    pub(crate) fn new_bytes(
        buffer: &'src [u8],
        names: &'names mut AstNameTable,
        allocator: *mut Allocator,
        mut options: ParseOptions,
    ) -> Self {
        let (resume_position, arena, local_map, local_stack) = match options.parse_fragment.take() {
            Some(fragment) => (
                fragment.resume_position,
                fragment.arena,
                fragment.local_map,
                fragment.local_stack,
            ),
            None => (
                Position { line: 0, column: 0 },
                AstArena::new(),
                DenseHashMap::new(AstName::default()),
                alloc::vec::Vec::with_capacity(16),
            ),
        };

        let name_self = names.get_or_add_str("self");
        let name_number = names.get_or_add_str("number");
        let name_error = names.get_or_add_str(K_PARSE_NAME_ERROR);
        let name_nil = names.get_or_add_str("nil");

        let mut parser = Parser {
            options,
            lexer: Lexer::new(buffer, names, resume_position),
            allocator,
            arena,
            comment_locations: alloc::vec::Vec::new(),
            hotcomments: alloc::vec::Vec::new(),
            lexemes: alloc::vec::Vec::new(),
            hotcomment_header: true,
            recursion_counter: 0,
            name_self,
            name_number,
            name_error,
            name_nil,
            end_mismatch_suspect: None,
            function_stack: alloc::vec::Vec::with_capacity(8),
            type_function_depth: 0,
            local_map,
            local_stack,
            classes_within_module: DenseHashMap::new(AstName::default()),
            parse_errors: alloc::vec::Vec::new(),
            // C++ sizes this `[unsigned(Lexeme::Type::Reserved_END)]`; 256 only
            // covered char tokens and overflowed on reserved-keyword types
            // (ReservedEnd=296 indexed into a len-256 vec).
            match_recovery_stop_on_token: alloc::vec![0; Type::Reserved_END.0 as usize],
            declared_export_bindings: DenseHashMap::new(AstName::default()),
            has_module_return: false,
            scratch_attr: alloc::vec::Vec::new(),
            scratch_stat: alloc::vec::Vec::with_capacity(16),
            scratch_string: alloc::vec::Vec::new(),
            scratch_string_2: alloc::vec::Vec::new(),
            scratch_expr: alloc::vec::Vec::with_capacity(16),
            scratch_expr_aux: alloc::vec::Vec::new(),
            scratch_name: alloc::vec::Vec::new(),
            scratch_pack_name: alloc::vec::Vec::new(),
            scratch_binding: alloc::vec::Vec::with_capacity(16),
            scratch_local: alloc::vec::Vec::with_capacity(16),
            scratch_table_type_props: alloc::vec::Vec::new(),
            scratch_cst_table_type_props: alloc::vec::Vec::new(),
            scratch_type: alloc::vec::Vec::new(),
            scratch_type_or_pack: alloc::vec::Vec::new(),
            scratch_declared_class_props: alloc::vec::Vec::new(),
            scratch_class_declarations: alloc::vec::Vec::new(),
            scratch_item: alloc::vec::Vec::new(),
            scratch_cst_item: alloc::vec::Vec::new(),
            scratch_arg_name: alloc::vec::Vec::new(),
            scratch_generic_types: alloc::vec::Vec::new(),
            scratch_generic_type_packs: alloc::vec::Vec::new(),
            scratch_opt_arg_name: alloc::vec::Vec::new(),
            scratch_position: alloc::vec::Vec::new(),
            scratch_position_2: alloc::vec::Vec::new(),
            scratch_cst_attr_list: alloc::vec::Vec::new(),
            scratch_data: alloc::vec::Vec::new(),
            cst_type_instantiations: alloc::vec::Vec::new(),
            cst_expr_functions: alloc::vec::Vec::new(),
            cst_node_map: CstNodeMap::new(),
        };

        let mut top = Function {
            vararg: true,
            loop_depth: 0,
        };
        parser.function_stack.push(top);

        if let Some(slot) = parser
            .match_recovery_stop_on_token
            .get_mut(Type::ReservedEnd.0 as usize)
        {
            *slot = 0;
        }
        if let Some(slot) = parser
            .match_recovery_stop_on_token
            .get_mut(Type::Eof.0 as usize)
        {
            *slot = 1;
        }

        parser.lexer.set_skip_comments(true);

        LUAU_ASSERT!(parser.hotcomment_header);
        parser.next_lexeme();

        parser.hotcomment_header = false;

        parser
    }
}
