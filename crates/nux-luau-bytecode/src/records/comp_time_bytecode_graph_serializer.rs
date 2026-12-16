use crate::records::bc_inst::BcInst;
use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::bytecode_graph_serializer::BytecodeGraphSerializer;
use crate::type_aliases::comp_time_bc_function::CompTimeBcFunction;
use alloc::vec::Vec;

#[derive(Debug)]
pub struct CompTimeBytecodeGraphSerializer<'a, 'enc> {
    pub(crate) base: BytecodeGraphSerializer<'a, 'enc>,
    pub(crate) consts: Vec<u32>,
}

impl<'a, 'enc> CompTimeBytecodeGraphSerializer<'a, 'enc> {
    pub fn comp_time_bytecode_graph_serializer_comp_time_bytecode_graph_serializer(
        bcb: &'a mut BytecodeBuilder<'enc>,
        fn_: &'a mut CompTimeBcFunction,
        consts: &mut Vec<u32>,
    ) -> Self {
        let mut base = BytecodeGraphSerializer::new(bcb, fn_);
        base.consts = Some(core::mem::take(consts));

        Self {
            base,
            consts: Vec::new(),
        }
    }

    pub fn get_vm_const_input_raw(&mut self, insn: &mut BcInst, index: u8) -> u32 {
        BytecodeGraphSerializer::get_vm_const_input_raw(&mut self.base, insn, index)
    }

    pub fn emit_bytecode(&mut self) -> Vec<u32> {
        self.base.emit_bytecode()
    }

    pub fn error(&self) -> bool {
        self.base.error
    }
}
