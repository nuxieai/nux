pub trait ReadLe: Sized + Copy {
    fn try_read_le(data: &[u8], offset: &mut usize) -> Option<Self>;
}

macro_rules! impl_read_le {
    ($($ty:ty),* $(,)?) => {
        $(
            impl ReadLe for $ty {
                #[inline]
                fn try_read_le(data: &[u8], offset: &mut usize) -> Option<Self> {
                    const SIZE: usize = core::mem::size_of::<$ty>();
                    let end = offset.checked_add(SIZE)?;
                    let slice = data.get(*offset..end)?;
                    let bytes: [u8; SIZE] = slice.try_into().ok()?;
                    *offset = end;
                    Some(<$ty>::from_le_bytes(bytes))
                }
            }
        )*
    };
}

impl_read_le!(u8, i8, u16, i16, u32, i32, u64, i64, f32, f64);

#[inline]
pub fn try_read<T: ReadLe>(data: &[u8], offset: &mut usize) -> Option<T> {
    T::try_read_le(data, offset)
}

#[inline]
pub fn read<T: ReadLe>(data: &[u8], offset: &mut usize) -> T {
    T::try_read_le(data, offset).expect("read out of bounds")
}
