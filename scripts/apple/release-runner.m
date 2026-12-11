/* SDK-free ARM64 release runner using public AppKit/Flutter APIs.
 * No Darling patches, diagnostic entrypoint, synthetic input, or timed exit.
 * The official Flutter release framework and production Dart app are unchanged.
 */
typedef unsigned long NSUInteger;
typedef signed char BOOL;
typedef struct { double x, y; } NSPoint;
typedef struct { double width, height; } NSSize;
typedef struct { NSPoint origin; NSSize size; } NSRect;
@interface NSObject
+ (id)alloc;
+ (id)new;
- (id)init;
- (void)dealloc;
- (oneway void)release;
@end
@interface NSString : NSObject @end
@interface NSAutoreleasePool : NSObject
- (void)drain;
@end
@interface NSView : NSObject
- (void)setFrame:(NSRect)frame;
@end
@interface NSViewController : NSObject
- (NSView *)view;
@end
@interface NSWindow : NSObject
- (id)initWithContentRect:(NSRect)rect styleMask:(NSUInteger)mask backing:(NSUInteger)backing defer:(BOOL)defer;
- (void)setTitle:(NSString *)title;
- (void)setContentViewController:(NSViewController *)controller;
- (void)setContentSize:(NSSize)size;
- (void)makeKeyAndOrderFront:(id)sender;
- (void)setReleasedWhenClosed:(BOOL)release;
@end
@interface NSMenu : NSObject
- (id)initWithTitle:(NSString *)title;
- (void)addItem:(id)item;
@end
@interface NSMenuItem : NSObject
- (id)initWithTitle:(NSString *)title action:(SEL)action keyEquivalent:(NSString *)key;
- (void)setSubmenu:(NSMenu *)menu;
@end
@interface NSApplication : NSObject
+ (id)sharedApplication;
- (BOOL)setActivationPolicy:(long)policy;
- (void)setDelegate:(id)delegate;
- (void)setMainMenu:(NSMenu *)menu;
- (void)activateIgnoringOtherApps:(BOOL)flag;
- (void)run;
- (void)terminate:(id)sender;
@end
@interface FlutterViewController : NSViewController
- (id)initWithProject:(id)project;
@end
@interface FOSSReleaseDelegate : NSObject {
    NSWindow *_window;
    FlutterViewController *_controller;
}
- (void)applicationDidFinishLaunching:(id)notification;
- (BOOL)applicationShouldTerminateAfterLastWindowClosed:(id)sender;
@end
@implementation FOSSReleaseDelegate
- (void)applicationDidFinishLaunching:(id)notification {
    (void)notification;
    _controller = [[FlutterViewController alloc] initWithProject:(id)0];
    NSRect frame = {{80,80},{960,640}};
    _window = [[NSWindow alloc] initWithContentRect:frame styleMask:15 backing:2 defer:0];
    [_window setReleasedWhenClosed:0];
    [_window setTitle:@"foss-rdp"];
    [_window setContentViewController:_controller];
    [_window setContentSize:frame.size];
    NSRect content = {{0,0},frame.size};
    [[_controller view] setFrame:content];
    [_window makeKeyAndOrderFront:(id)0];
    [[NSApplication sharedApplication] activateIgnoringOtherApps:1];
}
- (BOOL)applicationShouldTerminateAfterLastWindowClosed:(id)sender {
    (void)sender;
    return 1;
}
- (void)dealloc {
    [_window release];
    [_controller release];
    [super dealloc];
}
@end
int main(void) {
    NSAutoreleasePool *pool = [NSAutoreleasePool new];
    NSApplication *app = [NSApplication sharedApplication];
    [app setActivationPolicy:0];
    FOSSReleaseDelegate *delegate = [FOSSReleaseDelegate new];
    [app setDelegate:delegate];
    NSMenu *bar = [[NSMenu alloc] initWithTitle:@""];
    NSMenu *menu = [[NSMenu alloc] initWithTitle:@"foss-rdp"];
    NSMenuItem *root = [[NSMenuItem alloc] initWithTitle:@"foss-rdp" action:(SEL)0 keyEquivalent:@""];
    NSMenuItem *quit = [[NSMenuItem alloc] initWithTitle:@"Quit foss-rdp" action:@selector(terminate:) keyEquivalent:@"q"];
    [menu addItem:quit]; [root setSubmenu:menu]; [bar addItem:root];
    [app setMainMenu:bar];
    [app run];
    [quit release]; [root release]; [menu release]; [bar release];
    [delegate release]; [pool drain];
    return 0;
}
