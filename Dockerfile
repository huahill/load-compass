# Standalone multi-stage Dockerfile for building LoadCompass from source.
FROM rust:1.85-bookworm AS builder

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY xtask ./xtask
COPY src ./src
COPY templates ./templates

RUN cargo build --release --locked --bin lc

FROM debian:bookworm-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --create-home --home-dir /home/loadcompass loadcompass

COPY --from=builder /src/target/release/lc /usr/local/bin/lc
RUN ln -s /usr/local/bin/lc /usr/local/bin/loadcompass

USER 10001:10001
WORKDIR /work

LABEL org.opencontainers.image.title="LoadCompass" \
      org.opencontainers.image.description="Stateless Rust CLI for HTTP/1.1, HTTP/2, HTTP/3, and gRPC load testing, sharded HDR merge, and 6-layer L0-L3 diagnosis" \
      org.opencontainers.image.source="https://github.com/huahill/load-compass" \
      org.opencontainers.image.licenses="Apache-2.0"

ENTRYPOINT ["/usr/local/bin/lc"]
CMD ["--help"]
