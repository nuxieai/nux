use crate::records::parser::Parser;

impl Parser<'_, '_> {
    #[allow(non_snake_case)]
    pub fn restore_locals(&mut self, offset: u32) {
        let offset = offset as usize;

        for &local_id in self.local_stack.get(offset..).unwrap_or(&[]).iter().rev() {
            if let Some(l) = self.arena.local(local_id) {
                self.local_map.set(l.name, l.shadow);
            }
        }

        self.local_stack.truncate(offset);
    }
}
