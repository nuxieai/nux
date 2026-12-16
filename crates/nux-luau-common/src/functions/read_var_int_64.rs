use crate::functions::read::try_read;

pub fn try_read_var_int_64(data: &[u8], offset: &mut usize) -> Option<u64> {
    let mut result: u64 = 0;
    let mut shift: u32 = 0;

    loop {
        let byte = try_read::<u8>(data, offset)?;
        if shift == 63 && (byte & !1) != 0 {
            // The 10th byte may only supply bit 63 and must not set the continuation bit.
            return None;
        }
        result |= ((byte & 127) as u64) << shift;
        if (byte & 128) == 0 {
            return Some(result);
        }
        shift = shift.saturating_add(7);
    }
}

pub fn read_var_int_64(data: &[u8], offset: &mut usize) -> u64 {
    try_read_var_int_64(data, offset).expect("invalid or truncated varint64")
}

#[cfg(test)]
mod tests {
    use super::try_read_var_int_64;

    #[test]
    fn try_read_var_int_64_accepts_max_u64_and_rejects_overflow() {
        let max_encoded = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];
        let mut off = 0;
        assert_eq!(try_read_var_int_64(&max_encoded, &mut off), Some(u64::MAX));
        assert_eq!(off, 10);

        // 10th byte with payload bits above bit 63 must be rejected.
        let payload_overflow = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02];
        let mut off = 0;
        assert_eq!(try_read_var_int_64(&payload_overflow, &mut off), None);

        // 11-byte varint (continuation bit set on 10th byte) must be rejected.
        let continuation_overflow = [
            0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x81, 0x00,
        ];
        let mut off = 0;
        assert_eq!(try_read_var_int_64(&continuation_overflow, &mut off), None);
    }
}
