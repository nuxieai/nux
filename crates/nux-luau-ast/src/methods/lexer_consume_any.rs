use crate::functions::is_newline::is_newline;
use crate::records::lexer::Lexer;

impl Lexer<'_, '_> {
    #[inline(always)]
    pub(crate) fn consume_any(&mut self) {
        if let Some(&byte) = self.buffer.get(self.offset as usize) {
            if is_newline(byte as char) {
                self.line = self.line.saturating_add(1);
                self.line_offset = self.offset.saturating_add(1);
            }
        }

        self.offset = self.offset.saturating_add(1);
    }
}
