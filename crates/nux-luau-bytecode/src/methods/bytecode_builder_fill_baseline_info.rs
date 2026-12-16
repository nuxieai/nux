use crate::records::bytecode_builder::BytecodeBuilder;
use core::cmp;

impl BytecodeBuilder<'_> {
    pub fn fill_baseline_info(&self, span: usize, baseline: &mut [i32], _baseline_size: usize) {
        let span = span.max(1);
        for (chunk_idx, chunk) in self.lines.chunks(span).enumerate() {
            if let Some(&first) = chunk.first() {
                let min = chunk.iter().copied().fold(first, cmp::min);
                if let Some(slot) = baseline.get_mut(chunk_idx) {
                    *slot = min;
                }
            }
        }
    }
}
