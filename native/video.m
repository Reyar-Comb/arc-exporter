// The renderer passes a single textured triangle batch for each requested frame.
// The same IOSurface is both Metal's resolve target and AVFoundation's input.
#import <AVFoundation/AVFoundation.h>
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <VideoToolbox/VideoToolbox.h>
#include <unistd.h>

extern bool arc_export_cancelled(void);

typedef bool (*FrameConsumer)(void *context, const unsigned char *planes, int stride, int64_t pts);

typedef struct {
    const unsigned char *pixels;
    int width, height;
} TextureData;

typedef struct {
    TextureData atlas, track;
    const unsigned char *shader;
    size_t shaderLength;
} SceneAssets;

@interface FrameSlot : NSObject {
  @public
    CVPixelBufferRef pixels;
    CVMetalTextureRef surface;
}
@property(strong) id<MTLCommandBuffer> command;
@property(strong) id<MTLBuffer> vertices;
@property(strong) id<MTLTexture> colorTarget;
@property(strong) id<MTLTexture> srgbTarget;
@property(strong) id<MTLBuffer> planes;
@property NSInteger index;
@end

@implementation FrameSlot
- (void)clearSurface {
    if (surface) {
        CFRelease(surface);
        surface = NULL;
    }
    if (pixels) {
        CFRelease(pixels);
        pixels = NULL;
    }
    self.command = nil;
}
- (void)dealloc {
    [self clearSurface];
}
@end

@interface Exporter : NSObject {
  @public
    id<MTLDevice> device;
    id<MTLCommandQueue> queue;
    id<MTLRenderPipelineState> pipeline;
    id<MTLComputePipelineState> convert;
    FrameConsumer consume;
    bool rec709;
    id<MTLComputePipelineState> transfer;
    uint32_t planeStride;
    id<MTLTexture> atlas, track, multisample;
    CVMetalTextureCacheRef cache;
    AVAssetWriter *writer;
    AVAssetWriterInput *input;
    AVAssetWriterInputPixelBufferAdaptor *adaptor;
    NSArray<FrameSlot *> *slots;
    NSInteger width, height, fps;
    NSInteger submitted, written;
    BOOL finished;
}
@end

@implementation Exporter
- (void)dealloc {
    if (!finished && writer.status == AVAssetWriterStatusWriting) {
        [writer cancelWriting];
    }
    if (cache) {
        CFRelease(cache);
    }
}
@end

static bool fail(char *error, NSString *message) {
    snprintf(error, 1024, "%s", message.UTF8String ?: "Native video failure");
    return false;
}

static bool createPipeline(Exporter *exporter, NSString *source, NSUInteger samples, char *error) {
    NSError *underlyingError = nil;
    id<MTLLibrary> library = [exporter->device newLibraryWithSource:source
                                                            options:nil
                                                              error:&underlyingError];
    if (!library) {
        return fail(error, underlyingError.localizedDescription);
    }
    if (exporter->rec709) {
        id<MTLFunction> transfer = [library newFunctionWithName:@"encodeRec709"];
        exporter->transfer =
            [exporter->device newComputePipelineStateWithFunction:transfer error:&underlyingError];
        if (!exporter->transfer) {
            return fail(error, underlyingError.localizedDescription);
        }
    }
    if (exporter->consume) {
        id<MTLFunction> convert = [library newFunctionWithName:@"packI420"];
        exporter->convert = [exporter->device newComputePipelineStateWithFunction:convert
                                                                            error:&underlyingError];
        if (!exporter->convert) {
            return fail(error, underlyingError.localizedDescription);
        }
    }

    MTLRenderPipelineDescriptor *pipelineDescriptor = [MTLRenderPipelineDescriptor new];
    pipelineDescriptor.vertexFunction = [library newFunctionWithName:@"playfieldVertex"];
    pipelineDescriptor.fragmentFunction = [library newFunctionWithName:@"playfieldFragment"];
    pipelineDescriptor.rasterSampleCount = samples;
    MTLRenderPipelineColorAttachmentDescriptor *attachment = pipelineDescriptor.colorAttachments[0];
    attachment.pixelFormat = MTLPixelFormatBGRA8Unorm;
    attachment.blendingEnabled = YES;
    attachment.sourceRGBBlendFactor = MTLBlendFactorOne;
    attachment.destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
    attachment.sourceAlphaBlendFactor = MTLBlendFactorOne;
    attachment.destinationAlphaBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
    exporter->pipeline = [exporter->device newRenderPipelineStateWithDescriptor:pipelineDescriptor
                                                                          error:&underlyingError];
    if (!exporter->pipeline) {
        return fail(error, underlyingError.localizedDescription);
    }
    return true;
}

static id<MTLTexture> uploadTexture(Exporter *exporter, const uint8_t *pixels, int width,
                                    int height, bool mipmaps) {
    MTLTextureDescriptor *desc =
        [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm
                                                           width:width
                                                          height:height
                                                       mipmapped:mipmaps];
    desc.usage = MTLTextureUsageShaderRead;
    desc.storageMode = MTLStorageModeShared;
    id<MTLTexture> texture = [exporter->device newTextureWithDescriptor:desc];
    if (!texture) {
        return nil;
    }
    [texture replaceRegion:MTLRegionMake2D(0, 0, width, height)
               mipmapLevel:0
                 withBytes:pixels
               bytesPerRow:width * 4];

    if (mipmaps) {
        id<MTLCommandBuffer> command = [exporter->queue commandBuffer];
        id<MTLBlitCommandEncoder> blit = [command blitCommandEncoder];
        if (!blit) {
            return nil;
        }
        [blit generateMipmapsForTexture:texture];
        [blit endEncoding];
        [command commit];
        [command waitUntilCompleted];
        if (command.status != MTLCommandBufferStatusCompleted) {
            return nil;
        }
    }
    return texture;
}

static bool createRenderTargets(Exporter *exporter, NSUInteger samples, char *error) {
    if (samples > 1) {
        MTLTextureDescriptor *targetDescriptor =
            [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm
                                                               width:exporter->width
                                                              height:exporter->height
                                                           mipmapped:NO];
        targetDescriptor.textureType = MTLTextureType2DMultisample;
        targetDescriptor.sampleCount = samples;
        targetDescriptor.storageMode =
            [exporter->device hasUnifiedMemory] ? MTLStorageModeMemoryless : MTLStorageModePrivate;
        targetDescriptor.usage = MTLTextureUsageRenderTarget;
        exporter->multisample = [exporter->device newTextureWithDescriptor:targetDescriptor];
        if (!exporter->multisample) {
            return fail(error, @"Cannot allocate multisample target");
        }
    }
    return true;
}

static NSDictionary *compressionSettings(Exporter *exporter, int bitrate) {
    NSString *hardwareEncoder =
        (__bridge NSString *)kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder;
    return @{
        AVVideoCodecKey : AVVideoCodecTypeH264,
        AVVideoWidthKey : @(exporter->width),
        AVVideoHeightKey : @(exporter->height),
        AVVideoEncoderSpecificationKey : @{hardwareEncoder : @YES},
        AVVideoCompressionPropertiesKey : @{
            AVVideoAverageBitRateKey : @(bitrate),
            AVVideoExpectedSourceFrameRateKey : @(exporter->fps),
            AVVideoAllowFrameReorderingKey : @NO,
            AVVideoMaxKeyFrameIntervalKey : @(exporter->fps * 2)
        }
    };
}

static NSDictionary *bufferAttributes(Exporter *exporter) {
    return @{
        (id)kCVPixelBufferPixelFormatTypeKey : @(kCVPixelFormatType_32BGRA),
        (id)kCVPixelBufferWidthKey : @(exporter->width),
        (id)kCVPixelBufferHeightKey : @(exporter->height),
        (id)kCVPixelBufferMetalCompatibilityKey : @YES,
        (id)kCVPixelBufferIOSurfacePropertiesKey : @{}
    };
}

static bool startWriter(Exporter *exporter, const char *path, int bitrate, char *error) {
    NSError *underlyingError = nil;
    exporter->writer = [[AVAssetWriter alloc] initWithURL:[NSURL fileURLWithPath:@(path)]
                                                 fileType:AVFileTypeMPEG4
                                                    error:&underlyingError];
    if (!exporter->writer) {
        return fail(error, underlyingError.localizedDescription);
    }
    exporter->input =
        [AVAssetWriterInput assetWriterInputWithMediaType:AVMediaTypeVideo
                                           outputSettings:compressionSettings(exporter, bitrate)];
    exporter->input.expectsMediaDataInRealTime = NO;
    exporter->adaptor = [AVAssetWriterInputPixelBufferAdaptor
        assetWriterInputPixelBufferAdaptorWithAssetWriterInput:exporter->input
                                   sourcePixelBufferAttributes:bufferAttributes(exporter)];
    if (![exporter->writer canAddInput:exporter->input]) {
        return fail(error, @"Unsupported H.264 output configuration");
    }
    [exporter->writer addInput:exporter->input];
    if (![exporter->writer startWriting]) {
        return fail(error, exporter->writer.error.localizedDescription);
    }
    [exporter->writer startSessionAtSourceTime:kCMTimeZero];
    if (!exporter->adaptor.pixelBufferPool) {
        return fail(error, @"H.264 encoder pixel buffer pool unavailable");
    }
    return true;
}

static bool prepareRenderer(Exporter *exporter, int width, int height, const SceneAssets *assets,
                            char *error) {
    exporter->width = width;
    exporter->height = height;
    exporter->device = MTLCreateSystemDefaultDevice();
    exporter->queue = [exporter->device newCommandQueue];
    if (!exporter->queue) {
        return fail(error, @"Metal device or command queue unavailable");
    }

    TextureData atlas = assets->atlas, track = assets->track;
    exporter->atlas = uploadTexture(exporter, atlas.pixels, atlas.width, atlas.height, false);
    exporter->track = uploadTexture(exporter, track.pixels, track.width, track.height, true);
    if (!exporter->atlas || !exporter->track) {
        return fail(error, @"Cannot allocate skin or filtered runway texture");
    }

    NSUInteger samples = [exporter->device supportsTextureSampleCount:4] ? 4 : 1;
    NSString *source = [[NSString alloc] initWithBytes:assets->shader
                                                length:assets->shaderLength
                                              encoding:NSUTF8StringEncoding];
    return createPipeline(exporter, source, samples, error) &&
           createRenderTargets(exporter, samples, error);
}

void *video_open(const char *path, int width, int height, int fps, int bitrate, bool rec709,
                 const SceneAssets *assets, FrameConsumer consume, char *error) {
    @autoreleasepool {
        Exporter *exporter = [Exporter new];
        exporter->consume = consume;
        exporter->rec709 = rec709;
        exporter->planeStride = (width + 63) & ~63;
        exporter->fps = fps;
        if (!prepareRenderer(exporter, width, height, assets, error)) {
            return NULL;
        }

        if (!consume) {
            if (CVMetalTextureCacheCreate(NULL, NULL, exporter->device, NULL, &exporter->cache) !=
                kCVReturnSuccess) {
                fail(error, @"Cannot create Metal texture cache");
                return NULL;
            }
            if (!startWriter(exporter, path, bitrate, error)) {
                return NULL;
            }
        }
        exporter->slots = @[ [FrameSlot new], [FrameSlot new], [FrameSlot new], [FrameSlot new] ];
        return (__bridge_retained void *)exporter;
    }
}

static bool appendHardwareFrame(Exporter *exporter, FrameSlot *slot, char *error) {
    double start = NSProcessInfo.processInfo.systemUptime;
    while (!exporter->input.readyForMoreMediaData) {
        if (arc_export_cancelled()) {
            return fail(error, @"Export cancelled");
        }
        if (exporter->writer.status != AVAssetWriterStatusWriting ||
            NSProcessInfo.processInfo.systemUptime - start > 30) {
            return fail(error, exporter->writer.error.localizedDescription
                                   ?: @"Timed out waiting for encoder");
        }
        usleep(250);
    }
    if (![exporter->adaptor appendPixelBuffer:slot->pixels
                         withPresentationTime:CMTimeMake(slot.index, (int)exporter->fps)]) {
        return fail(error, exporter->writer.error.localizedDescription);
    }
    return true;
}

// A slot can be reused only after Metal completes and the writer retains its pixel buffer.
static bool appendOldestFrame(Exporter *exporter, void *context, char *error) {
    FrameSlot *slot = exporter->slots[exporter->written % exporter->slots.count];
    [slot.command waitUntilCompleted];
    if (slot.command.status == MTLCommandBufferStatusError) {
        return fail(error, slot.command.error.localizedDescription);
    }
    if (exporter->consume) {
        if (!exporter->consume(context, slot.planes.contents, exporter->planeStride, slot.index)) {
            return fail(error, @"Software encoder rejected frame");
        }
    } else if (!appendHardwareFrame(exporter, slot, error)) {
        return false;
    }
    [slot clearSurface];
    exporter->written++;
    return true;
}

static id<MTLTexture> colorTarget(Exporter *exporter, MTLTextureUsage extra) {
    MTLTextureDescriptor *target =
        [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm
                                                           width:exporter->width
                                                          height:exporter->height
                                                       mipmapped:NO];
    target.storageMode = MTLStorageModePrivate;
    target.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead | extra;
    return [exporter->device newTextureWithDescriptor:target];
}

static bool prepareSoftwareTarget(Exporter *exporter, FrameSlot *slot, char *error) {
    if (slot.planes && slot.colorTarget) {
        return true;
    }

    slot.colorTarget = colorTarget(exporter, exporter->rec709 ? MTLTextureUsageShaderWrite : 0);

    size_t ySize = exporter->planeStride * (size_t)exporter->height;
    slot.planes = [exporter->device newBufferWithLength:ySize + ySize / 2
                                                options:MTLResourceStorageModeShared];
    if (!slot.planes || !slot.colorTarget) {
        return fail(error, @"Cannot allocate shared encoder planes");
    }
    return true;
}

static bool uploadVertices(Exporter *exporter, FrameSlot *slot, const void *vertices, size_t bytes,
                           char *error) {
    if (!slot.vertices || slot.vertices.length < bytes) {
        slot.vertices = [exporter->device newBufferWithLength:MAX(bytes * 2, 4096)
                                                      options:MTLResourceStorageModeShared];
    }
    if (!slot.vertices) {
        return fail(error, @"Cannot allocate vertex buffer");
    }
    memcpy(slot.vertices.contents, vertices, bytes);
    return true;
}

static bool prepareFrame(Exporter *exporter, FrameSlot *slot, const void *vertices, size_t bytes,
                         char *error) {
    if (exporter->rec709 && !slot.srgbTarget) {
        slot.srgbTarget = colorTarget(exporter, 0);
        if (!slot.srgbTarget) {
            return fail(error, @"Cannot allocate sRGB intermediate texture");
        }
    }
    if (exporter->consume) {
        if (!prepareSoftwareTarget(exporter, slot, error)) {
            return false;
        }
    } else if (CVPixelBufferPoolCreatePixelBuffer(NULL, exporter->adaptor.pixelBufferPool,
                                                  &slot->pixels) != kCVReturnSuccess ||
               CVMetalTextureCacheCreateTextureFromImage(
                   NULL, exporter->cache, slot->pixels,
                   exporter->rec709
                       ? (__bridge CFDictionaryRef)
                             @{(id)kCVMetalTextureUsage : @(MTLTextureUsageShaderWrite)}
                       : NULL,
                   MTLPixelFormatBGRA8Unorm, exporter->width, exporter->height, 0,
                   &slot->surface) != kCVReturnSuccess) {
        return fail(error, @"Cannot acquire Metal-compatible frame");
    } else {
        CVBufferSetAttachment(slot->pixels, kCVImageBufferColorPrimariesKey,
                              kCVImageBufferColorPrimaries_ITU_R_709_2,
                              kCVAttachmentMode_ShouldPropagate);
        CVBufferSetAttachment(slot->pixels, kCVImageBufferTransferFunctionKey,
                              exporter->rec709 ? kCVImageBufferTransferFunction_ITU_R_709_2
                                               : kCVImageBufferTransferFunction_sRGB,
                              kCVAttachmentMode_ShouldPropagate);
        CVBufferSetAttachment(slot->pixels, kCVImageBufferYCbCrMatrixKey,
                              kCVImageBufferYCbCrMatrix_ITU_R_709_2,
                              kCVAttachmentMode_ShouldPropagate);
    }

    return uploadVertices(exporter, slot, vertices, bytes, error);
}

static MTLRenderPassDescriptor *renderPass(Exporter *exporter, FrameSlot *slot) {
    MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
    id<MTLTexture> target = slot.srgbTarget ?: slot.colorTarget ?: CVMetalTextureGetTexture(slot->surface);
    pass.colorAttachments[0].texture = exporter->multisample ?: target;
    if (exporter->multisample) {
        pass.colorAttachments[0].resolveTexture = target;
    }
    pass.colorAttachments[0].storeAction =
        exporter->multisample ? MTLStoreActionMultisampleResolve : MTLStoreActionStore;
    pass.colorAttachments[0].loadAction = MTLLoadActionClear;
    pass.colorAttachments[0].clearColor = MTLClearColorMake(0.12, 0.10, 0.18, 1);
    return pass;
}

static bool convertTransfer(Exporter *exporter, FrameSlot *slot, char *error) {
    id<MTLComputeCommandEncoder> compute = [slot.command computeCommandEncoder];
    if (!compute) {
        return fail(error, @"Cannot create transfer conversion encoder");
    }
    [compute setComputePipelineState:exporter->transfer];
    [compute setTexture:slot.srgbTarget atIndex:0];
    [compute setTexture:slot.colorTarget ?: CVMetalTextureGetTexture(slot->surface) atIndex:1];
    MTLSize groups = MTLSizeMake((exporter->width + 15) / 16, (exporter->height + 7) / 8, 1);
    [compute dispatchThreadgroups:groups threadsPerThreadgroup:MTLSizeMake(16, 8, 1)];
    [compute endEncoding];
    return true;
}

static bool convertToI420(Exporter *exporter, FrameSlot *slot, char *error) {
    id<MTLComputeCommandEncoder> compute = [slot.command computeCommandEncoder];
    if (!compute) {
        return fail(error, @"Cannot create I420 conversion encoder");
    }

    [compute setComputePipelineState:exporter->convert];
    [compute setTexture:slot.colorTarget atIndex:0];
    [compute setBuffer:slot.planes offset:0 atIndex:0];
    [compute setBytes:&exporter->planeStride length:sizeof(exporter->planeStride) atIndex:1];
    MTLSize blocks = MTLSizeMake((exporter->width + 31) / 32, (exporter->height + 15) / 16, 1);
    [compute dispatchThreadgroups:blocks threadsPerThreadgroup:MTLSizeMake(16, 8, 1)];
    [compute endEncoding];
    return true;
}

static bool drawFrame(Exporter *exporter, FrameSlot *slot, size_t count, char *error) {
    slot.command = [exporter->queue commandBuffer];
    id<MTLRenderCommandEncoder> commands =
        [slot.command renderCommandEncoderWithDescriptor:renderPass(exporter, slot)];
    if (!commands) {
        return fail(error, @"Cannot create Metal render encoder");
    }
    [commands setRenderPipelineState:exporter->pipeline];
    [commands setVertexBuffer:slot.vertices offset:0 atIndex:0];
    float size[2] = {(float)exporter->width / exporter->height * 900, 900};
    [commands setVertexBytes:size length:sizeof(size) atIndex:1];
    [commands setFragmentTexture:exporter->atlas atIndex:0];
    [commands setFragmentTexture:exporter->track atIndex:1];
    [commands drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:count];
    [commands endEncoding];
    return true;
}

bool video_frame(void *handle, void *context, const void *vertices, size_t count, size_t bytes,
                 char *error) {
    @autoreleasepool {
        Exporter *exporter = (__bridge Exporter *)handle;
        if (exporter->submitted - exporter->written == (NSInteger)exporter->slots.count &&
            !appendOldestFrame(exporter, context, error)) {
            return false;
        }
        FrameSlot *slot = exporter->slots[exporter->submitted % exporter->slots.count];
        if (!prepareFrame(exporter, slot, vertices, bytes, error) ||
            !drawFrame(exporter, slot, count, error) ||
            (exporter->rec709 && !convertTransfer(exporter, slot, error)) ||
            (exporter->consume && !convertToI420(exporter, slot, error))) {
            return false;
        }
        [slot.command commit];
        slot.index = exporter->submitted++;
        return true;
    }
}

// Still images read the resolved BGRA render target without opening a video encoder.
bool render_still(int width, int height, const SceneAssets *assets, const void *vertices,
                  size_t count, size_t bytes, unsigned char *bgra, char *error) {
    @autoreleasepool {
        Exporter *exporter = [Exporter new];
        if (!prepareRenderer(exporter, width, height, assets, error)) {
            return false;
        }

        FrameSlot *slot = [FrameSlot new];
        slot.colorTarget = colorTarget(exporter, exporter->rec709 ? MTLTextureUsageShaderWrite : 0);
        size_t rowBytes = (size_t)width * 4;
        size_t stride = (rowBytes + 255) & ~(size_t)255;
        id<MTLBuffer> readback =
            [exporter->device newBufferWithLength:stride * height
                                          options:MTLResourceStorageModeShared];
        if (!readback || !slot.colorTarget) {
            return fail(error, @"Cannot allocate still image target");
        }
        if (!uploadVertices(exporter, slot, vertices, bytes, error) ||
            !drawFrame(exporter, slot, count, error)) {
            return false;
        }

        id<MTLBlitCommandEncoder> blit = [slot.command blitCommandEncoder];
        if (!blit) {
            return fail(error, @"Cannot create still image readback encoder");
        }
        [blit copyFromTexture:slot.colorTarget
                         sourceSlice:0
                         sourceLevel:0
                        sourceOrigin:MTLOriginMake(0, 0, 0)
                          sourceSize:MTLSizeMake(width, height, 1)
                            toBuffer:readback
                   destinationOffset:0
              destinationBytesPerRow:stride
            destinationBytesPerImage:stride * height];
        [blit endEncoding];
        [slot.command commit];
        [slot.command waitUntilCompleted];
        if (slot.command.status != MTLCommandBufferStatusCompleted) {
            return fail(error,
                        slot.command.error.localizedDescription ?: @"Cannot render still image");
        }

        const unsigned char *pixels = readback.contents;
        for (int y = 0; y < height; y++) {
            memcpy(bgra + y * rowBytes, pixels + y * stride, rowBytes);
        }
        return true;
    }
}

bool video_finish(void *handle, void *context, char *error) {
    @autoreleasepool {
        Exporter *exporter = (__bridge Exporter *)handle;
        while (exporter->written < exporter->submitted) {
            if (!appendOldestFrame(exporter, context, error)) {
                return false;
            }
        }
        if (exporter->consume) {
            exporter->finished = YES;
            return true;
        }

        [exporter->writer
            endSessionAtSourceTime:CMTimeMake(exporter->submitted, (int)exporter->fps)];
        [exporter->input markAsFinished];
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        [exporter->writer finishWritingWithCompletionHandler:^{
            dispatch_semaphore_signal(done);
        }];
        while (
            dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 100 * NSEC_PER_MSEC))) {
            if (arc_export_cancelled()) {
                return fail(error, @"Export cancelled");
            }
        }
        if (exporter->writer.status != AVAssetWriterStatusCompleted) {
            return fail(error, exporter->writer.error.localizedDescription);
        }
        exporter->finished = YES;
        return true;
    }
}

void video_close(void *handle) {
    @autoreleasepool {
        CFBridgingRelease(handle);
    }
}
