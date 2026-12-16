use crate::records::bytecode_builder::BytecodeBuilder;

impl BytecodeBuilder<'_> {
    pub fn set_dump_source(&mut self, source: &str) {
        self.dump_source.clear();

        // Faithful to C++ `while (pos != npos)`: each iteration pushes exactly one line
        // (the chunk up to the next '\n', or the remainder), and a trailing '\n' yields a
        // final EMPTY line — which dumpSourceRemarks relies on to emit the trailing newline.
        for chunk in source.split('\n') {
            self.dump_source
                .push(chunk.strip_suffix('\r').unwrap_or(chunk).to_owned());
        }
    }
}
