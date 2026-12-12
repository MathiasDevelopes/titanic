use twilight_interactions::command::{CommandModel, CreateCommand};

use super::{Command, CommandCtx, view, voice};
use crate::{
    error::BotError,
    player::QueuePos,
    sources::{Query, SourceError, Starts},
    ui::{self, Reply},
};

#[derive(Debug, CommandModel, CreateCommand)]
#[command(
    name = "play",
    desc = "Play a YouTube/Spotify link (track, album, playlist), an audio stream URL, or search YouTube",
    contexts = "guild"
)]
pub(super) struct Play {
    #[command(
        desc = "YouTube/Spotify link, audio stream URL, or search terms",
        max_length = 300
    )]
    query: String,
}

impl Command for Play {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
        let channel = voice::caller_channel(ctx)?;
        let player = ctx.app.players.get(ctx.guild_id);
        if player.is_some() {
            voice::require_same_voice(ctx)?;
        } else {
            voice::require_join_access(ctx, channel).await?;
        }

        let query = Query::parse(&self.query)?;
        let starts = match &player {
            Some(player) if !player.is_idle() => Starts::Later,
            _ => Starts::Now,
        };
        let resolving = ctx.app.sources.resolve(&query, starts);
        let batch = match player {
            Some(_) => resolving.await?,
            None => {
                ctx.app
                    .players
                    .join_while(ctx.guild_id, channel, resolving)
                    .await?
            }
        };
        // why: copied out before the batch moves into the queue, once per command
        let first = batch
            .tracks
            .first()
            .cloned()
            .ok_or(SourceError::NoResults)?;
        let collection = batch.collection.clone();
        let limited = batch.limited;

        let added = ctx.app.players.enqueue(ctx.guild_id, batch)?;

        Ok(ui::queued(&ui::QueuedView {
            first: view::track(&first),
            collection: collection.as_deref(),
            count: added.count,
            dropped: added.dropped,
            limited,
            starts_now: added.starts_now,
            first_position: added.first_position.map(QueuePos::get),
        }))
    }
}
