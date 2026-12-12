/* Disposable x86_64 compatibility runtime only. Real portal permission and real
 * PipeWire pixels, not a release patch or a fake CG image provider. */
#include <CoreGraphics/CoreGraphics.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

extern int darling_screen_capture_permitted(void);
extern int darling_screen_capture_request_access(void);
extern int foss_capture_copy_bgra(int32_t, int32_t, uint32_t, uint32_t, void *);

bool CGPreflightScreenCaptureAccess(void) {
    return darling_screen_capture_permitted() != 0;
}
bool CGRequestScreenCaptureAccess(void) {
    return darling_screen_capture_request_access() == 0;
}
CGImageRef CGDisplayCreateImage(CGDirectDisplayID display) {
    if (!CGPreflightScreenCaptureAccess() || !CGDisplayIsActive(display)) return NULL;
    CGRect bounds = CGDisplayBounds(display);
    size_t width = CGDisplayPixelsWide(display), height = CGDisplayPixelsHigh(display);
    if (!width || !height || width > 16384 || height > 16384 || width * height > 512 * 1024 * 1024 / 4)
        return NULL;
    void *pixels = calloc(height, width * 4);
    if (!pixels) return NULL;
    CGColorSpaceRef space = NULL;
    CGContextRef context = NULL;
    CGImageRef image = NULL;
    if (foss_capture_copy_bgra((int32_t)bounds.origin.x, (int32_t)bounds.origin.y, width, height, pixels))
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
