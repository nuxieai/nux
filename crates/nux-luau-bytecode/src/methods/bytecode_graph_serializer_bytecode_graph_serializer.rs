use crate::records::bc_function::BcFunction;
use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::bytecode_graph_serializer::BytecodeGraphSerializer;

impl<'a, 'enc> BytecodeGraphSerializer<'a, 'enc> {
    pub fn bytecode_graph_serializer_bytecode_graph_serializer(
        bcb: &'a mut BytecodeBuilder<'enc>,
        func: &'a mut BcFunction,
    ) -> Self {
        BytecodeGraphSerializer::new(bcb, func)
    }
}
