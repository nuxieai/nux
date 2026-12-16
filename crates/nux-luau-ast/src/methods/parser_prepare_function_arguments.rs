use crate::records::ast_array::AstArray;
use crate::records::ast_local::AstLocal;
use crate::records::binding::Binding;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::scratch::{ScratchBinding, ScratchLocal, ScratchMark};

impl Parser<'_, '_> {
    #[allow(non_snake_case)]
    pub(crate) fn prepare_function_arguments(
        &mut self,
        start: &Location,
        hasself: bool,
        args: ScratchMark<ScratchBinding>,
    ) -> (*mut AstLocal, AstArray<*mut AstLocal>) {
        let mut self_local: *mut AstLocal = core::ptr::null_mut();

        if hasself {
            // C++: push_local(Binding(Name(name_self, start), nullptr));
            // `Parser::Name { name, location }` is the (AstName, Location) pair.
            let binding = Binding::new(
                crate::records::name::Name {
                    name: self.name_self,
                    location: *start,
                },
                core::ptr::null_mut(),
                crate::records::position::Position::default(),
                false,
            );
            self_local = self.push_local(&binding);
        }

        let mut guard = self.scratch_guard::<ScratchLocal>();
        let vars = guard.mark();
        let p = guard.parser();
        let args_len = p.scratch_len(args);
        for i in 0..args_len {
            if let Some(binding) = p.scratch_get(args, i).cloned() {
                let local = p.push_local(&binding);
                p.scratch_push(vars, local);
            }
        }

        let copied = p.copy_scratch(vars);
        (self_local, copied)
    }
}
