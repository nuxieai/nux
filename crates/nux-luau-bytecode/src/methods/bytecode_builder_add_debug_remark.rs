use crate::enums::dump_flags::DumpFlags;
use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::functions::vformat_append::vformatAppend;

impl BytecodeBuilder<'_> {
    pub fn add_debug_remark(&mut self, args: core::fmt::Arguments<'_>) {
        if (self.dump_flags & (DumpFlags::Dump_Remarks as u32)) == 0 {
            return;
        }

        let offset = self.debug_remark_buffer.len();

        // C++ `addDebugRemark(const char* format, ...)` printf-formats the whole remark.
        // Rust has no printf, so callers pass the fully-rendered message as a single
        // `format_args!(...)` (the C-style `%d`/`%.2f` become `{}`/`{:.2}`).
        vformatAppend(&mut self.debug_remark_buffer, args);

        // we null-terminate all remarks to avoid storing remark length
        self.debug_remark_buffer.push('\0');

        self.debug_remarks
            .push((self.insns.len() as u32, offset as u32));

        let remark_str = self
            .debug_remark_buffer
            .get(offset..)
            .and_then(|s| s.split('\0').next())
            .unwrap_or("")
            .to_owned();

        self.dump_remarks.push((self.debug_line, remark_str));
    }
}
