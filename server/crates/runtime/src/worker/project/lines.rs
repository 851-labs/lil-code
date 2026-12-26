//! Count inserted and deleted lines against the exact reviewed version.
//! Keep line endings so adding a final newline counts as a replacement.
use std::collections::HashMap;

pub(super) fn changes(before: &str, after: &str) -> (u64, u64) {
    let mut old: Vec<_> = before.split_inclusive('\n').collect();
    let mut new: Vec<_> = after.split_inclusive('\n').collect();
    while !old.is_empty() && old.last() == new.last() {
        old.pop();
        new.pop();
    }
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[prefix..], &new[prefix..]);
    let common = common_lines(old, new);
    ((new.len() - common) as u64, (old.len() - common) as u64)
}

// Bit-parallel longest common subsequence. Each set bit marks a column
// where the subsequence length increases. Sparse match masks keep memory
// linear even when every line differs.
fn common_lines(old: &[&str], new: &[&str]) -> usize {
    let mut masks = HashMap::<&str, Vec<(usize, u64)>>::new();
    for (i, line) in old.iter().enumerate() {
        let words = masks.entry(line).or_default();
        let index = i / 64;
        let bit = 1u64 << (i % 64);
        if let Some((last, mask)) = words.last_mut()
            && *last == index
        {
            *mask |= bit;
        } else {
            words.push((index, bit));
        }
    }
    let mut row = vec![0u64; old.len().div_ceil(64)];
    for line in new {
        let Some(words) = masks.get(line) else {
            continue;
        };
        let mut words = words.iter().peekable();
        let mut carry = 1;
        let mut borrow = false;
        for (index, word) in row.iter_mut().enumerate() {
            let matches = words
                .next_if(|(i, _)| *i == index)
                .map_or(0, |(_, mask)| *mask);
            let x = *word | matches;
            let y = (*word << 1) | carry;
            carry = *word >> 63;
            let (difference, next) = x.borrowing_sub(y, borrow);
            borrow = next;
            *word = x & !difference;
        }
    }
    row.iter().map(|word| word.count_ones() as usize).sum()
}

#[test]
fn count_separate_edits_and_repeated_lines() {
    assert_eq!(changes("", "a\nb"), (2, 0));
    assert_eq!(changes("a\n", "a"), (1, 1));
    let shared = "x\n".repeat(130);
    assert_eq!(
        changes(&format!("a\n{shared}b\n"), &format!("c\n{shared}d\ne\n")),
        (3, 2)
    );
}
