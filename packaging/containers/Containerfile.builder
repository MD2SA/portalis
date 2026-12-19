# Release builder: Rocky Linux 9 (glibc 2.34) + rustup stable + cargo-deb +
# cargo-generate-rpm. Rocky 9 has the oldest glibc in the tested set, so the
# one binary built here is what the tarball, the .deb and the .rpm all ship
# (see docs/PACKAGING.md).
FROM docker.io/library/rockylinux:9
RUN dnf install -y --setopt=install_weak_deps=False \
        bash gcc gcc-c++ make pkgconf-pkg-config \
        fontconfig-devel wayland-devel libxkbcommon-devel libxcb-devel \
        libxkbcommon-x11 vulkan-loader binutils ca-certificates xz \
    && dnf clean all
# EL9 ships libxkbcommon-x11 as a runtime-only package with no unversioned
# linker symlink, and the xkbcommon crate links -lxkbcommon-x11 directly.
RUN ln -s libxkbcommon-x11.so.0 /usr/lib64/libxkbcommon-x11.so
ENV RUSTUP_HOME=/opt/rustup \
    PATH=/opt/cargo/bin:$PATH
RUN curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs -o /tmp/rustup-init.sh \
    && CARGO_HOME=/opt/cargo sh /tmp/rustup-init.sh -y --profile minimal \
        --default-toolchain stable --no-modify-path \
    && rm /tmp/rustup-init.sh \
    && CARGO_HOME=/opt/cargo cargo install --locked cargo-deb cargo-generate-rpm \
    && rm -rf /opt/cargo/registry /opt/cargo/git
WORKDIR /src
