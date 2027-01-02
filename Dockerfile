# syntax=docker/dockerfile:1

FROM rust:bookworm AS builder
WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY src ./src
COPY tests ./tests

RUN cargo build --release --bin fin-ai-news-pulse

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=builder /app/target/release/fin-ai-news-pulse /usr/local/bin/fin-ai-news-pulse
COPY --from=builder /app/config ./config
COPY --from=builder /app/static ./static
COPY --from=builder /app/editions ./editions

ENV FIN_AI_ROOT_DIR=/app \
    DATA_DIR=/data \
    CACHE_DIR=/data/cache \
    DB_PATH=/data/news_pulse.db \
    AUTO_INGEST=0 \
    MARKET_DATA_ENABLED=0 \
    LLM_PROVIDER=none

VOLUME ["/data"]
EXPOSE 8000

CMD ["fin-ai-news-pulse", "serve", "--host", "0.0.0.0", "--port", "8000"]
