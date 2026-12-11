/* Exercise the actual Darwin dylib using the public, authoritative C header. */
#include "foss_rdp.h"
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>

#define LOAD(name) __typeof__(&name) api_##name = (__typeof__(&name))dlsym(library, #name); \
    if (!api_##name) { fprintf(stderr, "missing symbol %s\n", #name); return 20; }

int main(int argc, char **argv) {
    if (argc != 4) return 2;
    char *end = NULL;
    unsigned long port = strtoul(argv[3], &end, 10);
    if (!end || *end || port == 0 || port > 65535) return 3;
    void *library = dlopen(argv[1], RTLD_NOW);
    if (!library) { fprintf(stderr, "%s\n", dlerror()); return 10; }
    LOAD(frdp_ping)
    LOAD(frdp_string_free)
    LOAD(frdp_session_connect)
    LOAD(frdp_session_get_info)
    LOAD(frdp_session_poll_frame)
    LOAD(frdp_frame_free)
    LOAD(frdp_session_disconnect)
    for (int cycle = 0; cycle < 3; ++cycle) {
        char *error = NULL;
        if (api_frdp_ping(argv[2], (uint16_t)port, &error) != 0) {
            fprintf(stderr, "ping failed: %s\n", error ? error : "no error text");
            api_frdp_string_free(error);
            return 30;
        }
        FrdpStreamInfo info = {0};
        FrdpSession *session = api_frdp_session_connect(argv[2], (uint16_t)port, 0, &info, &error);
        if (!session) {
            fprintf(stderr, "connect failed: %s\n", error ? error : "no error text");
            api_frdp_string_free(error);
            return 31;
        }
        FrdpStreamInfo queried = {0};
        if (api_frdp_session_get_info(session, &queried) != 0 ||
            info.width != 640 || info.height != 480 || info.fps != 15 ||
            queried.width != info.width || queried.height != info.height || queried.fps != info.fps) {
            api_frdp_session_disconnect(session);
            return 32;
        }
        int frames = 0;
        for (int attempt = 0; attempt < 30 && frames < 6; ++attempt) {
            FrdpFrame *frame = NULL;
            int result = api_frdp_session_poll_frame(session, 1000, &frame, &error);
            if (result == 1) continue;
            if (result != 0 || !frame) {
                fprintf(stderr, "poll failed: %s\n", error ? error : "no frame");
                api_frdp_string_free(error);
                api_frdp_session_disconnect(session);
                return 33;
            }
            if (!frame->data || frame->width != info.width || frame->height != info.height ||
                frame->stride != (size_t)info.width * 4 || frame->len != frame->stride * info.height) {
                api_frdp_frame_free(frame);
                api_frdp_session_disconnect(session);
                return 34;
            }
            /* Xvfb root is red. Check many decoded RGBA pixels away from cursor.
             * Tolerance permits ordinary lossy H.264 color conversion. */
            int correct = 0;
            for (unsigned int y = 40; y < 440; y += 40) {
                for (unsigned int x = 40; x < 600; x += 40) {
                    const uint8_t *p = frame->data + y * frame->stride + x * 4;
                    if (p[0] > 180 && p[1] < 80 && p[2] < 80 && p[3] == 255) ++correct;
                }
            }
            api_frdp_frame_free(frame);
            if (correct < 120) {
                fprintf(stderr, "decoded content mismatch: only %d red pixels\n", correct);
                api_frdp_session_disconnect(session);
                return 35;
            }
            ++frames;
        }
        api_frdp_session_disconnect(session);
        if (frames != 6) return 36;
        printf("DARWIN_STREAM_CYCLE_OK %d frames=%d\n", cycle + 1, frames);
        fflush(stdout);
    }
    puts("DARWIN_NETWORK_DECODE_RECONNECT_OK");
    return 0;
}
