use crate::records::lexeme::Lexeme;
use nux_luau_common::LUAU_ASSERT;

impl Lexeme {
    pub fn getBlock_depth(&self, source: &[u8]) -> u32 {
        self.get_block_depth(source)
    }
}

#[allow(non_snake_case)]
impl Lexeme {
    pub fn get_block_depth(&self, source: &[u8]) -> u32 {
        LUAU_ASSERT!(
            self.r#type == crate::records::lexeme::Type::RawString
                || self.r#type == crate::records::lexeme::Type::BlockComment
        );

        let Some(offset) = self.data.as_data_offset() else {
            LUAU_ASSERT!(false);
            return 0;
        };

        let end_idx = (offset as usize).saturating_add(self.length as usize);

        // If we have a well-formed string, we are guaranteed to see 2 `]` characters after the end of the string contents
        LUAU_ASSERT!(source.get(end_idx).copied() == Some(b']'));

        let Some(tail) = source.get(end_idx.saturating_add(1)..) else {
            LUAU_ASSERT!(false);
            return 0;
        };

        let mut depth: u32 = 0;
        for &byte in tail {
            if byte == b']' {
                return depth;
            }
            depth = depth.saturating_add(1);
        }

        LUAU_ASSERT!(false);
        0
    }
}
