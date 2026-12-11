/* Minimal SDK-free x86_64 AppKit/Flutter ABI declarations for this experiment.
 * Public selectors from FlutterEngine/FlutterDartProject/FlutterViewController.
 * No replacement Flutter or AppKit implementations; dynamically linked to the
 * official matching debug framework and actual Darling AppKit/Foundation.
 */
typedef __SIZE_TYPE__ NSUInteger;
typedef signed char BOOL;
typedef double CGFloat;
typedef struct { CGFloat x, y; } NSPoint;
typedef struct { CGFloat width, height; } NSSize;
typedef struct { NSPoint origin; NSSize size; } NSRect;
@interface NSObject
+ (id)alloc;
+ (id)new;
- (id)init;
- (BOOL)isKindOfClass:(Class)classObject;
- (oneway void)release;
@end
@interface NSString : NSObject @end
@interface NSAutoreleasePool : NSObject
- (void)drain;
@end
@interface NSException : NSObject
- (NSString *)name;
- (NSString *)reason;
@end
@interface NSDate : NSObject
+ (id)dateWithTimeIntervalSinceNow:(double)seconds;
- (double)timeIntervalSinceNow;
@end
@interface NSBundle : NSObject @end
@interface NSEvent : NSObject
+ (id)mouseEventWithType:(NSUInteger)type location:(NSPoint)point modifierFlags:(NSUInteger)flags timestamp:(double)timestamp windowNumber:(long)number context:(id)context eventNumber:(long)eventNumber clickCount:(long)clickCount pressure:(float)pressure;
+ (id)keyEventWithType:(NSUInteger)type location:(NSPoint)point modifierFlags:(NSUInteger)flags timestamp:(double)timestamp windowNumber:(long)number context:(id)context characters:(NSString *)characters charactersIgnoringModifiers:(NSString *)plain isARepeat:(BOOL)repeat keyCode:(unsigned short)code;
@end
@interface NSApplication : NSObject
+ (id)sharedApplication;
- (BOOL)setActivationPolicy:(long)policy;
- (void)finishLaunching;
- (void)activateIgnoringOtherApps:(BOOL)flag;
- (id)nextEventMatchingMask:(NSUInteger)mask untilDate:(NSDate *)date inMode:(NSString *)mode dequeue:(BOOL)dequeue;
- (void)sendEvent:(NSEvent *)event;
- (void)postEvent:(NSEvent *)event atStart:(BOOL)atStart;
- (void)updateWindows;
@end
@interface NSArray : NSObject
- (NSUInteger)count;
- (id)objectAtIndex:(NSUInteger)index;
@end
@interface NSView : NSObject
- (void)setFrame:(NSRect)frame;
- (NSRect)bounds;
- (NSArray *)subviews;
@end
@interface NSViewController : NSObject
- (NSView *)view;
@end
@interface NSWindow : NSObject
- (id)initWithContentRect:(NSRect)rect styleMask:(NSUInteger)mask backing:(NSUInteger)backing defer:(BOOL)defer;
- (void)setTitle:(NSString *)title;
- (void)setContentSize:(NSSize)size;
- (void)setContentViewController:(NSViewController *)controller;
- (void)makeKeyAndOrderFront:(id)sender;
- (void)close;
- (long)windowNumber;
@end
@interface FlutterDartProject : NSObject
- (id)initWithPrecompiledDartBundle:(NSBundle *)bundle;
@end
@interface FlutterEngine : NSObject
- (id)initWithName:(NSString *)name project:(FlutterDartProject *)project allowHeadlessExecution:(BOOL)headless;
- (BOOL)runWithEntrypoint:(NSString *)entrypoint;
- (void)shutDownEngine;
@end
@interface FlutterViewController : NSViewController
- (id)initWithEngine:(FlutterEngine *)engine nibName:(NSString *)name bundle:(NSBundle *)bundle;
@end
extern NSString *const NSDefaultRunLoopMode;
extern Class NSClassFromString(NSString *name);
extern int puts(const char *);
extern int frdp_test_backing_coordinates(void);
extern void NSLog(NSString *, ...);
extern void setbuf(void *, char *);
extern void *__stdoutp;

int main(void) {
    setbuf(__stdoutp, (char *)0);
    NSAutoreleasePool *pool = [NSAutoreleasePool new];
    @try {
        puts("FRDP_APP_SHELL_MAIN_ENTERED");
        NSApplication *app = [NSApplication sharedApplication];
        if (!app) return 10;
        [app setActivationPolicy:0];
        [app finishLaunching];
        puts("FRDP_APPKIT_INITIALIZED");
        if (frdp_test_backing_coordinates()) return 17;
        puts("FRDP_NATIVE_BACKING_TRANSFORMS_TESTED");
        FlutterDartProject *project = [[FlutterDartProject alloc] initWithPrecompiledDartBundle:(id)0];
        FlutterEngine *engine = [[FlutterEngine alloc] initWithName:@"foss-rdp-darling-probe" project:project allowHeadlessExecution:0];
        if (!engine) return 11;
        puts("FRDP_FLUTTER_ENGINE_INSTANCE_CREATED");
        FlutterViewController *controller = [[FlutterViewController alloc] initWithEngine:engine nibName:(id)0 bundle:(id)0];
        if (!controller) return 12;
        NSRect frame = {{80,80}, {960,640}};
        NSWindow *window = [[NSWindow alloc] initWithContentRect:frame styleMask:15 backing:2 defer:0];
        if (!window) return 13;
        [window setTitle:@"foss-rdp Darling experiment"];
        [window setContentViewController:controller];
        [window makeKeyAndOrderFront:(id)0];
        [app activateIgnoringOtherApps:1];
        // Restore explicit content geometry after the controller has appeared.
        NSSize contentSize = {960,640};
        [window setContentSize:contentSize];
        NSRect viewFrame = {{0,0}, contentSize};
        [[controller view] setFrame:viewFrame];
        NSRect rootBounds = [[controller view] bounds];
        NSArray *children = [[controller view] subviews];
        NSView *flutterView = (id)0;
        Class flutterViewClass = NSClassFromString(@"FlutterView");
        for (NSUInteger i = 0; i < [children count]; ++i) {
            id child = [children objectAtIndex:i];
            if ([child isKindOfClass:flutterViewClass]) flutterView = child;
        }
        NSLog(@"FRDP_NATIVE_ROOT_GEOMETRY %gx%g children=%lu", rootBounds.size.width, rootBounds.size.height, [children count]);
        if (!flutterView) { puts("FRDP_APP_SHELL_NO_FLUTTER_VIEW"); return 15; }
        NSRect flutterBounds = [flutterView bounds];
        NSLog(@"FRDP_NATIVE_VIEW_GEOMETRY root=%gx%g flutter=%gx%g", rootBounds.size.width, rootBounds.size.height, flutterBounds.size.width, flutterBounds.size.height);
        if (rootBounds.size.width != 960 || rootBounds.size.height != 640 ||
            flutterBounds.size.width != 960 || flutterBounds.size.height != 640) return 16;
        puts("FRDP_NATIVE_VIEW_GEOMETRY_OK");
        puts("FRDP_NATIVE_WINDOW_CREATED_NOT_PRESENTATION_PROOF");
        // Loading the controller view may already start the engine. Its documented
        // run method returns NO on a second call, so success is proven by Dart
        // markers in the host gate, not by guessing what this BOOL means.
        (void)[engine runWithEntrypoint:(id)0];
        puts("FRDP_ENGINE_RUN_REQUESTED");
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:25];
        BOOL inputPosted = 0;
        while ([deadline timeIntervalSinceNow] > 0) {
            if (!inputPosted && [deadline timeIntervalSinceNow] < 20) {
                // Native synthetic input through the real NSApplication event
                // queue and NSWindow responder chain, not a direct Dart call.
                // This is NOT proof of X11/hardware input translation.
                NSPoint center = {480,320};
                long number = [window windowNumber];
                NSEvent *down = [NSEvent mouseEventWithType:1 location:center modifierFlags:0 timestamp:1 windowNumber:number context:(id)0 eventNumber:1 clickCount:1 pressure:1.0f];
                NSEvent *up = [NSEvent mouseEventWithType:2 location:center modifierFlags:0 timestamp:1.1 windowNumber:number context:(id)0 eventNumber:2 clickCount:1 pressure:0.0f];
                NSEvent *keyDown = [NSEvent keyEventWithType:10 location:center modifierFlags:0 timestamp:1.2 windowNumber:number context:(id)0 characters:@"x" charactersIgnoringModifiers:@"x" isARepeat:0 keyCode:7];
                NSEvent *keyUp = [NSEvent keyEventWithType:11 location:center modifierFlags:0 timestamp:1.3 windowNumber:number context:(id)0 characters:@"x" charactersIgnoringModifiers:@"x" isARepeat:0 keyCode:7];
                if (!down || !up || !keyDown || !keyUp) return 14;
                [app postEvent:down atStart:0]; [app postEvent:up atStart:0];
                [app postEvent:keyDown atStart:0]; [app postEvent:keyUp atStart:0];
                puts("FRDP_NATIVE_SYNTHETIC_INPUT_POSTED");
                inputPosted = 1;
            }
            NSAutoreleasePool *iteration = [NSAutoreleasePool new];
            NSEvent *event = [app nextEventMatchingMask:~(NSUInteger)0 untilDate:[NSDate dateWithTimeIntervalSinceNow:0.05] inMode:NSDefaultRunLoopMode dequeue:1];
            if (event) [app sendEvent:event];
            [app updateWindows];
            [iteration drain];
        }
        [engine shutDownEngine];
        puts("FRDP_APP_SHELL_LOOP_COMPLETED");
        // NSWindow defaults to releasing itself on close; do not release twice.
        [window close];
        [controller release]; [engine release]; [project release];
    } @catch (NSException *exception) {
        NSLog(@"FRDP_APP_SHELL_EXCEPTION %@: %@", [exception name], [exception reason]);
        return 20;
    }
    [pool drain];
    return 0;
}
