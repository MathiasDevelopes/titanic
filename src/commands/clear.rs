use twilight_interactions::command::{CommandModel, CreateCommand};

use super::{Command, CommandCtx, voice};
use crate::{
    error::BotError,
    ui::{self, Reply},
};

#[derive(Debug, CommandModel, CreateCommand)]
#[command(
    name = "clear",
    desc = "Remove every queued track but keep the current one playing",
    contexts = "guild"
)]
pub(super) struct Clear;

impl Command for Clear {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
        Ok(ui::cleared(voice::require_same_voice(ctx)?.clear()))
    }
}
