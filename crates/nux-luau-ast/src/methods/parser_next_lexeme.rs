use crate::functions::is_space::is_space;
use crate::records::comment::Comment;
use crate::records::lexeme::Type;
use crate::records::parser::Parser;

impl Parser {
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
                unsafe {
                    let text_ptr = lexeme.data.as_data() as *const u8;
                    if *text_ptr == b'!' {
                        let mut end = lexeme.get_length();
                        while end > 0
                            && is_space(*text_ptr.add((end as usize).saturating_sub(1)) as char)
                        {
                            end = end.saturating_sub(1);
                        }

                        // A byte source (`Parser::parse_bytes`) may hold any
                        // byte here; directives are ASCII, so a lossy copy
                        // keeps them and never builds an invalid `str`.
                        let content =
                            alloc::string::String::from_utf8_lossy(core::slice::from_raw_parts(
                                text_ptr.add(1),
                                end.saturating_sub(1) as usize,
                            ))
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
