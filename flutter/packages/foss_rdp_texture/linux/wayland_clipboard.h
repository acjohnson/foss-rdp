#pragma once
#include <flutter_linux/flutter_linux.h>

// Use the viewer's own GTK window and Wayland seat, never a remote-control
// portal or a hidden helper window. The channel is unavailable on other stacks.
void register_wayland_clipboard(FlPluginRegistrar* registrar);
