/* Typed Darwin -> host ELF dispatch for the real optional capture client.
 * Do not use generic symbol-resolver exports as callable C functions: a
 * resolver's return value is a function address, not the API's integer result.
 * All callbacks and PipeWire threads stay in the host library. */
#include <elfcalls.h>
#include <pthread.h>
#include <stdint.h>

extern struct elf_calls *_elfcalls;
static pthread_once_t once = PTHREAD_ONCE_INIT;
static int (*permitted)(void);
static int (*request)(void);
static int (*copy_bgra)(int32_t, int32_t, uint32_t, uint32_t, void *);
static void load(void) {
    void *library = _elfcalls->dlopen_fatal(CAPTURE_HOST_LIBRARY);
    permitted = (int (*)(void))_elfcalls->dlsym_fatal(library, "darling_screen_capture_permitted");
    request = (int (*)(void))_elfcalls->dlsym_fatal(library, "darling_screen_capture_request_access");
    copy_bgra = (int (*)(int32_t, int32_t, uint32_t, uint32_t, void *))
        _elfcalls->dlsym_fatal(library, "foss_capture_copy_bgra");
}
int foss_capture_native_permitted(void) {
    pthread_once(&once, load);
    return permitted();
}
int foss_capture_native_request(void) {
    pthread_once(&once, load);
    return request();
}
int foss_capture_native_copy(int32_t x, int32_t y, uint32_t w, uint32_t h, void *pixels) {
    pthread_once(&once, load);
    return copy_bgra(x, y, w, h, pixels);
}
