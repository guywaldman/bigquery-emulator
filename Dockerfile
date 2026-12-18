FROM rust:1-bookworm AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY crates crates
COPY vendor vendor
RUN --mount=type=cache,target=/src/target --mount=type=cache,target=/usr/local/cargo/registry \
    cargo build --release --locked && cp target/release/bigquery-emulator /tmp/

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends libstdc++6 && rm -rf /var/lib/apt/lists/*
COPY --from=builder /tmp/bigquery-emulator /usr/local/bin/
WORKDIR /tmp
USER 65534:65534
EXPOSE 9050 9060
STOPSIGNAL SIGINT
ENTRYPOINT ["bigquery-emulator", "--host", "0.0.0.0"]
