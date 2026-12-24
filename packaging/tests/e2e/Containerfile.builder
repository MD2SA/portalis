FROM docker.io/library/rust:1-bookworm
RUN apt-get update \
    && apt-get install -y --no-install-recommends gcc libc6-dev pkg-config \
        libfontconfig-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
