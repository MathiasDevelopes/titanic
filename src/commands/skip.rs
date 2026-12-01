use twilight_interactions::command::{CommandModel, CommandOption, CreateCommand, CreateOption};

use super::{Command, CommandCtx, voice};
use crate::{
    error::BotError,
    ui::{self, Reply},
};

#[derive(Debug, Clone, Copy, CommandOption, CreateOption)]
pub(super) enum SkipWhat {
    #[option(name = "This track", value = "track")]
    Track,
    #[option(name = "Rest of this album/playlist", value = "group")]
    Group,
}

#[derive(Debug, CommandModel, CreateCommand)]
#[command(
    name = "skip",
    desc = "Skip the current track, or the rest of its album/playlist",
    contexts = "guild"
)]
pub(super) struct Skip {
    #[command(desc = "What to skip (default: this track)")]
    what: Option<SkipWhat>,
}

impl Command for Skip {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
        let player = voice::require_same_voice(ctx)?;
        let skipped = match self.what.unwrap_or(SkipWhat::Track) {
            SkipWhat::Track => player.skip()?,
            SkipWhat::Group => player.skip_group()?,
        };
        Ok(ui::skipped(&skipped.title, skipped.count))
    }
}
