use twilight_interactions::command::{CommandModel, CreateCommand};

use super::{Command, CommandCtx, voice};
use crate::{
    error::{BotError, UserError},
    player::Volume,
    ui::{self, Reply},
};

#[derive(Debug, CommandModel, CreateCommand)]
#[command(
    name = "volume",
    desc = "Change the volume (anything but 100% costs extra CPU)",
    contexts = "guild"
)]
pub(super) struct SetVolume {
    #[command(
        desc = "Percent of the original, 0-200",
        min_value = 0,
        max_value = 200
    )]
    percent: i64,
}

impl Command for SetVolume {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
        let volume = Volume::from_percent(self.percent).ok_or(UserError::InvalidVolume)?;
        voice::require_same_voice(ctx)?.set_volume(volume);
        Ok(ui::volume_set(volume.percent()))
    }
}
