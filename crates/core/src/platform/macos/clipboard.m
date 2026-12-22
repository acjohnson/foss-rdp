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

ptrdiff_t frdp_macos_clipboard_change_count(void) {
    @autoreleasepool {
        return (ptrdiff_t)[NSPasteboard generalPasteboard].changeCount;
    }
}

ptrdiff_t frdp_macos_clipboard_read_rich(bool image, uint8_t *out, size_t capacity) {
    @autoreleasepool {
        NSPasteboardItem *item = [NSPasteboard generalPasteboard].pasteboardItems.firstObject;
        NSPasteboardType type = image ? NSPasteboardTypePNG : NSPasteboardTypeHTML;
        NSData *data = [item dataForType:type];
        if (data == nil || data.length > capacity) {
            return -1;
        }
        if (data.length != 0) {
            memcpy(out, data.bytes, data.length);
        }
        return (ptrdiff_t)data.length;
    }
}

bool frdp_macos_clipboard_write_rich(bool image, const uint8_t *bytes, size_t length,
                                    const uint8_t *fallback, size_t fallback_length) {
    @autoreleasepool {
        NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
        NSPasteboardType type = image ? NSPasteboardTypePNG : NSPasteboardTypeHTML;
        if (!image) {
            NSString *text = [[NSString alloc] initWithBytes:fallback
                                                       length:fallback_length
                                                     encoding:NSUTF8StringEncoding];
            if (text == nil || ![item setString:text forType:NSPasteboardTypeString]) {
                return false;
            }
        }
        NSData *data = [NSData dataWithBytes:bytes length:length];
        if (![item setData:data forType:type]) {
            return false;
        }
        NSPasteboard *pasteboard = [NSPasteboard generalPasteboard];
        [pasteboard clearContents];
        return [pasteboard writeObjects:@[item]];
    }
}
