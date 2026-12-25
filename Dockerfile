FROM rust:1-bookworm AS builder
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY integrations ./integrations
COPY plugin ./plugin
RUN cargo build --release --locked --bin eling

FROM debian:bookworm-slim
RUN useradd --uid 10001 --home-dir /data --shell /usr/sbin/nologin eling \
    && install -d -o eling -g eling /data
COPY --from=builder /build/target/release/eling /usr/local/bin/eling
COPY LICENSE NOTICE /usr/share/doc/eling/
ENV HOME=/data \
    ELING_DB_PATH=/data/memory.db \
    ELING_SERVER_BIND=0.0.0.0:8787
USER eling
WORKDIR /data
VOLUME ["/data"]
EXPOSE 8787
HEALTHCHECK --interval=30s --timeout=10s --start-period=5s --retries=3 \
    CMD ELING_SERVER_URL=http://127.0.0.1:8787 eling status --json > /dev/null || exit 1
ENTRYPOINT ["eling"]
CMD ["serve"]
