//! Compact type-erased sorting helpers for `primer-plan`.
//!
//! Avoids monomorphizing `core::slice::sort` (`driftsort` / `ipnsort` /
//! `smallsort` — ~3.5–4 KiB per key type) across the ~15 distinct tuple types
//! sorted during plan validation and table construction. Both algorithms
//! guarantee worst-case `O(n log n)` comparisons, preserving the loader's
//! `sort_work` meter guarantees.

use core::cmp::Ordering;

fn sift_down(mut root: usize, end: usize, op: &mut dyn FnMut(usize, usize, bool) -> Ordering) {
    loop {
        let left = root.saturating_mul(2).saturating_add(1);
        if left >= end {
            break;
        }
        let right = left.saturating_add(1);
        let child = if right < end && op(left, right, false) == Ordering::Less {
            right
        } else {
            left
        };
        if op(root, child, false) == Ordering::Less {
            let _ = op(root, child, true);
            root = child;
        } else {
            break;
        }
    }
}

#[inline(never)]
fn insertion_sort_dyn(len: usize, op: &mut dyn FnMut(usize, usize, bool) -> Ordering) {
    for i in 1..len {
        let mut j = i;
        while j > 0 {
            let prev = j.saturating_sub(1);
            if op(prev, j, false) == Ordering::Greater {
                let _ = op(prev, j, true);
                j = prev;
            } else {
                break;
            }
        }
    }
}

fn is_sorted_dyn(len: usize, op: &mut dyn FnMut(usize, usize, bool) -> Ordering) -> bool {
    for i in 1..len {
        if op(i.saturating_sub(1), i, false) == Ordering::Greater {
            return false;
        }
    }
    true
}

#[inline(never)]
fn heapsort_dyn(len: usize, op: &mut dyn FnMut(usize, usize, bool) -> Ordering) {
    if len < 2 {
        return;
    }
    if len <= 16 {
        insertion_sort_dyn(len, op);
        return;
    }
    if is_sorted_dyn(len, op) {
        return;
    }
    for start in (0..(len >> 1)).rev() {
        sift_down(start, len, op);
    }
    for end in (1..len).rev() {
        let _ = op(0, end, true);
        sift_down(0, end, op);
    }
}

#[inline(never)]
fn stable_sort_dyn(len: usize, op: &mut dyn FnMut(usize, usize, bool) -> Ordering) {
    if len < 2 {
        return;
    }
    if len <= 16 {
        insertion_sort_dyn(len, op);
        return;
    }
    if is_sorted_dyn(len, op) {
        return;
    }
    let mut src: Vec<usize> = (0..len).collect();
    let mut dst: Vec<usize> = vec![0; len];
    let mut width = 1usize;
    while width < len {
        let mut left = 0usize;
        while left < len {
            let mid = left.saturating_add(width).min(len);
            let right = mid.saturating_add(width).min(len);
            let (mut i, mut j, mut k) = (left, mid, left);
            while i < mid && j < right {
                let a = src.get(i).copied().unwrap_or(0);
                let b = src.get(j).copied().unwrap_or(0);
                if op(a, b, false) != Ordering::Greater {
                    if let Some(slot) = dst.get_mut(k) {
                        *slot = a;
                    }
                    i = i.saturating_add(1);
                } else {
                    if let Some(slot) = dst.get_mut(k) {
                        *slot = b;
                    }
                    j = j.saturating_add(1);
                }
                k = k.saturating_add(1);
            }
            while i < mid {
                if let (Some(&v), Some(slot)) = (src.get(i), dst.get_mut(k)) {
                    *slot = v;
                }
                i = i.saturating_add(1);
                k = k.saturating_add(1);
            }
            while j < right {
                if let (Some(&v), Some(slot)) = (src.get(j), dst.get_mut(k)) {
                    *slot = v;
                }
                j = j.saturating_add(1);
                k = k.saturating_add(1);
            }
            left = right;
        }
        core::mem::swap(&mut src, &mut dst);
        width = width.saturating_mul(2);
    }
    for start in 0..src.len() {
        let mut curr = start;
        loop {
            let next = src.get(curr).copied().unwrap_or(curr);
            if next == start {
                if let Some(slot) = src.get_mut(curr) {
                    *slot = curr;
                }
                break;
            }
            let _ = op(curr, next, true);
            if let Some(slot) = src.get_mut(curr) {
                *slot = curr;
            }
            curr = next;
        }
    }
}

fn sort_with<T>(
    slice: &mut [T],
    mut cmp: impl FnMut(&T, &T) -> Ordering,
    algo: fn(usize, &mut dyn FnMut(usize, usize, bool) -> Ordering),
) {
    let len = slice.len();
    algo(len, &mut |a, b, do_swap| {
        if do_swap {
            slice.swap(a, b);
            Ordering::Equal
        } else {
            match (slice.get(a), slice.get(b)) {
                (Some(x), Some(y)) => cmp(x, y),
                _ => Ordering::Equal,
            }
        }
    });
}

pub fn sort_unstable_by<T>(slice: &mut [T], cmp: impl FnMut(&T, &T) -> Ordering) {
    sort_with(slice, cmp, heapsort_dyn);
}

pub fn sort_unstable<T: Ord>(slice: &mut [T]) {
    sort_unstable_by(slice, Ord::cmp);
}

pub fn sort_unstable_by_key<T, K: Ord>(slice: &mut [T], mut key: impl FnMut(&T) -> K) {
    sort_unstable_by(slice, |a, b| key(a).cmp(&key(b)));
}

pub fn sort_by<T>(slice: &mut [T], cmp: impl FnMut(&T, &T) -> Ordering) {
    sort_with(slice, cmp, stable_sort_dyn);
}

pub fn sort<T: Ord>(slice: &mut [T]) {
    sort_by(slice, Ord::cmp);
}

pub fn sort_by_key<T, K: Ord>(slice: &mut [T], mut key: impl FnMut(&T) -> K) {
    sort_by(slice, |a, b| key(a).cmp(&key(b)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unstable_sort_matches_std_across_sizes() {
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for len in [0usize, 1, 2, 3, 4, 5, 7, 16, 63, 64, 65, 257] {
            let orig: Vec<u32> = (0..len).map(|_| (next() % 23) as u32).collect();
            let mut a = orig.clone();
            let mut b = orig;
            sort_unstable(&mut a);
            b.sort_unstable();
            assert_eq!(a, b, "len={len}");
        }
    }

    #[test]
    fn stable_sort_preserves_equal_key_order() {
        let mut seed: u64 = 0xdead_beef_cafe_babe;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for len in [0usize, 1, 2, 3, 4, 5, 8, 17, 64, 129, 300] {
            let orig: Vec<(u32, usize)> = (0..len).map(|i| ((next() % 11) as u32, i)).collect();
            let mut a = orig.clone();
            let mut b = orig;
            sort_by_key(&mut a, |&(k, _)| k);
            b.sort_by_key(|&(k, _)| k);
            assert_eq!(a, b, "len={len}");
        }
    }
}
