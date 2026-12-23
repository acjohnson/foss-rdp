// Production UIKit host. No diagnostic entrypoint, synthetic input or timed exit.
#import <UIKit/UIKit.h>
#import <Flutter/Flutter.h>

#include "clipboard-packet.h"

static BOOL clipboardFocused(void) {
    return [UIApplication sharedApplication].applicationState == UIApplicationStateActive;
}

static NSData *clipboardData(id value) {
    if ([value isKindOfClass:[NSData class]]) return value;
    if ([value isKindOfClass:[NSString class]]) return [value dataUsingEncoding:NSUTF8StringEncoding];
    return nil;
}

static FlutterStandardTypedData *readClipboard(void) {
    if (!clipboardFocused()) return nil;
    NSDictionary *item = [UIPasteboard generalPasteboard].items.firstObject;
    NSData *png = clipboardData(item[@"public.png"]);
    NSMutableData *packed = [NSMutableData data];
    if (png.length > 0 && png.length <= FRDP_PNG_LIMIT) {
        uint8_t kind = FRDP_PNG;
        [packed appendBytes:&kind length:1];
        [packed appendData:png];
    } else {
        NSData *text = clipboardData(item[@"public.utf8-plain-text"]) ?:
                       clipboardData(item[@"public.plain-text"]) ?:
                       clipboardData(item[@"public.text"]);
        NSData *html = clipboardData(item[@"public.html"]);
        if (text && text.length <= FRDP_TEXT_LIMIT) {
            uint8_t header[FRDP_TEXT_HEADER];
            frdp_clipboard_text_header(header, (uint32_t)text.length);
            [packed appendBytes:header length:sizeof(header)];
            [packed appendData:text];
            if (html && html.length <= FRDP_TEXT_LIMIT) [packed appendData:html];
        }
    }
    return packed.length ? [FlutterStandardTypedData typedDataWithBytes:packed] : nil;
}

static BOOL writeClipboard(NSData *packed) {
    FrdpClipboardPacket packet;
    if (!clipboardFocused() || !frdp_clipboard_packet(packed.bytes, packed.length, &packet)) return NO;
    UIPasteboard *pasteboard = [UIPasteboard generalPasteboard];
    if (packet.kind == FRDP_PNG) {
        NSData *png = [packed subdataWithRange:NSMakeRange(packet.first_offset, packet.first_size)];
        pasteboard.items = @[@{@"public.png": png}];
        return YES;
    }
    const uint8_t *bytes = packed.bytes;
    NSString *text = [[NSString alloc] initWithBytes:bytes + packet.first_offset
                                              length:packet.first_size encoding:NSUTF8StringEncoding];
    if (!text) return NO;
    NSMutableDictionary *item = [NSMutableDictionary dictionaryWithObject:text forKey:@"public.utf8-plain-text"];
    if (packet.html_size != 0) {
        item[@"public.html"] = [packed subdataWithRange:NSMakeRange(
            packet.first_offset + packet.first_size, packet.html_size)];
    }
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
        } else if ([call.method isEqualToString:@"focused"]) {
            result(@(clipboardFocused()));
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
