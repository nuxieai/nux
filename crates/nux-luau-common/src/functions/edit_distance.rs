#[allow(non_snake_case)]
pub fn editDistance(mut a: &[u8], mut b: &[u8]) -> usize {
    let prefix = a
        .iter()
        .zip(b.iter())
        .take_while(|(ac, bc)| ac == bc)
        .count();
    a = a.get(prefix..).unwrap_or(&[]);
    b = b.get(prefix..).unwrap_or(&[]);

    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(ac, bc)| ac == bc)
        .count();
    a = a.get(..a.len().saturating_sub(suffix)).unwrap_or(&[]);
    b = b.get(..b.len().saturating_sub(suffix)).unwrap_or(&[]);

    let a_len = a.len();
    let b_len = b.len();
    if a_len == 0 {
        return b_len;
    }
    if b_len == 0 {
        return a_len;
    }

    let max_distance = a_len.saturating_add(b_len);
    let Some(rows) = a_len.checked_add(2) else {
        return max_distance;
    };
    let Some(b_stride) = b_len.checked_add(2) else {
        return max_distance;
    };
    let Some(total_cells) = rows.checked_mul(b_stride) else {
        return max_distance;
    };

    let mut distances = alloc::vec![0usize; total_cells];

    // Row 0: sentinel row filled with `max_distance`.
    if let Some(row0) = distances.get_mut(..b_stride) {
        row0.fill(max_distance);
    }
    // Row 1: `[max_distance, 0, 1, ..., b_len]`.
    if let Some(row1) = distances.get_mut(b_stride..b_stride.wrapping_mul(2)) {
        if let Some((first, tail)) = row1.split_first_mut() {
            *first = max_distance;
            for (y, slot) in tail.iter_mut().enumerate() {
                *slot = y;
            }
        }
    }

    // Track both the 1-based row index and pre-multiplied byte-matrix row offset
    // for each seen byte so the inner loop needs no multiplication.
    let mut seen_char_to_row = [0usize; 256];
    let mut seen_char_row_off = [0usize; 256];

    let mut prev_off = b_stride;
    let mut curr_off = b_stride.wrapping_mul(2);

    for (x_idx, &ax) in a.iter().enumerate() {
        let x = x_idx.wrapping_add(1);
        let mut last_matched_y = 0usize;

        let Some((earlier, rest)) = distances.split_at_mut_checked(curr_off) else {
            return max_distance;
        };
        let Some(prev_row) = earlier.get(prev_off..curr_off) else {
            return max_distance;
        };
        let Some(curr_row) = rest.get_mut(..b_stride) else {
            return max_distance;
        };
        let (Some(prev_tail), Some(curr_head_tail)) =
            (prev_row.get(2..), curr_row.split_at_mut_checked(2))
        else {
            return max_distance;
        };
        let (curr_head, curr_tail) = curr_head_tail;
        if let [sentinel, col1] = curr_head {
            *sentinel = max_distance;
            *col1 = x;
        }

        // `diag` tracks `prev_row[y]` (starting at `prev_row[1] == x_idx`) and
        // `left` tracks `curr_row[y]` (starting at `curr_row[1] == x`), keeping
        // substitution, insertion, deletion, and writes completely bounds-free.
        let mut diag = x_idx;
        let mut left = x;

        for (y_idx, ((&by, &up), dst)) in b
            .iter()
            .zip(prev_tail.iter())
            .zip(curr_tail.iter_mut())
            .enumerate()
        {
            let y = y_idx.wrapping_add(1);
            let byte_idx = usize::from(by);
            let x1 = seen_char_to_row.get(byte_idx).copied().unwrap_or(0);
            let x1_off = seen_char_row_off.get(byte_idx).copied().unwrap_or(0);
            let y1 = last_matched_y;

            let cost = if ax == by {
                last_matched_y = y;
                0
            } else {
                1
            };

            let base_trans = earlier
                .get(x1_off.wrapping_add(y1))
                .copied()
                .unwrap_or(max_distance);
            let transposition = base_trans
                .wrapping_add(x.wrapping_sub(x1))
                .wrapping_add(y.wrapping_sub(y1))
                .wrapping_sub(1);
            let substitution = diag.wrapping_add(cost);
            let insertion = up.wrapping_add(1);
            let deletion = left.wrapping_add(1);

            let cell = core::cmp::min(
                core::cmp::min(insertion, deletion),
                core::cmp::min(substitution, transposition),
            );
            *dst = cell;
            diag = up;
            left = cell;
        }

        let ax_idx = usize::from(ax);
        if let Some(slot) = seen_char_to_row.get_mut(ax_idx) {
            *slot = x;
        }
        if let Some(slot) = seen_char_row_off.get_mut(ax_idx) {
            *slot = prev_off;
        }

        prev_off = curr_off;
        curr_off = curr_off.wrapping_add(b_stride);
    }

    distances.last().copied().unwrap_or(max_distance)
}
