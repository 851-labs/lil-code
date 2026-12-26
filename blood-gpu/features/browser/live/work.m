// What changes files, step by step. `jobs.blood` decides what is done. Nothing here writes over anything, and the only
// function that deletes is at the end.
#include "files.h"
#include <copyfile.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <fts.h>
#include <string.h>
#include <sys/attr.h>
#include <sys/clonefile.h>
#include <sys/mount.h>
#include <sys/xattr.h>
#include <time.h>
#include <unistd.h>

// How a copy goes on, for its callback.
typedef struct {
    void *files;
    uint64_t ticket, bytes, items, last;
    off_t of_file;
    int why;
} Copy;
static void tell_copied(Copy *c) {
    uint64_t time = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
    if (time - c->last < 100000000) return;
    c->last = time;
    MisoNews *n = [MisoNews kind:NEWS_COPIED ticket:c->ticket];
    [n number:c->bytes];
    [n number:c->items];
    [(__bridge MisoFiles *)c->files post:n];
}
static int on_copy(int what, int stage, copyfile_state_t state, const char *from, const char *to, void *context) {
    (void)from;
    (void)to;
    Copy *c = context;
    // To go on would try the same again, for ever when the disk is full.
    if (stage == COPYFILE_ERR) {
        c->why = errno ?: EIO;
        return COPYFILE_QUIT;
    }
    if (what == COPYFILE_COPY_DATA && stage == COPYFILE_PROGRESS) {
        off_t copied = 0;
        copyfile_state_get(state, COPYFILE_STATE_COPIED, &copied);
        c->bytes += (uint64_t)(copied - c->of_file);
        c->of_file = copied;
    }
    if ([(__bridge MisoFiles *)c->files isStopped:c->ticket]) {
        c->why = ECANCELED;
        return COPYFILE_QUIT;
    }
    tell_copied(c);
    return COPYFILE_CONTINUE;
}
// Gives a copy the date that the original was made, which `copyfile` leaves out. 0, or why not.
static int copy_birth(const struct stat *it, const char *to) {
    struct stat there;
    if (lstat(to, &there) != 0) return errno;
    if (memcmp(&there.st_birthtimespec, &it->st_birthtimespec, sizeof there.st_birthtimespec) == 0) return 0;
    // A locked one can't have another date.
    bool locked = there.st_flags & UF_IMMUTABLE;
    if (locked && lchflags(to, there.st_flags & ~(uint32_t)UF_IMMUTABLE) != 0) return errno;
    struct attrlist what = {.bitmapcount = ATTR_BIT_MAP_COUNT, .commonattr = ATTR_CMN_CRTIME};
    struct timespec date = it->st_birthtimespec;
    int why = setattrlist(to, &what, &date, sizeof date, FSOPT_NOFOLLOW) == 0 ? 0 : errno;
    if (locked && lchflags(to, there.st_flags) != 0) return errno;
    // Not every disk has such a date.
    return why == ENOTSUP || why == EINVAL ? 0 : why;
}
// Gives a folder all that belongs to another one.
static int copy_folder(const char *from, const char *to) {
    struct stat it;
    if (lstat(from, &it) != 0) return errno;
    errno = 0;
    if (copyfile(from, to, NULL, COPYFILE_METADATA | COPYFILE_NOFOLLOW) != 0) return errno ?: EIO;
    return copy_birth(&it, to);
}
// A file or a link. Only what differs takes room on a disk that can clone.
static int copy_one(Copy *c, const char *from, const struct stat *it, const char *to) {
    // To read a pipe or a device would wait for ever.
    if (!S_ISREG(it->st_mode) && !S_ISLNK(it->st_mode)) return ENOTSUP;
    copyfile_state_t state = copyfile_state_alloc();
    copyfile_state_set(state, COPYFILE_STATE_STATUS_CB, &on_copy);
    copyfile_state_set(state, COPYFILE_STATE_STATUS_CTX, c);
    c->of_file = 0;
    errno = 0;
    int done = copyfile(from, to, state, COPYFILE_ALL | COPYFILE_NOFOLLOW | COPYFILE_EXCL | COPYFILE_CLONE);
    int why = c->why ?: done == 0 ? 0 : errno ?: EIO;
    copyfile_state_free(state);
    if (why == 0) why = copy_birth(it, to);
    if (why) return why;
    // A clone has no progress, so the rest of the file comes here.
    if (it->st_size > c->of_file) c->bytes += (uint64_t)(it->st_size - c->of_file);
    c->items++;
    tell_copied(c);
    return 0;
}
static bool counterpart(char *out, size_t room, const char *path, size_t top, const char *copy) {
    return snprintf(out, room, "%s%s", copy, path + top) < (int)room;
}
// Copies a file or a folder with all that belongs to it to a path where nothing is. 0, or why not: what is there then
// is not whole. `copied` is how many bytes and items.
//
// `copyfile` could do whole folders, but it gives a folder its permissions first, and then can't fill a read-only one.
int32_t files_copy(uint64_t handle, uint64_t ticket, const uint8_t *from, size_t from_length, const uint8_t *to,
                   size_t to_length, uint64_t *copied, size_t count) {
    @autoreleasepool {
        if (count != 2) return EINVAL;
        NSString *a = text_of(from, from_length), *b = text_of(to, to_length);
        MisoFiles *f = files_of(handle);
        Copy c = {.files = (__bridge void *)f, .ticket = ticket};
        char *roots[] = {(char *)a.UTF8String, NULL}, other[PATH_MAX];
        FTS *walk = fts_open(roots, FTS_PHYSICAL | FTS_NOCHDIR, NULL);
        if (!walk) return errno;
        int why = 0;
        errno = 0;
        for (FTSENT *e; why == 0 && (e = fts_read(walk));) {
            if ([f isStopped:ticket]) why = ECANCELED;
            else if (e->fts_info == FTS_DNR || e->fts_info == FTS_ERR || e->fts_info == FTS_NS) why = e->fts_errno ?: EIO;
            else if (!counterpart(other, sizeof other, e->fts_path, strlen(roots[0]), b.UTF8String)) why = ENAMETOOLONG;
            else if (e->fts_info == FTS_D) why = mkdir(other, 0700) == 0 ? 0 : errno;
            else if (e->fts_info == FTS_DP) {
                // Last, since its contents change its dates.
                why = copy_folder(e->fts_path, other);
            } else why = copy_one(&c, e->fts_path, e->fts_statp, other);
            errno = 0;
        }
        // The walk ends the same way when it can't go on.
        if (why == 0) why = errno;
        fts_close(walk);
        if (why) return why;
        copied[0] = c.bytes;
        copied[1] = c.items;
        return 0;
    }
}

// Whether another disk has room for something, before it is filled with a part of it. 0, or why not.
int32_t files_fits(uint64_t handle, uint64_t ticket, const uint8_t *path, size_t length, const uint8_t *folder,
                   size_t folder_length) {
    @autoreleasepool {
        NSString *top = text_of(path, length), *at = text_of(folder, folder_length);
        struct statfs disk;
        if (statfs(at.UTF8String, &disk) != 0) return errno;
        uint64_t room = (uint64_t)disk.f_bavail * disk.f_bsize, wants = 0;
        // The system makes this much when it is needed. Not every disk says it.
        NSNumber *more = nil;
        NSURL *url = [NSURL fileURLWithPath:at isDirectory:YES];
        [url getResourceValue:&more forKey:NSURLVolumeAvailableCapacityForImportantUsageKey error:NULL];
        if (more.unsignedLongLongValue > room) room = more.unsignedLongLongValue;
        MisoFiles *f = files_of(handle);
        char *roots[] = {(char *)top.UTF8String, NULL};
        FTS *walk = fts_open(roots, FTS_PHYSICAL | FTS_NOCHDIR, NULL);
        if (!walk) return errno;
        int why = 0;
        for (FTSENT *e; why == 0 && (e = fts_read(walk));) {
            if ([f isStopped:ticket]) why = ECANCELED;
            // What takes no blocks here, like a hole, may take none there.
            if (e->fts_info == FTS_F) wants += (uint64_t)e->fts_statp->st_blocks * 512;
            if (wants > room) why = ENOSPC;
        }
        fts_close(walk);
        return why;
    }
}

// How much there is to copy: bytes and items. 0, or why it can't be counted.
int32_t files_count(uint64_t handle, uint64_t ticket, const uint8_t *path, size_t length, uint64_t *out, size_t count) {
    @autoreleasepool {
        if (count != 2) return EINVAL;
        MisoFiles *f = files_of(handle);
        NSString *top = text_of(path, length);
        char *roots[] = {(char *)top.UTF8String, NULL};
        FTS *walk = fts_open(roots, FTS_PHYSICAL | FTS_NOCHDIR, NULL);
        if (!walk) return errno;
        out[0] = out[1] = 0;
        int why = 0;
        for (FTSENT *e; why == 0 && (e = fts_read(walk));) {
            if (out[1] % 256 == 0 && [f isStopped:ticket]) why = ECANCELED;
            if (e->fts_info == FTS_DP || e->fts_info == FTS_D) continue;
            out[1]++;
            if (e->fts_statp && e->fts_info != FTS_NS) out[0] += (uint64_t)e->fts_statp->st_size;
        }
        fts_close(walk);
        return why;
    }
}

// Whether a copy is what it was made from. Dates on some disks are only good for two seconds.
static bool is_same(const char *a, const struct stat *it, const char *b) {
    struct stat other;
    if (lstat(b, &other) != 0 || (it->st_mode & S_IFMT) != (other.st_mode & S_IFMT)) return false;
    if (S_ISLNK(it->st_mode)) {
        char x[PATH_MAX], y[PATH_MAX];
        ssize_t n = readlink(a, x, sizeof x), m = readlink(b, y, sizeof y);
        return n >= 0 && n == m && memcmp(x, y, (size_t)n) == 0;
    }
    if (!S_ISREG(it->st_mode)) return true;
    long apart = it->st_mtimespec.tv_sec - other.st_mtimespec.tv_sec;
    return it->st_size == other.st_size && apart <= 2 && apart >= -2;
}
// Whether everything in `from` is in its copy too, and the copy is safe on its disk.
int32_t files_check(const uint8_t *from, size_t from_length, const uint8_t *to, size_t to_length) {
    @autoreleasepool {
        NSString *a = text_of(from, from_length), *b = text_of(to, to_length);
        char *roots[] = {(char *)a.UTF8String, NULL}, other[PATH_MAX];
        FTS *walk = fts_open(roots, FTS_PHYSICAL | FTS_NOCHDIR, NULL);
        if (!walk) return errno;
        int why = 0;
        for (FTSENT *e; why == 0 && (e = fts_read(walk));) {
            if (e->fts_info == FTS_DP) continue;
            if (e->fts_info == FTS_DNR || e->fts_info == FTS_ERR || e->fts_info == FTS_NS) why = e->fts_errno ?: EIO;
            else if (!counterpart(other, sizeof other, e->fts_path, strlen(a.UTF8String), b.UTF8String)) why = ENAMETOOLONG;
            else if (!is_same(e->fts_path, e->fts_statp, other)) why = EIO;
        }
        fts_close(walk);
        if (why) return why;
        return sync_volume_np(b.UTF8String, SYNC_VOLUME_FULLSYNC | SYNC_VOLUME_WAIT) == 0 || errno == ENOTSUP ? 0 : errno;
    }
}

// Makes an empty folder with all that belongs to another one: dates, permissions, tags. 0, or why not.
int32_t files_shell(const uint8_t *from, size_t from_length, const uint8_t *to, size_t to_length) {
    @autoreleasepool {
        NSString *a = text_of(from, from_length), *b = text_of(to, to_length);
        if (mkdir(b.UTF8String, 0700) != 0) return errno;
        int why = copy_folder(a.UTF8String, b.UTF8String);
        if (why == 0) return 0;
        rmdir(b.UTF8String);
        return why;
    }
}
// Removes a folder that has nothing in it.
int32_t files_clear(const uint8_t *path, size_t length) {
    @autoreleasepool { return rmdir(text_of(path, length).UTF8String) == 0 ? 0 : errno; }
}

int32_t files_lock(const uint8_t *path, size_t length, bool on) {
    @autoreleasepool {
        const char *at = text_of(path, length).UTF8String;
        struct stat it;
        if (lstat(at, &it) != 0) return errno;
        uint32_t flags = on ? it.st_flags | UF_IMMUTABLE : it.st_flags & ~(uint32_t)UF_IMMUTABLE;
        return lchflags(at, flags) == 0 ? 0 : errno;
    }
}
// Gives a file these tags, each "Red\n6" with a 0 after it, and the color of the last one, as the Finder does.
int32_t files_tag(const uint8_t *path, size_t length, const uint8_t *tags, size_t tags_length) {
    @autoreleasepool {
        static const char *const NAME = "com.apple.metadata:_kMDItemUserTags";
        const char *at = text_of(path, length).UTF8String;
        NSMutableArray<NSString *> *all = [[text_of(tags, tags_length) componentsSeparatedByString:@"\0"] mutableCopy];
        [all removeObject:@""];
        uint8_t finder[32] = {0};
        getxattr(at, XATTR_FINDERINFO_NAME, finder, sizeof finder, 0, XATTR_NOFOLLOW);
        int color = 0;
        for (NSString *tag in all) {
            int one = [tag componentsSeparatedByString:@"\n"].lastObject.intValue;
            if (one > 0 && one < 8) color = one;
        }
        finder[9] = (uint8_t)((finder[9] & ~0x0e) | color << 1);
        bool empty = true;
        for (size_t i = 0; i < sizeof finder; i++) empty = empty && finder[i] == 0;
        int done;
        if (all.count == 0) done = removexattr(at, NAME, XATTR_NOFOLLOW) == 0 || errno == ENOATTR ? 0 : -1;
        else {
            NSData *data = [NSPropertyListSerialization dataWithPropertyList:all
                                                                      format:NSPropertyListBinaryFormat_v1_0
                                                                     options:0
                                                                       error:NULL];
            done = setxattr(at, NAME, data.bytes, data.length, 0, XATTR_NOFOLLOW);
        }
        if (done != 0) return errno;
        done = empty ? removexattr(at, XATTR_FINDERINFO_NAME, XATTR_NOFOLLOW)
                     : setxattr(at, XATTR_FINDERINFO_NAME, finder, sizeof finder, 0, XATTR_NOFOLLOW);
        return done == 0 || errno == ENOATTR || errno == EPERM ? 0 : errno;
    }
}

// Writes an alias to `target` at a path where nothing is.
int32_t files_alias(const uint8_t *target, size_t target_length, const uint8_t *at, size_t at_length) {
    @autoreleasepool {
        NSURL *to = [NSURL fileURLWithPath:text_of(target, target_length)];
        NSURL *place = [NSURL fileURLWithPath:text_of(at, at_length)];
        int held = open(place.path.UTF8String, O_CREAT | O_EXCL | O_WRONLY | O_NOFOLLOW | O_CLOEXEC, 0666);
        if (held < 0) return errno;
        close(held);
        NSError *error = nil;
        NSData *data = [to bookmarkDataWithOptions:NSURLBookmarkCreationSuitableForBookmarkFile
                    includingResourceValuesForKeys:nil
                                     relativeToURL:nil
                                             error:&error];
        if (data && [NSURL writeBookmarkData:data toURL:place options:0 error:&error]) return 0;
        NSError *below = error.userInfo[NSUnderlyingErrorKey];
        return [below.domain isEqualToString:NSPOSIXErrorDomain] && below.code > 0 ? (int32_t)below.code : EIO;
    }
}

// Packs what is in the folder `from`, or `from` itself with its name if `whole`, into an archive at a path where
// nothing is. 0, or why not.
int32_t files_pack(uint64_t handle, uint64_t ticket, const uint8_t *from, size_t from_length, bool whole,
                   const uint8_t *to, size_t to_length) {
    @autoreleasepool {
        MisoFiles *f = files_of(handle);
        NSTask *task = [NSTask new];
        task.executableURL = [NSURL fileURLWithPath:@"/usr/bin/ditto"];
        NSMutableArray *words = [@[ @"-c", @"-k", @"--sequesterRsrc" ] mutableCopy];
        if (whole) [words addObject:@"--keepParent"];
        [words addObjectsFromArray:@[ text_of(from, from_length), text_of(to, to_length) ]];
        task.arguments = words;
        task.standardInput = task.standardOutput = task.standardError = NSFileHandle.fileHandleWithNullDevice;
        dispatch_semaphore_t ended = dispatch_semaphore_create(0);
        task.terminationHandler = ^(NSTask *t) {
            (void)t;
            dispatch_semaphore_signal(ended);
        };
        if (![task launchAndReturnError:NULL]) return EIO;
        bool stopped = false;
        while (dispatch_semaphore_wait(ended, dispatch_time(DISPATCH_TIME_NOW, 50 * NSEC_PER_MSEC)) != 0) {
            if (stopped || ![f isStopped:ticket]) continue;
            stopped = true;
            [task terminate];
        }
        return stopped ? ECANCELED : task.terminationStatus == 0 ? 0 : EIO;
    }
}

// Deletes for good: one name in an open folder, and all below it. It never goes through a link or to another disk.
// With `copy`, only what is the same there: whatever changed or came since stays.
typedef struct {
    MisoFiles *files;
    uint64_t ticket;
    dev_t disk;
    const char *copy;
    size_t top;
} Removal;
static int remove_at(Removal *r, int folder, const char *name, const char *path) {
    if ([r->files isStopped:r->ticket]) return ECANCELED;
    struct stat it;
    if (fstatat(folder, name, &it, AT_SYMLINK_NOFOLLOW) != 0) return errno;
    if (it.st_dev != r->disk) return EXDEV;
    if (r->copy) {
        char other[PATH_MAX];
        if (!counterpart(other, sizeof other, path, r->top, r->copy) || !is_same(path, &it, other)) return ESTALE;
    }
    if (it.st_flags & UF_IMMUTABLE) {
        // Locked things inside go with what they are in. The person agreed to all of it.
        int file = openat(folder, name, O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK);
        if (file >= 0) {
            fchflags(file, it.st_flags & ~(uint32_t)UF_IMMUTABLE);
            close(file);
        } else lchflags(path, it.st_flags & ~(uint32_t)UF_IMMUTABLE);
    }
    if (!S_ISDIR(it.st_mode)) return unlinkat(folder, name, 0) == 0 ? 0 : errno;
    int inside = openat(folder, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (inside < 0) return errno;
    // Nothing can go from a read-only folder. It gets its permissions back if it stays.
    bool opens = it.st_uid == geteuid() && (it.st_mode & S_IRWXU) != S_IRWXU && fchmod(inside, it.st_mode | S_IRWXU) == 0;
    int first = 0;
    int listing = dup(inside);
    DIR *all = listing >= 0 ? fdopendir(listing) : NULL;
    if (!all) first = errno;
    // The names first: a folder that loses files while it is read can skip some.
    NSMutableArray<NSData *> *names = [NSMutableArray new];
    for (struct dirent *e; all && (e = readdir(all));) {
        if (strcmp(e->d_name, ".") == 0 || strcmp(e->d_name, "..") == 0) continue;
        [names addObject:[NSData dataWithBytes:e->d_name length:strlen(e->d_name) + 1]];
    }
    if (all) closedir(all);
    for (NSData *one in names) {
        @autoreleasepool {
            char below[PATH_MAX];
            const char *text = one.bytes;
            int why = snprintf(below, sizeof below, "%s/%s", path, text) < (int)sizeof below
                          ? remove_at(r, inside, text, below) : ENAMETOOLONG;
            if (why && !first) first = why;
            if (why == ECANCELED) break;
        }
    }
    if (!first && unlinkat(folder, name, AT_REMOVEDIR) != 0) first = errno;
    if (first && opens) fchmod(inside, it.st_mode & ALLPERMS);
    close(inside);
    return first;
}
// `graves.blood` says what may be given to this. 0, or the first thing that went wrong: the rest is gone.
int32_t files_remove(uint64_t handle, uint64_t ticket, const uint8_t *path, size_t length, const uint8_t *copy,
                     size_t copy_length) {
    @autoreleasepool {
        NSString *at = text_of(path, length), *other = text_of(copy, copy_length);
        NSString *around = at.stringByDeletingLastPathComponent, *name = at.lastPathComponent;
        if (![at hasPrefix:@"/"] || !name.length || [name isEqualToString:@"/"] || [name isEqualToString:@".."] ||
            [name isEqualToString:@"."]) return EINVAL;
        int folder = open(around.UTF8String, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        if (folder < 0) return errno;
        struct stat it;
        int why = fstatat(folder, name.UTF8String, &it, AT_SYMLINK_NOFOLLOW) == 0 ? 0 : errno;
        // Not a disk that is mounted there.
        struct stat parent;
        if (why == 0 && fstat(folder, &parent) != 0) why = errno;
        if (why == 0 && parent.st_dev != it.st_dev) why = EXDEV;
        Removal r = {files_of(handle), ticket, it.st_dev, other.length ? other.UTF8String : NULL, strlen(at.UTF8String)};
        if (why == 0) why = remove_at(&r, folder, name.UTF8String, at.UTF8String);
        close(folder);
        return why;
    }
}
