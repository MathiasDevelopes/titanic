# CODERULES.md

Coding rules for this repository. Use **MUST** for rules that are always followed, **SHOULD**
for strong defaults (deviate only with a `// why:` comment), and **MAY** for options.

Priorities, in order: **correct → simple → memory-efficient → CPU-efficient → fast to write.**

---

## 1. General principles

1. Code MUST be easy to read first. Clever code needs a comment explaining why it is needed.
2. Every module has **one** responsibility. If you cannot describe a module in one sentence,
   split it.
3. Keep logic as a **functional core with an imperative shell.** Decisions such as queue
   manipulation, parsing, and formatting MUST live in pure, synchronous functions. Discord
   I/O, songbird calls, and process spawning stay in thin async wrappers around them.
4. Do not build abstractions for features that do not exist yet (YAGNI). Generalise when the
   second real use case shows up, not before.

---

## 2. No duplicated code (DRY)

**One concept, one implementation.** Before adding a function, type, constant, or message
string, MUST search for an existing one (`rg -n "<name or literal>" src/`).

| Concern | Lives in exactly one place |
|---|---|
| User-facing text, embeds, colors, emojis | `src/ui/` |
| Mapping errors → user messages | `impl Error { fn user_message(&self) }` in `src/error.rs` |
| "Is the caller in a voice channel / the same one as the bot?" | one guard fn in `commands/` (for example `require_same_voice(ctx)`) |
| Deferring, replying, and editing interaction responses | one `Responder` helper. Commands never build raw interaction responses. |
| Duration/time formatting | `ui::fmt_duration` |
| Config values / limits | `Config` struct. **No magic numbers** in logic. |
| Command registration | `commands/mod.rs` registry (a single list) |

Rules:
- If you are about to copy-paste more than ~3 lines, MUST extract a function instead.
- Repeated `match` arms that differ only in a value SHOULD be data-driven (a table or a
  method on the enum).
- Similar commands (for example `pause`/`resume`) SHOULD share a helper with a parameter
  instead of two copies.
- Shared behaviour across commands MUST go through a trait or helper, not through repeated
  boilerplate. Each command implements a common trait, roughly:
  ```rust
  pub trait Command: CommandModel + CreateCommand {
      async fn run(self, ctx: &CommandCtx) -> Result<Reply, BotError>;
  }
  ```
  Logging, error reporting, and responses are handled **once** by the dispatcher, not in
  each command.
- DRY does not mean merging unrelated code. Two pieces of code that look alike but change
  for different reasons may stay separate. Add a short comment saying so.
- Optional check: `npx jscpd src --min-tokens 50` should report no new clones.

---

## 3. Rust style

### 3.1 Formatting and lints
- `rustfmt` with defaults. MUST NOT hand-format against it.
- Clippy `pedantic` is on (see §8). Fix warnings. Do not suppress them.
- To allow a lint locally, MUST use `#[expect(clippy::lint_name, reason = "...")]`, never
  bare `#[allow]` (the `allow_attributes` lint is denied). `#[expect]` warns when the
  suppression is no longer needed.

### 3.2 Naming and types
- Follow the Rust API Guidelines: `snake_case` fns, `CamelCase` types, and `SCREAMING_CASE`
  consts. Conversions use `as_`/`to_`/`into_`, and constructors are `new`/`with_*`/`from_*`.
- **Make invalid states unrepresentable.** Use enums instead of booleans and strings:
  `LoopMode::{Off, Track, Queue}`, not `loop_track: bool, loop_queue: bool`.
- Use **newtypes** for domain values that could be confused with each other, for example
  `Volume(u8)` with validation in its constructor and `QueuePos(NonZeroUsize)`. Use
  twilight's `Id<GuildMarker>` etc. as provided. Do not pass raw `u64` IDs around.
- Parse, don't validate: convert untrusted input (command options, URLs) into typed values
  at the boundary, once.

### 3.3 Functions and ownership
- Parameters: take `&str` over `&String`, `&[T]` over `&Vec<T>`, and `impl AsRef<..>` only
  when it removes real friction.
- MUST NOT `.clone()` to satisfy the borrow checker without first trying to restructure.
  Each remaining clone of a non-`Copy`, non-`Arc` value SHOULD be justified.
- Cloning an `Arc` MUST be written as `Arc::clone(&x)` (lint `clone_on_ref_ptr`) so cheap
  refcount bumps are visible.
- Functions SHOULD stay under ~50 lines and ~4 parameters. Above that, group parameters into
  a struct or split the function.
- Prefer iterators and combinators when they read clearly. Use a `for` loop when it reads
  better. Readability decides, not style dogma.
- Limit generic monomorphisation in hot or large code. Use `&dyn Trait` where the dynamic
  dispatch cost is irrelevant (command handling, for example). This keeps binary size and
  compile time down.

### 3.4 Error handling
- One crate error enum `BotError` (thiserror) in `error.rs`, with variants grouped by origin
  (`Discord`, `Voice`, `Source`, `UserInput`, …). Modules MAY have their own error enums that
  convert into it with `#[from]`.
- `anyhow` MUST only appear in `main.rs`.
- **No `unwrap()` in non-test code** (denied by lint). `expect("...")` is allowed only for
  true invariants, and its message must state the invariant
  (`expect("songbird registered at startup")`).
- No panics as control flow. A panic in one guild's task must never be able to take down
  the bot.
- Errors are logged **once**, at the dispatcher. Do not log and re-return the same error.
- User-facing error text comes from `BotError::user_message()`. Internal details (paths,
  tokens, stack info) MUST NOT reach Discord.

### 3.5 Documentation and comments
- **Keep comments to a minimum.** Code MUST explain itself through clear names, small
  functions, and types. If you need a comment to say *what* code does, rename or restructure
  it instead.
- `///` doc comments only where a `pub` item's name and signature don't already say it all,
  or where its behaviour is surprising. Do not restate the name in prose.
- The comments that remain explain **why**. Use `// why:` for design decisions, especially
  memory/CPU trade-offs.
- No commented-out code. Delete it, since git remembers.
- `TODO` is allowed only with context: `// TODO(perf): ...`. `todo!()` and
  `unimplemented!()` are denied.

### 3.6 Modules and visibility
- Default to private. Use `pub(crate)` for cross-module use, and `pub` only where needed.
- `mod.rs` files re-export only what callers need. No glob re-exports (`pub use x::*`).
- No circular dependencies between modules. The direction is
  `gateway → commands → player/sources → ui/error/config`.

---

## 4. Async and concurrency

- MUST NOT hold a `std::sync::Mutex`/`RwLock` guard across `.await` (the
  `await_holding_lock` lint is denied). Keep critical sections short and synchronous.
- Use a sync `Mutex` (std or `parking_lot`) for short, non-async critical sections. Use
  `tokio::sync::Mutex` **only** when the lock really must be held across an await, and
  explain why.
- Per-guild state: a map of `GuildId → Arc<GuildPlayer>` (for example `DashMap` or
  `RwLock<HashMap>`), with fine-grained interior state. No single global lock over all guilds.
- **No detached `tokio::spawn` fire-and-forget** for long-lived work. Track tasks with a
  `JoinSet` or keep the handle, and support cancellation through
  `tokio_util::sync::CancellationToken`.
- Graceful shutdown on SIGINT/SIGTERM: stop accepting commands, leave voice channels, close
  shards, and exit.
- Never block the runtime. Blocking or CPU-heavy work goes to `spawn_blocking`. Process
  spawning uses `tokio::process`.
- Bound everything that can grow: channels (`mpsc::channel(n)`, never `unbounded_channel`),
  queues, caches, and concurrent subprocesses.

---

## 5. Memory and efficiency rules

These rules exist because low RAM and CPU use is the point of this project.

### 5.1 General
- **Measure, don't guess.** Optimise only with numbers from `docs/PERF.md`, heaptrack,
  `cargo bloat`, or `tokio-console`. Record before/after figures.
- Pre-size collections when the size is known (`Vec::with_capacity`). Do not over-reserve
  for long-lived collections.
- Use `Box<str>`/`Arc<str>` for immutable strings stored long-term (track titles, URLs)
  instead of `String`. This saves the capacity word and avoids over-allocation.
- Use `Arc<T>` for data shared between owners, never deep clones. Use `Cow<'_, str>` when a
  function sometimes needs to allocate and sometimes does not.
- Avoid `format!` in hot paths and in anything that runs per audio frame. Use `write!` into
  an existing buffer if needed.
- Keep long-lived structs small: order fields so they don't add padding, use `Option<NonZero*>`,
  and box large rarely-used variants (`clippy::large_enum_variant`).
- Never read a whole audio file or response body into memory. Always **stream**.

### 5.2 Discord / gateway
- Intents: `GUILDS | GUILD_VOICE_STATES` only.
- Twilight cache: enable **only** the resource types actually read (expected: voice states
  and minimal guild/channel data). Never cache messages, members, presences, or emojis.
- Shard count: use what Discord recommends. Do not over-shard.
- Event handling: ignore irrelevant events as early as possible. Forward the voice-related
  events to songbird (`songbird.process(&event)`).

### 5.3 Voice / playback
- songbird features: `default-features = false`, enable only what is needed. **No
  `receive`**, because it costs memory and CPU and we don't use it.
- **Opus passthrough:** keep volume at 1.0 by default so songbird can forward Opus without
  decode and re-encode. `/volume` MUST document that non-100 volume costs CPU.
- Only the **current** track (plus at most one pre-loaded next track) is handed to songbird.
  Queued items are lightweight metadata, not live `Input`s or `TrackHandle`s.
- Leave the voice channel and **drop all guild state** (the queue included) after the idle
  timeout or when the bot is alone. The guild map MUST NOT grow without bound.

### 5.4 Sources (yt-dlp)
- All yt-dlp invocations go through **one** module (`sources/`) guarded by a
  `tokio::sync::Semaphore` whose size comes from config (default 2).
- Playlists are resolved with `--flat-playlist` (or the equivalent), storing only URL, title,
  and duration. Full extraction happens lazily, right before a track plays.
- Cap queue length and playlist import size through `Config` (for example 500 and 200).
- A **bounded** LRU cache of resolved metadata MAY be used. It must have a hard entry limit.
- Subprocess arguments are passed as an array. **Never build a shell string** from user
  input. Treat queries as untrusted, and reject or escape leading `-` so a query cannot be
  read as a yt-dlp flag.
- Every subprocess has a timeout and is killed on drop or cancel.

### 5.5 Runtime and allocator
- Tokio `worker_threads` comes from config (default 2). Do not default to one per CPU core.
- An alternative global allocator (`mimalloc` or `tikv-jemallocator`) MAY be added only behind
  a Cargo feature, and only with RSS measurements in `docs/PERF.md` showing it helps.

---

## 6. Dependencies

- Each new dependency needs a one-line justification in the commit or PR. Prefer std or a
  crate that is already in the tree.
- `default-features = false` on every dependency, then enable only the features that are
  needed.
- TLS: `rustls` only. No `native-tls`/OpenSSL.
- No duplicate major versions of the same crate (`cargo deny check bans`). Resolve conflicts
  instead of tolerating them.
- No git or path dependencies in `main` without a tracking note.

---

## 7. Testing

- Pure logic (queue ops, loop modes, shuffle, pagination, duration parsing, input
  validation) MUST have unit tests in the same file (`#[cfg(test)] mod tests`).
- Test names describe the behaviour, for example
  `skip_on_last_track_with_loop_queue_wraps_to_start`.
- Shuffle and other randomness take an injectable RNG (`&mut impl Rng`) so tests are
  deterministic.
- Tests needing a real Discord token or network are `#[ignore]` and documented.
- Fixing a non-trivial bug in testable code MUST include a regression test.
- Do **not** add a test when fixing an obvious mistake that should never have existed (a
  typo, a wrong constant, a missed call). Such tests only add bloat.
- `unwrap`/`expect` are allowed in tests (configured in `clippy.toml`).

---

## 8. Config files (keep these in sync with the rules above)

### `Cargo.toml` (excerpt)
```toml
[package]
edition = "2024"

[lints.rust]
unsafe_code = "forbid"
missing_debug_implementations = "warn"
unused_qualifications = "warn"
unreachable_pub = "warn"

[lints.clippy]
pedantic = { level = "warn", priority = -1 }
# relax a few pedantic lints that are noise for a binary crate
module_name_repetitions = "allow"
missing_errors_doc = "allow"
missing_panics_doc = "allow"
# stricter restriction lints
unwrap_used = "deny"
expect_used = "warn"
panic = "warn"
todo = "deny"
unimplemented = "deny"
dbg_macro = "deny"
print_stdout = "deny"
print_stderr = "deny"
allow_attributes = "deny"
allow_attributes_without_reason = "deny"
clone_on_ref_ptr = "warn"
str_to_string = "warn"
rc_buffer = "warn"
await_holding_lock = "deny"
large_futures = "warn"
redundant_clone = "warn"

[profile.release]
opt-level = 3
lto = "fat"
codegen-units = 1
strip = "symbols"
# why: unwind (not abort) so a panic in one guild's task doesn't kill every guild
panic = "unwind"

[profile.dev.package."*"]
opt-level = 2   # why: audio decoding deps are unusably slow at opt-level 0
```

### `clippy.toml`
```toml
allow-unwrap-in-tests = true
allow-expect-in-tests = true
allow-print-in-tests = true
too-many-arguments-threshold = 5
```

### `src/main.rs` header
```rust
#![forbid(unsafe_code)]
```

---

## 9. Logging

- Use `tracing` macros, never `println!`.
- Levels: `error` = needs a human, `warn` = degraded but recovering, `info` = lifecycle
  (startup, join/leave voice), `debug` = per-command, `trace` = per-event. **Nothing per
  audio frame**, at any level.
- Use structured fields (`info!(guild_id = %id, "joined voice")`) instead of interpolating
  into the message.
- Use `#[instrument(skip_all, fields(guild_id))]` on command handlers. Never record
  tokens or full config.

---

## 10. Commits

- Use conventional commits: `feat:`, `fix:`, `perf:`, `refactor:`, `test:`, `docs:`, `chore:`.
- `perf:` commits MUST include before/after numbers in the body.
- Do not mix refactors with behaviour changes in one commit.
