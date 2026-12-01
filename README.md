# titanic

A Discord music bot in Rust that keeps RAM and CPU use per guild as low as possible.
Read [`AGENTS.md`](./AGENTS.md) and [`CODERULES.md`](./CODERULES.md) before contributing.

## Running with Docker

The image bundles yt-dlp and deno, so nothing else is needed on the host.

```sh
docker build -t titanic .
docker run -d --name titanic --restart unless-stopped --env-file .env titanic
```

## Running without Docker

Requirements on the host:

- [`yt-dlp`](https://github.com/yt-dlp/yt-dlp) on `PATH` (or set `YTDLP_PATH`)
- [`deno`](https://deno.com), which yt-dlp needs to extract YouTube formats reliably

```sh
cp .env.example .env   # then fill in DISCORD_TOKEN
cargo run --release
```

The bot only needs the `GUILDS` and `GUILD_VOICE_STATES` intents (no privileged intents).

## Commands

`/play <link or search>`, `/skip`, `/pause`, `/resume`, `/stop`

`/play` accepts YouTube links, search terms, and Spotify track, album, and playlist links.
Spotify audio is never streamed: each track's metadata is read from Spotify's public embed page
(no API key) and matched on YouTube by title and duration right before it plays. Spotify only
exposes the first 100 tracks of a playlist this way.
