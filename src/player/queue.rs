use std::{collections::VecDeque, num::NonZeroUsize};

use crate::sources::TrackMeta;

/// Upcoming tracks for one guild. The playing track is owned by the player, not the queue.
#[derive(Debug)]
pub(crate) struct Queue {
    upcoming: VecDeque<TrackMeta>,
    max_len: NonZeroUsize,
}

/// Where a batch of newly added tracks landed. Positions are 1-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Added {
    pub(crate) first_position: usize,
    pub(crate) count: usize,
}

impl Queue {
    pub(crate) fn new(max_len: NonZeroUsize) -> Self {
        Self {
            upcoming: VecDeque::new(),
            max_len,
        }
    }

    /// Appends tracks until the queue is full; the rest are dropped.
    pub(crate) fn push(&mut self, tracks: impl IntoIterator<Item = TrackMeta>) -> Added {
        let first_position = self.upcoming.len() + 1;
        let room = self.max_len.get().saturating_sub(self.upcoming.len());
        let before = self.upcoming.len();
        self.upcoming.extend(tracks.into_iter().take(room));
        Added {
            first_position,
            count: self.upcoming.len() - before,
        }
    }

    pub(crate) fn pop_next(&mut self) -> Option<TrackMeta> {
        self.upcoming.pop_front()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.upcoming.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        // why: drop the allocation too, not just the elements
        self.upcoming = VecDeque::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::Origin;

    fn track(n: usize) -> TrackMeta {
        TrackMeta {
            url: format!("u{n}").into(),
            title: format!("t{n}").into(),
            duration_secs: None,
            origin: Origin::YouTube,
        }
    }

    fn queue(max: usize) -> Queue {
        Queue::new(NonZeroUsize::new(max).unwrap())
    }

    #[test]
    fn tracks_come_out_in_insertion_order() {
        let mut q = queue(10);
        q.push([track(1), track(2)]);
        assert_eq!(q.pop_next(), Some(track(1)));
        assert_eq!(q.pop_next(), Some(track(2)));
        assert_eq!(q.pop_next(), None);
    }

    #[test]
    fn push_reports_one_based_position_of_first_new_track() {
        let mut q = queue(10);
        q.push([track(1), track(2)]);
        assert_eq!(
            q.push([track(3)]),
            Added {
                first_position: 3,
                count: 1
            }
        );
    }

    #[test]
    fn push_past_capacity_keeps_only_what_fits() {
        let mut q = queue(3);
        q.push([track(1), track(2)]);
        assert_eq!(
            q.push((3..10).map(track)),
            Added {
                first_position: 3,
                count: 1
            }
        );
        assert_eq!(q.push([track(10)]).count, 0);
    }

    #[test]
    fn clear_empties_the_queue() {
        let mut q = queue(3);
        q.push([track(1)]);
        q.clear();
        assert!(q.is_empty());
    }
}
