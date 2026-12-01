use twilight_interactions::command::{CommandModel, CreateCommand};

use super::{Command, CommandCtx, voice};
use crate::{
    error::{BotError, UserError},
    player::QueuePos,
    ui::{self, Reply},
};

#[derive(Debug, CommandModel, CreateCommand)]
#[command(
    name = "remove",
    desc = "Remove one track from the queue",
    contexts = "guild"
)]
pub(super) struct Remove {
    #[command(desc = "Its number in /queue", min_value = 1)]
    position: i64,
}

impl Command for Remove {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
        let player = voice::require_same_voice(ctx)?;
        let position = usize::try_from(self.position)
            .ok()
            .and_then(QueuePos::new)
            .ok_or(UserError::NoSuchPosition)?;
        let removed = player.remove(position)?;
        Ok(ui::removed(position.get(), &removed.track.title))
    }
}
