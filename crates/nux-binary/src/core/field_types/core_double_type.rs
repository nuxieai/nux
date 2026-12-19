use crate::core::binary_reader::BinaryReader;
use crate::Result;

pub(super) fn deserialize(reader: &mut BinaryReader<'_>) -> Result<f32> {
    reader.read_f32()
}
