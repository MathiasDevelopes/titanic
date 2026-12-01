//! Slash command definitions, the shared [`Command`] trait, and the single dispatcher.

mod clear;
mod nowplaying;
mod pause;
mod play;
mod queue;
mod remove;
mod repeat;
mod respond;
mod shuffle;
mod skip;
mod stop;
mod view;
mod voice;
mod volume;

use std::sync::Arc;

use songbird::Songbird;
use tracing::{debug, instrument, warn};
use twilight_cache_inmemory::InMemoryCache;
use twilight_http::Client;
use twilight_interactions::command::{CommandInputData, CommandModel, CreateCommand};
use twilight_model::{
    application::{
        command::Command as CommandDefinition,
        interaction::{Interaction, InteractionData},
    },
    id::{
        Id,
        marker::{ApplicationMarker, GuildMarker, UserMarker},
    },
};

use crate::{
    error::{BotError, UserError},
    player::PlayerManager,
    sources::Sources,
    ui::{self, Reply},
};
use respond::Responder;

/// Long-lived services shared by every command.
#[derive(Debug)]
pub(crate) struct App {
    pub(crate) http: Arc<Client>,
    pub(crate) cache: InMemoryCache,
    pub(crate) songbird: Arc<Songbird>,
    pub(crate) players: PlayerManager,
    pub(crate) sources: Arc<Sources>,
    pub(crate) application_id: Id<ApplicationMarker>,
    pub(crate) bot_id: Id<UserMarker>,
}

/// Everything a command needs about the invocation it is handling.
#[derive(Debug)]
pub(crate) struct CommandCtx<'a> {
    pub(crate) app: &'a App,
    pub(crate) guild_id: Id<GuildMarker>,
    pub(crate) user_id: Id<UserMarker>,
}

/// A slash command. Deferring, logging, and replying are done by the dispatcher.
pub(crate) trait Command: CommandModel + CreateCommand {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError>;
}

macro_rules! registry {
    ($($command:ty),+ $(,)?) => {
        pub(crate) fn definitions() -> Vec<CommandDefinition> {
            vec![$(<$command>::create_command().into()),+]
        }

        async fn run_named(name: &str, input: CommandInputData<'_>, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
            $(
                if name == <$command>::NAME {
                    return <$command>::from_interaction(input)?.run(ctx).await;
                }
            )+
            Err(BotError::UnknownCommand(name.into()))
        }
    };
}

registry![
    play::Play,
    skip::Skip,
    pause::Pause,
    pause::Resume,
    stop::Stop,
    queue::ShowQueue,
    nowplaying::NowPlaying,
    remove::Remove,
    clear::Clear,
    shuffle::Shuffle,
    repeat::Loop,
    volume::SetVolume,
];

/// Defers, runs, and answers one interaction, logging any error exactly once.
#[instrument(skip_all, fields(guild_id, command))]
pub(crate) async fn handle(app: Arc<App>, interaction: Interaction) {
    let (guild_id, user_id) = (interaction.guild_id, interaction.author_id());
    let Some(InteractionData::ApplicationCommand(data)) = interaction.data else {
        return;
    };
    let mut data = *data;
    let name = std::mem::take(&mut data.name);
    let span = tracing::Span::current();
    span.record("command", name.as_str());
    if let Some(guild_id) = guild_id {
        span.record("guild_id", guild_id.get());
    }

    let responder = Responder::new(&app, interaction.id, &interaction.token);
    if let Err(error) = responder.defer().await {
        warn!(%error, "failed to defer interaction");
        return;
    }

    let result = match (guild_id, user_id) {
        (Some(guild_id), Some(user_id)) => {
            let ctx = CommandCtx {
                app: &app,
                guild_id,
                user_id,
            };
            run_named(&name, CommandInputData::from(data), &ctx).await
        }
        _ => Err(UserError::GuildOnly.into()),
    };
    let reply = result.unwrap_or_else(|error| {
        if error.is_user_caused() {
            debug!(%error, "command rejected");
        } else {
            warn!(%error, "command failed");
        }
        ui::error(error.user_message())
    });

    if let Err(error) = responder.edit(reply).await {
        warn!(%error, "failed to send reply");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_definition_passes_discord_validation() {
        for definition in definitions() {
            let result = twilight_validate::command::command(&definition);
            assert!(result.is_ok(), "/{}: {result:?}", definition.name);
        }
    }
}
