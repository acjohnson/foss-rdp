// Native Wayland keyboard fixture/driver, isolated test sessions only.
// stdin lines: XKB-keycode pressed (0/1). stdout: READY, then OK per edge.
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <wayland-client.h>
#include <xkbcommon/xkbcommon.h>
#include "virtual-keyboard-client.h"
#include "virtual-pointer-client.h"

static struct wl_seat *seat;
static struct zwlr_virtual_pointer_manager_v1 *pointer_manager;
static struct zwp_virtual_keyboard_manager_v1 *manager;
static void capabilities(void *data, struct wl_seat *s, uint32_t caps) {
    (void)data; (void)s; (void)caps;
}
static void seat_name(void *data, struct wl_seat *s, const char *name) {
    (void)data; (void)s; (void)name;
}
static const struct wl_seat_listener seat_listener = {capabilities, seat_name};
static void global(void *data, struct wl_registry *registry, uint32_t name,
                   const char *interface, uint32_t version) {
    (void)data; (void)version;
    if (!strcmp(interface, "wl_seat")) {
        seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
        wl_seat_add_listener(seat, &seat_listener, NULL);
    }
    if (!strcmp(interface, "zwlr_virtual_pointer_manager_v1"))
        pointer_manager = wl_registry_bind(registry, name,
            &zwlr_virtual_pointer_manager_v1_interface, 1);
    if (!strcmp(interface, "zwp_virtual_keyboard_manager_v1"))
        manager = wl_registry_bind(registry, name,
            &zwp_virtual_keyboard_manager_v1_interface, 1);
}
static void removed(void *data, struct wl_registry *registry, uint32_t name) {
    (void)data; (void)registry; (void)name;
}
int main(void) {
    setbuf(stdout, NULL);
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) return 1;
    struct wl_registry *registry = wl_display_get_registry(display);
    const struct wl_registry_listener listener = {global, removed};
    wl_registry_add_listener(registry, &listener, NULL);
    if (wl_display_roundtrip(display) < 0 || !seat || !manager) {
        fprintf(stderr, "registry incomplete: seat=%p manager=%p error=%d\n", (void *)seat, (void *)manager, wl_display_get_error(display));
        return 2;
    }
    // minifb opens a wl_pointer as well as a keyboard; give this hardware-free
    // source seat a pointer capability before creating the real viewer window.
    if (!pointer_manager) return 8;
    struct zwlr_virtual_pointer_v1 *pointer =
        zwlr_virtual_pointer_manager_v1_create_virtual_pointer(pointer_manager, seat);
    zwlr_virtual_pointer_v1_motion_absolute(pointer, 0, 32768, 32768, 65535, 65535);
    zwlr_virtual_pointer_v1_frame(pointer);
    struct xkb_context *context = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    struct xkb_keymap *keymap = xkb_keymap_new_from_names(context, NULL, 0);
    if (!keymap) return 3;
    char *map = xkb_keymap_get_as_string(keymap, XKB_KEYMAP_FORMAT_TEXT_V1);
    size_t size = strlen(map) + 1;
    int fd = memfd_create("keyboard-test-map", MFD_CLOEXEC);
    if (fd < 0 || write(fd, map, size) != (ssize_t)size) return 4;
    struct zwp_virtual_keyboard_v1 *keyboard =
        zwp_virtual_keyboard_manager_v1_create_virtual_keyboard(manager, seat);
    zwp_virtual_keyboard_v1_keymap(keyboard, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, fd, size);
    if (wl_display_roundtrip(display) < 0) return 5;
    close(fd); free(map);
    puts("READY");
    unsigned code, pressed;
    while (scanf("%u %u", &code, &pressed) == 2) {
        if (code < 8 || pressed > 1) return 6;
        zwp_virtual_keyboard_v1_key(keyboard, 0, code - 8, pressed);
        if (wl_display_roundtrip(display) < 0) return 7;
        puts("OK");
    }
    zwp_virtual_keyboard_v1_destroy(keyboard);
    wl_display_roundtrip(display);
    wl_display_disconnect(display);
    xkb_keymap_unref(keymap);
    xkb_context_unref(context);
    return 0;
}
