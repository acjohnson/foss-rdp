#import <AppKit/AppKit.h>
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <string.h>

// A negative return reports unavailable, non-text, or oversized clipboard.
ptrdiff_t frdp_macos_clipboard_read(uint8_t *out, size_t capacity) {
    @autoreleasepool {
        NSString *text = [[NSPasteboard generalPasteboard] stringForType:NSPasteboardTypeString];
        if (text == nil || [text lengthOfBytesUsingEncoding:NSUTF8StringEncoding] > capacity) {
            return -1;
        }
        NSData *utf8 = [text dataUsingEncoding:NSUTF8StringEncoding allowLossyConversion:NO];
        if (utf8 == nil || utf8.length > capacity) {
            return -1;
        }
        if (utf8.length != 0) {
            memcpy(out, utf8.bytes, utf8.length);
        }
        return (ptrdiff_t)utf8.length;
    }
}

bool frdp_macos_clipboard_write(const uint8_t *bytes, size_t length) {
    @autoreleasepool {
        NSString *text = [[NSString alloc] initWithBytes:bytes length:length encoding:NSUTF8StringEncoding];
        if (text == nil) {
            return false;
        }
        NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
        if (![item setString:text forType:NSPasteboardTypeString]) {
            return false;
        }
        NSPasteboard *pasteboard = [NSPasteboard generalPasteboard];
        [pasteboard clearContents];
        return [pasteboard writeObjects:@[item]];
    }
}
