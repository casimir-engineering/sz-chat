// File previews and pictures for the Rust helper (glue.h): QuickLook draws a file's preview as
// service/thumbnails/SZFriendsThumbnailMaker.m does, and ImageIO turns a person's own photo, or a friend's, into the
// 256 x 256 baseline JPEG avatars/SZFriendsPicturePipeline.m makes. Everything else about both (QOI, PNG, limits,
// where files go) is Rust's.

#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <ImageIO/ImageIO.h>
#import <QuickLookThumbnailing/QuickLookThumbnailing.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

#import "avatars/SZFriendsImageBytes.h"
#import "glue.h"

#pragma mark - Previews

// QuickLook's picture as straight-alpha RGBA fitted to `maxSide`; CoreGraphics draws premultiplied, so the colour of
// each translucent pixel is divided back out (SZFriendsPixelsFromImage).
static int PixelsFromImage(CGImageRef image, size_t maxSide, uint8_t *out, size_t cap, uint32_t *outWidth,
                           uint32_t *outHeight) {
    size_t sourceWidth = CGImageGetWidth(image), sourceHeight = CGImageGetHeight(image);
    if (sourceWidth == 0 || sourceHeight == 0) return 0;
    size_t longer = MAX(sourceWidth, sourceHeight);
    size_t width = sourceWidth, height = sourceHeight;
    if (longer > maxSide) {
        width = MAX((size_t)1, (sourceWidth * maxSide + longer / 2) / longer);
        height = MAX((size_t)1, (sourceHeight * maxSide + longer / 2) / longer);
    }
    if (width * height * 4 > cap) return 0;
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef context = CGBitmapContextCreate(out, width, height, 8, width * 4, space,
                                                 (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(space);
    if (context == NULL) return 0;
    memset(out, 0, width * height * 4);
    CGContextSetInterpolationQuality(context, kCGInterpolationHigh);
    CGContextDrawImage(context, CGRectMake(0, 0, width, height), image);
    CGContextRelease(context);
    for (size_t i = 0; i < width * height; i++) {
        uint8_t *px = out + i * 4;
        if (px[3] == 0 || px[3] == 255) continue;
        for (int c = 0; c < 3; c++) px[c] = (uint8_t)MIN(255u, ((unsigned)px[c] * 255u + px[3] / 2u) / px[3]);
    }
    *outWidth = (uint32_t)width;
    *outHeight = (uint32_t)height;
    return 1;
}

int szf_mac_thumbnail(const char *path, const char *type_identifier, uint32_t max_side, uint32_t timeout_ms,
                      uint8_t *out, size_t cap, uint32_t *width, uint32_t *height) {
    @autoreleasepool {
        NSString *file = path ? @(path) : nil;
        if (file.length == 0 || max_side == 0) return 0;
        // Scale 1: pixels, the same on every Mac, since the picture goes to someone else's screen. Thumbnail only: a
        // format QuickLook cannot draw would give the type's icon, which views draw themselves.
        QLThumbnailGenerationRequest *request = [[QLThumbnailGenerationRequest alloc]
              initWithFileAtURL:[NSURL fileURLWithPath:file]
                           size:CGSizeMake(max_side, max_side)
                          scale:1
            representationTypes:QLThumbnailGenerationRequestRepresentationTypeThumbnail];
        NSString *identifier = type_identifier ? @(type_identifier) : nil;
        UTType *type = identifier.length ? [UTType typeWithIdentifier:identifier] : nil;
        if (type != nil) request.contentType = type;
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        NSLock *lock = [[NSLock alloc] init];
        __block BOOL expired = NO;
        __block int made = 0;
        [QLThumbnailGenerator.sharedGenerator
            generateBestRepresentationForRequest:request
                               completionHandler:^(QLThumbnailRepresentation *representation, NSError *error) {
                                   (void)error;
                                   [lock lock];
                                   CGImageRef image = representation.CGImage;
                                   if (!expired && image) made = PixelsFromImage(image, max_side, out, cap, width, height);
                                   [lock unlock];
                                   dispatch_semaphore_signal(done);
                               }];
        long waited = dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, (int64_t)timeout_ms * NSEC_PER_MSEC));
        [lock lock];
        expired = waited != 0;
        int result = expired ? 0 : made;
        [lock unlock];
        // Nobody waits any more: QuickLook stops rather than work on a hostile file for nothing.
        if (expired) [QLThumbnailGenerator.sharedGenerator cancelRequest:request];
        return result;
    }
}

int szf_mac_type_identifier(const char *file_name, char *out, size_t cap) {
    @autoreleasepool {
        NSString *extension = file_name ? @(file_name).pathExtension : nil;
        if (extension.length == 0) return 0;
        UTType *type = [UTType typeWithFilenameExtension:extension];
        if (type == nil || type.isDynamic) return 0;
        const char *identifier = type.identifier.UTF8String;
        size_t length = strlen(identifier);
        if (length + 1 > cap) return 0;
        memcpy(out, identifier, length + 1);
        return (int)length;
    }
}

#pragma mark - Pictures

enum { OUTPUT_PIXELS = 256, MAX_OUTPUT = 48 * 1024, MAX_INPUT_PIXELS = 8192, DECODE_MAX_SIDE = 2048 };
static const size_t MAX_INPUT_BYTES = 5 * 1024 * 1024;
static const double BOMB_MIN_PIXELS = 2048.0 * 2048.0;
static const double BOMB_MAX_PIXELS_PER_BYTE = 1024.0;
static const double QUALITIES[] = {0.85, 0.75, 0.65, 0.55, 0.45, 0.35, 0.25, 0.15};

typedef int (*EndCheck)(const uint8_t *bytes, size_t length);

// JPEG, PNG, HEIC/HEIF and WebP, each with the check that the file reaches its end (ImageIO fills a truncated file
// with gray). Everything else ImageIO could decode is refused before its decoder runs.
static EndCheck AcceptedFormat(CFStringRef type) {
    NSString *name = (__bridge NSString *)type;
    if ([name isEqualToString:@"public.jpeg"]) return szfriends_jpeg_is_complete;
    if ([name isEqualToString:@"public.png"]) return szfriends_png_is_complete;
    if ([name isEqualToString:@"public.heic"] || [name isEqualToString:@"public.heif"]) return szfriends_bmff_is_complete;
    if ([name isEqualToString:@"org.webmproject.webp"]) return szfriends_webp_is_complete;
    return NULL;
}

static NSUInteger UnsignedProperty(NSDictionary *properties, CFStringRef key) {
    id value = properties[(__bridge NSString *)key];
    if (![value isKindOfClass:[NSNumber class]] || [value doubleValue] < 0) return 0;
    return [value unsignedIntegerValue];
}

static CGImageRef CreateSquare(CGImageRef image) {
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef context =
        CGBitmapContextCreate(NULL, OUTPUT_PIXELS, OUTPUT_PIXELS, 8, 0, space, (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
    CGColorSpaceRelease(space);
    if (!context) return NULL;
    CGContextSetRGBFillColor(context, 1, 1, 1, 1); // transparency becomes white
    CGContextFillRect(context, CGRectMake(0, 0, OUTPUT_PIXELS, OUTPUT_PIXELS));
    CGContextSetInterpolationQuality(context, kCGInterpolationHigh);
    CGContextDrawImage(context, CGRectMake(0, 0, OUTPUT_PIXELS, OUTPUT_PIXELS), image);
    CGImageRef square = CGBitmapContextCreateImage(context);
    CGContextRelease(context);
    return square;
}

// Baseline JPEG at the first quality that fits, metadata segments stripped, so "no metadata" is exact.
static int EncodeJPEG(CGImageRef image, uint8_t *out, size_t cap, size_t *length) {
    for (size_t i = 0; i < sizeof QUALITIES / sizeof QUALITIES[0]; i++) {
        NSMutableData *encoded = [NSMutableData data];
        CGImageDestinationRef destination =
            CGImageDestinationCreateWithData((__bridge CFMutableDataRef)encoded, CFSTR("public.jpeg"), 1, NULL);
        if (!destination) return SZF_PICTURE_ENCODE;
        NSDictionary *properties = @{(__bridge NSString *)kCGImageDestinationLossyCompressionQuality : @(QUALITIES[i])};
        CGImageDestinationAddImage(destination, image, (__bridge CFDictionaryRef)properties);
        BOOL ok = CGImageDestinationFinalize(destination);
        CFRelease(destination);
        if (!ok) return SZF_PICTURE_ENCODE;
        NSMutableData *stripped = [NSMutableData dataWithLength:encoded.length];
        size_t used = szfriends_jpeg_strip_metadata(encoded.bytes, encoded.length, stripped.mutableBytes);
        if (used == 0) return SZF_PICTURE_ENCODE;
        if (used <= MAX_OUTPUT && used <= cap) {
            memcpy(out, stripped.bytes, used);
            *length = used;
            return SZF_PICTURE_OK;
        }
    }
    return SZF_PICTURE_ENCODE;
}

int szf_mac_picture_own(const uint8_t *bytes, size_t length, int has_crop, double x, double y, double side,
                        uint8_t *out, size_t cap, size_t *out_length) {
    @autoreleasepool {
        if (length == 0) return SZF_PICTURE_UNREADABLE;
        if (length > MAX_INPUT_BYTES) return SZF_PICTURE_TOO_MANY_BYTES;
        NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO];
        NSDictionary *options = @{(__bridge NSString *)kCGImageSourceShouldCache : @NO};
        CGImageSourceRef source =
            CGImageSourceCreateWithData((__bridge CFDataRef)data, (__bridge CFDictionaryRef)options);
        EndCheck reachesEnd = source ? AcceptedFormat(CGImageSourceGetType(source)) : NULL;
        if (!reachesEnd || !reachesEnd(bytes, length) || CGImageSourceGetCount(source) < 1 ||
            CGImageSourceGetStatus(source) != kCGImageStatusComplete) {
            if (source) CFRelease(source);
            return SZF_PICTURE_UNREADABLE;
        }
        NSDictionary *properties = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(source, 0, NULL));
        NSUInteger width = UnsignedProperty(properties, kCGImagePropertyPixelWidth);
        NSUInteger height = UnsignedProperty(properties, kCGImagePropertyPixelHeight);
        NSUInteger orientation = UnsignedProperty(properties, kCGImagePropertyOrientation);
        int failure = SZF_PICTURE_OK;
        if (width == 0 || height == 0) failure = SZF_PICTURE_UNREADABLE;
        else if (MAX(width, height) > MAX_INPUT_PIXELS) failure = SZF_PICTURE_TOO_MANY_PIXELS;
        else if ((double)width * height > BOMB_MIN_PIXELS &&
                 (double)width * height > (double)length * BOMB_MAX_PIXELS_PER_BYTE) {
            failure = SZF_PICTURE_BOMB;
        }
        if (failure != SZF_PICTURE_OK) {
            CFRelease(source);
            return failure;
        }
        // Orientations 5 to 8 turn the picture a quarter: the person sees width and height swapped.
        BOOL quarter = orientation >= 5 && orientation <= 8;
        double shownWidth = quarter ? height : width, shownHeight = quarter ? width : height;
        CGRect square;
        if (!has_crop) {
            double edge = MIN(shownWidth, shownHeight);
            square = CGRectMake(floor((shownWidth - edge) / 2), floor((shownHeight - edge) / 2), edge, edge);
        } else {
            double cx = round(x), cy = round(y), cs = round(side);
            if (!isfinite(cx) || !isfinite(cy) || !isfinite(cs) || cs < 1 || cx < 0 || cy < 0 ||
                cx + cs > shownWidth || cy + cs > shownHeight) {
                CFRelease(source);
                return SZF_PICTURE_CROP_OFF_IMAGE;
            }
            square = CGRectMake(cx, cy, cs, cs);
        }
        // No more pixels than the crop needs at 256 x 256, capped at 2,048, the EXIF orientation applied; never
        // the embedded EXIF thumbnail, which can be stale.
        double longest = MAX(shownWidth, shownHeight);
        double needed = ceil(longest * OUTPUT_PIXELS / square.size.width);
        double decodeSide = MIN(longest, MIN(MAX(needed, OUTPUT_PIXELS), DECODE_MAX_SIDE));
        NSDictionary *thumbnail = @{
            (__bridge NSString *)kCGImageSourceCreateThumbnailFromImageAlways : @YES,
            (__bridge NSString *)kCGImageSourceCreateThumbnailWithTransform : @YES,
            (__bridge NSString *)kCGImageSourceThumbnailMaxPixelSize : @(decodeSide),
            (__bridge NSString *)kCGImageSourceShouldCacheImmediately : @YES,
        };
        CGImageRef decoded = CGImageSourceCreateThumbnailAtIndex(source, 0, (__bridge CFDictionaryRef)thumbnail);
        CFRelease(source);
        if (!decoded) return SZF_PICTURE_UNREADABLE;
        double scaleX = (double)CGImageGetWidth(decoded) / shownWidth;
        double scaleY = (double)CGImageGetHeight(decoded) / shownHeight;
        double cx = floor(square.origin.x * scaleX), cy = floor(square.origin.y * scaleY);
        double cs = MAX(1.0, round(square.size.width * MIN(scaleX, scaleY)));
        cs = MIN(cs, MIN(CGImageGetWidth(decoded) - cx, CGImageGetHeight(decoded) - cy));
        CGImageRef cropped = cs >= 1 ? CGImageCreateWithImageInRect(decoded, CGRectMake(cx, cy, cs, cs)) : NULL;
        CGImageRelease(decoded);
        if (!cropped) return SZF_PICTURE_UNREADABLE;
        CGImageRef output = CreateSquare(cropped);
        CGImageRelease(cropped);
        if (!output) return SZF_PICTURE_ENCODE;
        int encoded = EncodeJPEG(output, out, cap, out_length);
        CGImageRelease(output);
        return encoded;
    }
}

int szf_mac_picture_received(const uint8_t *bytes, size_t length, uint8_t *out, size_t cap, size_t *out_length) {
    @autoreleasepool {
        // Decoded only after its markers show a small baseline JPEG of exactly 256 x 256: progressive and
        // arithmetic-coded files, the classic way to make a tiny JPEG cost seconds, are refused before ImageIO.
        szfriends_jpeg_info info;
        BOOL ok = length > 0 && length <= MAX_OUTPUT && szfriends_jpeg_read_header(bytes, length, &info) == 0 &&
                  info.frame_count == 1 && (info.sof_marker == 0xC0 || info.sof_marker == 0xC1) &&
                  info.precision == 8 && info.width == OUTPUT_PIXELS && info.height == OUTPUT_PIXELS &&
                  (info.components == 1 || info.components == 3) && szfriends_jpeg_is_complete(bytes, length);
        if (!ok) return SZF_PICTURE_RECEIVED_INVALID;
        NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO];
        NSDictionary *sourceOptions = @{(__bridge NSString *)kCGImageSourceShouldCache : @NO};
        CGImageSourceRef source =
            CGImageSourceCreateWithData((__bridge CFDataRef)data, (__bridge CFDictionaryRef)sourceOptions);
        CGImageRef image = NULL;
        if (source && CGImageSourceGetType(source) && CFEqual(CGImageSourceGetType(source), CFSTR("public.jpeg")) &&
            CGImageSourceGetCount(source) == 1 && CGImageSourceGetStatus(source) == kCGImageStatusComplete) {
            NSDictionary *options = @{
                (__bridge NSString *)kCGImageSourceCreateThumbnailFromImageAlways : @YES,
                (__bridge NSString *)kCGImageSourceCreateThumbnailWithTransform : @YES,
                (__bridge NSString *)kCGImageSourceThumbnailMaxPixelSize : @(OUTPUT_PIXELS),
                (__bridge NSString *)kCGImageSourceShouldCacheImmediately : @YES,
            };
            image = CGImageSourceCreateThumbnailAtIndex(source, 0, (__bridge CFDictionaryRef)options);
        }
        if (source) CFRelease(source);
        if (!image || CGImageGetWidth(image) != OUTPUT_PIXELS || CGImageGetHeight(image) != OUTPUT_PIXELS) {
            if (image) CGImageRelease(image);
            return SZF_PICTURE_RECEIVED_INVALID;
        }
        CGImageRef output = CreateSquare(image);
        CGImageRelease(image);
        if (!output) return SZF_PICTURE_ENCODE;
        int encoded = EncodeJPEG(output, out, cap, out_length);
        CGImageRelease(output);
        return encoded;
    }
}
