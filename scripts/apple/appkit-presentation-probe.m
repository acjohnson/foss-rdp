// Independent real AppKit/QuartzCore diagnostic; never linked into releases.
#import <Cocoa/Cocoa.h>
#import <QuartzCore/QuartzCore.h>
#import <Metal/Metal.h>
#import <MetalKit/MetalKit.h>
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

@interface ProbeMetalDelegate : NSObject <MTKViewDelegate> {
@public BOOL blue;
@public id<MTLCommandQueue> queue;
}
@end
@implementation ProbeMetalDelegate
- (void)mtkView:(MTKView *)view drawableSizeWillChange:(CGSize)size { (void)view; (void)size; }
- (void)drawInMTKView:(MTKView *)view {
    MTLRenderPassDescriptor *pass = view.currentRenderPassDescriptor;
    if (!pass) return;
    pass.colorAttachments[0].clearColor = MTLClearColorMake(blue ? 0 : 1, 0, blue ? 1 : 0, 1);
    id<MTLCommandBuffer> command = [queue commandBuffer];
    id<MTLRenderCommandEncoder> encoder = [command renderCommandEncoderWithDescriptor:pass];
    [encoder endEncoding];
    [command presentDrawable:view.currentDrawable];
    [command commit];
}
@end

int main(int argc, const char **argv) {
    @autoreleasepool {
        if (argc != 2 || (strcmp(argv[1], "bitmap") && strcmp(argv[1], "layer") && strcmp(argv[1], "metal") && strcmp(argv[1], "mtk") && strcmp(argv[1], "mtk-nested") && strcmp(argv[1], "mtk-visible"))) return 2;
        BOOL mtkMode = !strcmp(argv[1], "mtk") || !strcmp(argv[1], "mtk-nested") || !strcmp(argv[1], "mtk-visible");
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
        MTKView *mtk = nil;
        ProbeMetalDelegate *delegate = nil;
        if (mtkMode) {
            mtk = [[MTKView alloc] initWithFrame:NSMakeRect(0,0,320,240)];
            NSLog(@"MTK_INITIAL_LAYER opacity=%g alpha=%g hidden=%d", mtk.layer.opacity, mtk.alphaValue, mtk.layer.hidden);
            if (!strcmp(argv[1], "mtk-visible")) mtk.layer.opacity = 1.0;
            mtk.device = MTLCreateSystemDefaultDevice();
            mtk.paused = YES;
            delegate = [ProbeMetalDelegate new];
            delegate->queue = [mtk.device newCommandQueue];
            mtk.delegate = delegate;
            if (!strcmp(argv[1], "mtk-nested")) [view addSubview:mtk];
            else window.contentView = mtk;
        }
        window.title = @"FOSS_RDP_APPKIT_PRESENTATION_PROBE";
        [window center];
        [window makeKeyAndOrderFront:nil];
        [app finishLaunching];
        [app activateIgnoringOtherApps:YES];
        for (int phase = 0; phase != 2; ++phase) {
            view->blue = phase != 0;
            if (delegate) delegate->blue = phase != 0;
            if (layered && !metalMode && !mtkMode) {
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
                    if (mtkMode) [mtk draw];
                    [app updateWindows];
                }
            }
        }
        if (delegate) [delegate->queue release];
        [delegate release];
        [mtk release];
        [queue release];
        [window close];
        [view release];
        [window release];
    }
    return 0;
}
