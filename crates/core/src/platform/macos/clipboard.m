#if __has_include(<AppKit/AppKit.h>)
#import <AppKit/AppKit.h>
#else
// The Linux Apple build has a Darwin C sysroot but no framework headers.
// Declare only the public Objective-C selectors used below; the symbols
// themselves come from the real AppKit and Foundation at link time.
typedef unsigned long NSUInteger;
typedef long NSInteger;
#if __OBJC_BOOL_IS_BOOL
typedef _Bool BOOL;
#else
typedef signed char BOOL;
#endif
typedef unsigned long NSStringEncoding;
#define NSUTF8StringEncoding ((NSStringEncoding)4)
#define NO ((BOOL)0)
#define nil ((id)0)
@interface NSObject
+ (instancetype)alloc;
- (instancetype)init;
@end
@interface NSData : NSObject
+ (instancetype)dataWithBytes:(const void *)bytes length:(NSUInteger)length;
@property(readonly) const void *bytes;
@property(readonly) NSUInteger length;
@end
@interface NSString : NSObject
- (instancetype)initWithBytes:(const void *)bytes
                         length:(NSUInteger)length
                       encoding:(NSStringEncoding)encoding;
- (NSUInteger)lengthOfBytesUsingEncoding:(NSStringEncoding)encoding;
- (NSData *)dataUsingEncoding:(NSStringEncoding)encoding allowLossyConversion:(BOOL)lossy;
@end
@interface NSArray<__covariant ObjectType> : NSObject
+ (instancetype)arrayWithObjects:(const id [])objects count:(NSUInteger)count;
@property(readonly) ObjectType firstObject;
@end
typedef NSString *NSPasteboardType;
@interface NSPasteboardItem : NSObject
- (BOOL)setString:(NSString *)text forType:(NSPasteboardType)type;
- (NSString *)stringForType:(NSPasteboardType)type;
- (BOOL)setData:(NSData *)data forType:(NSPasteboardType)type;
- (NSData *)dataForType:(NSPasteboardType)type;
@end
@interface NSPasteboard : NSObject
+ (instancetype)generalPasteboard;
@property(readonly) NSInteger changeCount;
@property(readonly) NSArray<NSPasteboardItem *> *pasteboardItems;
- (NSInteger)clearContents;
- (BOOL)writeObjects:(NSArray *)objects;
@end
#endif
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <string.h>

// A negative return reports unavailable, non-text, or oversized clipboard.
ptrdiff_t frdp_macos_clipboard_read(uint8_t *out, size_t capacity) {
    @autoreleasepool {
        NSPasteboardItem *item = [NSPasteboard generalPasteboard].pasteboardItems.firstObject;
        NSString *text = [item stringForType:@"public.utf8-plain-text"];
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
        if (![item setString:text forType:@"public.utf8-plain-text"]) {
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
        NSPasteboardType type = image ? @"public.png" : @"public.html";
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
        NSPasteboardType type = image ? @"public.png" : @"public.html";
        if (!image) {
            NSString *text = [[NSString alloc] initWithBytes:fallback
                                                       length:fallback_length
                                                     encoding:NSUTF8StringEncoding];
            if (text == nil || ![item setString:text forType:@"public.utf8-plain-text"]) {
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
