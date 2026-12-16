use alloc::sync::Arc;

/// Safe, cheaply-cloneable byte-string handle for bytecode string tables.
///
/// `data == None` represents the vacant-slot sentinel in `DenseHashMap`
/// (matching C++ `StringRef { nullptr, 0 }`). `data == Some(bytes)` represents
/// an actual string, including the empty string `""` (`Some(Arc::from(&[][..]))`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StringRef {
    pub(crate) data: Option<Arc<[u8]>>,
}

impl core::hash::Hash for StringRef {
    #[inline]
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.data.as_deref().hash(state);
    }
}

impl StringRef {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self {
            data: Some(Arc::from(bytes)),
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        Self::from_bytes(s.as_bytes())
    }

    pub fn from_arc(bytes: Arc<[u8]>) -> Self {
        Self { data: Some(bytes) }
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        self.data.as_deref().unwrap_or(&[])
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.as_bytes().len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.as_bytes().is_empty()
    }

    #[inline]
    pub fn hash_bytes(bytes: &[u8]) -> usize {
        nux_luau_common::type_aliases::dense_hash_default::DenseHashDefault::<Self>::hash_value(
            &Some(bytes),
        )
    }

    #[inline]
    pub fn is_sentinel(&self) -> bool {
        self.data.is_none()
    }
}
