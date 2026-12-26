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
#include <sys/acl.h>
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
// What keeps a file from getting another name, from being changed and from being deleted.
enum { LOCKS = UF_IMMUTABLE | UF_APPEND };
// Takes the rules for others off something of ours, since they can forbid even its owner to delete or rename it.
static void strip_rules(const char *path) {
    acl_t none = acl_init(0);
    if (!none) return;
    acl_set_link_np(path, ACL_TYPE_EXTENDED, none);
    acl_free(none);
}
// Whether files there have attributes of their own. Elsewhere the system keeps them in a second file, "._name".
static bool has_attributes(const char *path) {
    struct statfs disk;
    struct attrlist what = {.bitmapcount = ATTR_BIT_MAP_COUNT, .volattr = ATTR_VOL_INFO | ATTR_VOL_CAPABILITIES};
    struct {
        uint32_t length;
        vol_capabilities_attr_t can;
    } __attribute__((aligned(4), packed)) has;
    if (statfs(path, &disk) != 0 || getattrlist(disk.f_mntonname, &what, &has, sizeof has, 0) != 0) return true;
    return has.can.capabilities[VOL_CAPABILITIES_INTERFACES] & VOL_CAP_INT_EXTENDED_ATTR;
}
// Whether this is such a second file. It is copied and goes with the first one.
static bool is_second(const char *path, const char *name) {
    if (strncmp(name, "._", 2) != 0 || !name[2]) return false;
    char first[PATH_MAX];
    size_t around = strlen(path) - strlen(name);
    struct stat it;
    return snprintf(first, sizeof first, "%.*s%s", (int)around, path, name + 2) < (int)sizeof first && lstat(first, &it) == 0;
}
// What an original was when it was copied. Any change of it, also of its tags, has another date of change.
typedef struct {
    uint64_t file;
    off_t size;
    struct timespec changed;
} Original;
static Original original_of(const struct stat *it, bool made_up) {
    Original o;
    memset(&o, 0, sizeof o);
    o.file = number_of(it, made_up);
    o.size = it->st_size;
    o.changed = it->st_ctimespec;
    return o;
}
// `noted` is when. It is by itself, since names of one file have to be found by the rest.
typedef struct {
    Original it;
    time_t noted;
} Known;
static void remember(MisoFiles *f, uint64_t ticket, const char *path, const struct stat *it, bool made_up) {
    Known k;
    memset(&k, 0, sizeof k);
    k.it = original_of(it, made_up);
    k.noted = time(NULL);
    @synchronized(f->originals) {
        if (!f->originals[@(ticket)]) f->originals[@(ticket)] = [NSMutableDictionary new];
        f->originals[@(ticket)][@(path)] = [NSData dataWithBytes:&k length:sizeof k];
    }
}
// The date of a change right before it was noted proves nothing on a disk with whole seconds: UNSURE.
enum { CHANGED, UNSURE, UNCHANGED };
static int state_of(MisoFiles *f, uint64_t ticket, const char *path, const struct stat *it, bool made_up, bool exact) {
    NSData *known;
    @synchronized(f->originals) { known = f->originals[@(ticket)][@(path)]; }
    if (!known) return CHANGED;
    const Known *k = known.bytes;
    Original now = original_of(it, made_up);
    if (k->it.file != now.file || k->it.size != now.size) return CHANGED;
    bool same = memcmp(&k->it, &now, sizeof now) == 0;
    if (exact) return same ? UNCHANGED : CHANGED;
    // Such a disk also cuts the dates off when a file leaves the memory.
    if (labs(k->it.changed.tv_sec - now.changed.tv_sec) > 2) return CHANGED;
    return same && it->st_ctimespec.tv_sec + 3 < k->noted ? UNCHANGED : UNSURE;
}
// One of the names of a file went, which changes the date for the others.
static void forget_name(MisoFiles *f, uint64_t ticket, const struct stat *before, int file, bool made_up) {
    struct stat now;
    if (fstat(file, &now) != 0 || now.st_size != before->st_size ||
        now.st_mtimespec.tv_sec != before->st_mtimespec.tv_sec || now.st_mtimespec.tv_nsec != before->st_mtimespec.tv_nsec) return;
    Original was = original_of(before, made_up);
    Known is;
    memset(&is, 0, sizeof is);
    is.it = original_of(&now, made_up);
    is.noted = time(NULL);
    NSData *new = [NSData dataWithBytes:&is length:sizeof is];
    @synchronized(f->originals) {
        NSMutableDictionary<NSString *, NSData *> *all = f->originals[@(ticket)];
        for (NSString *path in all.allKeys) {
            if (memcmp(&((const Known *)all[path].bytes)->it, &was, sizeof was) == 0) all[path] = new;
        }
    }
}
// Whether everything that belongs to a file besides its text is in the copy too.
static bool has_same_extras(const char *a, const char *b) {
    ssize_t size = listxattr(a, NULL, 0, XATTR_NOFOLLOW);
    if (size <= 0) return size == 0 || errno == ENOTSUP || errno == EPERM;
    NSMutableData *names = [NSMutableData dataWithLength:(NSUInteger)size + 1];
    size = listxattr(a, names.mutableBytes, names.length - 1, XATTR_NOFOLLOW);
    if (size < 0) return false;
    for (const char *name = names.bytes; name < (const char *)names.bytes + size; name += strlen(name) + 1) {
        // The system's own note, which it writes anew.
        if (strcmp(name, "com.apple.provenance") == 0) continue;
        ssize_t n = getxattr(a, name, NULL, 0, 0, XATTR_NOFOLLOW), m = getxattr(b, name, NULL, 0, 0, XATTR_NOFOLLOW);
        if (n < 0 || n != m) return false;
        NSMutableData *x = [NSMutableData dataWithLength:(NSUInteger)n], *y = [NSMutableData dataWithLength:(NSUInteger)n];
        if (getxattr(a, name, x.mutableBytes, (size_t)n, 0, XATTR_NOFOLLOW) != n ||
            getxattr(b, name, y.mutableBytes, (size_t)n, 0, XATTR_NOFOLLOW) != n || ![x isEqualToData:y]) return false;
    }
    return true;
}
// Reads a file and its copy. 0, ESTALE if they aren't the same, or why not.
static int compare(MisoFiles *f, uint64_t ticket, const char *a, const char *b) {
    enum { PIECE = 1 << 20 };
    int x = open(a, O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK);
    int y = open(b, O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK);
    int why = x < 0 || y < 0 ? errno : 0;
    char *one = malloc(PIECE), *other = malloc(PIECE);
    // Not what is in memory of an older state of a file on a server.
    if (why == 0) fcntl(x, F_NOCACHE, 1);
    for (off_t at = 0; why == 0;) {
        if ([f isStopped:ticket]) why = ECANCELED;
        ssize_t n = pread(x, one, PIECE, at), m = pread(y, other, PIECE, at);
        if (n < 0 || m < 0) why = errno ?: EIO;
        else if (n != m || memcmp(one, other, (size_t)n) != 0) why = ESTALE;
        if (n <= 0) break;
        at += n;
    }
    free(one);
    free(other);
    if (x >= 0) close(x);
    if (y >= 0) close(y);
    return why ?: has_same_extras(a, b) ? 0 : ESTALE;
}
// Gives a copy the date that the original was made, which `copyfile` leaves out. 0, or why not.
static int copy_birth(const struct stat *it, const char *to) {
    struct stat there;
    if (lstat(to, &there) != 0) return errno;
    if (memcmp(&there.st_birthtimespec, &it->st_birthtimespec, sizeof there.st_birthtimespec) == 0) return 0;
    // A locked one can't have another date.
    bool locked = there.st_flags & LOCKS;
    if (locked && lchflags(to, there.st_flags & ~(uint32_t)LOCKS) != 0) return errno;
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
    int done = copyfile(from, to, state, COPYFILE_ALL | COPYFILE_NOFOLLOW | COPYFILE_EXCL | COPYFILE_CLONE |
                                             COPYFILE_DATA_SPARSE);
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
// Whether a walk may go into the folder that it comes to now. That can be a disk that is mounted there.
static int may_enter(MisoFiles *f, const FTSENT *e) { return e->fts_info == FTS_D ? fence_at(f, e->fts_path) : 0; }
static int both_inside(MisoFiles *f, NSString *a, NSString *b) {
    return fence_at(f, a.UTF8String) ?: fence_at(f, b.UTF8String);
}
static bool counterpart(char *out, size_t room, const char *path, size_t top, const char *copy) {
    return snprintf(out, room, "%s%s", copy, path + top) < (int)room;
}
// Copies a file or a folder with all that belongs to it to a path where nothing is. 0, or why not: what is there then
// is not whole. `copied` is how many bytes and items. The top one can still get another name: `files_finish` gives it
// what could forbid that.
//
// `copyfile` could do whole folders, but it gives a folder its permissions first, and then can't fill a read-only one.
int32_t files_copy(uint64_t handle, uint64_t ticket, const uint8_t *from, size_t from_length, const uint8_t *to,
                   size_t to_length, uint64_t *copied, size_t count) {
    @autoreleasepool {
        if (count != 2) return EINVAL;
        NSString *a = text_of(from, from_length), *b = text_of(to, to_length);
        MisoFiles *f = files_of(handle);
        int outside = both_inside(f, a, b);
        // `b` isn't there yet, but its folder is.
        if (outside) return outside;
        Copy c = {.files = (__bridge void *)f, .ticket = ticket};
        char *roots[] = {(char *)a.UTF8String, NULL}, other[PATH_MAX];
        FTS *walk = fts_open(roots, FTS_PHYSICAL | FTS_NOCHDIR, NULL);
        if (!walk) return errno;
        int why = 0;
        bool seconds = !has_attributes(roots[0]);
        struct statfs volume;
        bool made_up = statfs(roots[0], &volume) == 0 && disk_makes_up(&volume);
        errno = 0;
        for (FTSENT *e; why == 0 && (e = fts_read(walk));) {
            if (seconds && e->fts_level > 0 && is_second(e->fts_path, e->fts_name)) continue;
            // Before anything of it is read, so that a change during the copy counts.
            if (e->fts_statp && e->fts_info != FTS_DP && e->fts_info != FTS_NS) {
                remember(f, ticket, e->fts_path, e->fts_statp, made_up);
            }
            why = may_enter(f, e);
            if (why) break;
            if ([f isStopped:ticket]) why = ECANCELED;
            else if (e->fts_info == FTS_DNR || e->fts_info == FTS_ERR || e->fts_info == FTS_NS) why = e->fts_errno ?: EIO;
            else if (!counterpart(other, sizeof other, e->fts_path, strlen(roots[0]), b.UTF8String)) why = ENAMETOOLONG;
            else if (e->fts_info == FTS_D) why = mkdir(other, 0700) == 0 ? fence_at(f, other) : errno;
            else if (e->fts_info == FTS_DP) {
                // Last, since its contents change its dates.
                why = copy_folder(e->fts_path, other);
            } else why = copy_one(&c, e->fts_path, e->fts_statp, other);
            errno = 0;
        }
        // The walk ends the same way when it can't go on.
        if (why == 0) why = errno;
        fts_close(walk);
        struct stat top;
        if (why == 0) {
            const char *made = b.UTF8String;
            strip_rules(made);
            if (lstat(made, &top) != 0) why = errno;
            else if (top.st_flags & LOCKS && lchflags(made, top.st_flags & ~(uint32_t)LOCKS) != 0) why = errno;
        }
        // Two names that are one on this disk.
        if (why == EEXIST) why = ENAMETOOLONG;
        if (why) return why;
        copied[0] = c.bytes;
        copied[1] = c.items;
        return 0;
    }
}

// Gives a copy with its last name the rules and locks of the original.
int32_t files_finish(uint64_t handle, const uint8_t *from, size_t from_length, const uint8_t *to, size_t to_length) {
    @autoreleasepool {
        NSString *old = text_of(from, from_length), *new = text_of(to, to_length);
        int outside = both_inside(files_of(handle), old, new);
        if (outside) return outside;
        const char *a = old.UTF8String, *b = new.UTF8String;
        struct stat it, there;
        if (lstat(a, &it) != 0 || lstat(b, &there) != 0) return errno;
        if (copyfile(a, b, NULL, COPYFILE_ACL | COPYFILE_NOFOLLOW) != 0 && errno != ENOTSUP) return errno;
        if (!(it.st_flags & LOCKS)) return 0;
        return lchflags(b, there.st_flags | (it.st_flags & LOCKS)) == 0 || errno == ENOTSUP ? 0 : errno;
    }
}
// Whether a person may delete something, which a move to another disk does at its end. 0, or why not.
int32_t files_may_go(uint64_t handle, const uint8_t *path, size_t length) {
    @autoreleasepool {
        const char *at = text_of(path, length).UTF8String;
        struct stat it;
        int outside = fence_at(files_of(handle), at);
        if (outside) return outside;
        if (lstat(at, &it) != 0) return errno;
        // This would ask about what the link leads to.
        if (S_ISLNK(it.st_mode)) return 0;
        return access(at, _DELETE_OK) == 0 ? 0 : errno;
    }
}

// Whether another disk has room for something, before it is filled with a part of it. 0, or why not.
int32_t files_fits(uint64_t handle, uint64_t ticket, const uint8_t *path, size_t length, const uint8_t *folder,
                   size_t folder_length) {
    @autoreleasepool {
        NSString *top = text_of(path, length), *at = text_of(folder, folder_length);
        MisoFiles *f = files_of(handle);
        struct statfs disk;
        int outside = both_inside(f, top, at);
        if (outside) return outside;
        if (statfs(at.UTF8String, &disk) != 0) return errno;
        uint64_t room = (uint64_t)disk.f_bavail * disk.f_bsize, wants = 0;
        // The system makes this much when it is needed. Not every disk says it.
        NSNumber *more = nil;
        NSURL *url = [NSURL fileURLWithPath:at isDirectory:YES];
        [url getResourceValue:&more forKey:NSURLVolumeAvailableCapacityForImportantUsageKey error:NULL];
        if (more.unsignedLongLongValue > room) room = more.unsignedLongLongValue;
        char *roots[] = {(char *)top.UTF8String, NULL};
        FTS *walk = fts_open(roots, FTS_PHYSICAL | FTS_NOCHDIR, NULL);
        if (!walk) return errno;
        int why = 0;
        for (FTSENT *e; why == 0 && (e = fts_read(walk));) {
            why = may_enter(f, e);
            if (why) break;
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
        int outside = fence_at(f, top.UTF8String);
        if (outside) return outside;
        char *roots[] = {(char *)top.UTF8String, NULL};
        FTS *walk = fts_open(roots, FTS_PHYSICAL | FTS_NOCHDIR, NULL);
        if (!walk) return errno;
        out[0] = out[1] = 0;
        int why = 0;
        for (FTSENT *e; why == 0 && (e = fts_read(walk));) {
            why = may_enter(f, e);
            if (why) break;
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
int32_t files_check(uint64_t handle, const uint8_t *from, size_t from_length, const uint8_t *to, size_t to_length) {
    @autoreleasepool {
        NSString *a = text_of(from, from_length), *b = text_of(to, to_length);
        MisoFiles *f = files_of(handle);
        int outside = both_inside(f, a, b);
        if (outside) return outside;
        char *roots[] = {(char *)a.UTF8String, NULL}, other[PATH_MAX];
        FTS *walk = fts_open(roots, FTS_PHYSICAL | FTS_NOCHDIR, NULL);
        if (!walk) return errno;
        int why = 0;
        bool seconds = !has_attributes(roots[0]);
        for (FTSENT *e; why == 0 && (e = fts_read(walk));) {
            if (e->fts_info == FTS_DP || (seconds && e->fts_level > 0 && is_second(e->fts_path, e->fts_name))) continue;
            why = may_enter(f, e);
            if (why) break;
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
int32_t files_shell(uint64_t handle, const uint8_t *from, size_t from_length, const uint8_t *to, size_t to_length) {
    @autoreleasepool {
        NSString *a = text_of(from, from_length), *b = text_of(to, to_length);
        int outside = both_inside(files_of(handle), a, b);
        if (outside) return outside;
        if (mkdir(b.UTF8String, 0700) != 0) return errno;
        int why = copy_folder(a.UTF8String, b.UTF8String);
        if (why == 0) return 0;
        rmdir(b.UTF8String);
        return why;
    }
}
// Removes a folder that has nothing in it.
int32_t files_clear(uint64_t handle, const uint8_t *path, size_t length) {
    @autoreleasepool {
        const char *at = text_of(path, length).UTF8String;
        int outside = fence_at(files_of(handle), at);
        if (outside) return outside;
        return rmdir(at) == 0 ? 0 : errno;
    }
}

// Opens the file `id`, also a link itself, to change what belongs to it: 0, or why not. What can't be read can't be
// opened. Then `file` is -1, and only the path is left.
static int open_only(MisoFiles *f, const char *path, const uint64_t *id, int *file, struct stat *it) {
    int folder;
    *file = -1;
    int why = disk_open(path, id, &folder, it);
    if (folder >= 0 && !fence_holds(f, folder)) why = EPERM;
    if (why == 0) {
        *file = openat(folder, strrchr(path, '/') + 1, O_EVTONLY | O_SYMLINK | O_CLOEXEC | O_NONBLOCK);
        struct stat held;
        if (*file < 0) why = errno == EACCES || errno == EPERM ? 0 : errno;
        else if (fstat(*file, &held) != 0 || held.st_dev != it->st_dev || held.st_ino != it->st_ino) why = ESTALE;
    }
    if (folder >= 0) close(folder);
    if (why && *file >= 0) close(*file);
    return why;
}
int32_t files_lock(uint64_t handle, const uint8_t *path, size_t length, bool on, const uint64_t *id, size_t count) {
    @autoreleasepool {
        const char *at = text_of(path, length).UTF8String;
        struct stat it;
        int file;
        if (count != 2) return EINVAL;
        int why = open_only(files_of(handle), at, id, &file, &it);
        if (why) return why;
        uint32_t flags = on ? it.st_flags | UF_IMMUTABLE : it.st_flags & ~(uint32_t)UF_IMMUTABLE;
        why = (file < 0 ? lchflags(at, flags) : fchflags(file, flags)) == 0 ? 0 : errno;
        if (file >= 0) close(file);
        return why;
    }
}
// Gives a file these tags, each "Red\n6" with a 0 after it, and the color of the last one, as the Finder does.
int32_t files_tag(uint64_t handle, const uint8_t *path, size_t length, const uint8_t *tags, size_t tags_length, const uint64_t *id,
                  size_t count) {
    @autoreleasepool {
        static const char *const NAME = "com.apple.metadata:_kMDItemUserTags";
        const char *at = text_of(path, length).UTF8String;
        struct stat it;
        int file;
        if (count != 2) return EINVAL;
        int why = open_only(files_of(handle), at, id, &file, &it);
        if (why) return why;
        // Nobody who can't read a file may change its tags.
        if (file < 0) return EACCES;
        NSMutableArray<NSString *> *all = [[text_of(tags, tags_length) componentsSeparatedByString:@"\0"] mutableCopy];
        [all removeObject:@""];
        uint8_t finder[32] = {0};
        fgetxattr(file, XATTR_FINDERINFO_NAME, finder, sizeof finder, 0, 0);
        int color = 0;
        for (NSString *tag in all) {
            int one = [tag componentsSeparatedByString:@"\n"].lastObject.intValue;
            if (one > 0 && one < 8) color = one;
        }
        finder[9] = (uint8_t)((finder[9] & ~0x0e) | color << 1);
        bool empty = true;
        for (size_t i = 0; i < sizeof finder; i++) empty = empty && finder[i] == 0;
        int done;
        if (all.count == 0) done = fremovexattr(file, NAME, 0) == 0 || errno == ENOATTR ? 0 : -1;
        else {
            NSData *data = [NSPropertyListSerialization dataWithPropertyList:all
                                                                      format:NSPropertyListBinaryFormat_v1_0
                                                                     options:0
                                                                       error:NULL];
            done = fsetxattr(file, NAME, data.bytes, data.length, 0, 0);
        }
        if (done != 0) why = errno;
        else {
            done = empty ? fremovexattr(file, XATTR_FINDERINFO_NAME, 0)
                         : fsetxattr(file, XATTR_FINDERINFO_NAME, finder, sizeof finder, 0, 0);
            why = done == 0 || errno == ENOATTR || errno == EPERM ? 0 : errno;
        }
        close(file);
        return why;
    }
}

// Hides the ending of a name, or shows it. `was` says how it was.
static int hide_ending(int file, bool on, uint64_t *was) {
    uint8_t finder[32] = {0};
    if (fgetxattr(file, XATTR_FINDERINFO_NAME, finder, sizeof finder, 0, 0) < 0 && errno != ENOATTR) return errno;
    *was = finder[9] >> 4 & 1;
    finder[9] = (uint8_t)((finder[9] & ~0x10) | (on ? 0x10 : 0));
    bool empty = true;
    for (size_t i = 0; i < sizeof finder; i++) empty = empty && finder[i] == 0;
    int done = empty ? fremovexattr(file, XATTR_FINDERINFO_NAME, 0)
                     : fsetxattr(file, XATTR_FINDERINFO_NAME, finder, sizeof finder, 0, 0);
    return done == 0 || errno == ENOATTR ? 0 : errno;
}
int32_t files_hide_ending(uint64_t handle, const uint8_t *path, size_t length, bool on, const uint64_t *id, size_t count, uint64_t *was,
                          size_t was_length) {
    @autoreleasepool {
        struct stat it;
        int file;
        if (count != 2 || was_length != 1) return EINVAL;
        int why = open_only(files_of(handle), text_of(path, length).UTF8String, id, &file, &it);
        if (why || file < 0) return why ?: EACCES;
        why = hide_ending(file, on, was);
        close(file);
        return why;
    }
}
// Gives a file a comment, or none for an empty text. `old` gets the one that it had. One that can't be kept for Undo
// stays, and so does what isn't a text. The Finder has a second copy among its own notes, which this doesn't touch.
static int comment(int file, NSString *text, uint8_t *old, size_t old_length, uint64_t *used) {
    static const char *const NAME = "com.apple.metadata:kMDItemFinderComment";
    ssize_t size = fgetxattr(file, NAME, NULL, 0, 0, 0);
    if (size < 0 && errno != ENOATTR) return errno;
    used[0] = 0;
    if (size > 0) {
        NSMutableData *data = [NSMutableData dataWithLength:(NSUInteger)size];
        if (fgetxattr(file, NAME, data.mutableBytes, data.length, 0, 0) != size) return EAGAIN;
        NSString *was = [NSPropertyListSerialization propertyListWithData:data options:0 format:NULL error:NULL];
        if (![was isKindOfClass:NSString.class]) return EFTYPE;
        NSData *chars = [was dataUsingEncoding:NSUTF8StringEncoding];
        if (!chars || chars.length > old_length) return EFBIG;
        [chars getBytes:old length:chars.length];
        used[0] = chars.length;
    }
    if (!text.length) return fremovexattr(file, NAME, 0) == 0 || errno == ENOATTR ? 0 : errno;
    NSData *data = [NSPropertyListSerialization dataWithPropertyList:text
                                                              format:NSPropertyListBinaryFormat_v1_0
                                                             options:0
                                                               error:NULL];
    if (!data) return EINVAL;
    return fsetxattr(file, NAME, data.bytes, data.length, 0, 0) == 0 ? 0 : errno;
}
int32_t files_comment(uint64_t handle, const uint8_t *path, size_t length, const uint8_t *text, size_t text_length, const uint64_t *id,
                      size_t count, uint8_t *old, size_t old_length, uint64_t *used, size_t used_length) {
    @autoreleasepool {
        struct stat it;
        int file;
        if (count != 2 || used_length != 1) return EINVAL;
        int why = open_only(files_of(handle), text_of(path, length).UTF8String, id, &file, &it);
        if (why || file < 0) return why ?: EACCES;
        why = comment(file, text_of(text, text_length), old, old_length, used);
        close(file);
        return why;
    }
}

// Writes an alias to `target` at a path where nothing is.
int32_t files_alias(uint64_t handle, const uint8_t *target, size_t target_length, const uint8_t *at, size_t at_length) {
    @autoreleasepool {
        int outside = both_inside(files_of(handle), text_of(target, target_length), text_of(at, at_length));
        if (outside) return outside;
        NSURL *to = [NSURL fileURLWithPath:text_of(target, target_length)];
        NSURL *place = [NSURL fileURLWithPath:text_of(at, at_length)];
        int held = open(place.path.UTF8String, O_CREAT | O_EXCL | O_WRONLY | O_NOFOLLOW | O_CLOEXEC, 0666);
        if (held < 0) return errno;
        struct stat own, there;
        bool known = fstat(held, &own) == 0;
        close(held);
        NSError *error = nil;
        NSData *data = [to bookmarkDataWithOptions:NSURLBookmarkCreationSuitableForBookmarkFile
                    includingResourceValuesForKeys:nil
                                     relativeToURL:nil
                                             error:&error];
        if (data && [NSURL writeBookmarkData:data toURL:place options:0 error:&error]) return 0;
        // Our own empty file, if it still is that.
        const char *left = place.path.UTF8String;
        if (known && lstat(left, &there) == 0 && there.st_ino == own.st_ino && there.st_size == 0) unlink(left);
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
        int outside = both_inside(f, text_of(from, from_length), text_of(to, to_length));
        if (outside) return outside;
        // `ditto` would wait for ever to read a pipe.
        char *roots[] = {(char *)text_of(from, from_length).UTF8String, NULL};
        FTS *walk = fts_open(roots, FTS_PHYSICAL | FTS_NOCHDIR, NULL);
        if (!walk) return errno;
        int why = 0;
        for (FTSENT *e; why == 0 && (e = fts_read(walk));) {
            why = may_enter(f, e);
            if (why) break;
            if ([f isStopped:ticket]) why = ECANCELED;
            if (e->fts_info == FTS_DEFAULT) why = ENOTSUP;
        }
        fts_close(walk);
        if (why) return why;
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
// The same numbers are in `graves.blood`.
enum { GRAVE_NAMED, GRAVE_TRASH, GRAVE_PART, GRAVE_MOVED };
typedef struct {
    MisoFiles *files;
    uint64_t ticket, how;
    dev_t disk;
    // Whether the disk makes up its numbers, and whether its dates are good to the last bit.
    bool made_up, exact;
    // Of something moved: where the copy is. Only what is the same there goes: whatever changed or came since stays.
    const char *copy;
    size_t top;
} Removal;
static int unlock_at(int folder, const char *name, const char *path, uint32_t flags) {
    int file = openat(folder, name, O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK);
    if (file < 0) return lchflags(path, flags);
    int done = fchflags(file, flags);
    close(file);
    return done;
}
static int remove_at(Removal *r, int folder, const char *name, const char *path);
// Removes what is in an open folder. 0, or the first thing that went wrong.
static int remove_inside(Removal *r, int folder, const char *path) {
    int first = 0;
    int listing = dup(folder);
    DIR *all = listing >= 0 ? fdopendir(listing) : NULL;
    if (!all) return errno;
    // The names first: a folder that loses files while it is read can skip some.
    NSMutableArray<NSData *> *names = [NSMutableArray new], *seconds = [NSMutableArray new];
    for (struct dirent *e; (e = readdir(all));) {
        if (strcmp(e->d_name, ".") == 0 || strcmp(e->d_name, "..") == 0) continue;
        // "._name" after "name", which takes it along on some disks.
        [strncmp(e->d_name, "._", 2) == 0 ? seconds : names addObject:[NSData dataWithBytes:e->d_name
                                                                                    length:strlen(e->d_name) + 1]];
    }
    closedir(all);
    [names addObjectsFromArray:seconds];
    for (NSData *one in names) {
        @autoreleasepool {
            char below[PATH_MAX];
            const char *text = one.bytes;
            int why = snprintf(below, sizeof below, "%s/%s", path, text) < (int)sizeof below
                          ? remove_at(r, folder, text, below) : ENAMETOOLONG;
            // It is gone, whoever did it.
            if (why == ENOENT) continue;
            if (why && !first) first = why;
            if (why == ECANCELED) break;
        }
    }
    return first;
}
static int remove_at(Removal *r, int folder, const char *name, const char *path) {
    if ([r->files isStopped:r->ticket]) return ECANCELED;
    struct stat it;
    if (fstatat(folder, name, &it, AT_SYMLINK_NOFOLLOW) != 0) return errno;
    if (it.st_dev != r->disk) return EXDEV;
    bool is_folder = S_ISDIR(it.st_mode), changed = false;
    if (r->how == GRAVE_MOVED) {
        char other[PATH_MAX];
        if (!counterpart(other, sizeof other, path, r->top, r->copy) || !is_same(path, &it, other)) return ESTALE;
        int state = state_of(r->files, r->ticket, path, &it, r->made_up, r->exact);
        if (state == UNSURE && S_ISREG(it.st_mode)) {
            struct stat now;
            int why = compare(r->files, r->ticket, path, other);
            if (why) return why;
            if (fstatat(folder, name, &now, AT_SYMLINK_NOFOLLOW) != 0) return errno;
            bool same = now.st_ino == it.st_ino && now.st_size == it.st_size &&
                        labs(now.st_mtimespec.tv_sec - it.st_mtimespec.tv_sec) <= 2 &&
                        labs(now.st_ctimespec.tv_sec - it.st_ctimespec.tv_sec) <= 2;
            if (!same) return ESTALE;
        } else if (state == UNSURE && !has_same_extras(path, other)) state = CHANGED;
        changed = state == CHANGED;
        // What is in a changed folder is looked at one by one.
        if (changed && !is_folder) return ESTALE;
    }
    if (r->how == GRAVE_PART) strip_rules(path);
    // Locked things inside go with what they are in. The person agreed to all of it.
    bool locked = it.st_flags & LOCKS;
    if (locked) unlock_at(folder, name, path, it.st_flags & ~(uint32_t)LOCKS);
    int first = 0;
    if (!is_folder) {
        int file = r->how == GRAVE_MOVED && it.st_nlink > 1 && S_ISREG(it.st_mode)
                       ? openat(folder, name, O_EVTONLY | O_NOFOLLOW | O_CLOEXEC) : -1;
        first = unlinkat(folder, name, 0) == 0 ? 0 : errno;
        if (file >= 0) {
            if (!first) forget_name(r->files, r->ticket, &it, file, r->made_up);
            close(file);
        }
    } else {
        int inside = openat(folder, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
        if (inside < 0) first = errno;
        else {
            // Nothing can go from a read-only folder.
            bool opens = it.st_uid == geteuid() && (it.st_mode & S_IRWXU) != S_IRWXU &&
                         fchmod(inside, it.st_mode | S_IRWXU) == 0;
            first = remove_inside(r, inside, path);
            if (!first && changed) first = ESTALE;
            if (!first && unlinkat(folder, name, AT_REMOVEDIR) != 0) first = errno;
            if (first && opens) fchmod(inside, it.st_mode & ALLPERMS);
            close(inside);
        }
    }
    // What stays is as it was.
    if (first && locked) unlock_at(folder, name, path, it.st_flags);
    return first;
}
// `graves.blood` says what may be given to this. 0, or the first thing that went wrong: the rest is gone. `id` is the
// disk and the file that it has to be, or zeros. No folder on the way may be a link.
int32_t files_remove(uint64_t handle, uint64_t ticket, uint64_t how, const uint8_t *path, size_t length,
                     const uint8_t *copy, size_t copy_length, const uint64_t *id, size_t count) {
    @autoreleasepool {
        NSString *at = text_of(path, length), *other = text_of(copy, copy_length);
        if (count != 2 || how > GRAVE_MOVED || (how == GRAVE_MOVED) != (other.length > 0)) return EINVAL;
        const char *real = at.UTF8String;
        int folder;
        struct stat it, parent;
        struct statfs volume;
        int why = disk_open(real, id, &folder, &it);
        if (folder < 0) return why;
        if (why == 0 && (fstat(folder, &parent) != 0 || fstatfs(folder, &volume) != 0)) why = errno;
        if (!fence_holds(files_of(handle), folder)) why = EPERM;
        // Not a disk that is mounted there.
        if (why == 0 && parent.st_dev != it.st_dev) why = EXDEV;
        // A Trash of somebody else is not for us to empty.
        if (why == 0 && how == GRAVE_TRASH && parent.st_uid != geteuid()) why = EPERM;
        if (why == 0) {
            Removal r = {files_of(handle), ticket, how, it.st_dev, disk_makes_up(&volume),
                         strcmp(volume.f_fstypename, "apfs") == 0, other.UTF8String, strlen(real)};
            why = remove_at(&r, folder, strrchr(real, '/') + 1, real);
        }
        close(folder);
        return why;
    }
}
