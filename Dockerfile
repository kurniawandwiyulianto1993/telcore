# syntax=docker/dockerfile:1.7

FROM rust:1.85-bookworm AS builder
WORKDIR /app

# Build dependencies required by ring/aws-lc-sys and TLS crates
RUN apt-get update -qq && apt-get install -y --no-install-recommends \
    cmake \
    pkg-config \
    libssl-dev \
    && rm -rf /var/lib/apt/lists/*

# Copy workspace manifests first for better layer caching
COPY Cargo.toml Cargo.lock ./
COPY crates/core/Cargo.toml crates/core/Cargo.toml
COPY crates/db/Cargo.toml crates/db/Cargo.toml
COPY crates/events/Cargo.toml crates/events/Cargo.toml
COPY bins/api-server/Cargo.toml bins/api-server/Cargo.toml
COPY bins/billing-worker/Cargo.toml bins/billing-worker/Cargo.toml
COPY bins/network-worker/Cargo.toml bins/network-worker/Cargo.toml

# Copy source trees and offline SQLx query metadata
COPY .sqlx ./.sqlx
COPY crates ./crates
COPY bins ./bins

ARG SQLX_OFFLINE=true
ENV SQLX_OFFLINE=${SQLX_OFFLINE}

RUN cargo build --release --locked \
    --bin api-server \
    --bin billing-worker \
    --bin network-worker

# Shared minimal non-root runtime base
FROM debian:bookworm-slim AS runtime-base
RUN apt-get update -qq && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 telcore \
    && useradd --system --uid 10001 --gid telcore --home-dir /nonexistent --shell /usr/sbin/nologin telcore

WORKDIR /app
USER telcore:telcore

FROM runtime-base AS billing-worker
COPY --from=builder --chown=telcore:telcore /app/target/release/billing-worker /usr/local/bin/billing-worker
ENTRYPOINT ["/usr/local/bin/billing-worker"]

FROM runtime-base AS network-worker
COPY --from=builder --chown=telcore:telcore /app/target/release/network-worker /usr/local/bin/network-worker
ENTRYPOINT ["/usr/local/bin/network-worker"]

FROM runtime-base AS api-server
COPY --from=builder --chown=telcore:telcore /app/target/release/api-server /usr/local/bin/api-server
EXPOSE 8080
HEALTHCHECK --interval=15s --timeout=5s --start-period=15s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8080/healthz || exit 1
ENTRYPOINT ["/usr/local/bin/api-server"]
