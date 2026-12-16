//! Safe wrapper over `alloc::collections::VecDeque<T>` preserving the Luau
//! `VecDeque` method surface.

use alloc::collections::VecDeque as StdVecDeque;
use alloc::vec::Vec;
use core::mem;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct VecDeque<T> {
    inner: StdVecDeque<T>,
}

impl<T> VecDeque<T> {
    pub fn new() -> Self {
        Self {
            inner: StdVecDeque::new(),
        }
    }

    pub fn with_allocator(_alloc: ()) -> Self {
        Self::new()
    }

    pub fn get_allocator(&self) {}

    /// Construct from a list of elements in order.
    pub fn from_init_list(items: Vec<T>) -> Self {
        Self {
            inner: StdVecDeque::from(items),
        }
    }

    pub fn size(&self) -> usize {
        self.inner.len()
    }

    pub fn capacity(&self) -> usize {
        self.inner.capacity()
    }

    pub fn empty(&self) -> bool {
        self.inner.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.inner.len() == self.inner.capacity()
    }

    pub fn is_contiguous(&self) -> bool {
        self.inner.as_slices().1.is_empty()
    }

    pub fn max_size(&self) -> usize {
        usize::MAX
            .checked_div(mem::size_of::<T>())
            .unwrap_or(usize::MAX)
    }

    pub fn push_back(&mut self, value: T) {
        self.inner.push_back(value);
    }

    pub fn emplace_back(&mut self, value: T) -> Option<&mut T> {
        self.inner.push_back(value);
        self.back_mut()
    }

    pub fn pop_back(&mut self) {
        assert!(self.inner.pop_back().is_some());
    }

    pub fn push_front(&mut self, value: T) {
        self.inner.push_front(value);
    }

    pub fn emplace_front(&mut self, value: T) -> Option<&mut T> {
        self.inner.push_front(value);
        self.front_mut()
    }

    pub fn pop_front(&mut self) {
        assert!(self.inner.pop_front().is_some());
    }

    pub fn clear(&mut self) {
        self.inner.clear();
    }

    pub fn reserve(&mut self, new_capacity: usize) {
        let additional = new_capacity.saturating_sub(self.inner.len());
        self.inner.reserve_exact(additional);
    }

    pub fn shrink_to_fit(&mut self) {
        self.inner.make_contiguous();
        self.inner.shrink_to_fit();
    }

    pub fn at(&self, pos: usize) -> Option<&T> {
        self.inner.get(pos)
    }

    pub fn at_mut(&mut self, pos: usize) -> Option<&mut T> {
        self.inner.get_mut(pos)
    }

    pub fn operator_index(&self, pos: usize) -> Option<&T> {
        self.at(pos)
    }

    pub fn operator_index_mut(&mut self, pos: usize) -> Option<&mut T> {
        self.at_mut(pos)
    }

    pub fn front(&self) -> Option<&T> {
        self.inner.front()
    }

    pub fn front_mut(&mut self) -> Option<&mut T> {
        self.inner.front_mut()
    }

    pub fn back(&self) -> Option<&T> {
        self.inner.back()
    }

    pub fn back_mut(&mut self) -> Option<&mut T> {
        self.inner.back_mut()
    }

    pub fn operator_assign(&mut self, other: &VecDeque<T>) -> &mut Self
    where
        T: Clone,
    {
        self.inner.clone_from(&other.inner);
        self
    }

    pub fn operator_assign_mut(&mut self, other: VecDeque<T>) -> &mut Self {
        *self = other;
        self
    }
}

impl<T> Default for VecDeque<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone> From<&[T]> for VecDeque<T> {
    fn from(init: &[T]) -> Self {
        Self {
            inner: StdVecDeque::from(init.to_vec()),
        }
    }
}
