#include <VideoToolbox/VideoToolbox.h>

typedef struct {
    CMVideoFormatDescriptionRef format;
    VTDecompressionSessionRef session;
} Decoder;

void device_decoder_free(Decoder *decoder) {
    if (decoder->session) {
        VTDecompressionSessionInvalidate(decoder->session);
        CFRelease(decoder->session);
    }
    if (decoder->format) CFRelease(decoder->format);
    free(decoder);
}

Decoder *device_decoder_create(const uint8_t *sps, size_t sps_len, const uint8_t *pps,
                               size_t pps_len, uint32_t *width, uint32_t *height) {
    Decoder *decoder = calloc(1, sizeof(Decoder));
    if (!decoder) return NULL;
    const uint8_t *sets[] = {sps, pps};
    size_t sizes[] = {sps_len, pps_len};
    if (CMVideoFormatDescriptionCreateFromH264ParameterSets(NULL, 2, sets, sizes, 4,
                                                           &decoder->format)) goto error;
    CMVideoDimensions size = CMVideoFormatDescriptionGetDimensions(decoder->format);
    if (size.width <= 0 || size.height <= 0 || size.width > 4096 || size.height > 4096) goto error;
    *width = size.width;
    *height = size.height;
    int32_t bgra = kCVPixelFormatType_32BGRA;
    CFNumberRef pixelFormat = CFNumberCreate(NULL, kCFNumberSInt32Type, &bgra);
    CFDictionaryRef attrs = CFDictionaryCreate(NULL, (const void **)&kCVPixelBufferPixelFormatTypeKey,
        (const void **)&pixelFormat, 1, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    OSStatus status = VTDecompressionSessionCreate(NULL, decoder->format, NULL, attrs,
                                                  NULL, &decoder->session);
    CFRelease(attrs);
    CFRelease(pixelFormat);
    if (!status) return decoder;
error:
    device_decoder_free(decoder);
    return NULL;
}

bool device_decoder_frame(Decoder *decoder, const uint8_t *bytes, size_t length,
                          uint8_t *output, size_t capacity) {
    CMBlockBufferRef block = NULL;
    CMSampleBufferRef sample = NULL;
    __block bool decoded = false;
    if (CMBlockBufferCreateWithMemoryBlock(NULL, NULL, length, NULL, NULL, 0, length,
                                           0, &block)) return false;
    if (CMBlockBufferReplaceDataBytes(bytes, block, 0, length)) goto done;
    if (CMSampleBufferCreateReady(NULL, block, decoder->format, 1, 0, NULL, 1,
                                  &length, &sample)) goto done;
    // Zero flags require synchronous output. The caller owns output until this call returns.
    if (VTDecompressionSessionDecodeFrameWithOutputHandler(decoder->session, sample, 0, NULL,
        ^(OSStatus status, VTDecodeInfoFlags flags, CVImageBufferRef image, CMTime pts, CMTime duration) {
            if (status || !image || CVPixelBufferGetPixelFormatType(image) != kCVPixelFormatType_32BGRA)
                return;
            CMVideoDimensions size = CMVideoFormatDescriptionGetDimensions(decoder->format);
            size_t row = (size_t)size.width * 4;
            if (CVPixelBufferGetWidth(image) != size.width || CVPixelBufferGetHeight(image) != size.height ||
                row * size.height != capacity || CVPixelBufferLockBaseAddress(image, kCVPixelBufferLock_ReadOnly))
                return;
            size_t stride = CVPixelBufferGetBytesPerRow(image);
            const uint8_t *pixels = CVPixelBufferGetBaseAddress(image);
            if (pixels && stride >= row) {
                for (size_t y = 0; y < size.height; ++y)
                    memcpy(output + row * y, pixels + stride * y, row);
                decoded = true;
            }
            CVPixelBufferUnlockBaseAddress(image, kCVPixelBufferLock_ReadOnly);
        })) decoded = false;
done:
    if (sample) CFRelease(sample);
    CFRelease(block);
    return decoded;
}
