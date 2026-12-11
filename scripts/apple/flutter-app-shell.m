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
@interface NSEvent : NSObject @end
@interface NSApplication : NSObject
+ (id)sharedApplication;
- (BOOL)setActivationPolicy:(long)policy;
- (void)finishLaunching;
- (void)activateIgnoringOtherApps:(BOOL)flag;
- (id)nextEventMatchingMask:(NSUInteger)mask untilDate:(NSDate *)date inMode:(NSString *)mode dequeue:(BOOL)dequeue;
- (void)sendEvent:(NSEvent *)event;
- (void)updateWindows;
@end
@interface NSViewController : NSObject @end
@interface NSWindow : NSObject
- (id)initWithContentRect:(NSRect)rect styleMask:(NSUInteger)mask backing:(NSUInteger)backing defer:(BOOL)defer;
- (void)setTitle:(NSString *)title;
- (void)setContentViewController:(NSViewController *)controller;
- (void)makeKeyAndOrderFront:(id)sender;
- (void)close;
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
extern int puts(const char *);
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
        puts("FRDP_NATIVE_WINDOW_CREATED_NOT_PRESENTATION_PROOF");
        // Loading the controller view may already start the engine. Its documented
        // run method returns NO on a second call, so success is proven by Dart
        // markers in the host gate, not by guessing what this BOOL means.
        (void)[engine runWithEntrypoint:(id)0];
        puts("FRDP_ENGINE_RUN_REQUESTED");
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:25];
        while ([deadline timeIntervalSinceNow] > 0) {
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
