/* Real Wayland SHM fullscreen source for capture acceptance; not a capture API
 * shim. Four asymmetric quadrants must survive portal, CoreGraphics and H264. */
#define _GNU_SOURCE
#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <wayland-client.h>
#include "xdg-shell-client.h"

static struct wl_compositor *compositor;
static struct wl_shm *shm;
static struct xdg_wm_base *shell;
static struct wl_surface *surface;
static struct wl_buffer *buffer;
static struct wl_buffer *alternate;
static void ping(void *data, struct xdg_wm_base *base, uint32_t serial) {
    (void)data; xdg_wm_base_pong(base, serial);
}
static const struct xdg_wm_base_listener shell_listener = { .ping = ping };
static void global(void *data, struct wl_registry *registry, uint32_t name,
                   const char *interface, uint32_t version) {
    (void)data; (void)version;
    if (!strcmp(interface, "wl_compositor"))
        compositor = wl_registry_bind(registry, name, &wl_compositor_interface, 1);
    if (!strcmp(interface, "wl_shm"))
        shm = wl_registry_bind(registry, name, &wl_shm_interface, 1);
    if (!strcmp(interface, "xdg_wm_base")) {
        shell = wl_registry_bind(registry, name, &xdg_wm_base_interface, 1);
        xdg_wm_base_add_listener(shell, &shell_listener, NULL);
    }
}
static void removed(void *data, struct wl_registry *registry, uint32_t name) {
    (void)data; (void)registry; (void)name;
}
static const struct wl_callback_listener frame_listener;
static void presented(void *data, struct wl_callback *callback, uint32_t time) {
    (void)data; (void)time;
    static int first = 1;
    if (first) { puts("WAYLAND_CAPTURE_PATTERN_PRESENTED"); fflush(stdout); first = 0; }
    wl_callback_destroy(callback);
    callback = wl_surface_frame(surface);
    wl_callback_add_listener(callback, &frame_listener, NULL);
    static unsigned int tick;
    if (tick == 1) { puts("WAYLAND_CAPTURE_PATTERN_ANIMATING"); fflush(stdout); }
    wl_surface_attach(surface, (++tick & 1) ? alternate : buffer, 0, 0);
    /* Immutable alternating SHM buffers: genuine animation without writing a
     * buffer while the compositor owns it. Pixel variation stays below the
     * lossy-codec tolerance; quadrants and their orientation remain distinct. */
    wl_surface_damage(surface, 0, 0, 640, 480);
    wl_surface_commit(surface);
}
static const struct wl_callback_listener frame_listener = { .done = presented };
static void configure(void *data, struct xdg_surface *xdg, uint32_t serial) {
    (void)data;
    xdg_surface_ack_configure(xdg, serial);
    struct wl_callback *callback = wl_surface_frame(surface);
    wl_callback_add_listener(callback, &frame_listener, NULL);
    wl_surface_attach(surface, buffer, 0, 0);
    wl_surface_damage(surface, 0, 0, 640, 480);
    wl_surface_commit(surface);
    puts("WAYLAND_CAPTURE_PATTERN_COMMITTED"); fflush(stdout);
}
static const struct xdg_surface_listener surface_listener = { .configure = configure };
static void size(void *data, struct xdg_toplevel *top, int32_t width, int32_t height, struct wl_array *states) {
    (void)data; (void)top; (void)states;
    if (width && height && (width != 640 || height != 480)) {
        fprintf(stderr, "unexpected source geometry %dx%d\n", width, height); exit(6);
    }
}
static void closed(void *data, struct xdg_toplevel *top) { (void)data; (void)top; exit(0); }
static const struct xdg_toplevel_listener top_listener = { .configure = size, .close = closed };
int main(int argc, char **argv) {
    char *end = NULL;
    long phase = argc == 2 ? strtol(argv[1], &end, 10) : 0;
    if (argc > 2 || (argc == 2 && (!end || *end || end == argv[1])) || phase < 0 || phase > 2) return 7;
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) return 1;
    struct wl_registry *registry = wl_display_get_registry(display);
    const struct wl_registry_listener listener = { global, removed };
    wl_registry_add_listener(registry, &listener, NULL);
    if (wl_display_roundtrip(display) < 0 || !compositor || !shm || !shell) return 2;
    int fd = memfd_create("capture-pattern", MFD_CLOEXEC);
    const size_t length = 640 * 480 * 4;
    if (fd < 0 || ftruncate(fd, length * 2) != 0) return 3;
    uint32_t *pixels = mmap(NULL, length * 2, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (pixels == MAP_FAILED) return 4;
    const uint32_t colors[] = { 0xffff0000, 0xff00ff00, 0xff0000ff, 0xffffff00 };
    for (int y = 0; y < 480; ++y)
        for (int x = 0; x < 640; ++x)
            pixels[y * 640 + x] = colors[((y >= 240) * 2 + (x >= 320) + phase) % 4];
    for (size_t i = 0; i < length / 4; ++i)
        pixels[length / 4 + i] = 0xff000000 | (pixels[i] & 0x00f0f0f0);
    struct wl_shm_pool *pool = wl_shm_create_pool(shm, fd, length * 2);
    buffer = wl_shm_pool_create_buffer(pool, 0, 640, 480, 640 * 4, WL_SHM_FORMAT_ARGB8888);
    alternate = wl_shm_pool_create_buffer(pool, length, 640, 480, 640 * 4, WL_SHM_FORMAT_ARGB8888);
    wl_shm_pool_destroy(pool); close(fd);
    surface = wl_compositor_create_surface(compositor);
    struct xdg_surface *xdg = xdg_wm_base_get_xdg_surface(shell, surface);
    xdg_surface_add_listener(xdg, &surface_listener, NULL);
    struct xdg_toplevel *top = xdg_surface_get_toplevel(xdg);
    xdg_toplevel_add_listener(top, &top_listener, NULL);
    xdg_toplevel_set_title(top, "foss-rdp capture acceptance source");
    xdg_toplevel_set_fullscreen(top, NULL);
    wl_surface_commit(surface);
    while (wl_display_dispatch(display) >= 0) { }
    munmap(pixels, length * 2);
    wl_display_disconnect(display);
    return 5;
}
