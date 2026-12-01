# Performance log

Append-only. One row per measurement, always using the same scenarios so numbers compare:

- **Idle**: bot connected to the gateway, in 1 guild, not in voice.
- **Playing**: same, playing one YouTube track (Opus passthrough, volume 100%) in 1 guild.

RSS is "Maximum resident set size" from `/usr/bin/time -v ./target/release/titanic`.

| Date | Commit | Scenario | Idle RSS | Playing RSS | Release binary | Notes |
|---|---|---|---|---|---|---|
| 2026-12-01 | 584dec8 | baseline (YouTube groundwork) | not measured: no Discord token in CI env | not measured | 15.2 MB (stripped, fat LTO) | first entry; measure RSS on first real deploy. cargo-bloat not installed |
| 2026-12-01 | feat: Spotify resolver | binary size after adding Spotify links | not measured: no Discord token | not measured | 15.25 MB (+56 KB) | queued TrackMeta stays 40 B (1-byte origin fits in padding); each Spotify track costs one extra flat `ytsearch5` yt-dlp run when it starts playing |
