/* Disposable x86_64 compatibility runtime only. Real portal permission and real
 * PipeWire pixels, not a release patch or a fake CG image provider. */
#include <CoreGraphics/CoreGraphics.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <stdio.h>

extern int foss_capture_native_permitted(void);
extern int foss_capture_native_request(void);
extern int foss_capture_native_copy(int32_t, int32_t, uint32_t, uint32_t, void *);

bool CGPreflightScreenCaptureAccess(void) {
    return foss_capture_native_permitted() == 1;
}
bool CGRequestScreenCaptureAccess(void) {
    return foss_capture_native_request() == 0;
}
CGImageRef CGDisplayCreateImage(CGDirectDisplayID display) {
    fprintf(stderr, "capture extension: display %u active check\n", display);
    if (!CGPreflightScreenCaptureAccess() || !CGDisplayIsActive(display)) return NULL;
    fprintf(stderr, "capture extension: display bounds\n");
    CGRect bounds = CGDisplayBounds(display);
    size_t width = CGDisplayPixelsWide(display), height = CGDisplayPixelsHigh(display);
    if (!width || !height || width > 16384 || height > 16384 || width * height > 512 * 1024 * 1024 / 4)
        return NULL;
    void *pixels = calloc(height, width * 4);
    if (!pixels) return NULL;
    CGColorSpaceRef space = NULL;
    CGContextRef context = NULL;
    CGImageRef image = NULL;
    fprintf(stderr, "capture extension: host copy %zux%zu\n", width, height);
    if (foss_capture_native_copy((int32_t)bounds.origin.x, (int32_t)bounds.origin.y, width, height, pixels))
        goto cleanup;
    space = CGColorSpaceCreateDeviceRGB();
    if (!space) goto cleanup;
    context = CGBitmapContextCreate(pixels, width, height, 8, width * 4, space,
        kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst);
    if (context) image = CGBitmapContextCreateImage(context);
cleanup:
    if (context) CGContextRelease(context);
    if (space) CGColorSpaceRelease(space);
    free(pixels);
    return image;
}
