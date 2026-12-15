FROM rust:1.100.1-trixie
RUN apt-get update && apt-get install -y --no-install-recommends \
    clang libclang-dev pkg-config libegl-dev libgles-dev \
    libgl1-mesa-dri libxcursor1 libwayland-dev libx11-dev libxkbcommon-dev \
    libpipewire-0.3-dev libspa-0.2-dev libx264-dev xvfb x11-utils \
    && install -d -m 1777 /tmp/.X11-unix \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /source
COPY . .
RUN cargo build --locked --release -p foss-rdp-server --example prepared_encoder_probe \
    && cargo build --locked --release -p foss-rdp-client --features native-gl --bin foss-rdp-client \
    && install -D target/release/examples/prepared_encoder_probe /opt/replay/encode \
    && install -D target/release/foss-rdp-client /opt/replay/view \
    && install -D tools/local-replay/headless.sh /opt/replay/headless \
    && cc -O2 tools/x264-helper/main.c -o /opt/replay/x264-helper $(pkg-config --cflags --libs x264) \
    && rm -rf target
WORKDIR /results
