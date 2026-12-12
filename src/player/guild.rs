use std::{
    num::NonZeroUsize,
    pin::pin,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use dashmap::DashMap;
use songbird::{
    Event, EventContext, EventHandler, Songbird, TrackEvent,
    tracks::{PlayMode, TrackHandle},
};
use tokio::{sync::mpsc, task::JoinHandle};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tracing::{debug, info, warn};
use twilight_model::id::{Id, marker::GuildMarker};

use super::{
    queue::{Added, Entry, EntryId, Finish, LoopMode, Queue, QueuePos, Skipped},
    volume::Volume,
};
use crate::{
    error::UserError,
    sources::{Opened, Resolved, SourceError, Sources, Station, StationInfo, TrackMeta},
    sync::lock,
};

pub(super) type PlayerMap = DashMap<Id<GuildMarker>, Arc<GuildPlayer>>;

// why: events are wake-up signals; a few in flight is plenty and keeps memory fixed
const EVENT_CAPACITY: usize = 8;
// why: YouTube stream URLs expire about 6 h after extraction; refetch well before that
const PRELOAD_MAX_AGE: Duration = Duration::from_hours(4);

/// Per-guild playback state. Commands change the [`Queue`]; a single task per guild
/// (see [`GuildPlayer::run`]) then makes songbird play whatever the queue says is current.
#[derive(Debug)]
pub(crate) struct GuildPlayer {
    guild_id: Id<GuildMarker>,
    queue: Mutex<Queue>,
    playing: Mutex<Option<Playing>>,
    volume: Mutex<Volume>,
    events: mpsc::Sender<PlayerEvent>,
    cancel: CancellationToken,
}

#[derive(Debug)]
struct Playing {
    entry: EntryId,
    handle: TrackHandle,
    station: Option<Arc<StationInfo>>,
}

#[derive(Debug, Clone, Copy)]
enum PlayerEvent {
    QueueChanged,
    Ended { entry: EntryId, how: Finish },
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
            playing: Mutex::new(None),
            volume: Mutex::new(Volume::NORMAL),
            events,
            cancel,
        });
        tasks.spawn(Arc::clone(&player).run(receiver, deps));
        player
    }

    pub(crate) fn enqueue(&self, batch: Resolved) -> Result<Added, UserError> {
        let added = self.update(|queue| queue.push(batch));
        if added.count == 0 {
            return Err(UserError::QueueFull);
        }
        Ok(added)
    }

    pub(crate) fn skip(&self) -> Result<Skipped, UserError> {
        self.update(Queue::skip).ok_or(UserError::NothingPlaying)
    }

    pub(crate) fn skip_group(&self) -> Result<Skipped, UserError> {
        self.update(Queue::skip_group)
            .ok_or(UserError::NothingPlaying)
    }

    pub(crate) fn remove(&self, position: QueuePos) -> Result<Entry, UserError> {
        self.update(|queue| queue.remove(position))
            .ok_or(UserError::NoSuchPosition)
    }

    pub(crate) fn clear(&self) -> usize {
        self.update(Queue::clear)
    }

    pub(crate) fn shuffle(&self) -> usize {
        self.update(|queue| queue.shuffle(&mut rand::rng()))
    }

    pub(crate) fn set_loop_mode(&self, mode: LoopMode) {
        self.update(|queue| queue.set_loop_mode(mode));
    }

    /// Nothing is playing or queued.
    pub(crate) fn is_idle(&self) -> bool {
        lock(&self.queue).is_empty()
    }

    /// Reads the queue, e.g. to render it. Keep `read` short: the queue is locked meanwhile.
    pub(crate) fn view<R>(&self, read: impl FnOnce(&Queue) -> R) -> R {
        read(&lock(&self.queue))
    }

    pub(crate) fn set_paused(&self, paused: bool) -> Result<(), UserError> {
        self.with_playing(|handle| {
            if paused {
                handle.pause()
            } else {
                handle.play()
            }
        })
    }

    pub(crate) fn volume(&self) -> Volume {
        *lock(&self.volume)
    }

    /// Applies to the playing track right away and to every track after it.
    pub(crate) fn set_volume(&self, volume: Volume) {
        *lock(&self.volume) = volume;
        let _ = self.with_playing(|handle| handle.set_volume(volume.gain()));
    }

    /// A handle to the track songbird is playing, for reading its position.
    pub(crate) fn playing_handle(&self) -> Option<TrackHandle> {
        lock(&self.playing)
            .as_ref()
            .map(|playing| playing.handle.clone())
    }

    /// What the playing radio station last reported; `None` when the track is not radio.
    pub(crate) fn station(&self) -> Option<Station> {
        lock(&self.playing)
            .as_ref()?
            .station
            .as_ref()
            .map(|station| station.get())
    }

    /// Ends the player task, which leaves voice and drops all guild state.
    pub(crate) fn stop(&self) {
        self.cancel.cancel();
    }

    fn update<R>(&self, change: impl FnOnce(&mut Queue) -> R) -> R {
        let result = change(&mut lock(&self.queue));
        // why: a full channel already holds a wake-up, so dropping this one loses nothing
        let _ = self.events.try_send(PlayerEvent::QueueChanged);
        result
    }

    fn with_playing<E>(
        &self,
        action: impl FnOnce(&TrackHandle) -> Result<(), E>,
    ) -> Result<(), UserError> {
        let playing = lock(&self.playing);
        let playing = playing.as_ref().ok_or(UserError::NothingPlaying)?;
        action(&playing.handle).map_err(|_| UserError::NothingPlaying)
    }

    async fn run(self: Arc<Self>, mut events: mpsc::Receiver<PlayerEvent>, deps: PlayerDeps) {
        let mut preload = None;
        loop {
            tokio::select! {
                () = self.cancel.cancelled() => break,
                () = self.reconcile(&deps, &mut preload) => {}
            }
            self.refresh_preload(&deps, &mut preload);
            let idle = self.is_idle();
            let mut idle_timer = pin!(tokio::time::sleep(deps.idle_timeout));
            tokio::select! {
                () = self.cancel.cancelled() => break,
                () = &mut idle_timer, if idle => {
                    if self.try_retire(&deps.players) {
                        break;
                    }
                }
                Some(event) = events.recv() => self.on_event(event, &deps.sources),
            }
        }
        self.shut_down(&deps).await;
    }

    fn on_event(&self, event: PlayerEvent, sources: &Sources) {
        let PlayerEvent::Ended { entry, how } = event else {
            return;
        };
        let mut playing = lock(&self.playing);
        if playing.as_ref().is_some_and(|p| p.entry == entry) {
            *playing = None;
            drop(playing);
            let mut queue = lock(&self.queue);
            if how == Finish::Failed
                && let Some(current) = queue.current().filter(|current| current.id == entry)
            {
                // why: the cached stream may be what broke, so the next play starts fresh
                sources.forget(&current.track);
            }
            queue.finish(entry, how);
        }
    }

    /// Makes songbird play the queue's current track, starting or stopping as needed.
    async fn reconcile(&self, deps: &PlayerDeps, preload: &mut Option<Preload>) {
        loop {
            // why: cloned so the queue isn't locked while the stream is being opened
            let wanted = lock(&self.queue)
                .current()
                .map(|entry| (entry.id, entry.track.clone()));
            let wanted_id = wanted.as_ref().map(|(id, _)| *id);
            {
                let mut playing = lock(&self.playing);
                if playing.as_ref().map(|p| p.entry) == wanted_id {
                    return;
                }
                if let Some(old) = playing.take() {
                    let _ = old.handle.stop();
                }
            }
            let Some((id, track)) = wanted else { return };

            let opened = match preload.take_if(|preload| preload.entry == id) {
                Some(ready) => ready.into_opened(&deps.sources, &track).await,
                None => deps.sources.open(&track).await,
            };
            if lock(&self.queue).current().map(|entry| entry.id) != Some(id) {
                continue;
            }
            let started = match opened {
                Ok(opened) => self.start(deps, id, &track, opened).await,
                Err(error) => {
                    warn!(guild_id = %self.guild_id, url = %track.url, %error, "skipping unplayable track");
                    false
                }
            };
            if started {
                return;
            }
            deps.sources.forget(&track);
            lock(&self.queue).finish(id, Finish::Failed);
        }
    }

    async fn start(
        &self,
        deps: &PlayerDeps,
        entry: EntryId,
        track: &TrackMeta,
        opened: Opened,
    ) -> bool {
        let call = deps.songbird.get_or_insert(self.guild_id);
        let handle = call.lock().await.play_only_input(opened.input);
        let _ = handle.set_volume(self.volume().gain());
        let url: Arc<str> = track.url.as_ref().into();
        let watched = [TrackEvent::End, TrackEvent::Error]
            .into_iter()
            .all(|kind| {
                let notifier = TrackEndNotifier {
                    events: self.events.clone(),
                    entry,
                    guild_id: self.guild_id,
                    url: Arc::clone(&url),
                    kind,
                };
                handle.add_event(Event::Track(kind), notifier).is_ok()
            });
        if watched {
            debug!(guild_id = %self.guild_id, %url, "track started");
            *lock(&self.playing) = Some(Playing {
                entry,
                handle,
                station: opened.station,
            });
        }
        watched
    }

    /// Starts preparing whatever plays next, so it can start the moment the current track ends.
    fn refresh_preload(&self, deps: &PlayerDeps, preload: &mut Option<Preload>) {
        let next = lock(&self.queue)
            .peek_next()
            .map(|entry| (entry.id, entry.track.clone()));
        match next {
            Some((id, _)) if preload.as_ref().is_some_and(|p| p.entry == id) => {}
            Some((id, track)) => *preload = Some(Preload::start(id, track, &deps.sources)),
            None => *preload = None,
        }
    }

    /// Removes this player from the map only if nothing was queued in the meantime.
    fn try_retire(self: &Arc<Self>, players: &PlayerMap) -> bool {
        let removed = players.remove_if(&self.guild_id, |_, player| {
            Arc::ptr_eq(player, self) && player.is_idle()
        });
        removed.is_some()
            || !players
                .get(&self.guild_id)
                .is_some_and(|p| Arc::ptr_eq(p.value(), self))
    }

    async fn shut_down(self: Arc<Self>, deps: &PlayerDeps) {
        deps.players
            .remove_if(&self.guild_id, |_, player| Arc::ptr_eq(player, &self));
        *lock(&self.queue) = Queue::new(NonZeroUsize::MIN);
        if let Some(playing) = lock(&self.playing).take() {
            let _ = playing.handle.stop();
        }
        if let Err(error) = deps.songbird.remove(self.guild_id).await {
            debug!(guild_id = %self.guild_id, %error, "voice already gone");
        }
        info!(guild_id = %self.guild_id, "left voice");
    }
}

/// The next track's stream, opened in the background while the current track plays.
// why: opening means running yt-dlp and waiting out YouTube's pre-roll ad delay, several
// seconds that would otherwise be silence between tracks; at most one exists per guild
struct Preload {
    entry: EntryId,
    started: Instant,
    task: JoinHandle<Result<Opened, SourceError>>,
}

impl Preload {
    fn start(entry: EntryId, track: TrackMeta, sources: &Arc<Sources>) -> Self {
        let sources = Arc::clone(sources);
        Self {
            entry,
            started: Instant::now(),
            task: tokio::spawn(async move { sources.open(&track).await }),
        }
    }

    /// The preloaded stream, or a freshly opened one if preloading failed or went stale.
    async fn into_opened(
        mut self,
        sources: &Sources,
        track: &TrackMeta,
    ) -> Result<Opened, SourceError> {
        if self.started.elapsed() < PRELOAD_MAX_AGE
            && let Ok(Ok(opened)) = (&mut self.task).await
        {
            return Ok(opened);
        }
        sources.open(track).await
    }
}

// why: the task is owned, not detached; dropping a preload cancels it and kills its yt-dlp
impl Drop for Preload {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct TrackEndNotifier {
    events: mpsc::Sender<PlayerEvent>,
    entry: EntryId,
    guild_id: Id<GuildMarker>,
    url: Arc<str>,
    kind: TrackEvent,
}

#[async_trait::async_trait]
impl EventHandler for TrackEndNotifier {
    async fn act(&self, ctx: &EventContext<'_>) -> Option<Event> {
        let EventContext::Track(tracks) = ctx else {
            return None;
        };
        // why: songbird fires both End and Error for a failed track, in either order; both see
        // the errored state, so either one alone classifies the ending correctly
        let mut how = Finish::Played;
        for (state, _) in *tracks {
            if let PlayMode::Errored(error) = &state.playing {
                how = Finish::Failed;
                if self.kind == TrackEvent::Error {
                    warn!(guild_id = %self.guild_id, url = %self.url, %error, "track failed to play");
                }
            }
        }
        let _ = self
            .events
            .send(PlayerEvent::Ended {
                entry: self.entry,
                how,
            })
            .await;
        None
    }
}
