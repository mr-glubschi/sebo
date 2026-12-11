# syntax=docker/dockerfile:1

# --- Build the frontend ----------------------------------------------------
# Base images pinned by digest; Dependabot keeps them up to date.
FROM node:26-alpine@sha256:6bd9ab43c0ec0190ca7b2d193906cb8b7edf6e7f4afa43ddeccd6452710bffb5 AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

# --- Rust: build dependencies first (cache via cargo-chef) ----------------
FROM lukemathwalker/cargo-chef:latest-rust-alpine@sha256:315132933502dc191eeb673883ed3d8ea89828d03f614c60b4fd7c1044c24620 AS chef
RUN apk add --no-cache musl-dev
WORKDIR /app

FROM chef AS planner
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --release --locked --recipe-path recipe.json
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY migrations ./migrations
COPY --from=web /web/dist ./web/dist
RUN cargo build --release --locked

# --- Runtime image ---------------------------------------------------------
FROM alpine:3.25@sha256:69447917796609cfd4bc55d0e4989e311549510ca3c5ee4eb768e25dce5f78bc

RUN apk add --no-cache su-exec tzdata

COPY --from=builder /app/target/release/sebo /usr/local/bin/sebo
COPY --chmod=755 docker/entrypoint.sh /entrypoint.sh
COPY --chmod=755 docker/sebo-as-user /usr/local/bin/sebo-as-user
RUN for command in add-user delete-user list-users reset-2fa reset-password refresh-images; do \
      ln -s sebo-as-user "/usr/local/bin/$command"; \
    done

ENV PUID=99 \
    PGID=100 \
    TZ=Europe/Berlin \
    PORT=8080 \
    DATA_DIR=/data

VOLUME /data
EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --retries=3 \
  CMD wget -q -O /dev/null "http://127.0.0.1:${PORT}/healthz" || exit 1

LABEL org.opencontainers.image.title="SEBO" \
      org.opencontainers.image.description="Self-hosted Bookmarks" \
      org.opencontainers.image.source="https://github.com/mr-glubschi/sebo" \
      org.opencontainers.image.licenses="AGPL-3.0-only"

ENTRYPOINT ["/entrypoint.sh"]
CMD ["serve"]
