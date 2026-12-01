# Performance log

Append-only. One row per measurement, always using the same scenarios so numbers compare:

- **Idle**: bot connected to the gateway, in 1 guild, not in voice.
- **Playing**: same, playing one YouTube track (Opus passthrough, volume 100%) in 1 guild.

RSS is "Maximum resident set size" from `/usr/bin/time -v ./target/release/titanic`.

| Date | Commit | Scenario | Idle RSS | Playing RSS | Release binary | Notes |
|---|---|---|---|---|---|---|
| 2026-12-01 | 584dec8 | baseline (YouTube groundwork) | not measured: no Discord token in CI env | not measured | 15.2 MB (stripped, fat LTO) | first entry; measure RSS on first real deploy. cargo-bloat not installed |
