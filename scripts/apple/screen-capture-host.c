/* Real Linux-hosted compatibility backend. The pinned Darling screen-capture
 * client handles portal consent and PipeWire buffers; no frames are synthesized.
 * Keep host pthread callbacks inside the host library, not in Darwin TLS. */
#include <pthread.h>
#include <stdint.h>
#include <string.h>
#include <time.h>
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

/* xdpw may omit SPA_DATA_FLAG_READABLE on its SHM buffers. Current PipeWire
 * maps those with PROT_NONE. Repair only a validated readable file-backed
 * capture mapping in this disposable compatibility runtime; never synthesize
 * pixels or change portal consent. */
int foss_capture_readable_memfd(void *data, uint32_t size, int64_t fd, uint32_t offset) {
    struct stat st;
    int mode = fcntl((int)fd, F_GETFL);
    long page = sysconf(_SC_PAGESIZE);
    if (!data || !size || fd < 0 || page <= 0 || mode < 0 ||
        (mode & O_ACCMODE) == O_WRONLY || fstat((int)fd, &st) ||
        !S_ISREG(st.st_mode) || st.st_size < 0 ||
        (uint64_t)offset + size > (uint64_t)st.st_size) return -1;
    uintptr_t base = (uintptr_t)data & ~((uintptr_t)page - 1);
    size_t length = (uintptr_t)data - base + size;
    return mprotect((void *)base, length, PROT_READ);
}
#include "screen_capture_backend.h"

struct grab {
    pthread_mutex_t lock;
    pthread_cond_t ready;
    void *pixels;
    uint32_t width, height;
    int done, converted;
};
static void frame(const struct darling_screen_capture_frame *source, void *context) {
    struct grab *grab = context;
    pthread_mutex_lock(&grab->lock);
    if (!grab->done) {
        grab->converted = darling_screen_capture_convert_bgra_rect(source, grab->pixels,
            grab->width * 4, grab->width, grab->height, 0, 0, grab->width, grab->height,
            0, 0, grab->width, grab->height) == 0;
        grab->done = 1;
        pthread_cond_signal(&grab->ready);
    }
    pthread_mutex_unlock(&grab->lock);
}
int foss_capture_copy_bgra(int32_t x, int32_t y, uint32_t width, uint32_t height, void *pixels) {
    if (!pixels || !width || !height || width > 16384 || height > 16384 ||
        (uint64_t)width * height * 4 > 512 * 1024 * 1024) return -1;
    /* Preflight never prompts: this call cannot obtain consent on its own. */
    if (!darling_screen_capture_permitted()) return -2;
    struct grab grab = { .pixels = pixels, .width = width, .height = height };
    pthread_mutex_init(&grab.lock, NULL);
    pthread_cond_init(&grab.ready, NULL);
    struct darling_screen_capture_stream *stream = NULL;
    const struct darling_screen_capture_callbacks callbacks = { .frame = frame };
    int result = darling_screen_capture_open(x, y, width, height, 0, 0, &callbacks, &grab, &stream);
    if (!result && stream) {
        if (!darling_screen_capture_start(stream, 1) && !darling_screen_capture_wait(stream, 5000)) {
            struct timespec deadline;
            clock_gettime(CLOCK_REALTIME, &deadline);
            deadline.tv_sec += 3;
            pthread_mutex_lock(&grab.lock);
            while (!grab.done && !pthread_cond_timedwait(&grab.ready, &grab.lock, &deadline)) { }
            pthread_mutex_unlock(&grab.lock);
        }
        darling_screen_capture_start(stream, 0);
        darling_screen_capture_close(stream);
    }
    pthread_cond_destroy(&grab.ready);
    pthread_mutex_destroy(&grab.lock);
    return grab.done && grab.converted ? 0 : -3;
}
