use crate::core::binary_reader::BinaryReader;
use crate::Result;

pub(super) fn deserialize(reader: &mut BinaryReader<'_>) -> Result<bool> {
    Ok(reader.read_byte()? == 1)
}
