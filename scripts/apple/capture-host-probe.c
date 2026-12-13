/* Real host-runtime control for the disposable portal/PipeWire extension. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
extern int darling_screen_capture_request_access(void);
extern int foss_capture_copy_bgra(int32_t, int32_t, uint32_t, uint32_t, void *);
int main(void) {
    if (darling_screen_capture_request_access()) return 1;
    void *pixels = calloc(480, 640 * 4);
    if (!pixels) return 2;
    int result = 0;
    for (int attempt = 0; attempt < 3 && !result; ++attempt) {
        result = foss_capture_copy_bgra(0, 0, 640, 480, pixels);
        fprintf(stderr, "HOST_REAL_CAPTURE_RESULT=%d attempt=%d\n", result, attempt + 1);
    }
    free(pixels);
    return result ? 3 : 0;
}
