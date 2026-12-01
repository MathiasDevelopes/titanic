# titanic

A Discord music bot in Rust that keeps RAM and CPU use per guild as low as possible.
Read [`AGENTS.md`](./AGENTS.md) and [`CODERULES.md`](./CODERULES.md) before contributing.

## Running with Docker

The image bundles yt-dlp and deno, so nothing else is needed on the host. Every push to `main`
publishes `ghcr.io/mathiasdevelopes/titanic:latest` (plus a `sha-…` tag, and `X.Y.Z` for `vX.Y.Z`
tags) through `.github/workflows/container.yml`.

```sh
echo "DISCORD_TOKEN=your-token" > .env
docker compose up -d
```

To build it yourself instead: `docker build -t titanic .`

## Running without Docker

Requirements on the host:

- [`yt-dlp`](https://github.com/yt-dlp/yt-dlp) on `PATH` (or set `YTDLP_PATH`)
- [`deno`](https://deno.com), which yt-dlp needs to extract YouTube formats reliably

```sh
cp .env.example .env   # then fill in DISCORD_TOKEN
cargo run --release
```

The bot only needs the `GUILDS` and `GUILD_VOICE_STATES` intents (no privileged intents).

## Permissions

Scopes `bot` and `applications.commands`, with **View Channel**, **Connect**, and **Speak**.
**Move Members** is optional and lets it join full channels.

If a permission is missing in someone's voice channel, `/play` says which one.

## Commands

`/play <link or search>`, `/skip`, `/pause`, `/resume`, `/stop`

`/play` accepts YouTube links, search terms, and Spotify track, album, and playlist links.
Spotify audio is never streamed: each track's metadata is read from Spotify's public embed page
(no API key) and matched on YouTube by title and duration right before it plays. Spotify only
exposes the first 100 tracks of a playlist this way.
