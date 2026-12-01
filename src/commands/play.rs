use twilight_interactions::command::{CommandModel, CreateCommand};

use super::{Command, CommandCtx, voice};
use crate::{
    error::BotError,
    player::Added,
    sources::Query,
    ui::{self, Reply},
};

#[derive(Debug, CommandModel, CreateCommand)]
#[command(
    name = "play",
    desc = "Play a YouTube or Spotify link, or search YouTube",
    contexts = "guild"
)]
pub(super) struct Play {
    #[command(desc = "YouTube/Spotify link or search terms", max_length = 300)]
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
        let tracks = ctx.app.sources.resolve(&query).await?;
        // why: cloned before the track moves into the queue, once per command
        let single = match tracks.as_slice() {
            [track] => Some((track.title.clone(), track.url.clone(), track.duration_secs)),
            _ => None,
        };

        if player.is_none() {
            ctx.app.players.join(ctx.guild_id, channel).await?;
        }
        let Added {
            first_position,
            count,
        } = ctx.app.players.enqueue(ctx.guild_id, tracks)?;

        Ok(match single {
            Some((title, url, duration)) => ui::queued(&title, &url, duration, first_position),
            None => ui::queued_many(count, first_position),
        })
    }
}
