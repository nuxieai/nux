use crate::functions::log_2::log2;
use crate::functions::write_byte::writeByte;
use crate::functions::write_int::writeInt;
use crate::records::bytecode_builder::BytecodeBuilder;
use alloc::vec::Vec;
use core::cmp;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn write_line_info(&self, ss: &mut Vec<u8>) {
        LUAU_ASSERT!(!self.lines.is_empty());
        if self.lines.is_empty() {
            return;
        }

        let mut span = 1usize << 24;

        if nux_luau_common::FFlag::LuauVirtualBcBuilder.get() {
            span = self.calc_lines_span();
        } else {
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
        }

        let span = span.max(1);
        let mut baseline_one = 0i32;
        let mut baseline_scratch = Vec::new();
        let baseline_size = self
            .lines
            .len()
            .saturating_sub(1)
            .checked_div(span)
            .unwrap_or(0)
            .saturating_add(1);

        if baseline_size > 1 {
            baseline_scratch.resize(baseline_size, 0);
        }

        let baseline = if baseline_size > 1 {
            &mut baseline_scratch
        } else {
            core::slice::from_mut(&mut baseline_one)
        };

        if nux_luau_common::FFlag::LuauVirtualBcBuilder.get() {
            self.fill_baseline_info(span, baseline, baseline_size);
        } else {
            for (chunk_idx, chunk) in self.lines.chunks(span).enumerate() {
                if let Some(&first) = chunk.first() {
                    let min = chunk.iter().copied().fold(first, cmp::min);
                    if let Some(slot) = baseline.get_mut(chunk_idx) {
                        *slot = min;
                    }
                }
            }
        }

        let logspan = log2(span as i32);
        let logspan_u32 = u32::try_from(logspan).unwrap_or(0);
        writeByte(ss, logspan as u8);

        let mut last_offset = 0u8;
        for (i, &line) in self.lines.iter().enumerate() {
            let base = baseline
                .get(i.checked_shr(logspan_u32).unwrap_or(0))
                .copied()
                .unwrap_or(0);
            let delta = line.wrapping_sub(base);
            LUAU_ASSERT!((0..=255).contains(&delta));

            writeByte(ss, (delta as u8).wrapping_sub(last_offset));
            last_offset = delta as u8;
        }

        let mut last_line = 0i32;
        for &base in baseline.iter().take(baseline_size) {
            writeInt(ss, base.wrapping_sub(last_line));
            last_line = base;
        }
    }
}
