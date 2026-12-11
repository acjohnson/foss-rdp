/* Experimental real Metal compute subset of MPSImageBilinearScale for
 * Flutter Impeller ResizeTexture. This is NOT full MPS API conformance.
 * Unsupported formats/settings/selectors must fail, never encode a no-op.
 */
#import "metal-resize-api.h"

static void unsupported(NSString *reason) {
    [NSException raise:@"FRDPBilinearUnsupported" format:@"%@", reason];
}

@implementation MPSImageBilinearScale
- (id)init {
    [self release];
    unsupported(@"use initWithDevice:");
    return (id)0;
}
- (id)initWithDevice:(id<FRDPDevice>)device {
    self = [super init];
    if (!self) return self;
    if (!device) { [self release]; unsupported(@"nil Metal device"); return (id)0; }
    _frdpDevice = [(id)device retain];
    /* Pixel-center mapping with clamped edge samples. Float texture reads/writes
     * perform format conversion. No CPU readback or private-texture access. */
    NSString *shader = @"#include <metal_stdlib>\n"
        "using namespace metal;\n"
        "kernel void frdp_bilinear(texture2d<float, access::read> src [[texture(0)]], "
        "texture2d<float, access::write> dst [[texture(1)]], uint2 p [[thread_position_in_grid]]) {\n"
        " uint2 ds = uint2(dst.get_width(), dst.get_height());\n"
        " if (p.x >= ds.x || p.y >= ds.y) return;\n"
        " int2 hi = int2(src.get_width(), src.get_height()) - int2(1);\n"
        " float2 pos = (float2(p) + float2(0.5f)) * float2(src.get_width(), src.get_height()) / float2(ds) - float2(0.5f);\n"
        " int2 base = int2(floor(pos)); float2 f = pos - floor(pos);\n"
        " uint2 a = uint2(clamp(base, int2(0), hi));\n"
        " uint2 b = uint2(clamp(base + int2(1), int2(0), hi));\n"
        " float4 top = mix(src.read(a), src.read(uint2(b.x,a.y)), f.x);\n"
        " float4 bottom = mix(src.read(uint2(a.x,b.y)), src.read(b), f.x);\n"
        " dst.write(mix(top,bottom,f.y),p);\n"
        "}\n";
    id error = (id)0;
    id<FRDPLibrary> library = [device newLibraryWithSource:shader options:(id)0 error:&error];
    if (!library) {
        [self release];
        [NSException raise:@"FRDPBilinearCompileFailure" format:@"Metal shader compilation failed: %@", error];
        return (id)0;
    }
    id function = [library newFunctionWithName:@"frdp_bilinear"];
    _frdpPipeline = function ? [device newComputePipelineStateWithFunction:function error:&error] : (id)0;
    [function release];
    [(id)library release];
    if (!_frdpPipeline) {
        [self release];
        [NSException raise:@"FRDPBilinearPipelineFailure" format:@"Metal pipeline creation failed: %@", error];
        return (id)0;
    }
    return self;
}
- (void)dealloc {
    [_frdpPipeline release];
    [_frdpDevice release];
    [super dealloc];
}
- (void)encodeToCommandBuffer:(id<FRDPCommandBuffer>)buffer sourceTexture:(id<FRDPTexture>)source destinationTexture:(id<FRDPTexture>)destination {
    if (!buffer || !source || !destination || (id)source == (id)destination ||
        [buffer device] != _frdpDevice || [source device] != _frdpDevice || [destination device] != _frdpDevice) {
        unsupported(@"missing, in-place, or foreign-device resources"); return;
    }
    id<FRDPTexture> textures[2] = {source, destination};
    for (unsigned int i = 0; i < 2; ++i) {
        NSUInteger format = [textures[i] pixelFormat];
        if ([textures[i] textureType] != 2 || [textures[i] sampleCount] != 1 ||
            [textures[i] depth] != 1 || [textures[i] arrayLength] != 1 ||
            ![textures[i] width] || ![textures[i] height] ||
            (format != FRDPRGBA8Unorm && format != FRDPBGRA8Unorm)) {
            unsupported(@"only nonempty single-sample RGBA8/BGRA8 unorm 2D textures are supported"); return;
        }
    }
    // Unknown usage (0) permits all uses; explicit usage must permit these accesses.
    if (([source usage] && !([source usage] & 1)) ||
        ([destination usage] && !([destination usage] & 2))) {
        unsupported(@"texture usage does not permit shader read/write"); return;
    }
    id<FRDPComputeEncoder> encoder = [buffer computeCommandEncoder];
    if (!encoder) { unsupported(@"compute encoder creation failed"); return; }
    [encoder setComputePipelineState:_frdpPipeline];
    [encoder setTexture:source atIndex:0];
    [encoder setTexture:destination atIndex:1];
    NSUInteger side = [(id<FRDPPipeline>)_frdpPipeline maxTotalThreadsPerThreadgroup] >= 64 ? 8 : 1;
    MTLSize groups = {([destination width] + side - 1) / side, ([destination height] + side - 1) / side, 1};
    MTLSize threads = {side, side, 1};
    [encoder dispatchThreadgroups:groups threadsPerThreadgroup:threads];
    [encoder endEncoding];
}
@end
