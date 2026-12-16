use crate::records::lexeme::Type;
use crate::records::lexer::Lexer;

#[allow(non_snake_case)]
pub(crate) fn should_parse_type_pack(lexer: &mut Lexer<'_, '_>) -> bool {
    lexer.current().r#type == Type::Dot3
        || (lexer.current().r#type == Type::Name && lexer.lookahead().r#type == Type::Dot3)
}
