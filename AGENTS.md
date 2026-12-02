# AGENTS.md

Instructions for AI coding agents working in this repository. Read this file **and**
[`CODERULES.md`](./CODERULES.md) before you change anything. If they conflict,
`CODERULES.md` wins on code questions and this file wins on process questions.

---

## 1. What we are building

A **Discord music bot written in Rust** that plays audio in voice channels. It is controlled
with slash commands only.

The goal of the project is to use **as little RAM and CPU as possible** for each guild while
staying reliable. Every design decision is judged against that goal. A feature that adds
noticeable memory or CPU cost needs a justification in the PR description.

### Core features (v1)
- `/play <query or url>`: resolve and enqueue a track or playlist, then join the caller's voice channel
- `/skip`, `/stop`, `/pause`, `/resume`
- `/queue` (paginated), `/nowplaying`, `/remove <n>`, `/clear`, `/shuffle`, `/loop <off|track|queue>`
- `/volume <0-200>` (see the passthrough note in CODERULES §5.3)
- Auto-leave after a configurable idle timeout, or when the bot is alone in the channel

### Non-goals (do not add without asking)
- Prefix or message commands. The bot must **not** request the `MESSAGE_CONTENT` intent.
- Web dashboards, databases, or persistent queues
- Audio receive or recording
- Lyrics, filters/EQ, or "24/7 mode"

---

## 2. Tech stack (decided, do not swap)

| Concern | Choice | Notes |
|---|---|---|
| Language | Rust, **edition 2024**, latest stable toolchain | Pin it in `rust-toolchain.toml` |
| Discord gateway/HTTP | **twilight** (`twilight-gateway`, `twilight-http`, `twilight-model`, `twilight-cache-inmemory`) | Chosen over serenity because it is modular and has no implicit full cache. This keeps RSS low. |
| Slash command parsing | `twilight-interactions` | Derive-based command models |
| Voice | **songbird ≥ 0.6** with `twilight` + `driver` + `gateway` features, `default-features = false` | 0.6 adds **DAVE (E2EE)**. Discord has required DAVE for voice since 2026-03-01, so older songbird versions cannot connect. Do **not** enable `receive` or `builtin-queue`. |
| Decoding | symphonia (through songbird), Opus via `opus2` (through songbird) | No ffmpeg dependency |
| Source resolution | `yt-dlp` external binary (+ `deno` for YouTube's JS challenges) + direct HTTP | yt-dlp is a heavy Python process, so see CODERULES §5.4. Pure-Rust extractors (`rustypipe`, `rusty_ytdl`) were evaluated 2026-12 and are unmaintained/broken against current YouTube; the `yt-dlp` and `youtube_dl` crates only wrap the same binary. Re-evaluate before swapping. |
| Async runtime | `tokio`, with a bounded worker count from config | |
| HTTP client | one shared `reqwest::Client` with `rustls` | No OpenSSL |
| Errors | `thiserror` for module errors, and `anyhow` **only** in `main.rs` | |
| Logging | `tracing` + `tracing-subscriber` (`env-filter`) | |
| Config | environment variables (+ optional `.env` in dev) | `DISCORD_TOKEN` is required |

Before you add or bump **any** crate, check that its versions are compatible with the pinned
songbird and twilight versions on crates.io/docs.rs. songbird 0.6 targets twilight 0.17.
Mismatched twilight versions will not compile.

---

## 3. Repository layout

```
.
├── AGENTS.md            ← you are here
├── CODERULES.md         ← how code must be written
├── Cargo.toml           ← lints + release profile live here (see CODERULES §8)
├── clippy.toml
├── deny.toml
├── rust-toolchain.toml
├── docs/
│   └── PERF.md          ← memory/CPU measurements log (append, never rewrite)
└── src/
    ├── main.rs          ← startup, config, runtime, shutdown. Nothing else.
    ├── config.rs        ← typed config, parsed once at startup
    ├── error.rs         ← crate-wide error enum + user-facing message mapping
    ├── gateway/         ← shard loop, event dispatch, songbird event forwarding
    ├── commands/        ← one file per command + mod.rs registry
    ├── player/
    │   ├── queue.rs     ← PURE queue logic (no Discord, no async). Heavily unit-tested.
    │   ├── guild.rs     ← per-guild player state, glue between queue and songbird
    │   └── manager.rs   ← GuildId → player map, idle/auto-leave handling
    ├── sources/         ← query/URL → TrackMeta resolution (yt-dlp, HTTP)
    └── ui/              ← ALL embeds, reply text, and formatting live here
```

Placement rules:
- Discord formatting (embeds, strings shown to users) goes **only** in `ui/`.
- Business logic that does not need I/O goes into pure functions or types (for example,
  `player/queue.rs`) so it can be tested without Discord.
- New commands go in a new file under `commands/` and are registered in `commands/mod.rs`.
  No other file may need to change to add a simple command.

---

## 4. How to work

### Before writing code
1. Read `AGENTS.md` and `CODERULES.md`.
2. **Search for existing code before writing new code.** Run `rg` for the function, type, or
   string you are about to add. If something similar exists, reuse or extend it. Do not
   write a second version (CODERULES §2).
3. For anything larger than a small fix, write a short plan: files touched, new types, and the
   expected memory impact. Then implement.

### While writing code
- Keep changes small and focused. One logical change per commit.
- Do not reformat or refactor unrelated code in the same change.
- Never silence a lint by editing `Cargo.toml`/`clippy.toml`. Use a local
  `#[expect(lint, reason = "...")]` with a real reason, or fix the code.
- Never add `unsafe`. The crate is `#![forbid(unsafe_code)]`.
- Never log, print, or commit the bot token or any secret.
- `README.md` is a short overview: what the bot is, how to run it, and where these rules are.
  Do not add command lists, feature explanations, or setup details for every option. Discord
  shows command help, and design notes belong in commit messages and code. Change the README
  only when how to run the bot changes.

### Required checks (must all pass before you say "done")
```sh
cargo fmt --all --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
cargo deny check            # licenses, advisories, duplicate deps
cargo machete               # unused dependencies
```
If a tool is missing, say so explicitly in your summary. Do not skip the check silently.

### When a change can affect memory or CPU
These include new dependencies, new per-guild state, caching, queue changes, and source
resolution. For them:
```sh
cargo build --release
/usr/bin/time -v ./target/release/<bin>   # note "Maximum resident set size"
cargo bloat --release --crates            # binary size by crate (if installed)
```
Append the result to `docs/PERF.md` (date, commit, scenario, idle RSS, RSS while playing in
1 guild, notes). Use the same scenario each time so numbers can be compared.

### Definition of done
- [ ] All required checks pass
- [ ] New logic has unit tests (pure logic is required, Discord I/O glue is optional)
- [ ] No duplicated logic introduced (you searched first)
- [ ] Code is self-explanatory with minimal comments; non-obvious decisions have a `// why:` comment
- [ ] No new dependency without a one-line justification in the PR/commit message
- [ ] `docs/PERF.md` updated if memory/CPU-relevant
- [ ] Summary to the human lists what changed, what was not done, and any open questions

---

## 5. Things that will bite you

- **The interaction deadline is 3 seconds.** Any command that resolves a source must **defer**
  the interaction first, then edit the response later.
- **DAVE.** Voice connections without DAVE are rejected with close code 4017. Keep songbird
  ≥ 0.6, and do not disable DAVE as a workaround.
- **Volume ≠ 1.0 costs CPU.** songbird can pass Opus through without re-encoding only when
  one track plays at volume 1.0. Any other volume forces a decode and re-encode.
- **yt-dlp is expensive.** Each invocation is a Python process using tens of MB.
  Concurrency is bounded (CODERULES §5.4). Never resolve a whole playlist eagerly.
- **Never hold a lock across `.await`.** See CODERULES §4.
- **Intents.** Only `GUILDS | GUILD_VOICE_STATES`. Do not add more.

---

## 6. Communication with the human

- If a requirement is ambiguous **and** a wrong guess is expensive, ask. Otherwise choose the
  simplest option that follows these rules and state the assumption in your summary.
- If you could not do something, or a check fails and you could not fix it, say so plainly.
  Do not claim success.
