use twilight_interactions::command::{CommandModel, CreateCommand};

use super::{Command, CommandCtx, voice};
use crate::{
    error::BotError,
    ui::{self, Reply},
};

#[derive(Debug, CommandModel, CreateCommand)]
#[command(name = "skip", desc = "Skip the current track", contexts = "guild")]
pub(super) struct Skip;

impl Command for Skip {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
        voice::require_same_voice(ctx)?.skip()?;
        Ok(ui::skipped())
    }
}
