# Performance log

Append-only. One row per measurement, always using the same scenarios so numbers compare:

- **Idle**: bot connected to the gateway, in 1 guild, not in voice.
- **Playing**: same, playing one YouTube track (Opus passthrough, volume 100%) in 1 guild.

RSS is "Maximum resident set size" from `/usr/bin/time -v ./target/release/titanic`.

| Date | Commit | Scenario | Idle RSS | Playing RSS | Release binary | Notes |
|---|---|---|---|---|---|---|
| 2026-12-01 | 584dec8 | baseline (YouTube groundwork) | not measured: no Discord token in CI env | not measured | 15.2 MB (stripped, fat LTO) | first entry; measure RSS on first real deploy. cargo-bloat not installed |
| 2026-12-01 | feat: Spotify resolver | binary size after adding Spotify links | not measured: no Discord token | not measured | 15.25 MB (+56 KB) | queued TrackMeta stays 40 B (1-byte origin fits in padding); each Spotify track costs one extra flat `ytsearch5` yt-dlp run when it starts playing |
| 2026-12-01 | feat: preload next track | queue groups, 7 new commands, next-track preload | not measured: no Discord token | not measured | 15.41 MB (+0.16 MB) | gap between tracks: ~2 s yt-dlp extraction + YouTube ad delay (~3-5 s) before, ~0 s after once the current track outlasts the preload. Per guild: one preloaded lazy Input (URL + headers, not connected) and +16 B per queued track. A preload discarded by skip/shuffle/remove is one wasted yt-dlp run |
| 2026-12-02 | feat: source caches | stream + Spotify match caches | not measured: no Discord token | not measured | 15.43 MB (+0.02 MB) | opening a track again: 1.6-1.8 s (yt-dlp, plus the ad delay when YouTube sets one) before, ~20 us from cache after. Caps: 64 streams (~2.5 KB each) and 1024 matches (~150 B each), about 300 KB when full, shared by all guilds |
| 2026-12-07 | feat: raw stream URLs | MP3 + AAC decoders for internet radio | not measured: no Discord token | not measured | 16.26 MB (+0.83 MB vs 15.43 MB at 9b542f4) | symphonia `mp3` + `aac` features. YouTube path unchanged (still Opus passthrough). A radio stream is MP3/AAC, so while one plays songbird decodes and re-encodes to Opus: more CPU per guild than a YouTube track, never yt-dlp. Queued radio entry is one TrackMeta, no request until it plays |
| 2026-12-11 | feat: stream URL guards | private-address guard + audio probe for stream URLs | not measured: no Discord token | not measured | 16.28 MB (+0.02 MB) | `/play <stream url>` now makes one GET and drops it after the headers (Content-Type check, `icy-name` title), bounded by `HTTP_TIMEOUT`. DNS filtering adds no per-request cost beyond the lookup reqwest already did. No new per-guild state |
| 2026-12-11 | feat: ICY song titles | live StreamTitle + icy-description in /nowplaying | not measured: no Discord token | not measured | 16.31 MB (+0.03 MB) | per playing radio stream: one reused metadata buffer (at most 4080 B) and two strings ≤ 100 chars behind an `Arc<Mutex>`; nothing per queued track. Stripping copies audio within the read buffer songbird already fills (no extra allocation), and only every `icy-metaint` bytes (16 KB on NRK, ~0.7 s) does any parsing |
| 2026-12-12 | perf: faster first track | /play joins voice while resolving; a search that plays now extracts its stream in the same yt-dlp run | not measured: no Discord token | not measured | 16.31 MB (±0) | search to stream opened, 3 runs from a cloud host: 2.58/2.85/2.69 s before, 2.19/1.90/2.18 s after (about 0.6 s less, one yt-dlp process fewer). Voice join now overlaps resolving instead of following it (not measured). No new per-guild state; a queued search stays a lazy flat search |
