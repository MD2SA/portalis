# Release builder: Debian stable + rustup stable + cargo-deb + cargo-generate-rpm.
# Build dependencies are the README "Debian / Ubuntu" row. Debian stable is the
# oldest glibc in the tested set, so the one binary built here is what the
# tarball, the .deb and the .rpm all ship (see docs/PACKAGING.md).
FROM docker.io/library/debian:stable-slim
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        bash build-essential pkg-config libfontconfig1-dev libwayland-dev \
        libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1 \
        binutils dpkg-dev curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup \
    PATH=/opt/cargo/bin:$PATH
RUN curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs -o /tmp/rustup-init.sh \
    && CARGO_HOME=/opt/cargo sh /tmp/rustup-init.sh -y --profile minimal \
        --default-toolchain stable --no-modify-path \
    && rm /tmp/rustup-init.sh \
    && CARGO_HOME=/opt/cargo cargo install --locked cargo-deb cargo-generate-rpm \
    && rm -rf /opt/cargo/registry /opt/cargo/git
WORKDIR /src
