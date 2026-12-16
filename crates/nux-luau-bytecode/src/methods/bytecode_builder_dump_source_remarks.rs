use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::functions::format_append::formatAppend;

impl BytecodeBuilder<'_> {
    pub fn dump_source_remarks(&self) -> alloc::string::String {
        let mut result = alloc::string::String::new();
        let mut next_remark: usize = 0;

        let mut remarks: Vec<(i32, alloc::string::String)> = self.dump_remarks.clone();
        remarks.sort();

        for (i, line) in self.dump_source.iter().enumerate() {
            let indent = line
                .as_bytes()
                .iter()
                .take_while(|&&b| b == b' ' || b == b'\t')
                .count();
            let line_num = i32::try_from(i).unwrap_or(i32::MAX).saturating_add(1);

            while let Some(remark) = remarks.get(next_remark) {
                if remark.0 != line_num {
                    break;
                }
                formatAppend(
                    &mut result,
                    format_args!("{:.*}-- remark: {}\n", indent, line, remark.1),
                );
                let prev = remark;
                next_remark = next_remark.saturating_add(1);

                // skip duplicate remarks (due to inlining/unrolling)
                while remarks.get(next_remark).is_some_and(|r| r == prev) {
                    next_remark = next_remark.saturating_add(1);
                }
            }

            result.push_str(line);
            if i.saturating_add(1) < self.dump_source.len() {
                result.push('\n');
            }
        }

        result
    }
}
