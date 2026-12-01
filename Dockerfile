FROM rust:1.94.1-slim-bookworm@sha256:cf9dd0ec73e75f827fe59123fff9dc65af1a1c8363c3c31ee8d7f8ad0b6a5fb2 AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY src src
COPY templates templates
COPY prompts prompts
COPY config config
RUN cargo build --release --locked --bin shadow-tower

FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 10002 --create-home app \
    && mkdir -p /app/data && chown app:app /app/data
WORKDIR /app
COPY --from=build /build/target/release/shadow-tower /usr/local/bin/shadow-tower
COPY web web
USER 10002:10002
ENV SHADOW_LISTEN=0.0.0.0:8080 SHADOW_ALLOW_REMOTE=1 SHADOW_DATA_DIR=/app/data
EXPOSE 8080
ENTRYPOINT ["shadow-tower"]
