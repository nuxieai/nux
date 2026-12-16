use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::string_ref::StringRef;

impl BytecodeBuilder<'_> {
    pub fn set_debug_function_name(&mut self, name: StringRef) {
        let dump_bytes = self
            .dump_function_ptr
            .is_some()
            .then(|| alloc::string::String::from_utf8_lossy(name.as_bytes()).into_owned());
        let index = self.add_string_table_entry(name);
        self.record_debug_function_name(index, dump_bytes);
    }

    pub fn set_debug_function_name_bytes(&mut self, name: &[u8]) {
        let dump_bytes = self
            .dump_function_ptr
            .is_some()
            .then(|| alloc::string::String::from_utf8_lossy(name).into_owned());
        let index = self.add_string_table_entry_bytes(name);
        self.record_debug_function_name(index, dump_bytes);
    }

    fn record_debug_function_name(
        &mut self,
        index: u32,
        dump_bytes: Option<alloc::string::String>,
    ) {
        if let Some(func) = self.functions.get_mut(self.current_function as usize) {
            func.debugname = index;
            if let Some(dumpname) = dump_bytes {
                func.dumpname = dumpname;
            }
        }
    }
}
