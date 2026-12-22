# Local Ubuntu 24.04 LTS (glibc 2.39) builder for EdgeSync .deb packages.
# Produces binaries compatible with Ubuntu 24.04 LTS, Debian 13 (Trixie),
# Ubuntu 26.04.1 LTS, Arch Linux, and Omarchy.
FROM ubuntu:24.04

ARG DEBIAN_FRONTEND=noninteractive
ARG RUST_VERSION=1.100.0

RUN apt-get update && apt-get install -y --no-install-recommends \
      apt-utils \
      build-essential \
      ca-certificates \
      curl \
      dpkg-dev \
      git \
      libdbus-1-dev \
      libgl1-mesa-dev \
      libwayland-dev \
      libxkbcommon-dev \
      pkg-config \
    && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH

RUN curl -fsSL --proto '=https' --tlsv1.2 https://sh.rustup.rs \
      | sh -s -- -y --profile minimal --default-toolchain "${RUST_VERSION}" \
    && chmod -R a+rX "${RUSTUP_HOME}" "${CARGO_HOME}"

WORKDIR /src
