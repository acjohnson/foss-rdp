FROM debian:forky-slim
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    budgie-desktop labwc dbus-daemon dbus-x11 procps python3 python3-tk grim \
    pipewire wireplumber xdg-desktop-portal xdg-desktop-portal-wlr \
    libpipewire-0.3-0 libgtk-3-0t64 libgl1-mesa-dri libegl1 libgles2 \
    libwayland-dev libxkbcommon-dev wayland-protocols wayland-utils \
    xvfb xauth x11-utils xdotool x11-xserver-utils wev wlrctl python3-dbus libxtst6 gcc libc6-dev pkg-config libx11-6 libxcursor1 libxrandr2 libxi6 zenity fonts-dejavu-core \
    && rm -rf /var/lib/apt/lists/*
RUN useradd --uid 1001 --create-home tester
COPY scripts/keyboard /opt/keyboard
COPY crates/core/protocols/virtual-keyboard-unstable-v1.xml crates/core/protocols/wlr-virtual-pointer-unstable-v1.xml /opt/keyboard/
RUN cp /opt/keyboard/foss_test /usr/share/X11/xkb/symbols/foss_test && \
    for rules in evdev base; do \
      printf '\n! option = symbols\n  foss:extended = +foss_test(extended)\n' >> /usr/share/X11/xkb/rules/$rules; \
    done
RUN cd /opt/keyboard && \
    wayland-scanner client-header virtual-keyboard-unstable-v1.xml virtual-keyboard-client.h && \
    wayland-scanner private-code virtual-keyboard-unstable-v1.xml virtual-keyboard-code.c && \
    wayland-scanner client-header wlr-virtual-pointer-unstable-v1.xml virtual-pointer-client.h && \
    wayland-scanner private-code wlr-virtual-pointer-unstable-v1.xml virtual-pointer-code.c && \
    gcc -Wall -Wextra -Werror driver.c virtual-keyboard-code.c virtual-pointer-code.c -o driver $(pkg-config --cflags --libs wayland-client xkbcommon)
RUN cd /opt/keyboard && \
    wayland-scanner client-header wlr-foreign-toplevel-management-unstable-v1.xml toplevel-client.h && \
    wayland-scanner private-code wlr-foreign-toplevel-management-unstable-v1.xml toplevel-code.c && \
    gcc -Wall -Wextra -Werror toplevel.c toplevel-code.c -o toplevel $(pkg-config --cflags --libs wayland-client)
RUN dpkg-query -W budgie-desktop labwc libxkbcommon0 \
    && dpkg --compare-versions "$(dpkg-query -W -f='${Version}' budgie-desktop)" ge 10.10 \
    && command -v startbudgielabwc
WORKDIR /work
CMD ["sh", "/opt/keyboard/entrypoint.sh"]
