FROM ubuntu:24.04 AS rust-ci
ARG RUST_VERSION=1.100.1
ENV DEBIAN_FRONTEND=noninteractive RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo
ENV PATH=/opt/cargo/bin:$PATH
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl git build-essential pkg-config clang-18 llvm-18 lld-18 libclang-dev \
    python3 python3-tk file unzip zip xz-utils iproute2 dbus-x11 \
    libegl1-mesa-dev libgles2-mesa-dev libgl1-mesa-dri libxcursor1 libx11-dev \
    libwayland-dev libwayland-bin libxkbcommon-dev libpipewire-0.3-dev libspa-0.2-dev libx264-dev \
    xvfb xauth x11-xserver-utils x11-utils xdotool xwayland sway labwc wayland-utils wev \
    xdg-desktop-portal xdg-desktop-portal-wlr xdg-desktop-portal-gtk \
    pipewire pipewire-pulse wireplumber pulseaudio pulseaudio-utils \
    && rm -rf /var/lib/apt/lists/* \
    && install -d -m 1777 /tmp/.X11-unix \
    && curl --proto '=https' --tlsv1.2 -fsS https://sh.rustup.rs -o /tmp/rustup.sh \
    && sh /tmp/rustup.sh -y --no-modify-path --profile minimal --default-toolchain "$RUST_VERSION" --component clippy,rustfmt \
    && rm /tmp/rustup.sh
WORKDIR /workspace

FROM rust-ci AS windows-cross
RUN apt-get update && apt-get install -y --no-install-recommends g++-mingw-w64-x86-64-posix \
    && rm -rf /var/lib/apt/lists/* \
    && rustup target add x86_64-pc-windows-gnu
ENV CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc-posix \
    CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc-posix \
    CXX_x86_64_pc_windows_gnu=x86_64-w64-mingw32-g++-posix

FROM rust-ci AS apple-cross
RUN rustup target add aarch64-apple-darwin x86_64-apple-darwin aarch64-apple-ios

FROM rust-ci AS flutter-ci
ARG FLUTTER_REF=stable
RUN apt-get update && apt-get install -y --no-install-recommends \
    cmake ninja-build libgtk-3-dev liblzma-dev \
    && rm -rf /var/lib/apt/lists/* \
    && git clone --depth 1 --branch "$FLUTTER_REF" https://github.com/flutter/flutter.git /opt/flutter \
    && git config --system --add safe.directory /opt/flutter \
    && /opt/flutter/bin/flutter config --no-analytics \
    && /opt/flutter/bin/flutter precache --linux \
    && chmod -R a+rwX /opt/flutter/bin/cache
ENV PATH=/opt/flutter/bin:$PATH

FROM flutter-ci AS android-ci
ARG ANDROID_NDK_VERSION=27.0.12077973
ARG ACCEPT_ANDROID_SDK=0
ENV ANDROID_HOME=/opt/android-sdk ANDROID_SDK_ROOT=/opt/android-sdk
ENV ANDROID_NDK_HOME=/opt/android-sdk/ndk/${ANDROID_NDK_VERSION}
ENV PATH=/opt/android-sdk/cmdline-tools/latest/bin:$PATH
RUN test "$ACCEPT_ANDROID_SDK" = 1 \
    && apt-get update && apt-get install -y --no-install-recommends openjdk-17-jdk-headless \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir -p "$ANDROID_HOME/cmdline-tools" \
    && curl -fsSL https://dl.google.com/android/repository/commandlinetools-linux-11076708_latest.zip -o /tmp/android-tools.zip \
    && unzip -q /tmp/android-tools.zip -d /tmp/android-tools \
    && mv /tmp/android-tools/cmdline-tools "$ANDROID_HOME/cmdline-tools/latest" \
    && rm -rf /tmp/android-tools* \
    && yes | sdkmanager --licenses >/dev/null \
    && sdkmanager "ndk;$ANDROID_NDK_VERSION" 'platform-tools' 'platforms;android-36' 'build-tools;36.0.0' \
    && chmod -R a+rwX "$ANDROID_HOME" \
    && rustup target add aarch64-linux-android x86_64-linux-android \
    && cargo install cargo-ndk --locked
