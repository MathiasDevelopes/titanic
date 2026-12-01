//! Startup wiring, the per-shard event loop, and graceful shutdown.

use std::sync::Arc;

use songbird::{Songbird, shards::TwilightMap};
use tokio::task::JoinSet;
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tracing::{info, warn};
use twilight_cache_inmemory::{DefaultInMemoryCache, ResourceType};
use twilight_gateway::{CloseFrame, Event, EventTypeFlags, Intents, Shard, StreamExt as _};
use twilight_http::Client;

use crate::{
    commands::{self, App},
    config::Config,
    player::PlayerManager,
    sources::Sources,
};

const INTENTS: Intents = Intents::GUILDS.union(Intents::GUILD_VOICE_STATES);

// why: skip deserialising every event nothing here reads (close frames always come through)
const WANTED_EVENTS: EventTypeFlags = EventTypeFlags::GUILD_CREATE
    .union(EventTypeFlags::GUILD_DELETE)
    .union(EventTypeFlags::INTERACTION_CREATE)
    .union(EventTypeFlags::VOICE_STATE_UPDATE)
    .union(EventTypeFlags::VOICE_SERVER_UPDATE);

#[derive(Debug, thiserror::Error)]
pub(crate) enum StartupError {
    #[error("discord http: {0}")]
    Http(#[from] twilight_http::Error),
    #[error("discord response: {0}")]
    Body(#[from] twilight_http::response::DeserializeBodyError),
    #[error("starting shards: {0}")]
    Shards(#[from] twilight_gateway::error::StartRecommendedError),
    #[error("sources: {0}")]
    Sources(#[from] crate::sources::SourceError),
}

/// Runs the bot until `shutdown` is cancelled, then leaves all voice channels and closes shards.
pub(crate) async fn run(config: Config, shutdown: CancellationToken) -> Result<(), StartupError> {
    let http = Arc::new(Client::new(config.discord_token.clone()));
    let gateway_config = twilight_gateway::Config::new(config.discord_token.clone(), INTENTS);
    let shards: Vec<Shard> =
        twilight_gateway::create_recommended(&http, gateway_config, |_, builder| builder.build())
            .await?
            .collect();

    let application_id = http.current_user_application().await?.model().await?.id;
    let bot_id = http.current_user().await?.model().await?.id;
    http.interaction(application_id)
        .set_global_commands(&commands::definitions())
        .await?;

    let senders = TwilightMap::new(
        shards
            .iter()
            .map(|shard| (shard.id().number(), shard.sender()))
            .collect(),
    );
    let songbird = Arc::new(Songbird::twilight(Arc::new(senders), bot_id));
    let sources = Arc::new(Sources::new(&config)?);
    let app = Arc::new(App {
        http,
        cache: DefaultInMemoryCache::builder()
            .resource_types(ResourceType::VOICE_STATE)
            .build(),
        players: PlayerManager::new(
            &config,
            Arc::clone(&songbird),
            Arc::clone(&sources),
            shutdown.child_token(),
        ),
        songbird,
        sources,
        application_id,
        bot_id,
    });
    info!(shards = shards.len(), "connecting");

    let interactions = TaskTracker::new();
    let close_shards = CancellationToken::new();
    let mut shard_tasks = JoinSet::new();
    for shard in shards {
        let ctx = ShardCtx {
            app: Arc::clone(&app),
            interactions: interactions.clone(),
            accepting: shutdown.clone(),
            close: close_shards.clone(),
        };
        shard_tasks.spawn(run_shard(shard, ctx));
    }

    shutdown.cancelled().await;
    info!("shutting down");
    interactions.close();
    interactions.wait().await;
    app.players.wait_for_shutdown().await;
    close_shards.cancel();
    while shard_tasks.join_next().await.is_some() {}
    Ok(())
}

struct ShardCtx {
    app: Arc<App>,
    interactions: TaskTracker,
    accepting: CancellationToken,
    close: CancellationToken,
}

async fn run_shard(mut shard: Shard, ctx: ShardCtx) {
    let mut closing = false;
    loop {
        let item = tokio::select! {
            () = ctx.close.cancelled(), if !closing => {
                shard.close(CloseFrame::NORMAL);
                closing = true;
                continue;
            }
            item = shard.next_event(WANTED_EVENTS) => item,
        };
        let event = match item {
            None | Some(Ok(Event::GatewayClose(_))) if closing => break,
            None => break,
            Some(Ok(event)) => event,
            Some(Err(error)) => {
                warn!(shard = shard.id().number(), %error, "gateway receive error");
                continue;
            }
        };
        handle_event(&ctx, event).await;
    }
}

async fn handle_event(ctx: &ShardCtx, event: Event) {
    ctx.app.cache.update(&event);
    ctx.app.songbird.process(&event).await;
    match event {
        Event::InteractionCreate(interaction) if !ctx.accepting.is_cancelled() => {
            ctx.interactions
                .spawn(commands::handle(Arc::clone(&ctx.app), interaction.0));
        }
        Event::VoiceStateUpdate(update) => {
            if let Some(guild_id) = update.guild_id {
                ctx.app
                    .players
                    .on_voice_state_update(&ctx.app.cache, guild_id, ctx.app.bot_id);
            }
        }
        _ => {}
    }
}
