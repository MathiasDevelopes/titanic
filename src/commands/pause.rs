use twilight_interactions::command::{CommandModel, CreateCommand};

use super::{Command, CommandCtx, voice};
use crate::{
    error::BotError,
    ui::{self, Reply},
};

#[derive(Debug, CommandModel, CreateCommand)]
#[command(name = "pause", desc = "Pause the current track", contexts = "guild")]
pub(super) struct Pause;

#[derive(Debug, CommandModel, CreateCommand)]
#[command(name = "resume", desc = "Resume the paused track", contexts = "guild")]
pub(super) struct Resume;

impl Command for Pause {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
        set_paused(ctx, true)
    }
}

impl Command for Resume {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
        set_paused(ctx, false)
    }
}

fn set_paused(ctx: &CommandCtx<'_>, paused: bool) -> Result<Reply, BotError> {
    voice::require_same_voice(ctx)?.set_paused(paused)?;
    Ok(ui::paused(paused))
}
