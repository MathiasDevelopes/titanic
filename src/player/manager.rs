use std::{num::NonZeroUsize, sync::Arc, time::Duration};

use songbird::Songbird;
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use twilight_cache_inmemory::InMemoryCache;
use twilight_model::id::{
    Id,
    marker::{ChannelMarker, GuildMarker, UserMarker},
};

use super::{
    guild::{GuildPlayer, PlayerDeps, PlayerMap},
    queue::Added,
};
use crate::{
    config::Config,
    error::{BotError, UserError},
    sources::{Resolved, Sources},
};

/// Owns every guild's player and the voice connections behind them.
#[derive(Debug)]
pub(crate) struct PlayerManager {
    players: Arc<PlayerMap>,
    songbird: Arc<Songbird>,
    sources: Arc<Sources>,
    tasks: TaskTracker,
    shutdown: CancellationToken,
    idle_timeout: Duration,
    max_queue_len: NonZeroUsize,
}

impl PlayerManager {
    /// Players stop on their own once `shutdown` is cancelled; see [`Self::wait_for_shutdown`].
    pub(crate) fn new(
        config: &Config,
        songbird: Arc<Songbird>,
        sources: Arc<Sources>,
        shutdown: CancellationToken,
    ) -> Self {
        Self {
            players: Arc::default(),
            songbird,
            sources,
            tasks: TaskTracker::new(),
            shutdown,
            idle_timeout: config.idle_timeout,
            max_queue_len: config.max_queue_len,
        }
    }

    pub(crate) fn get(&self, guild_id: Id<GuildMarker>) -> Option<Arc<GuildPlayer>> {
        self.players
            .get(&guild_id)
            .map(|player| Arc::clone(player.value()))
    }

    /// Joins `channel_id` while `prepare` runs, so neither waits for the other. Leaves again
    /// if either fails, unless a player started in the meantime.
    pub(crate) async fn join_while<T, E>(
        &self,
        guild_id: Id<GuildMarker>,
        channel_id: Id<ChannelMarker>,
        prepare: impl Future<Output = Result<T, E>>,
    ) -> Result<T, BotError>
    where
        BotError: From<E>,
    {
        let (prepared, joined) = tokio::join!(prepare, self.songbird.join(guild_id, channel_id));
        if (prepared.is_err() || joined.is_err()) && !self.players.contains_key(&guild_id) {
            let _ = self.songbird.remove(guild_id).await;
        }
        let prepared = prepared?;
        joined?;
        Ok(prepared)
    }

    /// Queues tracks, starting a player for the guild if it has none.
    pub(crate) fn enqueue(
        &self,
        guild_id: Id<GuildMarker>,
        batch: Resolved,
    ) -> Result<Added, UserError> {
        // why: queueing while holding the map entry makes this atomic with an idle player retiring
        let player = self
            .players
            .entry(guild_id)
            .or_insert_with(|| self.spawn(guild_id));
        player.enqueue(batch)
    }

    fn spawn(&self, guild_id: Id<GuildMarker>) -> Arc<GuildPlayer> {
        let deps = PlayerDeps {
            players: Arc::clone(&self.players),
            songbird: Arc::clone(&self.songbird),
            sources: Arc::clone(&self.sources),
            idle_timeout: self.idle_timeout,
        };
        GuildPlayer::spawn(
            guild_id,
            self.max_queue_len,
            self.shutdown.child_token(),
            deps,
            &self.tasks,
        )
    }

    /// Stops the guild's player if the bot was disconnected or nobody else is left with it.
    pub(crate) fn on_voice_state_update(
        &self,
        cache: &InMemoryCache,
        guild_id: Id<GuildMarker>,
        bot_id: Id<UserMarker>,
    ) {
        let Some(player) = self.get(guild_id) else {
            return;
        };
        let bot_channel = cache
            .voice_state(bot_id, guild_id)
            .map(|state| state.channel_id());
        let has_company = bot_channel
            .and_then(|channel| cache.voice_channel_states(channel))
            .is_some_and(|mut states| states.any(|state| state.user_id() != bot_id));
        if !has_company {
            player.stop();
        }
    }

    /// Waits until every player has left voice. Call after cancelling the shutdown token.
    pub(crate) async fn wait_for_shutdown(&self) {
        self.tasks.close();
        self.tasks.wait().await;
    }
}
