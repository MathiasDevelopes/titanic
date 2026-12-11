use songbird::tracks::PlayMode;
use twilight_interactions::command::{CommandModel, CreateCommand};

use super::{Command, CommandCtx, view};
use crate::{
    error::{BotError, UserError},
    ui::{self, Reply},
};

#[derive(Debug, CommandModel, CreateCommand)]
#[command(
    name = "nowplaying",
    desc = "Show the current track and how far along it is",
    contexts = "guild"
)]
pub(super) struct NowPlaying;

impl Command for NowPlaying {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
        let player = ctx
            .app
            .players
            .get(ctx.guild_id)
            .ok_or(UserError::NothingPlaying)?;
        let handle = player.playing_handle().ok_or(UserError::NothingPlaying)?;
        let state = handle.get_info().await.ok();
        let position_secs = state.as_ref().map_or(0, |state| {
            u32::try_from(state.position.as_secs()).unwrap_or(u32::MAX)
        });
        let paused = state.is_some_and(|state| matches!(state.playing, PlayMode::Pause));
        let volume_percent = player.volume().percent();
        let station = player.station();

        player.view(|queue| {
            let current = queue.current().ok_or(UserError::NothingPlaying)?;
            let group = current.slot.and_then(|slot| {
                let group = queue.group(slot.group)?;
                Some((&*group.title, slot.number, group.size))
            });
            Ok(ui::now_playing(&ui::NowPlayingView {
                track: view::track(&current.track),
                station: station.as_ref().map(view::station),
                position_secs,
                paused,
                group,
                next: queue.peek_next().map(|entry| view::track(&entry.track)),
                repeat: view::repeat(queue.loop_mode()),
                volume_percent,
            }))
        })
    }
}
