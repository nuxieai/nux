//! Literal retained-owner ports of pinned `reader_test.cpp`.

use nux_binary::BinaryDataReader;

#[test]
fn wave_c8_reader_001_uint_leb_decoder() {
    let mut reader = BinaryDataReader::new(&[0x01]);
    assert_eq!(reader.read_var_uint(), 1);

    let mut reader = BinaryDataReader::new(&[0x0f]);
    assert_eq!(reader.read_var_uint(), 15);

    let mut reader = BinaryDataReader::new(&[0xe5, 0x8e, 0x26]);
    assert_eq!(reader.read_var_uint(), 624_485);
}

#[test]
#[allow(clippy::approx_constant)] // Literal values from pinned reader_test.cpp.
fn wave_c8_reader_003_float_decoder() {
    let mut reader = BinaryDataReader::new(&[0x00, 0x00, 0xc8, 0x42]);
    let decoded_number = reader.read_float32();
    assert_eq!(decoded_number, 100.0);
    assert_eq!(reader.position(), 4);

    let mut reader = BinaryDataReader::new(&[0xd0, 0x0f, 0x49, 0x40]);
    let decoded_number = reader.read_float32();
    assert_eq!(decoded_number, 3.14159);
    assert_eq!(reader.position(), 4);

    let mut reader = BinaryDataReader::new(&[0x51, 0xf8, 0x2d, 0xc0]);
    let decoded_number = reader.read_float32();
    assert_eq!(decoded_number, -2.718281);
    assert_eq!(reader.position(), 4);

    let mut reader = BinaryDataReader::new(&[0x51, 0xf8, 0x2d]);
    let _ = reader.read_float32();
    assert!(reader.did_overflow());
}

#[test]
fn wave_c8_reader_004_byte_decoder() {
    let bytes = [0x00, 0x00, 0xc8, 0x42];
    let mut reader = BinaryDataReader::new(&bytes);

    let decoded_byte = reader.read_byte();
    assert_eq!(decoded_byte, bytes[reader.position() - 1]);
    let decoded_byte = reader.read_byte();
    assert_eq!(decoded_byte, bytes[reader.position() - 1]);
    let decoded_byte = reader.read_byte();
    assert_eq!(decoded_byte, bytes[reader.position() - 1]);
    let decoded_byte = reader.read_byte();
    assert_eq!(decoded_byte, bytes[reader.position() - 1]);
    assert_eq!(reader.read_byte(), 0);
}
