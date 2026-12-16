use crate::records::bc_block::BcBlock;
use crate::records::bc_imm::BcImm;
use crate::records::bc_inst::BcInst;
use crate::records::bc_op::BcOp;
use crate::records::bc_phi::BcPhi;
use crate::records::bc_proj::BcProj;
use crate::records::bc_vm_const::BcVmConst;
use crate::records::class_shape::ClassShape;
use crate::records::debug_local_bytecode_graph::DebugLocal;
use crate::records::table_shape::TableShape;
use crate::records::typed_local_bytecode_graph::TypedLocal;
use crate::type_aliases::reg_map::RegMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use nux_luau_common::enums::luau_bytecode_type::LuauBytecodeType;

pub type VmConst = BcVmConst;

#[derive(Debug, Clone, Default)]
pub struct BcFunction {
    pub maxstacksize: u8,
    pub numparams: u8,
    pub nups: u8,
    pub is_vararg: bool,
    pub flags: u8,

    pub blocks: Vec<BcBlock>,
    pub instructions: Vec<BcInst>,
    pub constants: Vec<VmConst>,
    pub immediates: Vec<BcImm>,
    pub phis: Vec<BcPhi>,
    pub projections: Vec<BcProj>,
    pub table_shapes: Vec<TableShape>,
    pub class_shapes: Vec<ClassShape>,

    pub entry_block: BcOp,
    pub exit_block: BcOp,

    pub type_info: Vec<u8>,
    pub upvalue_types: Vec<LuauBytecodeType>,
    pub local_types: Vec<TypedLocal>,
    pub protos: Vec<u32>,

    pub debugname: Arc<[u8]>,
    pub linedefined: u32,
    pub upvalue_names: Vec<Arc<[u8]>>,
    pub locals: Vec<DebugLocal>,

    pub regs: RegMap,
}
