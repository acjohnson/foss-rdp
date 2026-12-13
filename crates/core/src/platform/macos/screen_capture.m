/* Runtime-loaded ScreenCaptureKit, using public macOS 12.3/13 API selectors.
 * Kept buildable with the build-only 11.3 SDK. No private API and no microphone.
 * Framework absence is a reported backend error, never simulated capture. */
#import <Foundation/Foundation.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <CoreGraphics/CoreGraphics.h>
#import <AudioToolbox/AudioToolbox.h>
#import <dispatch/dispatch.h>
#include <dlfcn.h>
#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <stdatomic.h>

extern int foss_sck_pcm_to_s16le(const float *, const float *, size_t, int, uint8_t *, size_t);

@class SCStream, SCDisplay, SCContentFilter, SCStreamConfiguration;
@interface SCDisplay : NSObject
@property(readonly) uint32_t displayID;
@property(readonly) NSInteger width;
@property(readonly) NSInteger height;
@end
@interface SCShareableContent : NSObject
@property(readonly) NSArray<SCDisplay *> *displays;
+ (void)getShareableContentExcludingDesktopWindows:(BOOL)exclude onScreenWindowsOnly:(BOOL)only completionHandler:(void (^)(SCShareableContent *, NSError *))handler;
@end
@interface SCContentFilter : NSObject
- (instancetype)initWithDisplay:(SCDisplay *)display excludingWindows:(NSArray *)windows;
@end
@interface SCStreamConfiguration : NSObject
@property size_t width;
@property size_t height;
@property OSType pixelFormat;
@property CMTime minimumFrameInterval;
@property NSInteger queueDepth;
@property BOOL showsCursor;
@property BOOL capturesAudio;
@property BOOL excludesCurrentProcessAudio;
@property NSInteger sampleRate;
@property NSInteger channelCount;
@end
@protocol SCStreamOutput <NSObject>
- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)sample ofType:(NSInteger)type;
@end
@protocol SCStreamDelegate <NSObject>
- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error;
@end
@interface SCStream : NSObject
- (instancetype)initWithFilter:(SCContentFilter *)filter configuration:(SCStreamConfiguration *)configuration delegate:(id<SCStreamDelegate>)delegate;
- (BOOL)addStreamOutput:(id<SCStreamOutput>)output type:(NSInteger)type sampleHandlerQueue:(dispatch_queue_t)queue error:(NSError **)error;
- (BOOL)removeStreamOutput:(id<SCStreamOutput>)output type:(NSInteger)type error:(NSError **)error;
- (void)startCaptureWithCompletionHandler:(void (^)(NSError *))handler;
- (void)stopCaptureWithCompletionHandler:(void (^)(NSError *))handler;
@end

static atomic_int terminalTimeout;
static void *framework;
uint64_t foss_sck_clock_us(void) { return (uint64_t)([NSProcessInfo processInfo].systemUptime * 1000000.0); }
static const CFStringRef *frameStatusKey;
static BOOL loadFramework(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        framework = dlopen("/System/Library/Frameworks/ScreenCaptureKit.framework/ScreenCaptureKit", RTLD_LAZY | RTLD_LOCAL);
        if (framework) frameStatusKey = dlsym(framework, "SCStreamFrameInfoStatus");
    });
    return framework && frameStatusKey && NSClassFromString(@"SCStream");
}
@interface FOSSCapture : NSObject <SCStreamOutput, SCStreamDelegate>
@property(strong) SCStream *stream;
@property(strong) NSCondition *condition;
@property(strong) NSMutableData *video;
@property(strong) NSMutableData *audio;
@property uint32_t width;
@property uint32_t height;
@property BOOL failed;
@property BOOL closing;
@property BOOL audioOnly;
@property uint64_t generation;
@property uint64_t activity;
@end
@implementation FOSSCapture
- (instancetype)init {
    if ((self = [super init])) {
        _condition = [NSCondition new];
        _audio = [NSMutableData new];
    }
    return self;
}
- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    (void)stream; (void)error;
    [_condition lock]; _failed = YES; [_condition broadcast]; [_condition unlock];
}
- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)sample ofType:(NSInteger)type {
    (void)stream;
    @autoreleasepool {
        if (!CMSampleBufferIsValid(sample) || !CMSampleBufferDataIsReady(sample)) return;
        [_condition lock];
        BOOL closing = _closing;
        [_condition unlock];
        if (closing) return;
        if (type == 0 && !_audioOnly) {
            CFArrayRef attachments = CMSampleBufferGetSampleAttachmentsArray(sample, false);
            if (!attachments || CFArrayGetCount(attachments) == 0) return;
            NSDictionary *info = (__bridge NSDictionary *)CFArrayGetValueAtIndex(attachments, 0);
            NSNumber *status = info[(__bridge NSString *)*frameStatusKey];
            if (!status) return;
            if (status.integerValue == 1) { /* idle: current pixels are unchanged */
                [_condition lock]; _activity = foss_sck_clock_us(); [_condition signal]; [_condition unlock]; return;
            }
            if (status.integerValue == 2 || status.integerValue == 3 || status.integerValue == 5) {
                [_condition lock]; _failed = YES; [_condition broadcast]; [_condition unlock]; return;
            }
            if (status.integerValue != 0) return; /* complete frames only */
            CVPixelBufferRef image = CMSampleBufferGetImageBuffer(sample);
            if (!image || CVPixelBufferGetPixelFormatType(image) != kCVPixelFormatType_32BGRA) return;
            size_t w = CVPixelBufferGetWidth(image), h = CVPixelBufferGetHeight(image);
            if (!w || !h || w > 16384 || h > 16384 || w * h > 512 * 1024 * 1024 / 4) return;
            if (CVPixelBufferLockBaseAddress(image, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) return;
            const uint8_t *base = CVPixelBufferGetBaseAddress(image);
            size_t stride = CVPixelBufferGetBytesPerRow(image);
            NSMutableData *pixels = nil;
            if (base && stride >= w * 4) {
                pixels = [NSMutableData dataWithLength:w * h * 4];
                for (size_t y = 0; y < h; ++y) memcpy((uint8_t *)pixels.mutableBytes + y * w * 4, base + y * stride, w * 4);
            }
            CVPixelBufferUnlockBaseAddress(image, kCVPixelBufferLock_ReadOnly);
            if (pixels) {
                [_condition lock];
                if (!_closing) { _video = pixels; _width = (uint32_t)w; _height = (uint32_t)h; ++_generation; _activity = foss_sck_clock_us(); [_condition signal]; }
                [_condition unlock];
            }
        } else if (type == 1 && _audioOnly) {
            CMAudioFormatDescriptionRef description = CMSampleBufferGetFormatDescription(sample);
            const AudioStreamBasicDescription *format = description ? CMAudioFormatDescriptionGetStreamBasicDescription(description) : NULL;
            if (!format || format->mFormatID != kAudioFormatLinearPCM || format->mSampleRate != 48000 ||
                format->mChannelsPerFrame != 2 || format->mBitsPerChannel != 32 ||
                !(format->mFormatFlags & kAudioFormatFlagIsFloat) || (format->mFormatFlags & kAudioFormatFlagIsBigEndian)) {
                [_condition lock]; _failed = YES; [_condition unlock]; return;
            }
            struct { AudioBufferList list; AudioBuffer extra; } storage = {0};
            CMBlockBufferRef block = NULL;
            OSStatus result = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(sample, NULL,
                &storage.list, sizeof(storage), NULL, NULL, 0, &block);
            if (result) { [_condition lock]; _failed = YES; [_condition unlock]; return; }
            BOOL planar = (format->mFormatFlags & kAudioFormatFlagIsNonInterleaved) != 0;
            AudioBufferList *list = &storage.list;
            CMItemCount count = CMSampleBufferGetNumSamples(sample);
            if (count > 0 && count <= 48000 && format->mBytesPerFrame == (planar ? 4u : 8u) && list->mNumberBuffers == (planar ? 2u : 1u)) {
                BOOL valid = YES;
                for (UInt32 i = 0; i < list->mNumberBuffers; ++i)
                    valid &= list->mBuffers[i].mData && list->mBuffers[i].mDataByteSize >= (uint64_t)count * sizeof(float) * (planar ? 1 : 2);
                if (valid) {
                    NSMutableData *pcm = [NSMutableData dataWithLength:(NSUInteger)count * 4];
                    if (foss_sck_pcm_to_s16le(list->mBuffers[0].mData,
                        planar ? list->mBuffers[1].mData : NULL, (size_t)count, planar,
                        pcm.mutableBytes, pcm.length)) { if (block) CFRelease(block); return; }
                    [_condition lock];
                    if (!_closing) {
                        /* At most one second; discard only whole stereo frames. */
                        if (_audio.length + pcm.length > 192000) [_audio setLength:0];
                        [_audio appendData:pcm];
                    }
                    [_condition unlock];
                } else { [_condition lock]; _failed = YES; [_condition unlock]; }
            } else if (count != 0) { [_condition lock]; _failed = YES; [_condition unlock]; }
            if (block) CFRelease(block);
        }
    }
}
@end

static void closeCapture(FOSSCapture *capture) {
    [capture.condition lock]; capture.closing = YES; capture.video = nil; [capture.audio setLength:0]; [capture.condition broadcast]; [capture.condition unlock];
    SCStream *stream = capture.stream;
    if (!stream) return;
    dispatch_semaphore_t stopped = dispatch_semaphore_create(0);
    /* The completion owns capture even if a broken runtime exceeds the deadline.
     * Detach the external handle now; never let a callback see freed Rust memory. */
    [stream stopCaptureWithCompletionHandler:^(NSError *error) {
        (void)error;
        NSError *ignored = nil;
        [stream removeStreamOutput:capture type:capture.audioOnly ? 1 : 0 error:&ignored];
        capture.stream = nil;
        dispatch_semaphore_signal(stopped);
    }];
    if (dispatch_semaphore_wait(stopped, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC))) atomic_store(&terminalTimeout, 1);
}
void *foss_sck_open(uint32_t displayID, int audio) {
    @autoreleasepool {
        if (atomic_load(&terminalTimeout) || !loadFramework()) return NULL;
        if (audio && ![[NSProcessInfo processInfo] isOperatingSystemAtLeastVersion:(NSOperatingSystemVersion){13,0,0}]) return NULL;
        __block SCShareableContent *content = nil;
        dispatch_semaphore_t fetched = dispatch_semaphore_create(0);
        [(id)NSClassFromString(@"SCShareableContent") getShareableContentExcludingDesktopWindows:NO onScreenWindowsOnly:YES completionHandler:^(SCShareableContent *value, NSError *error) {
            if (!error) content = value;
            dispatch_semaphore_signal(fetched);
        }];
        if (dispatch_semaphore_wait(fetched, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC))) { atomic_store(&terminalTimeout, 1); return NULL; }
        if (!content) return NULL;
        SCDisplay *display = nil;
        for (SCDisplay *candidate in content.displays) if (candidate.displayID == displayID) { display = candidate; break; }
        if (!display || display.width <= 0 || display.height <= 0 || display.width > 16384 || display.height > 16384) return NULL;
        SCContentFilter *filter = [[NSClassFromString(@"SCContentFilter") alloc] initWithDisplay:display excludingWindows:@[]];
        SCStreamConfiguration *config = [NSClassFromString(@"SCStreamConfiguration") new];
        config.width = CGDisplayPixelsWide(displayID); config.height = CGDisplayPixelsHigh(displayID);
        if (!config.width || !config.height || config.width > 16384 || config.height > 16384 || config.width * config.height > 512 * 1024 * 1024 / 4) return NULL;
        config.pixelFormat = kCVPixelFormatType_32BGRA; config.queueDepth = 3;
        config.minimumFrameInterval = CMTimeMake(1, 30); config.showsCursor = YES;
        if (audio) { config.capturesAudio = YES; config.sampleRate = 48000; config.channelCount = 2; config.excludesCurrentProcessAudio = YES; }
        FOSSCapture *capture = [FOSSCapture new];
        capture.audioOnly = audio != 0;
        capture.stream = [[NSClassFromString(@"SCStream") alloc] initWithFilter:filter configuration:config delegate:capture];
        NSError *error = nil;
        dispatch_queue_t queue = dispatch_queue_create("io.github.foss-rdp.sck", DISPATCH_QUEUE_SERIAL);
        if (!capture.stream) return NULL;
        if (![capture.stream addStreamOutput:capture type:audio ? 1 : 0 sampleHandlerQueue:queue error:&error]) {
            /* No capture was started; break ownership even if the runtime
             * retains its delegate. A rejected audio output must not leak a
             * capture/stream cycle on each negotiation attempt. */
            capture.stream = nil;
            return NULL;
        }
        dispatch_semaphore_t started = dispatch_semaphore_create(0);
        __block BOOL success = NO;
        [capture.stream startCaptureWithCompletionHandler:^(NSError *failure) { success = !failure; dispatch_semaphore_signal(started); }];
        if (dispatch_semaphore_wait(started, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC))) { atomic_store(&terminalTimeout, 1); closeCapture(capture); return NULL; }
        if (!success) { closeCapture(capture); return NULL; }
        return (__bridge_retained void *)capture;
    }
}
int foss_sck_video(void *handle, uint64_t previous, int force, uint32_t timeout,
                   uint8_t **pixels, uint32_t *width, uint32_t *height, size_t *length,
                   uint64_t *generation, uint64_t *timestamp) {
    @autoreleasepool {
        FOSSCapture *capture = (__bridge FOSSCapture *)handle;
        [capture.condition lock];
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:(double)MIN(timeout, 5000u) / 1000.0];
        while (!capture.failed && !capture.closing &&
               (!capture.video || (!force && capture.generation == previous)))
            if (![capture.condition waitUntilDate:deadline]) break;
        int result = capture.failed || capture.closing ? -1 : 0;
        if (!result && capture.video && (force || capture.generation != previous)) {
            *length = capture.video.length;
            *pixels = malloc(*length);
            if (*pixels) {
                memcpy(*pixels, capture.video.bytes, *length);
                *width = capture.width; *height = capture.height;
                *generation = capture.generation; *timestamp = capture.activity;
                result = 1;
            } else result = -1;
        }
        [capture.condition unlock];
        return result;
    }
}

int foss_sck_audio(void *handle, uint8_t *packet) {
    @autoreleasepool {
        FOSSCapture *capture = (__bridge FOSSCapture *)handle;
        [capture.condition lock];
        int result = capture.failed || capture.closing ? -1 : 0;
        if (!result && capture.audio.length >= 3840) {
            memcpy(packet, capture.audio.bytes, 3840);
            [capture.audio replaceBytesInRange:NSMakeRange(0, 3840) withBytes:NULL length:0];
            result = 1;
        }
        [capture.condition unlock];
        return result;
    }
}
void foss_sck_free(void *pixels) { free(pixels); }
void foss_sck_close(void *handle) {
    @autoreleasepool { FOSSCapture *capture = CFBridgingRelease(handle); closeCapture(capture); }
}

int foss_sck_available(int audio) {
    @autoreleasepool {
        return !atomic_load(&terminalTimeout) && loadFramework() && (!audio || [[NSProcessInfo processInfo] isOperatingSystemAtLeastVersion:(NSOperatingSystemVersion){13,0,0}]);
    }
}
