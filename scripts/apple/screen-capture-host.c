/* Real Linux-hosted compatibility backend. The pinned Darling screen-capture
 * client handles portal consent and PipeWire buffers; no frames are synthesized.
 * Keep callbacks in the host library. One process-scoped authorized source is
 * intentional: xdpw does not restart a stopped source on a cached portal session.
 * Every synchronous snapshot waits for a NEW callback; no pixels are cached. */
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <time.h>
#include "screen_capture_backend.h"

static pthread_mutex_t service_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_mutex_t frame_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t ready = PTHREAD_COND_INITIALIZER;
static struct darling_screen_capture_stream *stream;
static void *destination;
static uint32_t target_width, target_height;
static int32_t target_x, target_y;
static int done, converted;

static void frame(const struct darling_screen_capture_frame *source, void *context) {
    (void)context;
    pthread_mutex_lock(&frame_lock);
    if (destination && !done) {
        converted = darling_screen_capture_convert_bgra_rect(source, destination,
            target_width * 4, target_width, target_height, 0, 0, target_width, target_height,
            0, 0, target_width, target_height) == 0;
        done = 1;
        pthread_cond_signal(&ready);
    }
    pthread_mutex_unlock(&frame_lock);
}
static void close_source(void) {
    if (stream) {
        darling_screen_capture_start(stream, 0);
        darling_screen_capture_close(stream);
        stream = NULL;
    }
}
int foss_capture_copy_bgra(int32_t x, int32_t y, uint32_t width, uint32_t height, void *pixels) {
    if (!pixels || !width || !height || width > 16384 || height > 16384 ||
        (uint64_t)width * height * 4 > 512 * 1024 * 1024) return -1;
    /* Preflight never prompts: this call cannot obtain consent on its own. */
    if (!darling_screen_capture_permitted()) return -2;
    pthread_mutex_lock(&service_lock);
    if (stream && (target_x != x || target_y != y || target_width != width || target_height != height))
        close_source();
    if (!stream) {
        target_x = x; target_y = y; target_width = width; target_height = height;
        const struct darling_screen_capture_callbacks callbacks = { .frame = frame };
        if (darling_screen_capture_open(x, y, width, height, 0, 0, &callbacks, NULL, &stream) || !stream) {
            pthread_mutex_unlock(&service_lock);
            return -3;
        }
        atexit(close_source);
        if (darling_screen_capture_start(stream, 1) || darling_screen_capture_wait(stream, 5000)) {
            close_source();
            pthread_mutex_unlock(&service_lock);
            return -3;
        }
    }
    struct timespec deadline;
    clock_gettime(CLOCK_REALTIME, &deadline);
    deadline.tv_sec += 5;
    pthread_mutex_lock(&frame_lock);
    done = converted = 0;
    destination = pixels;
    while (!done && !pthread_cond_timedwait(&ready, &frame_lock, &deadline)) { }
    int result = done && converted ? 0 : -3;
    /* No callback can retain or touch the caller's pixels after this unlock. */
    destination = NULL;
    pthread_mutex_unlock(&frame_lock);
    pthread_mutex_unlock(&service_lock);
    return result;
}
