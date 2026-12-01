# syntax=docker/dockerfile:1

FROM rust:1.97.0-slim-trixie AS build
RUN apt-get update \
    && apt-get install -y --no-install-recommends cmake make \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
# why: rust-toolchain.toml is left out; the image tag pins the same toolchain without
# rustup downloading clippy/rustfmt into a release build
COPY Cargo.toml Cargo.lock ./
# why: dependencies get their own layer, reused (also from the CI cache) until Cargo.toml or
# Cargo.lock change; only the bot itself and the final LTO link are rebuilt per commit
RUN mkdir src && echo "fn main() {}" > src/main.rs \
    && cargo build --release --locked \
    && rm -rf src
COPY src ./src
# why: the placeholder build must not look newer than the real main.rs
RUN touch src/main.rs && cargo build --release --locked && cp target/release/titanic /titanic

FROM denoland/deno:bin-2.9.8 AS deno

FROM python:3.13-slim-trixie
ARG YTDLP_VERSION=2026.11.23
# why: the `default` extra bundles yt-dlp-ejs, which uses deno to solve YouTube's JS challenges
RUN pip install --no-cache-dir --root-user-action=ignore "yt-dlp[default]==${YTDLP_VERSION}"
COPY --from=deno /deno /usr/local/bin/deno
COPY --from=build /titanic /usr/local/bin/titanic
RUN useradd --create-home --uid 10001 titanic
USER titanic
ENV RUST_LOG=info
ENTRYPOINT ["/usr/local/bin/titanic"]
