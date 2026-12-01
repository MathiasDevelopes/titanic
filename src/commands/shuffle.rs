use twilight_interactions::command::{CommandModel, CreateCommand};

use super::{Command, CommandCtx, voice};
use crate::{
    error::BotError,
    ui::{self, Reply},
};

#[derive(Debug, CommandModel, CreateCommand)]
#[command(
    name = "shuffle",
    desc = "Shuffle the queued tracks",
    contexts = "guild"
)]
pub(super) struct Shuffle;

impl Command for Shuffle {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
        Ok(ui::shuffled(voice::require_same_voice(ctx)?.shuffle()))
    }
}
