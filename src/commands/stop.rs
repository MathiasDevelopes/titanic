use twilight_interactions::command::{CommandModel, CreateCommand};

use super::{Command, CommandCtx, voice};
use crate::{
    error::BotError,
    ui::{self, Reply},
};

#[derive(Debug, CommandModel, CreateCommand)]
#[command(
    name = "stop",
    desc = "Stop playback, clear the queue, and leave",
    contexts = "guild"
)]
pub(super) struct Stop;

impl Command for Stop {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
        voice::require_same_voice(ctx)?.stop();
        Ok(ui::stopped())
    }
}
