// The folders that everything here has to stay in. They are held open, and whatever is asked for is opened too and
// compared with them, so that a link, "..", another spelling or a mounted disk doesn't lead out. Without a fence there
// is no `MisoFiles`, and nothing here works without one.
#include "files.h"
#include <errno.h>
#include <fcntl.h>
#include <pwd.h>
#include <string.h>
#include <unistd.h>

typedef struct {
    int folder;
    dev_t disk;
} Post;

// A path is in a folder, or it is that folder.
static bool is_in(const char *path, const char *folder) {
    size_t size = strlen(folder);
    if (strcmp(folder, "/") == 0) return true;
    return strncmp(path, folder, size) == 0 && (path[size] == 0 || path[size] == '/');
}
bool fence_holds(MisoFiles *f, int file) {
    struct stat it;
    char path[PATH_MAX], folder[PATH_MAX];
    if (!f || fstat(file, &it) != 0 || fcntl(file, F_GETPATH, path) != 0) return false;
    const Post *all = f->fence.bytes;
    for (size_t i = 0; i < f->fence.length / sizeof(Post); i++) {
        // A disk that is mounted in one of them is not a part of it.
        if (all[i].disk != it.st_dev || fcntl(all[i].folder, F_GETPATH, folder) != 0) continue;
        if (is_in(path, folder)) return true;
    }
    return false;
}
// The folder that something is in, with links followed. What isn't a folder has the place of the one that it is in: a
// file with two names could tell the other one.
static int check_around(MisoFiles *f, const char *path) {
    const char *name = strrchr(path, '/');
    if (path[0] != '/') return EINVAL;
    char around[PATH_MAX];
    size_t size = name == path ? 1 : (size_t)(name - path);
    if (size >= sizeof around) return ENAMETOOLONG;
    memcpy(around, path, size);
    around[size] = 0;
    int folder = open(around, O_SEARCH | O_DIRECTORY | O_CLOEXEC);
    if (folder < 0) {
        int why = errno;
        // Nothing is said about a place outside, not even that nothing is there.
        return why == ENOENT && size > 1 ? check_around(f, around) ?: ENOENT : EPERM;
    }
    int why = fence_holds(f, folder) ? 0 : EPERM;
    close(folder);
    return why;
}
int fence_at(MisoFiles *f, const char *path) {
    if (path[0] != '/') return EINVAL;
    int file = open(path, O_EVTONLY | O_SYMLINK | O_CLOEXEC | O_NONBLOCK);
    struct stat it;
    if (file >= 0 && fstat(file, &it) == 0 && S_ISDIR(it.st_mode)) {
        int why = fence_holds(f, file) ? 0 : EPERM;
        close(file);
        return why;
    }
    if (file >= 0) close(file);
    return check_around(f, path);
}
int fence_through(MisoFiles *f, const char *path) {
    char real[PATH_MAX];
    if (path[0] != '/') return EINVAL;
    if (!realpath(path, real)) return fence_at(f, path) ?: ENOENT;
    return fence_at(f, real);
}
int fence_open(MisoFiles *f, const char *path, int *folder) {
    *folder = open(path, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    if (*folder < 0) return fence_through(f, path) ?: errno ?: EIO;
    if (fence_holds(f, *folder)) return 0;
    close(*folder);
    *folder = -1;
    return EPERM;
}
NSArray<NSString *> *fence_folders(MisoFiles *f) {
    NSMutableArray<NSString *> *all = [NSMutableArray new];
    const Post *posts = f->fence.bytes;
    char path[PATH_MAX];
    for (size_t i = 0; i < f->fence.length / sizeof(Post); i++)
        if (fcntl(posts[i].folder, F_GETPATH, path) == 0) [all addObject:@(path)];
    return all;
}

bool fence_needs(MisoFiles *f, const struct stat *it) {
    const Post *posts = f->fence.bytes;
    for (size_t i = 0; i < f->fence.length / sizeof(Post); i++) {
        // Up from there, by the folders themselves: a path could be written in another way.
        int at = openat(posts[i].folder, ".", O_SEARCH | O_DIRECTORY | O_CLOEXEC);
        struct stat own, last = {0};
        bool found = false;
        while (at >= 0 && fstat(at, &own) == 0) {
            found = own.st_dev == it->st_dev && own.st_ino == it->st_ino;
            if (found || (own.st_dev == last.st_dev && own.st_ino == last.st_ino)) break;
            last = own;
            int up = openat(at, "..", O_SEARCH | O_DIRECTORY | O_CLOEXEC);
            close(at);
            at = up;
        }
        if (at >= 0) close(at);
        if (found) return true;
    }
    return false;
}

// For now nobody can work on a person's own files: the home of whoever runs this is refused, with all in it and around
// it.
static bool is_home(const char *folder) {
    char room[4096], home[PATH_MAX];
    struct passwd entry, *found = NULL;
    if (getpwuid_r(getuid(), &entry, room, sizeof room, &found) != 0 || !found || !realpath(found->pw_dir, home)) return true;
    return is_in(folder, home) || is_in(home, folder);
}
// In a folder for temporary files, and not that folder itself. The rest of the disk belongs to the system or to people.
static bool is_throwaway(const char *folder) {
    char own[PATH_MAX], real[PATH_MAX];
    size_t size = confstr(_CS_DARWIN_USER_TEMP_DIR, own, sizeof own);
    bool in_own = size > 0 && size <= sizeof own && realpath(own, real) && is_in(folder, real) && strcmp(folder, real) != 0;
    return in_own || strncmp(folder, "/private/tmp/", strlen("/private/tmp/")) == 0;
}
// What else may be named: a folder in the home, or a disk of its own where disks are, which the system's never are.
static bool is_other_disk(int file, const char *folder, NSString *home) {
    static const char *const DISKS = "/Volumes/";
    struct statfs disk;
    if (home && is_in(folder, home.UTF8String)) return true;
    if (strncmp(folder, DISKS, strlen(DISKS)) != 0 || strchr(folder + strlen(DISKS), '/')) return false;
    return fstatfs(file, &disk) == 0 && !(disk.f_flags & MNT_ROOTFS) && strcmp(disk.f_mntonname, folder) == 0;
}
// The home and the app's own folder come first.
NSMutableData *fence_make(NSString *folders) {
    NSMutableData *all = [NSMutableData new];
    bool good = true;
    NSString *home = nil;
    for (NSString *path in [folders componentsSeparatedByString:@"\0"]) {
        if (!path.length) continue;
        Post one = {.folder = open(path.UTF8String, O_EVTONLY | O_DIRECTORY | O_CLOEXEC)};
        struct stat it;
        char real[PATH_MAX];
        if (one.folder < 0) {
            good = false;
            continue;
        }
        if (fstat(one.folder, &it) != 0 || fcntl(one.folder, F_GETPATH, real) != 0 || is_home(real)) good = false;
        else if (all.length < 2 * sizeof one) good = good && is_throwaway(real);
        else good = good && is_other_disk(one.folder, real, home);
        if (good && !home) home = @(real);
        one.disk = it.st_dev;
        [all appendBytes:&one length:sizeof one];
    }
    if (good && all.length) return all;
    fence_free(all);
    return nil;
}
void fence_free(NSMutableData *fence) {
    const Post *all = fence.bytes;
    for (size_t i = 0; i < fence.length / sizeof(Post); i++) close(all[i].folder);
}

// Whether something can't go anywhere: a folder of the fence, what has one in it, and the top of a disk.
bool files_stays(uint64_t handle, const uint8_t *path, size_t length) {
    @autoreleasepool {
        NSString *at = text_of(path, length);
        struct stat it, around;
        if (lstat(at.UTF8String, &it) != 0) return false;
        if (!S_ISDIR(it.st_mode)) return false;
        // By its own path: nobody may look into the thing itself, perhaps.
        if (stat(at.stringByDeletingLastPathComponent.UTF8String, &around) != 0) return true;
        return around.st_dev != it.st_dev || fence_needs(files_of(handle), &it);
    }
}
// For the calls that go by a path in other files: 0, ENOENT if its folder isn't there, or EPERM for one outside.
int32_t files_allows(uint64_t handle, const uint8_t *path, size_t length) {
    @autoreleasepool { return fence_at(files_of(handle), text_of(path, length).UTF8String); }
}
