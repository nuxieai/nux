//! Inline port of the upstream Luau lexer unit tests (`luau/tests/Lexer.test.cpp`,
//! `TEST_SUITE("LexerTests")`). Each C++ `TEST_CASE` becomes a Rust `#[test]`.
//! These are collocated unit tests for the hand-ported lexer; they exercise only
//! the lexer (no Analysis dependency) and run under `cargo test -p luau-ast`.
//!
//! API mapping vs C++:
//! - `Lexer lexer(input, size, table)` -> `Lexer::new(input, &mut names, Position{0,0})`
//! - `lexeme.type` -> `lexeme.r#type` (a `Type(i32)` newtype; char tokens are `Type(c)`)
//! - `lexeme.location` -> `lexeme.location` (`Location{begin,end}`)
//! - `lexeme.getBlockDepth()` -> `lexeme.getBlock_depth(source)` (translated name)
//! - `lexeme.data`/`getLength()` -> `lexeme.data_bytes(source)`/`get_length()`
//! - `lexeme.name` -> `lexeme.data.as_name()` (read as a C string)

#![cfg(test)]
#![allow(non_snake_case)]

use crate::enums::type_lexer::Type;
use crate::functions::find_confusable::find_confusable;
use crate::records::ast_name_table::AstNameTable;
use crate::records::lexeme::{Lexeme, QuoteStyle};
use crate::records::lexer::Lexer;
use crate::records::location::Location;
use crate::records::parse_options::ParseOptions;
use crate::records::parser::Parser;
use crate::records::position::Position;

/// Set up a lexer directly over `input` (no NUL terminator needed) and run `f`.
fn with_lexer<R>(input: &[u8], f: impl FnOnce(&mut Lexer<'_, '_>) -> R) -> R {
    let mut names = AstNameTable::new();
    let mut lexer = Lexer::new(input, &mut names, Position { line: 0, column: 0 });
    f(&mut lexer)
}

fn loc(bl: u32, bc: u32, el: u32, ec: u32) -> Location {
    Location {
        begin: Position {
            line: bl,
            column: bc,
        },
        end: Position {
            line: el,
            column: ec,
        },
    }
}

/// A single-character token's type (`':'`, `'{'`, ...): the char's code point.
fn ch(c: u8) -> Type {
    Type(c as i32)
}

/// The interned name of a `Name`/reserved lexeme (`Lexeme::name` in C++).
fn name_str(lx: &Lexeme, names: &AstNameTable) -> String {
    names.as_str_lossy(lx.data.as_name()).into_owned()
}

/// The raw payload bytes of a data-bearing lexeme (`std::string(lexeme.data,
/// lexeme.getLength())` in C++).
fn data_bytes(lx: &Lexeme, source: &[u8]) -> Vec<u8> {
    lx.data_bytes(source)
        .expect("data-bearing lexeme must have in-bounds byte slice")
        .to_vec()
}

#[test]
fn broken_string_works() {
    with_lexer(b"[[", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::BrokenString);
        assert_eq!(lexeme.location, loc(0, 0, 0, 2));
    });
}

#[test]
fn broken_comment() {
    with_lexer(b"--[[  ", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::BrokenComment);
        assert_eq!(lexeme.location, loc(0, 0, 0, 6));
    });
}

#[test]
fn broken_comment_kept() {
    with_lexer(b"--[[  ", |lexer| {
        lexer.set_skip_comments(true);
        assert_eq!(lexer.next().r#type, Type::BrokenComment);
    });
}

#[test]
fn comment_skipped() {
    with_lexer(b"--  ", |lexer| {
        lexer.set_skip_comments(true);
        assert_eq!(lexer.next().r#type, Type::Eof);
    });
}

#[test]
fn multiline_comment_with_lexeme_in_and_after() {
    with_lexer(b"--[[ function \n]] end", |lexer| {
        let comment = *lexer.next();
        let end = *lexer.next();
        assert_eq!(comment.r#type, Type::BlockComment);
        assert_eq!(comment.location, loc(0, 0, 1, 2));
        assert_eq!(end.r#type, Type::ReservedEnd);
        assert_eq!(end.location, loc(1, 3, 1, 6));
    });
}

#[test]
fn test_broken_escape_tolerant() {
    let input = br"'\3729472897292378'";
    with_lexer(input, |lexer| {
        let item = *lexer.next();
        assert_eq!(item.r#type, Type::QuotedString);
        assert_eq!(item.location, loc(0, 0, 0, input.len() as u32));
    });
}

#[test]
fn test_big_delimiters() {
    with_lexer(b"--[===[\n\n\n\n]===]", |lexer| {
        let item = *lexer.next();
        assert_eq!(item.r#type, Type::BlockComment);
        assert_eq!(item.location, loc(0, 0, 4, 5));
    });
}

#[test]
fn lookahead() {
    with_lexer(b"foo --[[ comment ]] bar : nil end", |lexer| {
        lexer.set_skip_comments(true);
        lexer.next(); // must call next() before reading data at least once

        let cur = *lexer.current();
        assert_eq!(cur.r#type, Type::Name);
        assert_eq!(name_str(&cur, lexer.names()), "foo");
        let la = lexer.lookahead();
        assert_eq!(la.r#type, Type::Name);
        assert_eq!(name_str(&la, lexer.names()), "bar");

        lexer.next();
        let cur = *lexer.current();
        assert_eq!(cur.r#type, Type::Name);
        assert_eq!(name_str(&cur, lexer.names()), "bar");
        assert_eq!(lexer.lookahead().r#type, ch(b':'));

        lexer.next();
        assert_eq!(lexer.current().r#type, ch(b':'));
        assert_eq!(lexer.lookahead().r#type, Type::ReservedNil);

        lexer.next();
        assert_eq!(lexer.current().r#type, Type::ReservedNil);
        assert_eq!(lexer.lookahead().r#type, Type::ReservedEnd);

        lexer.next();
        assert_eq!(lexer.current().r#type, Type::ReservedEnd);
        assert_eq!(lexer.lookahead().r#type, Type::Eof);

        lexer.next();
        assert_eq!(lexer.current().r#type, Type::Eof);
        assert_eq!(lexer.lookahead().r#type, Type::Eof);
    });
}

#[test]
fn string_interpolation_basic() {
    with_lexer(br#"`foo {"bar"}`"#, |lexer| {
        assert_eq!(lexer.next().r#type, Type::InterpStringBegin);
        assert_eq!(lexer.next().r#type, Type::QuotedString);
        let interp_end = *lexer.next();
        assert_eq!(interp_end.r#type, Type::InterpStringEnd);
        // The InterpStringEnd should start with }, not `.
        assert_eq!(interp_end.location.begin.column, 11);
    });
}

#[test]
fn string_interpolation_full() {
    with_lexer(br#"`foo {"bar"} {"baz"} end`"#, |lexer| {
        let src = lexer.source();
        let interp_begin = *lexer.next();
        assert_eq!(interp_begin.r#type, Type::InterpStringBegin);
        assert_eq!(interp_begin.to_string(src, lexer.names()), "`foo {");

        let quote1 = *lexer.next();
        assert_eq!(quote1.r#type, Type::QuotedString);
        assert_eq!(quote1.to_string(src, lexer.names()), "\"bar\"");

        let interp_mid = *lexer.next();
        assert_eq!(interp_mid.r#type, Type::InterpStringMid);
        assert_eq!(interp_mid.to_string(src, lexer.names()), "} {");
        assert_eq!(interp_mid.location.begin.column, 11);

        let quote2 = *lexer.next();
        assert_eq!(quote2.r#type, Type::QuotedString);
        assert_eq!(quote2.to_string(src, lexer.names()), "\"baz\"");

        let interp_end = *lexer.next();
        assert_eq!(interp_end.r#type, Type::InterpStringEnd);
        assert_eq!(interp_end.to_string(src, lexer.names()), "} end`");
        assert_eq!(interp_end.location.begin.column, 19);
    });
}

#[test]
fn string_interpolation_double_brace() {
    with_lexer(br#"`foo{{bad}}bar`"#, |lexer| {
        let src = lexer.source();
        let broken_interp_begin = *lexer.next();
        assert_eq!(broken_interp_begin.r#type, Type::BrokenInterpDoubleBrace);
        assert_eq!(data_bytes(&broken_interp_begin, src), b"foo");

        assert_eq!(lexer.next().r#type, Type::Name);

        let interp_end = *lexer.next();
        assert_eq!(interp_end.r#type, Type::InterpStringEnd);
        assert_eq!(data_bytes(&interp_end, src), b"}bar");
    });
}

#[test]
fn string_interpolation_double_but_unmatched_brace() {
    with_lexer(br#"`{{oops}`, 1"#, |lexer| {
        assert_eq!(lexer.next().r#type, Type::BrokenInterpDoubleBrace);
        assert_eq!(lexer.next().r#type, Type::Name);
        assert_eq!(lexer.next().r#type, Type::InterpStringEnd);
        assert_eq!(lexer.next().r#type, ch(b','));
        assert_eq!(lexer.next().r#type, Type::Number);
    });
}

#[test]
fn string_interpolation_unmatched_brace() {
    let input =
        b"{\n        `hello {\"world\"}\n    } -- this might be incorrectly parsed as a string";
    with_lexer(input, |lexer| {
        assert_eq!(lexer.next().r#type, ch(b'{'));
        assert_eq!(lexer.next().r#type, Type::InterpStringBegin);
        assert_eq!(lexer.next().r#type, Type::QuotedString);
        assert_eq!(lexer.next().r#type, Type::BrokenString);
        assert_eq!(lexer.next().r#type, ch(b'}'));
    });
}

#[test]
fn string_interpolation_with_unicode_escape() {
    with_lexer(br"`\u{1F41B}`", |lexer| {
        assert_eq!(lexer.next().r#type, Type::InterpStringSimple);
        assert_eq!(lexer.next().r#type, Type::Eof);
    });
}

#[test]
fn single_quoted_string() {
    with_lexer(b"'test'", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::QuotedString);
        assert_eq!(lexeme.get_quote_style(lexer.source()), QuoteStyle::Single);
    });
}

#[test]
fn double_quoted_string() {
    with_lexer(b"\"test\"", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::QuotedString);
        assert_eq!(lexeme.get_quote_style(lexer.source()), QuoteStyle::Double);
    });
}

#[test]
fn lexer_determines_string_block_depth_0() {
    with_lexer(b"[[ test ]]", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::RawString);
        assert_eq!(lexeme.getBlock_depth(lexer.source()), 0);
    });
}

#[test]
fn lexer_determines_string_block_depth_0_multiline_1() {
    with_lexer(b"[[ test\n    ]]", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::RawString);
        assert_eq!(lexeme.getBlock_depth(lexer.source()), 0);
    });
}

#[test]
fn lexer_determines_string_block_depth_0_multiline_2() {
    with_lexer(b"[[\n    test\n    ]]", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::RawString);
        assert_eq!(lexeme.getBlock_depth(lexer.source()), 0);
    });
}

#[test]
fn lexer_determines_string_block_depth_0_multiline_3() {
    with_lexer(b"[[\n    test ]]", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::RawString);
        assert_eq!(lexeme.getBlock_depth(lexer.source()), 0);
    });
}

#[test]
fn lexer_determines_string_block_depth_1() {
    with_lexer(b"[=[[%s]]=]", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::RawString);
        assert_eq!(lexeme.getBlock_depth(lexer.source()), 1);
    });
}

#[test]
fn lexer_determines_string_block_depth_2() {
    with_lexer(b"[==[ test ]==]", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::RawString);
        assert_eq!(lexeme.getBlock_depth(lexer.source()), 2);
    });
}

#[test]
fn lexer_determines_string_block_depth_2_multiline_1() {
    with_lexer(b"[==[ test\n    ]==]", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::RawString);
        assert_eq!(lexeme.getBlock_depth(lexer.source()), 2);
    });
}

#[test]
fn lexer_determines_string_block_depth_2_multiline_2() {
    with_lexer(b"[==[\n    test\n    ]==]", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::RawString);
        assert_eq!(lexeme.getBlock_depth(lexer.source()), 2);
    });
}

#[test]
fn lexer_determines_string_block_depth_2_multiline_3() {
    with_lexer(b"[==[\n\n    test ]==]", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::RawString);
        assert_eq!(lexeme.getBlock_depth(lexer.source()), 2);
    });
}

#[test]
fn lexer_determines_comment_block_depth_0() {
    with_lexer(b"--[[ test ]]", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::BlockComment);
        assert_eq!(lexeme.getBlock_depth(lexer.source()), 0);
    });
}

// C++ duplicates the name `lexer_determines_string_block_depth_1`/`_2` for these
// two comment cases; renamed here to keep Rust test names unique and accurate.
// Node: `cxx:Test:Luau.UnitTest:tests/Lexer.test.cpp:406:lexer_determines_string_block_depth_1`
#[test]
fn lexer_determines_comment_block_depth_1() {
    with_lexer("--[=[ μέλλον ]=]".as_bytes(), |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::BlockComment);
        assert_eq!(lexeme.getBlock_depth(lexer.source()), 1);
    });
}

// Node: `cxx:Test:Luau.UnitTest:tests/Lexer.test.cpp:418:lexer_determines_string_block_depth_2`
#[test]
fn lexer_determines_comment_block_depth_2() {
    with_lexer(b"--[==[ test ]==]", |lexer| {
        let lexeme = *lexer.next();
        assert_eq!(lexeme.r#type, Type::BlockComment);
        assert_eq!(lexeme.getBlock_depth(lexer.source()), 2);
    });
}

#[test]
fn fixup_quoted_bytes_handles_non_utf8_byte_escapes() {
    let mut bytes = br"a\255\xfe\0b".to_vec();
    assert!(Lexer::fixup_quoted_bytes(&mut bytes));
    assert_eq!(bytes, vec![b'a', 0xff, 0xfe, 0x00, b'b']);

    let mut invalid_dec = br"\256".to_vec();
    assert!(!Lexer::fixup_quoted_bytes(&mut invalid_dec));

    let mut multiline = b"\r\n\xff\xfe\r\nend".to_vec();
    Lexer::fixup_multiline_bytes(&mut multiline);
    assert_eq!(multiline, vec![0xff, 0xfe, b'\n', b'e', b'n', b'd']);
}

#[test]
fn parse_bytes_preserves_non_utf8_string_and_interp_escapes() {
    // Quoted string with non-UTF-8 escapes via Parser::parse_arena_bytes (reuses scratch_data: Vec<u8>)
    {
        let src = br#""\255\xfe\128""#;
        let mut names = AstNameTable::new();
        let mut parser = Parser::new_bytes(src, &mut names, ParseOptions::default());
        let slice = parser
            .parse_arena_bytes(None)
            .expect("quoted string with \\255\\xfe\\128 should parse");
        assert_eq!(parser.arena.bytes(slice), &[0xff, 0xfe, 0x80]);
    }

    // Simple interpolated string with non-UTF-8 escapes
    {
        let src = br#"`pre\255\xfepost`"#;
        let mut names = AstNameTable::new();
        let mut parser = Parser::new_bytes(src, &mut names, ParseOptions::default());
        let slice = parser
            .parse_arena_bytes(None)
            .expect("simple interp string with \\255\\xfe should parse");
        assert_eq!(parser.arena.bytes(slice), b"pre\xff\xfepost");
    }

    // Raw multiline string containing raw non-UTF-8 bytes + CRLF normalization
    {
        let src = b"[[\r\n\xff\xfe\r\nend]]";
        let mut names = AstNameTable::new();
        let mut parser = Parser::new_bytes(src, &mut names, ParseOptions::default());
        let slice = parser
            .parse_arena_bytes(None)
            .expect("raw multiline string with non-UTF-8 bytes should parse");
        assert_eq!(parser.arena.bytes(slice), b"\xff\xfe\nend");
    }

    // Full Parser::parse_bytes with quoted, interpolated, raw non-UTF-8 strings, and underscored numbers
    let src = b"return \"\\255\\xfe\\128\", `pre\\255{1_000}post\\xfe`, [[\r\n\xff\xfe]]";
    let mut names = AstNameTable::new();
    let result = Parser::parse_bytes(src, &mut names, ParseOptions::default());
    assert!(
        result.errors.is_empty(),
        "unexpected errors: {:?}",
        result.errors
    );
    assert!(result.root.is_some());
    // Verify recorded lexemes resolve safely against the source slice.
    let quoted_lex = result
        .lexemes
        .iter()
        .find(|lx| lx.r#type == Type::QuotedString)
        .expect("expected QuotedString lexeme");
    assert_eq!(
        quoted_lex.data_bytes(src),
        Some(br"\255\xfe\128".as_slice())
    );
}

#[test]
fn lexeme_offset_zero_and_confusable_lookup_are_safe() {
    // Number starting at byte offset 0 must not be confused with LexemeData::None.
    with_lexer(b"123", |lexer| {
        let src = lexer.source();
        let num = *lexer.next();
        assert_eq!(num.r#type, Type::Number);
        assert_eq!(num.data.as_data_offset(), Some(0));
        assert_eq!(num.data_bytes(src), Some(b"123".as_slice()));
        assert_eq!(num.to_string(src, lexer.names()), "'123'");
    });

    // Synthetic lexeme (LexemeData::None) uses fallback labels.
    let empty_names = AstNameTable::new();
    let synthetic = Lexeme::new(Location::default(), Type::QuotedString);
    assert_eq!(synthetic.data_bytes(b"anything"), None);
    assert_eq!(synthetic.to_string(b"", &empty_names), "string");

    // Confusable lookup returns safe Option<&'static str>.
    assert_eq!(find_confusable(0x2024), Some("."));
    assert_eq!(find_confusable(0x0001), None);

    // Direct method callback to Parser::run_parse must compile and work without a wrapper closure.
    let src = "return 1";
    let mut names = AstNameTable::new();
    let parsed = Parser::run_parse(
        src,
        &mut names,
        ParseOptions::default(),
        Parser::parse_chunk,
    );
    assert!(parsed.errors.is_empty());
    assert!(parsed.root.is_some());
}

#[test]
fn lexeme_name_and_attribute_to_string_match_empty_and_missing_semantics() {
    // Bare '@' has LexemeData::Name(AstName::NONE) -> formats as "''".
    with_lexer(b"@ ", |lexer| {
        let src = lexer.source();
        let attr = *lexer.next();
        assert_eq!(attr.r#type, Type::Attribute);
        assert!(attr.data.as_name().is_empty());
        assert_eq!(attr.to_string(src, lexer.names()), "''");
    });

    // When read_names is false, an uninterned identifier / attribute carries LexemeData::None.
    with_lexer(b"fresh_ident @fresh_attr", |lexer| {
        lexer.set_read_names(false);
        let src = lexer.source();
        let ident = *lexer.next();
        assert_eq!(ident.r#type, Type::Name);
        assert!(ident.data.as_name().is_empty());
        assert_eq!(ident.to_string(src, lexer.names()), "identifier");

        let attr = *lexer.next();
        assert_eq!(attr.r#type, Type::Attribute);
        assert!(attr.data.as_name().is_empty());
        assert_eq!(attr.to_string(src, lexer.names()), "attribute");
    });

    // Synthetic Name / Attribute lexemes use their fallback labels.
    let names = AstNameTable::new();
    assert_eq!(
        Lexeme::new(Location::default(), Type::Name).to_string(b"", &names),
        "identifier"
    );
    assert_eq!(
        Lexeme::new(Location::default(), Type::Attribute).to_string(b"", &names),
        "attribute"
    );
}

#[test]
fn quoted_property_names_do_not_retain_bytes_in_ast_arena() {
    let long_key = "k".repeat(8192);
    let source = format!(
        "type T = {{ [\"short\"]: number, [\"{long_key}\"]: string }}\n\
         declare extern type E with\n\
             [\"ext_short\"]: number\n\
             [\"{long_key}\"]: boolean\n\
         end\n"
    );
    let mut names = AstNameTable::new();
    let result = Parser::parse(
        &source,
        &mut names,
        ParseOptions {
            allow_declaration_syntax: true,
            ..ParseOptions::default()
        },
    );
    assert!(result.errors.is_empty(), "errors: {:?}", result.errors);
    assert_eq!(
        result.arena.bytes_len(),
        0,
        "quoted table-type and extern-type property keys must be interned without retaining arena bytes"
    );
    assert!(!names.get_str("short").is_empty());
    assert!(!names.get_str("ext_short").is_empty());
    assert!(!names.get_str(&long_key).is_empty());

    // Embedded NUL in a quoted property key still produces a parse error and does not intern.
    let mut err_names = AstNameTable::new();
    let err_result = Parser::parse(
        "type Bad = { [\"a\\0b\"]: number }\n",
        &mut err_names,
        ParseOptions::default(),
    );
    assert!(
        !err_result.errors.is_empty(),
        "expected parse error for NUL in quoted property name"
    );
    assert_eq!(err_result.arena.bytes_len(), 0);
}
