FROM rust:1-bookworm AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY crates crates
COPY vendor vendor
ARG FEATURES=full
ARG CARGO_BUILD_JOBS
RUN --mount=type=cache,target=/src/target --mount=type=cache,target=/usr/local/cargo/registry \
    case "$FEATURES" in slim|full) ;; *) echo "FEATURES must be slim or full" >&2; exit 1;; esac && \
    cargo build --profile dist --locked --no-default-features --features "$FEATURES" && \
    cp target/dist/bigquery-emulator /tmp/
RUN <<'EOF'
set -eu
arch="$(gcc -dumpmachine)"
mkdir -p /runtime/usr/lib/"$arch" /runtime/usr/bin /runtime/etc/ssl/certs /runtime/tmp
chmod 1777 /runtime/tmp
ldd /tmp/bigquery-emulator > /tmp/libraries
ldd /bin/cat >> /tmp/libraries
if grep -q 'not found' /tmp/libraries; then exit 1; fi
awk '/=> \// {print $3} /^[[:space:]]*\// {print $1}' /tmp/libraries | sort -u | xargs -r cp -L --parents -t /runtime/
for package in libc6 libstdc++6 libgcc-s1 coreutils; do
    mkdir -p /runtime/usr/share/doc/"$package"
    cp /usr/share/doc/"$package"/copyright /runtime/usr/share/doc/"$package"/
done
cp /bin/cat /runtime/usr/bin/
cp /etc/ssl/certs/ca-certificates.crt /runtime/etc/ssl/certs/
if [ "$FEATURES" = full ]; then
    for lib in data i18n uc; do
        cp -a /usr/lib/"$arch"/libicu"$lib".so.[0-9]* /runtime/usr/lib/"$arch"/
    done
    for doc in /usr/share/doc/libicu[0-9]*/copyright; do
        cp --parents "$doc" /runtime/
    done
fi
EOF

FROM scratch
COPY --from=builder /runtime/ /
COPY --from=builder /tmp/bigquery-emulator /usr/local/bin/
WORKDIR /tmp
USER 65534:65534
EXPOSE 9050 9060
STOPSIGNAL SIGINT
ENTRYPOINT ["/usr/local/bin/bigquery-emulator", "--host", "0.0.0.0"]
