# Build image for Strata's Linux packages and the Windows cross-build.
# Used by scripts/package.sh; nothing in it is pushed anywhere.
FROM rust:1-bookworm

ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
      # Tauri on Linux (WebKitGTK 4.1) and bundlers
      libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev \
      libssl-dev libdbus-1-dev pkg-config build-essential file patchelf xdg-utils rpm \
      curl wget rsync ca-certificates xz-utils \
      # Windows cross-build: clang-cl/lld for MSVC targets, NSIS for the installer
      clang lld llvm nsis \
    && rm -rf /var/lib/apt/lists/*

# Node.js 22 (official binaries, checked against the published SHA256SUMS)
ARG NODE_VERSION=22.12.0
RUN set -eux; \
    arch="$(dpkg --print-architecture)"; case "$arch" in amd64) n=x64 ;; arm64) n=arm64 ;; *) exit 1 ;; esac; \
    cd /tmp; \
    curl -fsSLO "https://nodejs.org/dist/v${NODE_VERSION}/node-v${NODE_VERSION}-linux-${n}.tar.xz"; \
    curl -fsSLO "https://nodejs.org/dist/v${NODE_VERSION}/SHASUMS256.txt"; \
    grep " node-v${NODE_VERSION}-linux-${n}.tar.xz\$" SHASUMS256.txt | sha256sum -c -; \
    tar -xJf "node-v${NODE_VERSION}-linux-${n}.tar.xz" -C /usr/local --strip-components=1 --no-same-owner; \
    rm -f node-*.tar.xz SHASUMS256.txt; \
    node --version

RUN rustup target add x86_64-pc-windows-msvc \
 && cargo install --locked cargo-xwin \
 && rm -rf /usr/local/cargo/registry/cache

WORKDIR /work
