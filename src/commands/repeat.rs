use twilight_interactions::command::{CommandModel, CommandOption, CreateCommand, CreateOption};

use super::{Command, CommandCtx, view, voice};
use crate::{
    error::BotError,
    player::LoopMode,
    ui::{self, Reply},
};

#[derive(Debug, Clone, Copy, CommandOption, CreateOption)]
pub(super) enum LoopChoice {
    #[option(name = "Off", value = "off")]
    Off,
    #[option(name = "This track", value = "track")]
    Track,
    #[option(name = "Whole queue", value = "queue")]
    Queue,
}

#[derive(Debug, CommandModel, CreateCommand)]
#[command(
    name = "loop",
    desc = "Loop the current track or the whole queue",
    contexts = "guild"
)]
pub(super) struct Loop {
    #[command(desc = "What to loop")]
    mode: LoopChoice,
}

impl Command for Loop {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
        let mode = match self.mode {
            LoopChoice::Off => LoopMode::Off,
            LoopChoice::Track => LoopMode::Track,
            LoopChoice::Queue => LoopMode::Queue,
        };
        voice::require_same_voice(ctx)?.set_loop_mode(mode);
        Ok(ui::repeat_set(view::repeat(mode)))
    }
}
