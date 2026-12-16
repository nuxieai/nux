use crate::enums::dump_flags::DumpFlags;
use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::function::Function;
use nux_luau_common::functions::format_append::formatAppend;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn annotate_instruction(&self, result: &mut String, fid: u32, instpos: u32) {
        if (self.dump_flags & DumpFlags::Dump_Code as u32) == 0 {
            return;
        }

        LUAU_ASSERT!(fid < self.functions.len() as u32);

        let Some(function): Option<&Function> = self.functions.get(fid as usize) else {
            return;
        };
        let dump: &String = &function.dump;
        let dumpinstoffs: &Vec<i32> = &function.dumpinstoffs;

        let mut next = instpos.saturating_add(1);

        LUAU_ASSERT!((next as usize) < dumpinstoffs.len());

        // Skip locations of multi-dword instructions
        while dumpinstoffs.get(next as usize).copied() == Some(-1) {
            next = next.saturating_add(1);
        }

        let Some(start_offset) = dumpinstoffs
            .get(instpos as usize)
            .and_then(|&v| usize::try_from(v).ok())
        else {
            return;
        };
        let Some(end_offset) = dumpinstoffs
            .get(next as usize)
            .and_then(|&v| usize::try_from(v).ok())
        else {
            return;
        };
        if let Some(slice) = dump.get(start_offset..end_offset) {
            formatAppend(result, format_args!("{}", slice));
        }
    }
}
