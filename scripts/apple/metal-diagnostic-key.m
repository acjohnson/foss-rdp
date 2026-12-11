/* Experimental Metal API constant, not a replacement graphics backend.
 * API: NSString *const MTLCommandBufferEncoderInfoErrorKey (macOS 11+).
 * Independent compatibility implementation/value evidence:
 * PureDarwin 0e59641d2b3c676192195c5d7a1b332f41ff1288,
 * src/Tools/pdmtl/objc/MetalExtras.mm.
 * Flutter uses this solely as an NSError.userInfo dictionary key in
 * impeller/renderer/backend/metal/command_buffer_mtl.mm.
 * This does not implement encoder diagnostics, GPU operations, or error success.
 * No Foundation SDK headers are needed to compile an Objective-C string literal.
 */
@class NSString;
__attribute__((visibility("default")))
NSString *const MTLCommandBufferEncoderInfoErrorKey = @"MTLCommandBufferEncoderInfoErrorKey";
