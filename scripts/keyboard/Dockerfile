FROM debian:forky-slim
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    budgie-desktop labwc dbus-daemon dbus-x11 procps python3 \
    pipewire wireplumber xdg-desktop-portal xdg-desktop-portal-wlr \
    libpipewire-0.3-0 libgtk-3-0t64 libgl1-mesa-dri libegl1 libgles2 \
    libwayland-dev libxkbcommon-dev wayland-protocols wayland-utils \
    xvfb x11-utils xdotool x11-xserver-utils wev wtype libxtst6 gcc pkg-config libx11-6 libxcursor1 libxrandr2 libxi6 zenity fonts-dejavu-core \
    && rm -rf /var/lib/apt/lists/*
RUN useradd --uid 1001 --create-home tester
COPY scripts/keyboard /opt/keyboard
COPY crates/core/protocols/virtual-keyboard-unstable-v1.xml /opt/keyboard/
RUN dpkg-query -W budgie-desktop labwc libxkbcommon0 \
    && dpkg --compare-versions "$(dpkg-query -W -f='${Version}' budgie-desktop)" ge 10.10 \
    && command -v startbudgielabwc
USER tester
WORKDIR /work
CMD ["dbus-run-session", "--", "python3", "scripts/keyboard/test.py"]
