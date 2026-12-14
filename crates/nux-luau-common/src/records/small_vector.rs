//! Safe inline-capacity wrapper over `smallvec::SmallVec<[T; N]>` preserving
//! the Luau `SmallVector<T, N>` API surface and allocation-free inline storage
//! for up to `N` elements.

use core::fmt;
use core::hash::{Hash, Hasher};
use core::ops::{Deref, DerefMut};
use core::slice;
use smallvec::SmallVec;

#[allow(non_camel_case_types)]
pub struct SmallVector<T, const N: usize> {
    inner: SmallVec<[T; N]>,
}

impl<T, const N: usize> SmallVector<T, N> {
    pub fn new() -> Self {
        Self {
            inner: SmallVec::new(),
        }
    }

    pub fn is_spilled(&self) -> bool {
        self.inner.spilled()
    }

    pub fn as_slice(&self) -> &[T] {
        self.inner.as_slice()
    }

    pub fn as_mut_slice(&mut self) -> &mut [T] {
        self.inner.as_mut_slice()
    }

    pub fn begin(&self) -> *const T {
        self.inner.as_ptr()
    }

    pub fn begin_mut(&mut self) -> *mut T {
        self.inner.as_mut_ptr()
    }

    pub fn end(&self) -> *const T {
        self.inner.as_ptr_range().end
    }

    pub fn end_mut(&mut self) -> *mut T {
        self.inner.as_mut_ptr_range().end
    }

    pub fn size(&self) -> u32 {
        self.inner.len() as u32
    }

    pub fn capacity(&self) -> u32 {
        self.inner.capacity() as u32
    }

    pub fn empty(&self) -> bool {
        self.inner.is_empty()
    }

    pub fn front(&self) -> &T {
        &self.inner[0]
    }

    pub fn front_mut(&mut self) -> &mut T {
        &mut self.inner[0]
    }

    pub fn back(&self) -> &T {
        let last = self.inner.len().saturating_sub(1);
        &self.inner[last]
    }

    pub fn back_mut(&mut self) -> &mut T {
        let last = self.inner.len().saturating_sub(1);
        &mut self.inner[last]
    }

    /// std-style alias for `push_back` — translations use Vec idioms.
    pub fn push(&mut self, value: T) {
        self.push_back(value);
    }

    pub fn push_back(&mut self, value: T) {
        self.inner.push(value);
    }

    /// `emplace_back` collapses to `push_back` of the constructed value.
    pub fn emplace_back(&mut self, value: T) -> &mut T {
        self.inner.push(value);
        self.back_mut()
    }

    pub fn pop_back(&mut self) {
        assert!(self.inner.pop().is_some());
    }

    pub fn clear(&mut self) {
        self.inner.clear();
    }

    pub fn reserve(&mut self, reserve_size: u32) {
        let additional = (reserve_size as usize).saturating_sub(self.inner.len());
        self.inner.reserve(additional);
    }
}

impl<T: Default, const N: usize> SmallVector<T, N> {
    pub fn resize(&mut self, new_size: u32) {
        self.inner.resize_with(new_size as usize, T::default);
    }
}

impl<T, const N: usize> Default for SmallVector<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, const N: usize> Deref for SmallVector<T, N> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T, const N: usize> DerefMut for SmallVector<T, N> {
    fn deref_mut(&mut self) -> &mut [T] {
        self.as_mut_slice()
    }
}

impl<T: Clone, const N: usize> Clone for SmallVector<T, N> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T: PartialEq, const N: usize> PartialEq for SmallVector<T, N> {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<T: Eq, const N: usize> Eq for SmallVector<T, N> {}

impl<T: Hash, const N: usize> Hash for SmallVector<T, N> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_slice().hash(state);
    }
}

impl<T: fmt::Debug, const N: usize> fmt::Debug for SmallVector<T, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.as_slice()).finish()
    }
}

impl<'a, T, const N: usize> IntoIterator for &'a SmallVector<T, N> {
    type Item = &'a T;
    type IntoIter = slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.as_slice().iter()
    }
}

impl<T, const N: usize> FromIterator<T> for SmallVector<T, N> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self {
            inner: iter.into_iter().collect(),
        }
    }
}

impl<T, const N: usize> crate::records::dense_hash_table::DenseDefault for SmallVector<T, N> {
    fn dense_default() -> Self {
        Self::new()
    }
}
