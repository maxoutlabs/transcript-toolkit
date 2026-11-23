//! One sort for the whole program. The standard library's sorts are fast but large, and a copy of one is
//! made for every type and comparison it is used with: in the Windows app those copies came to 61 KB of its
//! 1 MB. This is a stable merge sort on positions, written once; what is copied for each use is a few lines.
//! The lists sorted here are at most tens of thousands of items, where the difference in speed is nothing.

use std::cmp::Ordering;

/// Sorts `v` by `cmp`, keeping equal items in their order, as `slice::sort_by` does.
pub fn by<T>(v: &mut [T], mut cmp: impl FnMut(&T, &T) -> Ordering) {
    if v.len() < 2 {
        return;
    }
    let order = positions(v.len(), &mut |a, b| cmp(&v[a], &v[b]));
    permute(v, &order);
}

/// Sorts `v` by a key, keeping equal items in their order, as `slice::sort_by_key` does.
pub fn by_key<T, K: Ord>(v: &mut [T], mut key: impl FnMut(&T) -> K) {
    by(v, |a, b| key(a).cmp(&key(b)));
}

/// The order the items should be in, as their current positions: a bottom-up merge sort that takes from
/// the left run unless the right item is strictly smaller, which keeps it stable.
fn positions(n: usize, cmp: &mut dyn FnMut(usize, usize) -> Ordering) -> Vec<usize> {
    let mut a: Vec<usize> = (0..n).collect();
    let mut b = vec![0; n];
    let mut width = 1;
    while width < n {
        let mut i = 0;
        while i < n {
            let (mid, end) = ((i + width).min(n), (i + 2 * width).min(n));
            let (mut l, mut r, mut k) = (i, mid, i);
            while l < mid && r < end {
                if cmp(a[r], a[l]) == Ordering::Less {
                    b[k] = a[r];
                    r += 1;
                } else {
                    b[k] = a[l];
                    l += 1;
                }
                k += 1;
            }
            b[k..k + mid - l].copy_from_slice(&a[l..mid]);
            k += mid - l;
            b[k..k + end - r].copy_from_slice(&a[r..end]);
            i = end;
        }
        std::mem::swap(&mut a, &mut b);
        width *= 2;
    }
    a
}

/// Puts `v` in the order `order` gives: the item now at `order[k]` goes to `k`. Each cycle of the
/// permutation is followed once, swapping as it goes.
fn permute<T>(v: &mut [T], order: &[usize]) {
    let mut done = vec![false; v.len()];
    for start in 0..v.len() {
        let mut k = start;
        while !done[k] {
            done[k] = true;
            let from = order[k];
            if from == start {
                break;
            }
            v.swap(k, from);
            k = from;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agrees_with_the_standard_sort_and_keeps_equal_items_in_order() {
        // A small generator, so the test needs no dependency.
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for n in [0usize, 1, 2, 3, 7, 16, 33, 100, 1000, 4097] {
            let items: Vec<(u64, usize)> = (0..n).map(|i| (next() % 23, i)).collect();
            let mut mine = items.clone();
            by_key(&mut mine, |x| x.0);
            let mut std = items.clone();
            std.sort_by_key(|x| x.0);
            // The second field is the original position, so equal keys must come out in the same order.
            assert_eq!(mine, std, "n = {n}");
            let mut down = items.clone();
            by(&mut down, |a, b| b.0.cmp(&a.0));
            let mut std_down = items;
            std_down.sort_by_key(|x| std::cmp::Reverse(x.0));
            assert_eq!(down, std_down, "n = {n}, descending");
        }
        let mut words = vec!["pier".to_string(), "harbour".into(), "dock".into(), "harbour".into()];
        by(&mut words, |a, b| a.cmp(b));
        assert_eq!(words, ["dock", "harbour", "harbour", "pier"]);
    }
}
