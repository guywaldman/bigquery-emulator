FROM rust:1-bookworm AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY crates crates
COPY vendor vendor
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends libstdc++6 && rm -rf /var/lib/apt/lists/*
COPY --from=builder /src/target/release/bigquery-emulator /usr/local/bin/
WORKDIR /tmp
USER 65534:65534
EXPOSE 9050 9060
STOPSIGNAL SIGINT
ENTRYPOINT ["bigquery-emulator", "--host", "0.0.0.0"]
