use crate::functions::read::try_read;

pub fn try_read_var_int(data: &[u8], offset: &mut usize) -> Option<u32> {
    let mut result: u32 = 0;
    let mut shift: u32 = 0;

    loop {
        let byte = try_read::<u8>(data, offset)?;
        if shift == 28 && (byte & !0x0f) != 0 {
            // The 5th byte may only supply bits 28..=31 and must not set the continuation bit.
            return None;
        }
        result |= ((byte & 127) as u32) << shift;
        if (byte & 128) == 0 {
            return Some(result);
        }
        shift = shift.saturating_add(7);
    }
}

pub fn read_var_int(data: &[u8], offset: &mut usize) -> u32 {
    try_read_var_int(data, offset).expect("invalid or truncated varint")
}

#[cfg(test)]
mod tests {
    use super::try_read_var_int;

    #[test]
    fn try_read_var_int_accepts_max_u32_and_rejects_malformed() {
        let max_encoded = [0xff, 0xff, 0xff, 0xff, 0x0f];
        let mut off = 0;
        assert_eq!(try_read_var_int(&max_encoded, &mut off), Some(u32::MAX));
        assert_eq!(off, 5);

        // Truncated varint (continuation bit set at EOF).
        let truncated = [0x80];
        let mut off = 0;
        assert_eq!(try_read_var_int(&truncated, &mut off), None);

        // 5th byte with payload bits above bit 31 must be rejected.
        let payload_overflow = [0xff, 0xff, 0xff, 0xff, 0x10];
        let mut off = 0;
        assert_eq!(try_read_var_int(&payload_overflow, &mut off), None);

        // 6-byte varint (continuation bit set on 5th byte) must be rejected.
        let continuation_overflow = [0x80, 0x80, 0x80, 0x80, 0x80, 0x00];
        let mut off = 0;
        assert_eq!(try_read_var_int(&continuation_overflow, &mut off), None);
    }
}
