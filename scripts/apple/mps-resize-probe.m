/* Real command execution + readback, not just an Objective-C class lookup. */
#import "metal-resize-api.h"
extern int printf(const char *, ...);
extern int strcmp(const char *, const char *);
extern void *memset(void *, int, __SIZE_TYPE__);

static unsigned char input[19 * 19 * 4], output[19 * 19 * 4];
static unsigned channel(NSUInteger format, unsigned c) {
    return format == FRDPBGRA8Unorm && (c == 0 || c == 2) ? 2 - c : c;
}
static int test_case(id<FRDPDevice> device, id<FRDPCommandQueue> queue,
                     MPSImageBilinearScale *filter, unsigned sw, unsigned sh,
                     unsigned dw, unsigned dh, NSUInteger sf, NSUInteger df) {
    id sd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:sf width:sw height:sh mipmapped:0];
    id dd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:df width:dw height:dh mipmapped:0];
    [sd setStorageMode:0]; [dd setStorageMode:0]; // Shared, explicit CPU readback after completion.
    [sd setUsage:1]; [dd setUsage:2];
    id<FRDPTexture> src = [device newTextureWithDescriptor:sd];
    id<FRDPTexture> dst = [device newTextureWithDescriptor:dd];
    if (!src || !dst) { printf("RESIZE_TEXTURE_ALLOCATION_FAILED\n"); return 20; }
    for (unsigned y = 0; y < sh; ++y)
        for (unsigned x = 0; x < sw; ++x)
            for (unsigned c = 0; c < 4; ++c)
                input[(y * sw + x) * 4 + channel(sf, c)] = (unsigned char)((x * 37 + y * 61 + c * 47 + x * y * 13) % 256);
    memset(output, 0xa5, sizeof(output));
    MTLRegion sr = {{0, 0, 0}, {sw, sh, 1}}, dr = {{0, 0, 0}, {dw, dh, 1}};
    [src replaceRegion:sr mipmapLevel:0 withBytes:input bytesPerRow:sw * 4];
    [dst replaceRegion:dr mipmapLevel:0 withBytes:output bytesPerRow:dw * 4];
    id<FRDPCommandBuffer> buffer = [queue commandBuffer];
    if (!buffer) return 21;
    [filter encodeToCommandBuffer:buffer sourceTexture:src destinationTexture:dst];
    [buffer commit];
    [buffer waitUntilCompleted];
    if ([buffer status] != 4 || [buffer error]) { printf("RESIZE_COMMAND_FAILED status=%lu\n", [buffer status]); return 22; }
    [dst getBytes:output bytesPerRow:dw * 4 fromRegion:dr mipmapLevel:0];
    // Independent double-precision CPU reference; clamp before choosing neighbors.
    for (unsigned y = 0; y < dh; ++y) {
        double py = ((double)y + 0.5) * sh / dh - 0.5;
        if (py < 0) py = 0;
        if (py > sh - 1) py = sh - 1;
        unsigned y0 = (unsigned)py, y1 = y0 + (y0 + 1 < sh);
        double fy = py - y0;
        for (unsigned x = 0; x < dw; ++x) {
            double px = ((double)x + 0.5) * sw / dw - 0.5;
            if (px < 0) px = 0;
            if (px > sw - 1) px = sw - 1;
            unsigned x0 = (unsigned)px, x1 = x0 + (x0 + 1 < sw);
            double fx = px - x0;
            for (unsigned c = 0; c < 4; ++c) {
                unsigned sc = channel(sf, c);
                double a = input[(y0 * sw + x0) * 4 + sc];
                double b = input[(y0 * sw + x1) * 4 + sc];
                double e = input[(y1 * sw + x0) * 4 + sc];
                double d = input[(y1 * sw + x1) * 4 + sc];
                int expected = (int)((a + (b - a) * fx) * (1 - fy) + (e + (d - e) * fx) * fy + 0.5);
                int actual = output[(y * dw + x) * 4 + channel(df, c)];
                if (actual < expected - 1 || actual > expected + 1) {
                    printf("RESIZE_PIXEL_MISMATCH %ux%u->%ux%u pixel=%u,%u channel=%u expected=%d actual=%d\n", sw, sh, dw, dh, x, y, c, expected, actual);
                    return 23;
                }
            }
        }
    }
    [(id)src release]; [(id)dst release];
    printf("RESIZE_PIXELS_OK %ux%u->%ux%u formats=%lu,%lu\n", sw, sh, dw, dh, sf, df);
    return 0;
}
int main(void) {
    NSAutoreleasePool *pool = [NSAutoreleasePool new];
    int result = 0;
    @try {
        id<FRDPDevice> device = MTLCreateSystemDefaultDevice();
        if (!device) { printf("RESIZE_NO_REAL_METAL_DEVICE\n"); return 10; }
        id<FRDPCommandQueue> queue = [device newCommandQueue];
        if (!queue) return 11;
        MPSImageBilinearScale *filter = [[MPSImageBilinearScale alloc] initWithDevice:device];
        if (!filter) return 12;
        unsigned dimensions[][4] = {{2,2,2,2}, {2,2,4,4}, {7,5,3,2}, {3,5,19,17}, {1,1,7,3}, {1,5,9,1}};
        NSUInteger formats[][2] = {{70,70}, {80,80}, {70,80}, {80,70}};
        for (unsigned f = 0; f < sizeof(formats)/sizeof(formats[0]); ++f)
            for (unsigned i = 0; i < sizeof(dimensions)/sizeof(dimensions[0]); ++i) {
                unsigned *d = dimensions[i];
                result = test_case(device, queue, filter, d[0], d[1], d[2], d[3], formats[f][0], formats[f][1]);
                if (result) return result;
            }
        int refused = 0;
        @try { [filter encodeToCommandBuffer:(id)0 sourceTexture:(id)0 destinationTexture:(id)0]; }
        @catch (NSException *e) { refused = !strcmp([[e name] UTF8String], "FRDPBilinearUnsupported"); }
        if (!refused) return 30;
        refused = 0;
        @try { (void)[[MPSImageBilinearScale alloc] initWithDevice:(id)0]; }
        @catch (NSException *e) { refused = !strcmp([[e name] UTF8String], "FRDPBilinearUnsupported"); }
        if (!refused) return 31;
        [filter release]; [(id)queue release]; [(id)device release];
        printf("MPS_BILINEAR_REAL_PIXELS_24_CASES_OK_NEGATIVES_OK\n");
    } @catch (NSException *e) {
        printf("RESIZE_EXCEPTION %s: %s\n", [[e name] UTF8String], [[e reason] UTF8String]);
        result = 40;
    }
    [pool drain];
    return result;
}
