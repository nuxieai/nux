use crate::functions::log_2::log2;
use crate::records::bytecode_builder::BytecodeBuilder;
use core::cmp;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn calc_lines_span(&self) -> usize {
        LUAU_ASSERT!(!self.lines.is_empty());

        let mut span = 1usize << 24;

        let mut offset = 0usize;
        while let Some(&start_line) = self.lines.get(offset) {
            let mut next = offset;
            let mut min = start_line;
            let mut max = start_line;
            let end = offset.saturating_add(span);

            while next < end {
                let Some(&line) = self.lines.get(next) else {
                    break;
                };
                min = cmp::min(min, line);
                max = cmp::max(max, line);

                if max.saturating_sub(min) > 255 {
                    break;
                }
                next = next.saturating_add(1);
            }

            let run = next.saturating_sub(offset);
            if next < self.lines.len() && run < span {
                let shift = u32::try_from(log2(run as i32)).unwrap_or(0);
                span = 1usize.checked_shl(shift).unwrap_or(1);
            } else {
                offset = offset.saturating_add(span);
            }
        }

        span
    }
}
