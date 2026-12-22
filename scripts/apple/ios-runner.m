// Production UIKit host. No diagnostic entrypoint, synthetic input or timed exit.
#import <UIKit/UIKit.h>
#import <Flutter/Flutter.h>

static const NSUInteger TextLimit = 64 * 1024;
static const NSUInteger PngLimit = 4 * 1024 * 1024;

static NSData *clipboardData(id value) {
    if ([value isKindOfClass:[NSData class]]) return value;
    if ([value isKindOfClass:[NSString class]]) return [value dataUsingEncoding:NSUTF8StringEncoding];
    return nil;
}

static FlutterStandardTypedData *readClipboard(void) {
    if ([UIApplication sharedApplication].applicationState != UIApplicationStateActive) return nil;
    NSDictionary *item = [UIPasteboard generalPasteboard].items.firstObject;
    NSData *png = clipboardData(item[@"public.png"]);
    NSMutableData *packed = [NSMutableData data];
    if (png.length > 0 && png.length <= PngLimit) {
        uint8_t kind = 2;
        [packed appendBytes:&kind length:1];
        [packed appendData:png];
    } else {
        NSData *text = clipboardData(item[@"public.utf8-plain-text"] ?: item[@"public.text"]);
        NSData *html = clipboardData(item[@"public.html"]);
        if (text && text.length <= TextLimit) {
            uint8_t kind = 1;
            uint32_t length = CFSwapInt32HostToBig((uint32_t)text.length);
            [packed appendBytes:&kind length:1];
            [packed appendBytes:&length length:4];
            [packed appendData:text];
            if (html && html.length <= TextLimit) [packed appendData:html];
        }
    }
    return [FlutterStandardTypedData typedDataWithBytes:packed];
}

static BOOL writeClipboard(NSData *packed) {
    if ([UIApplication sharedApplication].applicationState != UIApplicationStateActive ||
        packed.length < 2) return NO;
    const uint8_t *bytes = packed.bytes;
    UIPasteboard *pasteboard = [UIPasteboard generalPasteboard];
    if (bytes[0] == 2 && packed.length - 1 <= PngLimit) {
        NSData *png = [packed subdataWithRange:NSMakeRange(1, packed.length - 1)];
        pasteboard.items = @[@{@"public.png": png}];
        return YES;
    }
    if (bytes[0] != 1 || packed.length < 5) return NO;
    NSUInteger size = ((NSUInteger)bytes[1] << 24) | ((NSUInteger)bytes[2] << 16) |
                      ((NSUInteger)bytes[3] << 8) | bytes[4];
    if (size > TextLimit || size > packed.length - 5) return NO;
    NSUInteger htmlSize = packed.length - 5 - size;
    if (htmlSize > TextLimit) return NO;
    NSString *text = [[NSString alloc] initWithBytes:bytes + 5 length:size encoding:NSUTF8StringEncoding];
    if (!text) return NO;
    NSMutableDictionary *item = [NSMutableDictionary dictionaryWithObject:text forKey:@"public.utf8-plain-text"];
    if (htmlSize != 0) item[@"public.html"] = [packed subdataWithRange:NSMakeRange(5 + size, htmlSize)];
    pasteboard.items = @[item];
    return YES;
}

@interface FOSSAppDelegate : FlutterAppDelegate
@end

@implementation FOSSAppDelegate
- (BOOL)application:(UIApplication *)application
    didFinishLaunchingWithOptions:(NSDictionary *)launchOptions {
    FlutterViewController *controller = [[FlutterViewController alloc]
        initWithProject:nil nibName:nil bundle:nil];
    FlutterMethodChannel *clipboard = [FlutterMethodChannel
        methodChannelWithName:@"foss_rdp/clipboard" binaryMessenger:controller.binaryMessenger];
    [clipboard setMethodCallHandler:^(FlutterMethodCall *call, FlutterResult result) {
        if ([call.method isEqualToString:@"available"]) {
            result(@YES);
        } else if ([call.method isEqualToString:@"read"]) {
            result(readClipboard());
        } else if ([call.method isEqualToString:@"write"] &&
                   [call.arguments isKindOfClass:[FlutterStandardTypedData class]]) {
            result(@(writeClipboard(((FlutterStandardTypedData *)call.arguments).data)));
        } else {
            result(FlutterMethodNotImplemented);
        }
    }];
    self.window = [[UIWindow alloc] initWithFrame:[UIScreen mainScreen].bounds];
    self.window.rootViewController = controller;
    [self.window makeKeyAndVisible];
    return [super application:application didFinishLaunchingWithOptions:launchOptions];
}
@end

int main(int argc, char *argv[]) {
    @autoreleasepool {
        return UIApplicationMain(argc, argv, nil, NSStringFromClass([FOSSAppDelegate class]));
    }
}
