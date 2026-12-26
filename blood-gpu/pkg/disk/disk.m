// Changes of a disk that need the Mac's own calls, for `disk.blood`.
#include <Foundation/Foundation.h>
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static NSString *text_of(const uint8_t *path, size_t length) {
    return [[NSString alloc] initWithBytes:path length:length encoding:NSUTF8StringEncoding];
}

// Gives something another path, both without links in them. 0, or why not: EEXIST if there is something already, also
// when another program made it a moment ago. The same name in other capitals is not something else.
int32_t disk_rename(const uint8_t *from, size_t from_length, const uint8_t *to, size_t to_length) {
    NSString *old = text_of(from, from_length);
    NSString *new = text_of(to, to_length);
    if (!old || !new) return EINVAL;
    const char *a = old.UTF8String, *b = new.UTF8String;
    if (renamex_np(a, b, RENAME_EXCL | RENAME_NOFOLLOW_ANY) == 0) return 0;
    if (errno != ENOTSUP && errno != EINVAL) return errno;
    // A volume that can't promise that. Something empty of ours holds the place, and a rename goes over it. One with
    // anything in it would refuse.
    struct stat it;
    if (lstat(a, &it) != 0) return errno;
    if ([new hasPrefix:[old stringByAppendingString:@"/"]]) return EINVAL;
    bool same = [old compare:new options:NSCaseInsensitiveSearch] == NSOrderedSame && pathconf(a, _PC_CASE_SENSITIVE) == 0;
    if (!same) {
        if (S_ISDIR(it.st_mode)) {
            if (mkdir(b, 0700) != 0) return errno;
        } else {
            int held = open(b, O_CREAT | O_EXCL | O_WRONLY | O_NOFOLLOW, 0600);
            if (held < 0) return errno;
            close(held);
        }
    }
    if (rename(a, b) == 0) return 0;
    int why = errno;
    if (!same) S_ISDIR(it.st_mode) ? rmdir(b) : unlink(b);
    return why;
}

// Moves something to the Trash and writes where it is now. 0, -1 when the volume has none, or what went wrong.
int32_t disk_trash(const uint8_t *path, size_t length, uint8_t *place, size_t room, uint64_t *used, size_t count) {
    @autoreleasepool {
        NSString *file = text_of(path, length);
        if (!file || count != 1) return EINVAL;
        NSURL *now = nil;
        NSError *error = nil;
        // Not a folder: a link to one goes by itself then.
        NSURL *url = [NSURL fileURLWithPath:file isDirectory:NO];
        if (![NSFileManager.defaultManager trashItemAtURL:url resultingItemURL:&now error:&error]) {
            if ([error.domain isEqualToString:NSCocoaErrorDomain]) {
                if (error.code == NSFeatureUnsupportedError) return -1;
                if (error.code == NSFileNoSuchFileError || error.code == NSFileReadNoSuchFileError) return ENOENT;
                if (error.code == NSFileWriteNoPermissionError) return EACCES;
                if (error.code == NSFileWriteVolumeReadOnlyError) return EROFS;
                if (error.code == NSFileWriteOutOfSpaceError) return ENOSPC;
            }
            NSError *below = error.userInfo[NSUnderlyingErrorKey];
            return [below.domain isEqualToString:NSPOSIXErrorDomain] && below.code > 0 ? (int32_t)below.code : EIO;
        }
        const char *text = now.fileSystemRepresentation;
        size_t size = text ? strlen(text) : 0;
        // Without its place it can't be taken back, but it is in the Trash.
        used[0] = size <= room ? size : 0;
        memcpy(place, text, used[0]);
        return 0;
    }
}
