use std::sync::Arc;

use twilight_http::{error::ErrorType, response::StatusCode};
use twilight_model::{
    channel::ChannelType,
    guild::Permissions,
    id::{
        Id,
        marker::{ChannelMarker, RoleMarker, UserMarker},
    },
};
use twilight_util::permission_calculator::PermissionCalculator;

use super::CommandCtx;
use crate::{
    error::{BotError, UserError},
    player::GuildPlayer,
};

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

/// Checks up front that the bot can join and be heard in `channel_id`, so the caller gets a
/// specific reason instead of a silent bot.
// why: computed from three REST calls at join time rather than caching every guild's roles
// and channels, which would cost memory for the bot's whole lifetime
pub(super) async fn require_join_access(
    ctx: &CommandCtx<'_>,
    channel_id: Id<ChannelMarker>,
) -> Result<(), BotError> {
    let http = &ctx.app.http;
    let (channel, roles, member) = tokio::try_join!(
        async {
            match http.channel(channel_id).await {
                Ok(response) => Ok(response.model().await?),
                Err(error) if is_forbidden(&error) => Err(UserError::CannotSeeChannel.into()),
                Err(error) => Err(BotError::from(error)),
            }
        },
        async { Ok::<_, BotError>(http.roles(ctx.guild_id).await?.model().await?) },
        async {
            let member = http.guild_member(ctx.guild_id, ctx.app.bot_id).await?;
            Ok::<_, BotError>(member.model().await?)
        },
    )?;

    let everyone = roles
        .iter()
        .find(|role| role.id.cast() == ctx.guild_id)
        .map_or(Permissions::empty(), |role| role.permissions);
    let member_roles: Vec<(Id<RoleMarker>, Permissions)> = roles
        .iter()
        .filter(|role| member.roles.contains(&role.id))
        .map(|role| (role.id, role.permissions))
        .collect();
    let permissions =
        PermissionCalculator::new(ctx.guild_id, ctx.app.bot_id, everyone, &member_roles)
            .in_channel(
                channel.kind,
                channel.permission_overwrites.as_deref().unwrap_or_default(),
            );

    let occupants = ctx
        .app
        .cache
        .voice_channel_states(channel_id)
        .map_or(0, Iterator::count);
    let full = channel
        .user_limit
        .filter(|limit| *limit > 0)
        .is_some_and(|limit| occupants >= limit as usize);
    Ok(check_voice_access(channel.kind, permissions, full)?)
}

fn check_voice_access(
    kind: ChannelType,
    permissions: Permissions,
    full: bool,
) -> Result<(), UserError> {
    if kind == ChannelType::GuildStageVoice {
        return Err(UserError::StageChannel);
    }
    let required = [
        (Permissions::VIEW_CHANNEL, UserError::CannotSeeChannel),
        (Permissions::CONNECT, UserError::CannotConnect),
    ];
    for (permission, error) in required {
        if !permissions.contains(permission) {
            return Err(error);
        }
    }
    if full && !permissions.contains(Permissions::MOVE_MEMBERS) {
        return Err(UserError::ChannelFull);
    }
    if !permissions.contains(Permissions::SPEAK) {
        return Err(UserError::CannotSpeak);
    }
    Ok(())
}

fn is_forbidden(error: &twilight_http::Error) -> bool {
    matches!(
        error.kind(),
        ErrorType::Response { status, .. } if *status == StatusCode::FORBIDDEN
    )
}

fn channel_of(ctx: &CommandCtx<'_>, user_id: Id<UserMarker>) -> Option<Id<ChannelMarker>> {
    ctx.app
        .cache
        .voice_state(user_id, ctx.guild_id)
        .map(|state| state.channel_id())
}

#[cfg(test)]
mod tests {
    use super::*;

    const VOICE: ChannelType = ChannelType::GuildVoice;
    const ALL_NEEDED: Permissions = Permissions::VIEW_CHANNEL
        .union(Permissions::CONNECT)
        .union(Permissions::SPEAK);

    #[test]
    fn view_connect_and_speak_are_enough() {
        assert_eq!(check_voice_access(VOICE, ALL_NEEDED, false), Ok(()));
    }

    #[test]
    fn each_missing_permission_has_its_own_error() {
        let without = |p| ALL_NEEDED.difference(p);
        let check = |p| check_voice_access(VOICE, without(p), false);
        assert_eq!(
            check(Permissions::VIEW_CHANNEL),
            Err(UserError::CannotSeeChannel)
        );
        assert_eq!(check(Permissions::CONNECT), Err(UserError::CannotConnect));
        assert_eq!(check(Permissions::SPEAK), Err(UserError::CannotSpeak));
    }

    #[test]
    fn full_channel_blocks_unless_bot_can_move_members() {
        assert_eq!(
            check_voice_access(VOICE, ALL_NEEDED, true),
            Err(UserError::ChannelFull)
        );
        let movers = ALL_NEEDED | Permissions::MOVE_MEMBERS;
        assert_eq!(check_voice_access(VOICE, movers, true), Ok(()));
    }

    #[test]
    fn stage_channels_are_rejected() {
        let stage = check_voice_access(ChannelType::GuildStageVoice, Permissions::all(), false);
        assert_eq!(stage, Err(UserError::StageChannel));
    }
}
