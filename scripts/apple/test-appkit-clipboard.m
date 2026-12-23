#import <AppKit/AppKit.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

static NSString * const Plain = @"Clipboard 日本語 📝";
static NSString * const Html = @"<b>Clipboard 日本語 📝</b>";
static NSString * const Png = @"iVBORw0KGgoAAAANSUhEUgAAAAMAAAABCAYAAAAb4BS0AAAAFUlEQVR4nGPgEpH7/5/hf0O0iCcDAB4wBHIwTSooAAAAAElFTkSuQmCC";

#ifdef TEST_PRODUCTION_BRIDGE
extern ptrdiff_t frdp_macos_clipboard_read(uint8_t *, size_t);
extern ptrdiff_t frdp_macos_clipboard_read_rich(bool, uint8_t *, size_t);
extern bool frdp_macos_clipboard_write_rich(bool, const uint8_t *, size_t, const uint8_t *, size_t);
#endif

static BOOL equalBytes(NSData *data, ptrdiff_t length, const uint8_t *bytes) {
    return length >= 0 && data.length == (NSUInteger)length && !memcmp(data.bytes, bytes, data.length);
}

int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc != 3 || (strcmp(argv[1], "copy") && strcmp(argv[1], "paste")) ||
            (strcmp(argv[2], "png") && strcmp(argv[2], "html"))) return 2;
        BOOL copy = strcmp(argv[1], "copy") == 0;
        BOOL image = strcmp(argv[2], "png") == 0;
        NSData *bytes = image ? [[NSData alloc] initWithBase64EncodedString:Png options:0] :
                               [Html dataUsingEncoding:NSUTF8StringEncoding];
        BOOL passed = NO;
#ifdef TEST_PRODUCTION_BRIDGE
        NSData *fallback = [Plain dataUsingEncoding:NSUTF8StringEncoding];
        if (copy) {
            passed = frdp_macos_clipboard_write_rich(image, bytes.bytes, bytes.length,
                                                   fallback.bytes, fallback.length);
        } else {
            uint8_t data[512];
            ptrdiff_t count = frdp_macos_clipboard_read_rich(image, data, sizeof(data));
            passed = equalBytes(bytes, count, data) && frdp_macos_clipboard_read_rich(image, data, 1) < 0;
            if (!image) {
                count = frdp_macos_clipboard_read(data, sizeof(data));
                passed = passed && equalBytes(fallback, count, data);
            }
        }
#else
        NSPasteboard *pasteboard = [NSPasteboard generalPasteboard];
        NSPasteboardType type = image ? NSPasteboardTypePNG : NSPasteboardTypeHTML;
        if (copy) {
            NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
            if (![item setData:bytes forType:type] ||
                (!image && ![item setString:Plain forType:NSPasteboardTypeString])) return 1;
            [pasteboard clearContents];
            passed = [pasteboard writeObjects:@[item]];
        } else {
            NSPasteboardItem *item = pasteboard.pasteboardItems.firstObject;
            NSData *actual = [item dataForType:type];
            passed = actual && equalBytes(bytes, (ptrdiff_t)actual.length, actual.bytes);
            if (image) {
                NSBitmapImageRep *bitmap = passed ? [NSBitmapImageRep imageRepWithData:actual] : nil;
                passed = bitmap.pixelsWide == 3 && bitmap.pixelsHigh == 1 && bitmap.hasAlpha;
                // Exact bytes verified above include straight RGBA at alpha zero.
            } else {
                passed = passed && [[item stringForType:NSPasteboardTypeString] isEqualToString:Plain];
            }
        }
#endif
        if (!passed) fprintf(stderr, "AppKit clipboard %s %s failed\n", argv[1], argv[2]);
        return passed ? 0 : 1;
    }
}
