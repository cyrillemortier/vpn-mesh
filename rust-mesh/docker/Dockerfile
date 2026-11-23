# syntax=docker/dockerfile:1
# Contexte de build : la racine de rust-mesh  (docker build -f docker/Dockerfile .)
FROM rust:1.100-bookworm AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release -p mesh-agent

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends iproute2 nftables ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY --from=builder /src/target/release/mesh /usr/local/bin/mesh
ENV MESH_STATE_DIR=/var/lib/rust-mesh \
    MESH_SOCKET=/run/rust-mesh/meshd.sock \
    RUST_LOG=info
VOLUME /var/lib/rust-mesh
EXPOSE 51820/udp
ENTRYPOINT ["mesh", "daemon"]
