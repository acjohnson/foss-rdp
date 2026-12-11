/* Small, SDK-free ABI declaration subset for the x86_64 Darling experiment.
 * Types/selectors correspond to darling-metal's public Metal headers, pinned
 * with the runtime by install-darling.sh. Not a general-purpose Apple SDK.
 */
#ifndef FOSS_METAL_RESIZE_API_H
#define FOSS_METAL_RESIZE_API_H
typedef __SIZE_TYPE__ NSUInteger;
typedef signed char BOOL;
typedef struct { NSUInteger width, height, depth; } MTLSize;
typedef struct { NSUInteger x, y, z; } MTLOrigin;
typedef struct { MTLOrigin origin; MTLSize size; } MTLRegion;
enum { FRDPRGBA8Unorm = 70, FRDPBGRA8Unorm = 80 };
@interface NSObject
+ (id)alloc;
+ (id)new;
- (id)init;
- (id)retain;
- (oneway void)release;
- (void)dealloc;
@end
@interface NSString : NSObject
- (const char *)UTF8String;
@end
@interface NSException : NSObject
+ (void)raise:(NSString *)name format:(NSString *)format, ...;
- (NSString *)name;
- (NSString *)reason;
@end
@interface NSAutoreleasePool : NSObject
- (void)drain;
@end
@interface MPSKernel : NSObject @end
@interface MPSUnaryImageKernel : MPSKernel @end
@protocol FRDPTexture
- (NSUInteger)width;
- (NSUInteger)height;
- (NSUInteger)depth;
- (NSUInteger)arrayLength;
- (NSUInteger)sampleCount;
- (NSUInteger)textureType;
- (NSUInteger)pixelFormat;
- (NSUInteger)usage;
- (id)device;
- (void)replaceRegion:(MTLRegion)region mipmapLevel:(NSUInteger)level withBytes:(const void *)bytes bytesPerRow:(NSUInteger)row;
- (void)getBytes:(void *)bytes bytesPerRow:(NSUInteger)row fromRegion:(MTLRegion)region mipmapLevel:(NSUInteger)level;
@end
@protocol FRDPPipeline
- (NSUInteger)maxTotalThreadsPerThreadgroup;
@end
@protocol FRDPLibrary
- (id)newFunctionWithName:(NSString *)name;
@end
@protocol FRDPComputeEncoder
- (void)setComputePipelineState:(id)pipeline;
- (void)setTexture:(id)texture atIndex:(NSUInteger)index;
- (void)dispatchThreadgroups:(MTLSize)groups threadsPerThreadgroup:(MTLSize)threads;
- (void)endEncoding;
@end
@protocol FRDPBlitEncoder
- (void)copyFromTexture:(id)source sourceSlice:(NSUInteger)sourceSlice sourceLevel:(NSUInteger)sourceLevel sourceOrigin:(MTLOrigin)sourceOrigin sourceSize:(MTLSize)sourceSize toTexture:(id)destination destinationSlice:(NSUInteger)destinationSlice destinationLevel:(NSUInteger)destinationLevel destinationOrigin:(MTLOrigin)destinationOrigin;
- (void)endEncoding;
@end
@protocol FRDPCommandBuffer
- (id)device;
- (id<FRDPComputeEncoder>)computeCommandEncoder;
- (id<FRDPBlitEncoder>)blitCommandEncoder;
- (void)commit;
- (void)waitUntilCompleted;
- (NSUInteger)status;
- (id)error;
@end
@protocol FRDPCommandQueue
- (id<FRDPCommandBuffer>)commandBuffer;
@end
@protocol FRDPDevice
- (id<FRDPLibrary>)newLibraryWithSource:(NSString *)source options:(id)options error:(id *)error;
- (id<FRDPPipeline>)newComputePipelineStateWithFunction:(id)function error:(id *)error;
- (id<FRDPCommandQueue>)newCommandQueue;
- (id<FRDPTexture>)newTextureWithDescriptor:(id)descriptor;
@end
@interface MTLTextureDescriptor : NSObject
+ (id)texture2DDescriptorWithPixelFormat:(NSUInteger)format width:(NSUInteger)width height:(NSUInteger)height mipmapped:(BOOL)mipmapped;
- (void)setStorageMode:(NSUInteger)mode;
- (void)setUsage:(NSUInteger)usage;
@end
@interface MPSImageBilinearScale : MPSUnaryImageKernel {
    id _frdpDevice;
    id _frdpPipeline;
}
- (id)initWithDevice:(id<FRDPDevice>)device;
- (void)encodeToCommandBuffer:(id<FRDPCommandBuffer>)buffer sourceTexture:(id<FRDPTexture>)source destinationTexture:(id<FRDPTexture>)destination;
@end
extern id<FRDPDevice> MTLCreateSystemDefaultDevice(void);
#endif
