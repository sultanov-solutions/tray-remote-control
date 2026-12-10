# Build container for Tray Remote Control: Rust plus everything needed to build for Linux and for Windows.
# Sources are sent into the /work volume over ssh (see ../build.sh), results are fetched back.
FROM rust:1-bookworm

RUN apt-get update && apt-get install -y --no-install-recommends \
        gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64 \
        libgtk-3-dev libxdo-dev libayatana-appindicator3-dev libwebkit2gtk-4.1-dev pkg-config \
    && rm -rf /var/lib/apt/lists/* \
    && rustup target add x86_64-pc-windows-gnu \
    && rustup component add clippy rustfmt

# Windows builds are linked with mingw
ENV CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
    CARGO_TARGET_DIR=/work/target
WORKDIR /work
CMD ["sleep", "infinity"]
