//! Compact type-erased sorting helpers shared across runtime crates.
//!
//! Avoids monomorphizing `core::slice::sort` (`driftsort` / `ipnsort` /
//! `smallsort` — ~3.5–7 KiB per `(T, Closure)`) across internal sort call
//! sites in draw-order, hit-testing, scene3d, haptics, text, video admission,
//! and animation.
//!
//! Small slices (`len <= 16`) use an in-place, zero-allocation insertion sort;
//! larger slices guarantee worst-case `O(n log n)` comparisons via bottom-up
//! index merge sort (stable) or heapsort (unstable), with zero `unsafe`.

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
fn merge_sort_perm(len: usize, op: &mut dyn FnMut(usize, usize, bool) -> Ordering) -> Vec<usize> {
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
    src
}

#[inline(never)]
fn apply_perm_dyn(perm: &mut [usize], op: &mut dyn FnMut(usize, usize, bool) -> Ordering) {
    for start in 0..perm.len() {
        let mut curr = start;
        loop {
            let next = perm.get(curr).copied().unwrap_or(curr);
            if next == start {
                if let Some(slot) = perm.get_mut(curr) {
                    *slot = curr;
                }
                break;
            }
            let _ = op(curr, next, true);
            if let Some(slot) = perm.get_mut(curr) {
                *slot = curr;
            }
            curr = next;
        }
    }
}

#[inline(never)]
fn sort_stable_dyn(len: usize, op: &mut dyn FnMut(usize, usize, bool) -> Ordering) {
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
    let mut perm = merge_sort_perm(len, op);
    apply_perm_dyn(&mut perm, op);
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
    sort_with(slice, cmp, sort_stable_dyn);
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
    fn stable_and_unstable_sorts_match_std_across_sizes() {
        let mut seed: u64 = 0x517c_c1b7_2722_0a95;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for len in [0usize, 1, 2, 3, 5, 16, 17, 33, 64, 129] {
            let orig: Vec<(u32, usize)> = (0..len)
                .map(|idx| ((next() % 11) as u32, idx))
                .collect();
            let mut a = orig.clone();
            let mut b = orig.clone();
            sort_by_key(&mut a, |&(k, _)| k);
            b.sort_by_key(|&(k, _)| k);
            assert_eq!(a, b, "stable len={len}");

            let mut u1: Vec<u32> = orig.iter().map(|&(k, _)| k).collect();
            let mut u2 = u1.clone();
            sort_unstable_by_key(&mut u1, |&k| k);
            u2.sort_unstable();
            assert_eq!(u1, u2, "unstable len={len}");
        }
    }
}
