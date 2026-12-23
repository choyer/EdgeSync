# Development and CI container for EdgeSync (used by Takt for portable Linux builds & tests).
# Multi-arch (amd64 / arm64); matches Rust 1.100.0 from mise.toml and Linux deps from packaging/deb/Dockerfile.builder.
FROM ubuntu:24.04

ARG DEBIAN_FRONTEND=noninteractive
ARG RUST_VERSION=1.100.0

RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential \
      ca-certificates \
      curl \
      git \
      libdbus-1-dev \
      libgl1-mesa-dev \
      libwayland-dev \
      libxkbcommon-dev \
      pkg-config \
      python3 \
    && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH

RUN curl -fsSL --proto '=https' --tlsv1.2 https://sh.rustup.rs \
      | sh -s -- -y --profile minimal --default-toolchain "${RUST_VERSION}" \
        --component rustfmt --component clippy \
    && chmod -R a+rX "${RUSTUP_HOME}" "${CARGO_HOME}"

WORKDIR /src
