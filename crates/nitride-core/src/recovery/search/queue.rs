//! Equal-priority recovery states retain enqueue order without per-state heap work.
use std::collections::{BTreeMap, VecDeque};

pub(super) struct Queue<K, T> {
    // Every other key is below the active key, even when active is empty.
    // Equal keys always append to the same FIFO bucket.
    active: Option<(K, VecDeque<T>)>,
    other: BTreeMap<K, VecDeque<T>>,
}

impl<K: Ord + Copy, T> Queue<K, T> {
    pub(super) fn new() -> Self {
        Self {
            active: None,
            other: BTreeMap::new(),
        }
    }
    #[inline]
    pub(super) fn push(&mut self, (key, value): (K, T)) {
        match self.active.as_mut() {
            Some((rank, items)) if key >= *rank => {
                if key > *rank {
                    if !items.is_empty() {
                        self.other.insert(*rank, std::mem::take(items));
                    }
                    *rank = key;
                }
                items.push_back(value);
            }
            Some(_) => self.other.entry(key).or_default().push_back(value),
            None => self.active = Some((key, VecDeque::from([value]))),
        }
    }
    #[inline]
    pub(super) fn peek(&self) -> Option<(&K, &T)> {
        if let Some((rank, items)) = &self.active {
            if let Some(value) = items.front() {
                return Some((rank, value));
            }
        }
        self.other
            .last_key_value()
            .and_then(|(rank, items)| items.front().map(|v| (rank, v)))
    }
    #[inline]
    pub(super) fn pop(&mut self) -> Option<(K, T)> {
        if self
            .active
            .as_ref()
            .is_none_or(|(_, items)| items.is_empty())
        {
            self.active = self.other.pop_last();
        }
        let (rank, items) = self.active.as_mut()?;
        items.pop_front().map(|value| (*rank, value))
    }
    #[inline]
    pub(super) fn is_empty(&self) -> bool {
        self.other.is_empty()
            && self
                .active
                .as_ref()
                .is_none_or(|(_, items)| items.is_empty())
    }
    pub(super) fn clear(&mut self) {
        if let Some((_, items)) = &mut self.active {
            items.clear();
        }
        self.other.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::Queue;
    use std::collections::BinaryHeap;

    #[test]
    fn equal_priority_is_fifo_across_preemption_and_empty_active_bucket() {
        let mut queue = Queue::new();
        queue.push((4, 0));
        queue.push((4, 1));
        queue.push((3, 2));
        assert_eq!(queue.pop(), Some((4, 0)));
        queue.push((5, 3));
        assert_eq!(queue.pop(), Some((5, 3)));
        queue.push((2, 4));
        assert_eq!(queue.peek(), Some((&4, &1)));
        assert_eq!(queue.pop(), Some((4, 1)));
        assert_eq!(queue.pop(), Some((3, 2)));
        assert_eq!(queue.pop(), Some((2, 4)));
        assert!(queue.is_empty());
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn bucket_frontier_matches_serial_ranked_heap_through_interleaving_and_clears() {
        let mut queue = Queue::new();
        let mut expected = BinaryHeap::new();
        let mut random = 0x9e3779b97f4a7c15u64;
        for serial in 0..10_000u64 {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            if serial % 257 == 0 {
                queue.clear();
                expected.clear();
            } else if random & 3 != 0 {
                let rank = (
                    std::cmp::Reverse((random & 3) as u32),
                    std::cmp::Reverse(if serial % 19 == 0 {
                        usize::MAX
                    } else {
                        (random >> 8) as usize % 8
                    }),
                    std::cmp::Reverse((random >> 16) as u32 % 4),
                    if serial % 31 == 0 {
                        usize::MAX
                    } else {
                        (random >> 24) as usize % 16
                    },
                );
                queue.push((rank, serial));
                expected.push((rank, std::cmp::Reverse(serial), serial));
            } else {
                assert_eq!(
                    queue.pop(),
                    expected.pop().map(|(rank, _, value)| (rank, value))
                );
            }
            assert_eq!(
                queue.peek(),
                expected.peek().map(|(rank, _, value)| (rank, value))
            );
            assert_eq!(queue.is_empty(), expected.is_empty());
        }
        while !expected.is_empty() {
            assert_eq!(
                queue.pop(),
                expected.pop().map(|(rank, _, value)| (rank, value))
            );
        }
        assert!(queue.is_empty());
        assert_eq!(queue.pop(), None);
    }
}
