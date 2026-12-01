use std::sync::Arc;

use twilight_model::id::{Id, marker::ChannelMarker};

use super::CommandCtx;
use crate::{error::UserError, player::GuildPlayer};

pub(super) fn caller_channel(ctx: &CommandCtx<'_>) -> Result<Id<ChannelMarker>, UserError> {
    channel_of(ctx, ctx.user_id).ok_or(UserError::NotInVoice)
}

/// The guild's player, provided the caller is listening in the bot's channel.
pub(super) fn require_same_voice(ctx: &CommandCtx<'_>) -> Result<Arc<GuildPlayer>, UserError> {
    let player = ctx
        .app
        .players
        .get(ctx.guild_id)
        .ok_or(UserError::NothingPlaying)?;
    let caller = caller_channel(ctx)?;
    if channel_of(ctx, ctx.app.bot_id).is_some_and(|bot| bot != caller) {
        return Err(UserError::NotSameVoice);
    }
    Ok(player)
}

fn channel_of(
    ctx: &CommandCtx<'_>,
    user_id: Id<twilight_model::id::marker::UserMarker>,
) -> Option<Id<ChannelMarker>> {
    ctx.app
        .cache
        .voice_state(user_id, ctx.guild_id)
        .map(|state| state.channel_id())
}
