#![forbid(unsafe_code)]

mod commands;
mod config;
mod error;
mod gateway;
mod player;
mod sources;
mod sync;
mod ui;

use anyhow::Context as _;
use tokio_util::sync::CancellationToken;
use tracing::info;
use tracing_subscriber::EnvFilter;

use crate::config::Config;

fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,songbird=warn")),
        )
        .init();

    let config = Config::from_env().context("invalid configuration")?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(config.worker_threads.get())
        .enable_all()
        .build()
        .context("building tokio runtime")?;

    runtime.block_on(async {
        let shutdown = CancellationToken::new();
        let mut bot = std::pin::pin!(gateway::run(config, shutdown.clone()));
        tokio::select! {
            result = &mut bot => return result.context("bot stopped"),
            () = shutdown_signal() => shutdown.cancel(),
        }
        bot.await.context("shutting down")
    })?;
    info!("bye");
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            },
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
