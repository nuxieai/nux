use crate::records::bc_function::BcFunction;
use crate::records::bytecode_builder::BytecodeBuilder;
use crate::type_aliases::jumps::Jumps;
use alloc::vec::Vec;

#[derive(Debug)]
pub struct BytecodeGraphSerializer<'a, 'enc> {
    pub(crate) bcb: &'a mut BytecodeBuilder<'enc>,
    pub(crate) func: &'a mut BcFunction,
    pub(crate) jumps: Jumps,
    pub(crate) error: bool,
    pub(crate) consts: Option<Vec<u32>>,
}

impl<'a, 'enc> BytecodeGraphSerializer<'a, 'enc> {
    pub(crate) fn new(bcb: &'a mut BytecodeBuilder<'enc>, func: &'a mut BcFunction) -> Self {
        Self {
            bcb,
            func,
            jumps: Vec::new(),
            error: false,
            consts: None,
        }
    }
}
