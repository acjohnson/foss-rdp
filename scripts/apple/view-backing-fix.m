/* Experimental AppKit compatibility correction, linked ONLY into the probe.
 * Pinned Cocotron NSView convertRectTo/FromBacking scale without accounting for
 * isFlipped. FlutterViewController deliberately negates backing-coordinate Y
 * (see dispatchMouseEvent:phase:), as backing coordinates are unflipped with
 * coincident origins. Preserve size, but reflect the rectangle about Y=0.
 * This is not a Dart/event-coordinate workaround or change to Flutter itself.
 */
typedef double CGFloat;
typedef signed char BOOL;
typedef struct { CGFloat x, y; } NSPoint;
typedef struct { CGFloat width, height; } NSSize;
typedef struct { NSPoint origin; NSSize size; } NSRect;
@interface NSObject
+ (id)alloc;
- (oneway void)release;
@end
@interface NSWindow : NSObject
- (CGFloat)backingScaleFactor;
@end
@interface NSView : NSObject
- (id)initWithFrame:(NSRect)frame;
- (BOOL)isFlipped;
- (NSWindow *)window;
- (NSRect)convertRectToBacking:(NSRect)rect;
- (NSRect)convertRectFromBacking:(NSRect)rect;
- (NSPoint)convertPointToBacking:(NSPoint)point;
- (NSPoint)convertPointFromBacking:(NSPoint)point;
@end

static NSRect backingTransform(NSRect rect, CGFloat factor, BOOL flipped) {
    if (flipped) rect.origin.y = -rect.origin.y - rect.size.height;
    rect.origin.x *= factor;
    rect.origin.y *= factor;
    rect.size.width *= factor;
    rect.size.height *= factor;
    return rect;
}
static CGFloat scale(NSView *view) {
    NSWindow *window = [view window];
    return window ? [window backingScaleFactor] : 1.0;
}

@implementation NSView (FossRdpExperimentalBacking)
- (NSRect)convertRectToBacking:(NSRect)rect {
    return backingTransform(rect, scale(self), [self isFlipped]);
}
- (NSRect)convertRectFromBacking:(NSRect)rect {
    // Reflection and uniform positive scaling commute. Both directions reflect.
    return backingTransform(rect, 1.0 / scale(self), [self isFlipped]);
}
@end

@interface FRDPFlippedBackingTestView : NSView @end
@implementation FRDPFlippedBackingTestView
- (BOOL)isFlipped { return 1; }
@end

static int equal(CGFloat a, CGFloat b) {
    CGFloat delta = a - b;
    return delta > -0.000001 && delta < 0.000001;
}
static int same(NSRect a, NSRect b) {
    return equal(a.origin.x, b.origin.x) && equal(a.origin.y, b.origin.y) &&
        equal(a.size.width, b.size.width) && equal(a.size.height, b.size.height);
}

int frdp_test_backing_coordinates(void) {
    // Pure geometry coverage at 1x and 2x, followed by the actual NSView API.
    NSRect inputs[] = {{{0,0},{0,0}}, {{13,29},{17,31}}, {{-10,-20},{5,7}}};
    for (int flipped = 0; flipped <= 1; ++flipped) {
        for (int factor = 1; factor <= 2; ++factor) {
            for (unsigned int i = 0; i < sizeof(inputs)/sizeof(inputs[0]); ++i) {
                NSRect rect = inputs[i];
                NSRect output = backingTransform(rect, factor, flipped);
                CGFloat expectedY = flipped ? -(rect.origin.y + rect.size.height) * factor : rect.origin.y * factor;
                if (!equal(output.origin.y, expectedY) ||
                    !same(backingTransform(output, 1.0/factor, flipped), rect)) return 1;
            }
        }
    }
    NSRect frame = {{0,0},{960,640}};
    NSView *plain = [[NSView alloc] initWithFrame:frame];
    NSView *flipped = [[FRDPFlippedBackingTestView alloc] initWithFrame:frame];
    if (!plain || !flipped) return 2;
    NSPoint point = {480,320};
    NSPoint plainBacking = [plain convertPointToBacking:point];
    NSPoint flippedBacking = [flipped convertPointToBacking:point];
    NSPoint restored = [flipped convertPointFromBacking:flippedBacking];
    int ok = equal(plainBacking.x,480) && equal(plainBacking.y,320) &&
        equal(flippedBacking.x,480) && equal(flippedBacking.y,-320) &&
        equal(restored.x,480) && equal(restored.y,320);
    [plain release]; [flipped release];
    return ok ? 0 : 3;
}
