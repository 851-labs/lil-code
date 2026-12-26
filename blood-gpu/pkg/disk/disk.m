// Changes of a disk that need the Mac's own calls, for `disk.blood`.
#include <Foundation/Foundation.h>
#include <copyfile.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdlib.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <unistd.h>

static NSString *text_of(const uint8_t *path, size_t length) {
    return [[NSString alloc] initWithBytes:path length:length encoding:NSUTF8StringEncoding];
}

static uint64_t mix(uint64_t h, uint64_t v) {
    h ^= v + 0x9e3779b97f4a7c15ull + (h << 6) + (h >> 2);
    return h * 0xff51afd7ed558ccdull;
}
// Whether the volume of this file has no numbers for its files, so that the system makes them up.
bool disk_makes_up(const struct statfs *volume) {
    return strcmp(volume->f_fstypename, "msdos") == 0 || strcmp(volume->f_fstypename, "exfat") == 0;
}
// What tells a file from others on its volume, whatever its name is. A made-up number belongs to the place of the
// contents. Another file can have it later, and an empty one has a new number after each rename. Its birth stays, cut to
// the two seconds that such a volume keeps: until the file leaves the memory it has more.
uint64_t disk_number(uint64_t inode, bool is_empty, struct timespec born, bool made_up) {
    if (!made_up) return inode;
    return mix(mix(1, is_empty ? 0 : inode), (uint64_t)born.tv_sec / 2);
}
static uint64_t number_of(const struct stat *it, bool made_up) {
    return disk_number(it->st_ino, S_ISREG(it->st_mode) && it->st_size == 0, it->st_birthtimespec, made_up);
}
// The volume of something in an open folder, and its number there.
static void tell_id(int folder, const struct stat *it, uint64_t *id) {
    struct statfs volume;
    id[0] = (uint64_t)(uint32_t)it->st_dev;
    id[1] = number_of(it, fstatfs(folder, &volume) == 0 && disk_makes_up(&volume));
}
// Which file a call may touch: a list with nothing in it means any, and becomes NULL here. A number of 0 is one that
// nobody knows, so it is refused.
int disk_wanted(const uint64_t **id, size_t count) {
    if (count == 0) *id = NULL;
    return count == 0 || (count == 2 && (*id)[1] != 0) ? 0 : EINVAL;
}
// Opens the folder of something, without a link anywhere in its path, and looks at it there: 0, or why not. ESTALE if
// it isn't the file `id`, its volume and number. Without one any will do. The caller closes `folder` if it isn't -1.
int disk_open(const char *path, const uint64_t *id, int *folder, struct stat *it) {
    *folder = -1;
    const char *name = strrchr(path, '/');
    if (path[0] != '/' || !name[1] || strcmp(name, "/.") == 0 || strcmp(name, "/..") == 0) return EINVAL;
    char around[PATH_MAX];
    size_t size = name == path ? 1 : (size_t)(name - path);
    if (size >= sizeof around) return ENAMETOOLONG;
    memcpy(around, path, size);
    around[size] = 0;
    *folder = open(around, O_SEARCH | O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW_ANY);
    if (*folder < 0) return errno;
    if (!it) return 0;
    if (fstatat(*folder, name + 1, it, AT_SYMLINK_NOFOLLOW) != 0) return errno;
    if (!id) return 0;
    uint64_t own[2];
    tell_id(*folder, it, own);
    return id[0] == own[0] && id[1] == own[1] ? 0 : ESTALE;
}
// The volume and the number of what is at a path without links. 0, or why not.
int32_t disk_id(const uint8_t *path, size_t length, uint64_t *id, size_t count) {
    @autoreleasepool {
        NSString *file = text_of(path, length);
        if (!file || count != 2) return EINVAL;
        int folder;
        struct stat it;
        int why = disk_open(file.UTF8String, NULL, &folder, &it);
        if (why == 0) tell_id(folder, &it, id);
        if (folder >= 0) close(folder);
        return why;
    }
}
static bool is_one(const struct stat *a, const struct stat *b) { return a->st_dev == b->st_dev && a->st_ino == b->st_ino; }

// For a volume that can't promise to leave a taken name alone. Something empty of ours holds the place, and a rename
// goes over it. One with anything in it would refuse.
static int rename_held(int from, const char *a, int to, const char *b, const struct stat *it) {
    struct stat there, own;
    bool is_folder = S_ISDIR(it->st_mode);
    // The same file under two names has two links, or it is one name in other capitals.
    if (fstatat(to, b, &there, AT_SYMLINK_NOFOLLOW) == 0) {
        if (!is_one(it, &there) || (!is_folder && it->st_nlink > 1) || strcasecmp(a, b) != 0) return EEXIST;
        return renameat(from, a, to, b) == 0 ? 0 : errno;
    }
    if (is_folder) {
        if (mkdirat(to, b, 0700) != 0 || fstatat(to, b, &own, AT_SYMLINK_NOFOLLOW) != 0) return errno;
    } else {
        int held = openat(to, b, O_CREAT | O_EXCL | O_WRONLY | O_NOFOLLOW | O_CLOEXEC, 0600);
        if (held < 0) return errno;
        bool known = fstat(held, &own) == 0;
        close(held);
        if (!known) return EIO;
    }
    // Another program can have put its own file there since.
    bool ours = fstatat(to, b, &there, AT_SYMLINK_NOFOLLOW) == 0 && is_one(&own, &there) &&
                (is_folder || there.st_size == 0);
    if (!ours) return EEXIST;
    if (renameat(from, a, to, b) == 0) return 0;
    int why = errno;
    ours = fstatat(to, b, &there, AT_SYMLINK_NOFOLLOW) == 0 && is_one(&own, &there) && (is_folder || there.st_size == 0);
    if (ours) unlinkat(to, b, is_folder ? AT_REMOVEDIR : 0);
    return why;
}
static int rename_in(int from, const char *a, int to, const char *b, const struct stat *it) {
    if (renameatx_np(from, a, to, b, RENAME_EXCL) == 0) return 0;
    return errno == ENOTSUP || errno == EINVAL ? rename_held(from, a, to, b, it) : errno;
}
typedef int (*Rename)(int from, const char *a, int to, const char *b, const struct stat *it);
static int change_path(const char *a, const char *b, const uint64_t *id, Rename rename) {
    int from = -1, to = -1;
    struct stat it;
    int why = disk_open(a, id, &from, &it);
    if (why == 0) why = disk_open(b, NULL, &to, NULL);
    if (why == 0) why = rename(from, strrchr(a, '/') + 1, to, strrchr(b, '/') + 1, &it);
    if (from >= 0) close(from);
    if (to >= 0) close(to);
    return why;
}
// Gives something another path, both without links in them. 0, or why not: EEXIST if there is something already, also
// when another program made it a moment ago. The same name in other capitals is not something else. ESTALE if it isn't
// the file `id`, unless that is zeros.
int32_t disk_rename(const uint8_t *from, size_t from_length, const uint8_t *to, size_t to_length, const uint64_t *id,
                    size_t count) {
    @autoreleasepool {
        NSString *old = text_of(from, from_length), *new = text_of(to, to_length);
        if (!old || !new || disk_wanted(&id, count)) return EINVAL;
        if ([new hasPrefix:[old stringByAppendingString:@"/"]]) return EINVAL;
        return change_path(old.UTF8String, new.UTF8String, id, rename_in);
    }
}

// For tests: as if `to` had been free when the system was asked, on a volume that can't promise more.
int32_t disk_rename_held(const uint8_t *from, size_t from_length, const uint8_t *to, size_t to_length) {
    @autoreleasepool {
        return change_path(text_of(from, from_length).UTF8String, text_of(to, to_length).UTF8String, NULL, rename_held);
    }
}

// Moves something to the Trash and writes where it is now. 0, -1 when the volume has none, or what went wrong.
// It has to be the file `id`, if there is one.
int32_t disk_trash(const uint8_t *path, size_t length, const uint64_t *id, size_t ids, uint8_t *place, size_t room,
                   uint64_t *used, size_t count) {
    @autoreleasepool {
        NSString *file = text_of(path, length);
        if (!file || count != 1 || disk_wanted(&id, ids)) return EINVAL;
        int folder;
        struct stat it, there;
        int why = disk_open(file.UTF8String, id, &folder, &it);
        if (folder >= 0) close(folder);
        if (why) return why;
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
        // The system goes by the path. If that was another file by then, it gets its place back.
        if (id && text && lstat(text, &there) == 0 && there.st_dev == it.st_dev && there.st_ino != it.st_ino &&
            it.st_size > 0) {
            char real[PATH_MAX];
            if (realpath(now.URLByDeletingLastPathComponent.fileSystemRepresentation, real)) {
                strlcat(real, "/", sizeof real);
                strlcat(real, strrchr(text, '/') + 1, sizeof real);
                if (change_path(real, file.UTF8String, NULL, rename_in) == 0) return ESTALE;
            }
        }
        size_t size = text ? strlen(text) : 0;
        // Without its place it can't be taken back, but it is in the Trash.
        used[0] = size <= room ? size : 0;
        memcpy(place, text, used[0]);
        return 0;
    }
}

// Gives `to` the permissions and the extended attributes of `from`. 0, or what went wrong. The date of the last change
// comes along with the permissions, so it is set to now again: `make` and others go by it.
int32_t disk_copy_facts(const uint8_t *from, size_t from_length, const uint8_t *to, size_t to_length) {
    @autoreleasepool {
        NSString *old = text_of(from, from_length);
        NSString *new = text_of(to, to_length);
        if (!old || !new) return EINVAL;
        int done = copyfile(old.UTF8String, new.UTF8String, NULL,
                        COPYFILE_SECURITY | COPYFILE_XATTR);
        if (done != 0) return errno;
        struct timespec times[2] = {{.tv_nsec = UTIME_OMIT}, {.tv_nsec = UTIME_NOW}};
        return utimensat(AT_FDCWD, new.UTF8String, times, 0) == 0 ? 0 : errno;
    }
}
