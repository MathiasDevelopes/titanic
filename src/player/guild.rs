use std::{
    num::NonZeroUsize,
    pin::pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use dashmap::DashMap;
use songbird::{
    Event, EventContext, EventHandler, Songbird, TrackEvent,
    tracks::{PlayMode, TrackHandle},
};
use tokio::sync::mpsc;
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tracing::{debug, info, warn};
use twilight_model::id::{Id, marker::GuildMarker};

use super::queue::{Added, Queue};
use crate::{
    error::UserError,
    sources::{Sources, TrackMeta},
};

pub(super) type PlayerMap = DashMap<Id<GuildMarker>, Arc<GuildPlayer>>;

// why: events are wake-up signals; a few in flight is plenty and keeps memory fixed
const EVENT_CAPACITY: usize = 8;

/// Per-guild playback state. A single task per guild (see [`GuildPlayer::run`]) drives songbird.
#[derive(Debug)]
pub(crate) struct GuildPlayer {
    guild_id: Id<GuildMarker>,
    queue: Mutex<Queue>,
    current: Mutex<Option<Current>>,
    events: mpsc::Sender<PlayerEvent>,
    cancel: CancellationToken,
}

#[derive(Debug)]
struct Current {
    handle: TrackHandle,
    generation: u64,
}

#[derive(Debug, Clone, Copy)]
enum PlayerEvent {
    Enqueued,
    TrackEnded { generation: u64 },
}

/// What the player task needs besides the player itself.
pub(super) struct PlayerDeps {
    pub(super) players: Arc<PlayerMap>,
    pub(super) songbird: Arc<Songbird>,
    pub(super) sources: Arc<Sources>,
    pub(super) idle_timeout: Duration,
}

impl GuildPlayer {
    /// Creates the player and starts its task on `tasks`.
    pub(super) fn spawn(
        guild_id: Id<GuildMarker>,
        max_queue_len: NonZeroUsize,
        cancel: CancellationToken,
        deps: PlayerDeps,
        tasks: &TaskTracker,
    ) -> Arc<Self> {
        let (events, receiver) = mpsc::channel(EVENT_CAPACITY);
        let player = Arc::new(Self {
            guild_id,
            queue: Mutex::new(Queue::new(max_queue_len)),
            current: Mutex::new(None),
            events,
            cancel,
        });
        tasks.spawn(Arc::clone(&player).run(receiver, deps));
        player
    }

    pub(crate) fn enqueue(&self, tracks: Vec<TrackMeta>) -> Result<Added, UserError> {
        let added = lock(&self.queue).push(tracks);
        if added.count == 0 {
            return Err(UserError::QueueFull);
        }
        // why: a full channel already holds a wake-up, so dropping this one loses nothing
        let _ = self.events.try_send(PlayerEvent::Enqueued);
        Ok(added)
    }

    pub(crate) fn skip(&self) -> Result<(), UserError> {
        self.with_current(TrackHandle::stop)
    }

    pub(crate) fn set_paused(&self, paused: bool) -> Result<(), UserError> {
        self.with_current(if paused {
            TrackHandle::pause
        } else {
            TrackHandle::play
        })
    }

    /// Ends the player task, which leaves voice and drops all guild state.
    pub(crate) fn stop(&self) {
        self.cancel.cancel();
    }

    fn with_current<E>(
        &self,
        action: impl FnOnce(&TrackHandle) -> Result<(), E>,
    ) -> Result<(), UserError> {
        let current = lock(&self.current);
        let current = current.as_ref().ok_or(UserError::NothingPlaying)?;
        action(&current.handle).map_err(|_| UserError::NothingPlaying)
    }

    async fn run(self: Arc<Self>, mut events: mpsc::Receiver<PlayerEvent>, deps: PlayerDeps) {
        let mut generation = 0;
        loop {
            let idle = lock(&self.current).is_none() && lock(&self.queue).is_empty();
            let mut idle_timer = pin!(tokio::time::sleep(deps.idle_timeout));
            tokio::select! {
                () = self.cancel.cancelled() => break,
                () = &mut idle_timer, if idle => {
                    if self.try_retire(&deps.players) {
                        break;
                    }
                }
                Some(event) = events.recv() => {
                    if self.should_advance(event) {
                        generation += 1;
                        tokio::select! {
                            () = self.cancel.cancelled() => break,
                            () = self.play_next(&deps, generation) => {}
                        }
                    }
                }
            }
        }
        self.shut_down(&deps).await;
    }

    fn should_advance(&self, event: PlayerEvent) -> bool {
        let mut current = lock(&self.current);
        match event {
            PlayerEvent::Enqueued => current.is_none(),
            PlayerEvent::TrackEnded { generation } => {
                let ended = current.as_ref().is_some_and(|c| c.generation == generation);
                if ended {
                    *current = None;
                }
                ended
            }
        }
    }

    async fn play_next(&self, deps: &PlayerDeps, generation: u64) {
        loop {
            let Some(track) = lock(&self.queue).pop_next() else {
                return;
            };
            let input = match deps.sources.open(&track).await {
                Ok(input) => input,
                Err(error) => {
                    warn!(guild_id = %self.guild_id, url = %track.url, %error, "skipping unplayable track");
                    continue;
                }
            };
            let call = deps.songbird.get_or_insert(self.guild_id);
            let handle = call.lock().await.play_only_input(input);
            let url: Arc<str> = track.url.into();
            let watched = [TrackEvent::End, TrackEvent::Error]
                .into_iter()
                .all(|kind| {
                    let notifier = TrackEndNotifier {
                        events: self.events.clone(),
                        generation,
                        guild_id: self.guild_id,
                        url: Arc::clone(&url),
                        kind,
                    };
                    handle.add_event(Event::Track(kind), notifier).is_ok()
                });
            if watched {
                debug!(guild_id = %self.guild_id, %url, "track started");
                *lock(&self.current) = Some(Current { handle, generation });
                return;
            }
        }
    }

    /// Removes this player from the map only if nothing was queued in the meantime.
    fn try_retire(self: &Arc<Self>, players: &PlayerMap) -> bool {
        let removed = players.remove_if(&self.guild_id, |_, player| {
            Arc::ptr_eq(player, self) && lock(&player.queue).is_empty()
        });
        removed.is_some()
            || !players
                .get(&self.guild_id)
                .is_some_and(|p| Arc::ptr_eq(p.value(), self))
    }

    async fn shut_down(self: Arc<Self>, deps: &PlayerDeps) {
        deps.players
            .remove_if(&self.guild_id, |_, player| Arc::ptr_eq(player, &self));
        lock(&self.queue).clear();
        if let Some(current) = lock(&self.current).take() {
            let _ = current.handle.stop();
        }
        if let Err(error) = deps.songbird.remove(self.guild_id).await {
            debug!(guild_id = %self.guild_id, %error, "voice already gone");
        }
        info!(guild_id = %self.guild_id, "left voice");
    }
}

struct TrackEndNotifier {
    events: mpsc::Sender<PlayerEvent>,
    generation: u64,
    guild_id: Id<GuildMarker>,
    url: Arc<str>,
    kind: TrackEvent,
}

#[async_trait::async_trait]
impl EventHandler for TrackEndNotifier {
    async fn act(&self, ctx: &EventContext<'_>) -> Option<Event> {
        // why: songbird fires End and Error for a failed track; report the cause only once
        if let (TrackEvent::Error, EventContext::Track(tracks)) = (self.kind, ctx) {
            for (state, _) in *tracks {
                if let PlayMode::Errored(error) = &state.playing {
                    warn!(guild_id = %self.guild_id, url = %self.url, %error, "track failed to play");
                }
            }
        }
        let _ = self
            .events
            .send(PlayerEvent::TrackEnded {
                generation: self.generation,
            })
            .await;
        None
    }
}

// why: every critical section is a plain field update, so a poisoned lock still holds valid data
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
