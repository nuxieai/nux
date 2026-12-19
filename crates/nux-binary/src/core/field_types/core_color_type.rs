use crate::core::binary_reader::BinaryReader;
use crate::Result;

pub(super) fn deserialize(reader: &mut BinaryReader<'_>) -> Result<u32> {
    reader.read_u32()
}
