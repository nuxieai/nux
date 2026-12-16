use crate::functions::is_space::is_space;
use crate::records::comment::Comment;
use crate::records::lexeme::Type;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn next_lexeme(&mut self) {
        let mut r#type = self.lexer.next_with(false, true).r#type;
        self.lexemes.push(*self.lexer.current());

        while r#type == Type::BrokenComment
            || r#type == Type::Comment
            || r#type == Type::BlockComment
        {
            let lexeme = *self.lexer.current();

            if self.options.capture_comments {
                self.comment_locations.push(Comment {
                    r#type: lexeme.r#type,
                    location: lexeme.location,
                });
            }

            // Subtlety: Broken comments are weird because we record them as comments AND pass them to the parser as a lexeme.
            // The parser will turn this into a proper syntax error.
            if lexeme.r#type == Type::BrokenComment {
                return;
            }

            // Comments starting with ! are called "hot comments" and contain directives for type checking / linting / compiling
            if lexeme.r#type == Type::Comment && lexeme.get_length() > 0 {
                if let Some(bytes) = lexeme.data_bytes(self.lexer.source()) {
                    if bytes.first().copied() == Some(b'!') {
                        let mut end = bytes.len();
                        while end > 0
                            && bytes
                                .get(end.saturating_sub(1))
                                .is_some_and(|&b| is_space(b as char))
                        {
                            end = end.saturating_sub(1);
                        }

                        // A byte source (`Parser::parse_bytes`) may hold any
                        // byte here; directives are ASCII, so a lossy copy
                        // keeps them and never builds an invalid `str`.
                        let content = alloc::string::String::from_utf8_lossy(
                            bytes.get(1..end).unwrap_or(&[]),
                        )
                        .into_owned();

                        self.hotcomments
                            .push(crate::records::hot_comment::HotComment {
                                header: self.hotcomment_header,
                                location: lexeme.location,
                                content,
                            });
                    }
                }
            }

            r#type = self.lexer.next_with(false, false).r#type;
            self.lexemes.push(*self.lexer.current());
        }
    }
}
