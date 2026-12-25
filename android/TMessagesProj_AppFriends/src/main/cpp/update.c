#include <jni.h>
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
#define ZSTD_STATIC_LINKING_ONLY
#include "zstd/zstd.h"

typedef struct { void *data; size_t size; } Mapped;

static int reading(const char *path, Mapped *file) {
    struct stat info;
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    if (fstat(fd, &info) == 0 && info.st_size > 0) {
        void *data = mmap(NULL, (size_t) info.st_size, PROT_READ, MAP_SHARED, fd, 0);
        if (data != MAP_FAILED) *file = (Mapped) { data, (size_t) info.st_size };
    }
    close(fd);
    return file->data != NULL;
}

// Builds `next`, which has `size` bytes, from `old` and what changed. All three are mapped files, so the system can give
// their memory back at any time. Nothing here decides whether the result is good: the signed SHA-256 does.
JNIEXPORT jboolean JNICALL Java_org_telegram_friends_UpdateDelta_rebuild(JNIEnv *env, jobject self, jstring old, jstring changes,
                                                                         jstring next, jlong size) {
    (void) self;
    const char *a = (*env)->GetStringUTFChars(env, old, NULL);
    const char *b = a ? (*env)->GetStringUTFChars(env, changes, NULL) : NULL;
    const char *c = b ? (*env)->GetStringUTFChars(env, next, NULL) : NULL;
    Mapped from = {0}, patch = {0};
    int good = 0;
    if (c && size > 0 && reading(a, &from) && reading(b, &patch) &&
        ZSTD_getFrameContentSize(patch.data, patch.size) == (unsigned long long) size) {
        int fd = open(c, O_RDWR | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
        // The room is taken first: writing to a mapped file on a full disk would end the app.
        if (fd >= 0 && posix_fallocate(fd, 0, size) == 0) {
            void *out = mmap(NULL, (size_t) size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
            ZSTD_DCtx *zstd = out != MAP_FAILED ? ZSTD_createDCtx() : NULL;
            if (zstd && !ZSTD_isError(ZSTD_DCtx_refPrefix(zstd, from.data, from.size)))
                good = ZSTD_decompressDCtx(zstd, out, (size_t) size, patch.data, patch.size) == (size_t) size;
            ZSTD_freeDCtx(zstd);
            if (out != MAP_FAILED) munmap(out, (size_t) size);
            good = good && fsync(fd) == 0;
        }
        if (fd >= 0) close(fd);
    }
    if (from.data) munmap(from.data, from.size);
    if (patch.data) munmap(patch.data, patch.size);
    if (c) (*env)->ReleaseStringUTFChars(env, next, c);
    if (b) (*env)->ReleaseStringUTFChars(env, changes, b);
    if (a) (*env)->ReleaseStringUTFChars(env, old, a);
    return good ? JNI_TRUE : JNI_FALSE;
}
