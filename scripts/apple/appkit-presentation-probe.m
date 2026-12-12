// Independent real AppKit/QuartzCore diagnostic; never linked into releases.
#import <Cocoa/Cocoa.h>
#import <QuartzCore/QuartzCore.h>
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
        if (argc != 2 || (strcmp(argv[1], "bitmap") && strcmp(argv[1], "layer"))) return 2;
        BOOL layered = !strcmp(argv[1], "layer");
        NSApplication *app = [NSApplication sharedApplication];
        [app setActivationPolicy:NSApplicationActivationPolicyRegular];
        NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,320,240)
            styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
        [window setReleasedWhenClosed:NO];
        ProbeView *view = [[ProbeView alloc] initWithFrame:NSMakeRect(0,0,320,240)];
        view->layered = layered;
        window.contentView = view;
        if (layered) view.wantsLayer = YES;
        window.title = @"FOSS_RDP_APPKIT_PRESENTATION_PROBE";
        [window center];
        [window makeKeyAndOrderFront:nil];
        [app finishLaunching];
        [app activateIgnoringOtherApps:YES];
        for (int phase = 0; phase != 2; ++phase) {
            view->blue = phase != 0;
            if (layered) {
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
                    [app updateWindows];
                }
            }
        }
        [window close];
        [view release];
        [window release];
    }
    return 0;
}
