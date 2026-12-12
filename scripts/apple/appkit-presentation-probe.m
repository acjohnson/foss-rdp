// Independent real AppKit/QuartzCore diagnostic; never linked into releases.
#import <Cocoa/Cocoa.h>
#import <QuartzCore/QuartzCore.h>
#import <Metal/Metal.h>
#include <stdio.h>
#include <string.h>

@interface ProbeView : NSView {
@public BOOL blue;
@public BOOL layered;
}
@end
@implementation ProbeView
- (BOOL)wantsUpdateLayer { return layered; }
- (void)updateLayer {}
- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    if (layered) return;
    [(blue ? [NSColor blueColor] : [NSColor redColor]) setFill];
    NSRectFill(self.bounds);
}
@end

int main(int argc, const char **argv) {
    @autoreleasepool {
        if (argc != 2 || (strcmp(argv[1], "bitmap") && strcmp(argv[1], "layer") && strcmp(argv[1], "metal"))) return 2;
        BOOL metalMode = !strcmp(argv[1], "metal");
        BOOL layered = strcmp(argv[1], "bitmap") != 0;
        NSApplication *app = [NSApplication sharedApplication];
        [app setActivationPolicy:NSApplicationActivationPolicyRegular];
        NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,320,240)
            styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
        [window setReleasedWhenClosed:NO];
        ProbeView *view = [[ProbeView alloc] initWithFrame:NSMakeRect(0,0,320,240)];
        view->layered = layered;
        window.contentView = view;
        if (layered) view.wantsLayer = YES;
        CAMetalLayer *metal = nil;
        id<MTLCommandQueue> queue = nil;
        if (metalMode) {
            metal = [CAMetalLayer layer];
            metal.device = MTLCreateSystemDefaultDevice();
            if (!metal.device) return 3;
            metal.pixelFormat = MTLPixelFormatBGRA8Unorm;
            metal.drawableSize = CGSizeMake(320, 240);
            metal.opaque = YES;
            view.layer = metal;
            queue = [metal.device newCommandQueue];
        }
        window.title = @"FOSS_RDP_APPKIT_PRESENTATION_PROBE";
        [window center];
        [window makeKeyAndOrderFront:nil];
        [app finishLaunching];
        [app activateIgnoringOtherApps:YES];
        for (int phase = 0; phase != 2; ++phase) {
            view->blue = phase != 0;
            if (layered && !metalMode) {
                CGColorRef color = CGColorCreateGenericRGB(phase ? 0 : 1, 0, phase ? 1 : 0, 1);
                view.layer.backgroundColor = color;
                CGColorRelease(color);
            }
            [view setNeedsDisplay:YES];
            NSDate *until = [NSDate dateWithTimeIntervalSinceNow:2];
            printf("APPKIT_PROBE_PHASE %s %s\n", argv[1], phase ? "blue" : "red");
            fflush(stdout);
            while ([until timeIntervalSinceNow] > 0) {
                @autoreleasepool {
                    NSEvent *event = [app nextEventMatchingMask:NSEventMaskAny
                        untilDate:[NSDate dateWithTimeIntervalSinceNow:0.01]
                        inMode:NSDefaultRunLoopMode dequeue:YES];
                    if (event) [app sendEvent:event];
                    if (metalMode) {
                        id<CAMetalDrawable> drawable = [metal nextDrawable];
                        if (!drawable) return 4;
                        MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
                        pass.colorAttachments[0].texture = drawable.texture;
                        pass.colorAttachments[0].clearColor = MTLClearColorMake(phase ? 0 : 1, 0, phase ? 1 : 0, 1);
                        pass.colorAttachments[0].loadAction = MTLLoadActionClear;
                        pass.colorAttachments[0].storeAction = MTLStoreActionStore;
                        id<MTLCommandBuffer> command = [queue commandBuffer];
                        id<MTLRenderCommandEncoder> encoder = [command renderCommandEncoderWithDescriptor:pass];
                        [encoder endEncoding];
                        [command presentDrawable:drawable];
                        [command commit];
                    }
                    [app updateWindows];
                }
            }
        }
        [queue release];
        [window close];
        [view release];
        [window release];
    }
    return 0;
}
