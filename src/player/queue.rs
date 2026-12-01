use std::{collections::VecDeque, num::NonZeroUsize};

use rand::{Rng, seq::SliceRandom};

use crate::sources::{Resolved, TrackMeta};

/// Identifies one queued play of a track; a track queued twice gets two ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EntryId(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GroupId(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LoopMode {
    #[default]
    Off,
    Track,
    Queue,
}

/// 1-based position among the upcoming tracks, as shown by `/queue`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QueuePos(NonZeroUsize);

impl QueuePos {
    pub(crate) fn new(position: usize) -> Option<Self> {
        NonZeroUsize::new(position).map(Self)
    }

    pub(crate) fn get(self) -> usize {
        self.0.get()
    }
}

/// The album or playlist an entry was queued from, and its 1-based number in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GroupSlot {
    pub(crate) group: GroupId,
    pub(crate) number: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub(crate) id: EntryId,
    pub(crate) slot: Option<GroupSlot>,
    pub(crate) track: TrackMeta,
}

#[derive(Debug)]
pub(crate) struct Group {
    pub(crate) id: GroupId,
    pub(crate) title: Box<str>,
    pub(crate) size: u32,
}

/// What a `push` did with a batch of tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Added {
    pub(crate) count: usize,
    /// Tracks dropped because the queue was full.
    pub(crate) dropped: usize,
    /// The first added track became the current one instead of waiting in line.
    pub(crate) starts_now: bool,
    /// Position of the first added track that waits in line, if any does.
    pub(crate) first_position: Option<QueuePos>,
}

/// How the current track stopped playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Finish {
    Played,
    Failed,
}

/// What a skip removed: one track, or the rest of its album/playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Skipped {
    pub(crate) title: Box<str>,
    pub(crate) count: usize,
}

/// One guild's playback order: the current track, what follows, and loop behaviour.
#[derive(Debug)]
pub(crate) struct Queue {
    current: Option<Entry>,
    upcoming: VecDeque<Entry>,
    groups: Vec<Group>,
    loop_mode: LoopMode,
    max_len: NonZeroUsize,
    next_entry: u64,
    next_group: u32,
}

impl Queue {
    pub(crate) fn new(max_len: NonZeroUsize) -> Self {
        Self {
            current: None,
            upcoming: VecDeque::new(),
            groups: Vec::new(),
            loop_mode: LoopMode::Off,
            max_len,
            next_entry: 0,
            next_group: 0,
        }
    }

    /// Appends a batch until the queue is full. Batches with a title become a group.
    pub(crate) fn push(&mut self, batch: Resolved) -> Added {
        let requested = batch.tracks.len();
        let starts_now = self.current.is_none() && requested > 0;
        let first_waiting = self.upcoming.len() + 1;
        let room = self.max_len.get().saturating_sub(self.upcoming.len()) + usize::from(starts_now);
        let count = requested.min(room);
        let group = batch
            .collection
            .filter(|_| count > 1)
            .map(|title| self.new_group(title, count));

        for (number, track) in (1..).zip(batch.tracks.into_iter().take(count)) {
            let slot = group.map(|group| GroupSlot { group, number });
            let entry = Entry {
                id: self.new_entry_id(),
                slot,
                track,
            };
            if self.current.is_none() {
                self.current = Some(entry);
            } else {
                self.upcoming.push_back(entry);
            }
        }
        let waiting = count - usize::from(starts_now);
        Added {
            count,
            dropped: requested - count,
            starts_now,
            first_position: (waiting > 0)
                .then(|| QueuePos::new(first_waiting))
                .flatten(),
        }
    }

    pub(crate) fn current(&self) -> Option<&Entry> {
        self.current.as_ref()
    }

    pub(crate) fn upcoming(&self) -> &VecDeque<Entry> {
        &self.upcoming
    }

    pub(crate) fn group(&self, id: GroupId) -> Option<&Group> {
        self.groups.iter().find(|group| group.id == id)
    }

    pub(crate) fn loop_mode(&self) -> LoopMode {
        self.loop_mode
    }

    pub(crate) fn set_loop_mode(&mut self, mode: LoopMode) {
        self.loop_mode = mode;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.current.is_none() && self.upcoming.is_empty()
    }

    /// Moves on after `id` stopped by itself. Ignored if `id` is no longer current.
    pub(crate) fn finish(&mut self, id: EntryId, how: Finish) {
        if self.current.as_ref().is_none_or(|current| current.id != id) {
            return;
        }
        match (how, self.loop_mode) {
            (Finish::Played, LoopMode::Track) => {}
            (Finish::Played, LoopMode::Queue) => self.advance(true),
            // why: a track that fails is never looped, or it would fail forever
            (Finish::Played, LoopMode::Off) | (Finish::Failed, _) => self.advance(false),
        }
    }

    /// The track that plays next if the current one ends normally.
    pub(crate) fn peek_next(&self) -> Option<&Entry> {
        match self.loop_mode {
            LoopMode::Track => self.current.as_ref(),
            LoopMode::Queue => self.upcoming.front().or(self.current.as_ref()),
            LoopMode::Off => self.upcoming.front(),
        }
    }

    pub(crate) fn skip(&mut self) -> Option<Skipped> {
        let title = self.current.as_ref()?.track.title.clone();
        self.advance(self.loop_mode == LoopMode::Queue);
        Some(Skipped { title, count: 1 })
    }

    /// Skips the current track and drops every queued track from its album/playlist.
    pub(crate) fn skip_group(&mut self) -> Option<Skipped> {
        let slot = self.current.as_ref()?.slot;
        let Some(group) = slot.and_then(|slot| self.group(slot.group)) else {
            return self.skip();
        };
        let (id, title) = (group.id, group.title.clone());
        let before = self.upcoming.len();
        self.upcoming
            .retain(|entry| entry.slot.is_none_or(|slot| slot.group != id));
        let count = before - self.upcoming.len() + 1;
        self.advance(false);
        Some(Skipped { title, count })
    }

    pub(crate) fn remove(&mut self, position: QueuePos) -> Option<Entry> {
        let removed = self.upcoming.remove(position.get() - 1)?;
        self.prune_groups();
        Some(removed)
    }

    /// Empties the upcoming tracks, keeping the current one. Returns how many were removed.
    pub(crate) fn clear(&mut self) -> usize {
        let removed = self.upcoming.len();
        // why: drop the allocation too, not just the elements
        self.upcoming = VecDeque::new();
        self.prune_groups();
        removed
    }

    pub(crate) fn shuffle(&mut self, rng: &mut impl Rng) -> usize {
        self.upcoming.make_contiguous().shuffle(rng);
        self.upcoming.len()
    }

    fn advance(&mut self, requeue_current: bool) {
        if let Some(done) = self.current.take()
            && requeue_current
        {
            self.upcoming.push_back(done);
        }
        self.current = self.upcoming.pop_front();
        self.prune_groups();
    }

    fn prune_groups(&mut self) {
        let in_use = |id: GroupId, entry: &Entry| entry.slot.is_some_and(|slot| slot.group == id);
        let (current, upcoming) = (&self.current, &self.upcoming);
        self.groups.retain(|group| {
            current
                .iter()
                .chain(upcoming)
                .any(|entry| in_use(group.id, entry))
        });
    }

    fn new_entry_id(&mut self) -> EntryId {
        self.next_entry += 1;
        EntryId(self.next_entry)
    }

    fn new_group(&mut self, title: Box<str>, size: usize) -> GroupId {
        self.next_group = self.next_group.wrapping_add(1);
        let id = GroupId(self.next_group);
        let size = u32::try_from(size).unwrap_or(u32::MAX);
        self.groups.push(Group { id, title, size });
        id
    }
}

#[cfg(test)]
mod tests {
    use rand::{SeedableRng, rngs::StdRng};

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

    fn single(n: usize) -> Resolved {
        Resolved {
            collection: None,
            tracks: vec![track(n)],
            limited: false,
        }
    }

    fn album(title: &str, range: std::ops::Range<usize>) -> Resolved {
        Resolved {
            collection: Some(title.into()),
            tracks: range.map(track).collect(),
            limited: false,
        }
    }

    fn queue(max: usize) -> Queue {
        Queue::new(NonZeroUsize::new(max).unwrap())
    }

    fn current_title(q: &Queue) -> Option<&str> {
        q.current().map(|entry| &*entry.track.title)
    }

    fn finish_current(q: &mut Queue, how: Finish) {
        let id = q.current().unwrap().id;
        q.finish(id, how);
    }

    #[test]
    fn first_push_starts_playing_and_the_rest_wait_in_order() {
        let mut q = queue(10);
        let added = q.push(album("A", 1..4));
        assert!(added.starts_now);
        assert_eq!(added.first_position, QueuePos::new(1));
        assert_eq!(current_title(&q), Some("t1"));
        finish_current(&mut q, Finish::Played);
        assert_eq!(current_title(&q), Some("t2"));
    }

    #[test]
    fn push_while_playing_reports_position_of_first_new_track() {
        let mut q = queue(10);
        q.push(album("A", 1..3));
        let added = q.push(single(9));
        assert!(!added.starts_now);
        assert_eq!(added.first_position, QueuePos::new(2));
    }

    #[test]
    fn push_past_capacity_keeps_only_what_fits() {
        let mut q = queue(3);
        q.push(single(0));
        let added = q.push(album("A", 1..10));
        assert_eq!((added.count, added.dropped), (3, 6));
        assert_eq!(q.push(single(10)).count, 0);
    }

    #[test]
    fn titled_batches_become_numbered_groups() {
        let mut q = queue(10);
        q.push(album("A", 1..4));
        let slot = q.upcoming()[1].slot.unwrap();
        assert_eq!(slot.number, 3);
        assert_eq!(&*q.group(slot.group).unwrap().title, "A");
        assert_eq!(q.group(slot.group).unwrap().size, 3);
    }

    #[test]
    fn single_tracks_never_form_a_group() {
        let mut q = queue(10);
        q.push(Resolved {
            collection: Some("A".into()),
            tracks: vec![track(1)],
            limited: false,
        });
        assert!(q.current().unwrap().slot.is_none());
    }

    #[test]
    fn loop_off_drops_finished_tracks() {
        let mut q = queue(10);
        q.push(single(1));
        finish_current(&mut q, Finish::Played);
        assert!(q.is_empty());
    }

    #[test]
    fn loop_track_replays_until_skipped() {
        let mut q = queue(10);
        q.push(album("A", 1..3));
        q.set_loop_mode(LoopMode::Track);
        finish_current(&mut q, Finish::Played);
        assert_eq!(current_title(&q), Some("t1"));
        q.skip();
        assert_eq!(current_title(&q), Some("t2"));
    }

    #[test]
    fn loop_queue_sends_finished_and_skipped_tracks_to_the_back() {
        let mut q = queue(10);
        q.push(album("A", 1..3));
        q.set_loop_mode(LoopMode::Queue);
        finish_current(&mut q, Finish::Played);
        q.skip();
        assert_eq!(current_title(&q), Some("t1"));
        assert_eq!(&*q.upcoming()[0].track.title, "t2");
    }

    #[test]
    fn failed_tracks_are_dropped_even_when_looping() {
        let mut q = queue(10);
        q.push(album("A", 1..3));
        q.set_loop_mode(LoopMode::Track);
        finish_current(&mut q, Finish::Failed);
        assert_eq!(current_title(&q), Some("t2"));
    }

    #[test]
    fn finishing_a_track_that_is_no_longer_current_does_nothing() {
        let mut q = queue(10);
        q.push(album("A", 1..3));
        let stale = q.current().unwrap().id;
        q.skip();
        q.finish(stale, Finish::Played);
        assert_eq!(current_title(&q), Some("t2"));
    }

    #[test]
    fn peek_next_follows_the_loop_mode() {
        let mut q = queue(10);
        q.push(single(1));
        assert!(q.peek_next().is_none());
        q.set_loop_mode(LoopMode::Queue);
        assert_eq!(&*q.peek_next().unwrap().track.title, "t1");
        q.push(single(2));
        assert_eq!(&*q.peek_next().unwrap().track.title, "t2");
        q.set_loop_mode(LoopMode::Track);
        assert_eq!(&*q.peek_next().unwrap().track.title, "t1");
    }

    #[test]
    fn skip_group_removes_the_rest_of_the_album_wherever_it_is() {
        let mut q = queue(20);
        q.push(album("A", 1..5));
        q.push(single(9));
        q.shuffle(&mut StdRng::seed_from_u64(7));
        let skipped = q.skip_group().unwrap();
        assert_eq!(
            skipped,
            Skipped {
                title: "A".into(),
                count: 4
            }
        );
        assert_eq!(current_title(&q), Some("t9"));
        assert!(q.upcoming().is_empty());
    }

    #[test]
    fn skip_group_on_a_single_track_skips_just_that_track() {
        let mut q = queue(10);
        q.push(single(1));
        q.push(single(2));
        assert_eq!(
            q.skip_group().unwrap(),
            Skipped {
                title: "t1".into(),
                count: 1
            }
        );
        assert_eq!(current_title(&q), Some("t2"));
    }

    #[test]
    fn groups_disappear_once_their_last_track_is_gone() {
        let mut q = queue(10);
        q.push(single(0));
        q.push(album("A", 1..3));
        let group = q.upcoming()[0].slot.unwrap().group;
        q.clear();
        assert!(q.group(group).is_none());
    }

    #[test]
    fn remove_takes_the_one_based_position() {
        let mut q = queue(10);
        q.push(album("A", 1..4));
        let removed = q.remove(QueuePos::new(2).unwrap()).unwrap();
        assert_eq!(&*removed.track.title, "t3");
        assert!(q.remove(QueuePos::new(5).unwrap()).is_none());
    }

    #[test]
    fn clear_keeps_the_current_track() {
        let mut q = queue(10);
        q.push(album("A", 1..4));
        assert_eq!(q.clear(), 2);
        assert_eq!(current_title(&q), Some("t1"));
    }

    #[test]
    fn shuffle_only_reorders_upcoming_tracks() {
        let mut q = queue(10);
        q.push(album("A", 1..8));
        q.shuffle(&mut StdRng::seed_from_u64(1));
        assert_eq!(current_title(&q), Some("t1"));
        let mut titles: Vec<_> = q
            .upcoming()
            .iter()
            .map(|e| e.track.title.to_string())
            .collect();
        assert_ne!(titles, ["t2", "t3", "t4", "t5", "t6", "t7"]);
        titles.sort();
        assert_eq!(titles, ["t2", "t3", "t4", "t5", "t6", "t7"]);
    }
}
