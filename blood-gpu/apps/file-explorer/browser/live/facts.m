// Questions about one file, about disks, and what the Mac does with files besides changing them. Each is answered from
// a thread of its own.
#include "files.h"
#include <sys/sysctl.h>
#include <AppKit/AppKit.h>
#include <ImageIO/ImageIO.h>
#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <pwd.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/xattr.h>
#include <time.h>
#include <unistd.h>

static void later(dispatch_block_t work) {
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        @autoreleasepool { work(); }
    });
}
static void failed(MisoFiles *f, uint64_t ticket, int why) {
    MisoNews *n = [MisoNews kind:NEWS_FAILED ticket:ticket];
    n->extra = (uint64_t)why;
    [f post:n];
}
static bool is_alias(int file, const struct stat *it) {
    uint8_t finder[32];
    return S_ISREG(it->st_mode) && fgetxattr(file, XATTR_FINDERINFO_NAME, finder, sizeof finder, 0, 0) == sizeof finder &&
           finder[8] & 0x80;
}
// Where an alias leads, without asking anybody and without connecting to a server. nil if it is lost. The system reads
// it by its path, so what it says counts only if the same file is still there.
static NSString *target_of(const Held *h, NSString *path) {
    NSURL *to = [NSURL URLByResolvingAliasFileAtURL:[NSURL fileURLWithPath:path]
                                            options:NSURLBookmarkResolutionWithoutUI | NSURLBookmarkResolutionWithoutMounting
                                              error:NULL];
    return is_still(h) ? to.path : nil;
}
// Follows links and aliases to what they lead to, all of it inside. 0 with its real path, or why not.
static int lead(MisoFiles *f, NSString *asked, NSString **found) {
    NSString *at = asked;
    // Nobody learns whether something is there from a question about a place outside.
    int outside = fence_at(f, at.UTF8String);
    if (outside) return outside;
    // An alias can lead to another one. A circle ends too.
    for (int i = 0; i < 16; i++) {
        char real[PATH_MAX];
        if (!realpath(at.UTF8String, real)) return errno;
        at = @(real);
        Held h;
        int why = hold(f, real, &h), file;
        if (why) return why;
        bool other = open_at(h.folder, h.name, &h.it, &file) == 0 && is_alias(file, &h.it);
        if (file >= 0) close(file);
        NSString *next = other ? target_of(&h, at) : nil;
        let_go(&h);
        if (!other) {
            *found = at;
            return 0;
        }
        if (!next) return ENOENT;
        at = next;
    }
    return ELOOP;
}

// Follows links and aliases to what they lead to, and tells of that.
void files_resolve(uint64_t handle, uint64_t ticket, const uint8_t *path, size_t length) {
    @autoreleasepool {
        MisoFiles *f = files_of(handle);
        NSString *asked = text_of(path, length);
        later(^{
            NSString *at = nil;
            MisoNews *n = [MisoNews kind:NEWS_FOUND ticket:ticket];
            int why = lead(f, asked, &at);
            if (!why) why = item_read(f, n, at.UTF8String, false);
            why ? failed(f, ticket, why) : [f post:n];
        });
    }
}

static id property_of(int file, const char *name) {
    ssize_t size = fgetxattr(file, name, NULL, 0, 0, 0);
    if (size <= 0 || size > 1 << 20) return nil;
    NSMutableData *data = [NSMutableData dataWithLength:(NSUInteger)size];
    size = fgetxattr(file, name, data.mutableBytes, data.length, 0, 0);
    if (size <= 0) return nil;
    data.length = (NSUInteger)size;
    return [NSPropertyListSerialization propertyListWithData:data options:0 format:NULL error:NULL];
}
static void add_text(MisoNews *n, NSString *text) {
    // A 0 ends each.
    const char *chars = text.UTF8String ?: "";
    [n->text appendBytes:chars length:strlen(chars) + 1];
}
static size_t read_piece(void *file, void *to, off_t at, size_t size) {
    ssize_t n = pread((int)(intptr_t)file, to, size, at);
    return n > 0 ? (size_t)n : 0;
}
// How large a picture is on the screen, or nil.
static NSString *dimensions_of(int file, off_t size) {
    CGDataProviderDirectCallbacks read = {.getBytesAtPosition = read_piece};
    CGDataProviderRef data = CGDataProviderCreateDirect((void *)(intptr_t)file, size, &read);
    CGImageSourceRef image = data ? CGImageSourceCreateWithDataProvider(data, NULL) : NULL;
    NSString *out = nil;
    if (image) {
        NSDictionary *facts = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(image, 0, NULL));
        NSNumber *w = facts[(__bridge NSString *)kCGImagePropertyPixelWidth];
        NSNumber *h = facts[(__bridge NSString *)kCGImagePropertyPixelHeight];
        bool turned = [facts[(__bridge NSString *)kCGImagePropertyOrientation] intValue] >= 5;
        if (w && h) out = [NSString stringWithFormat:@"%@×%@", turned ? h : w, turned ? w : h];
        CFRelease(image);
    }
    if (data) CFRelease(data);
    return out;
}
// The version of an app or another bundle, or nil.
static NSString *version_of(int folder) {
    enum { MOST = 1 << 20 };
    int file = openat(folder, "Contents/Info.plist", O_RDONLY | O_NOFOLLOW_ANY | O_CLOEXEC | O_NONBLOCK);
    if (file < 0) return nil;
    NSMutableData *text = [NSMutableData dataWithLength:MOST];
    ssize_t n = read(file, text.mutableBytes, MOST);
    close(file);
    if (n <= 0) return nil;
    text.length = (NSUInteger)n;
    id facts = [NSPropertyListSerialization propertyListWithData:text options:0 format:NULL error:NULL];
    id version = [facts isKindOfClass:NSDictionary.class] ? facts[@"CFBundleShortVersionString"] : nil;
    return [version isKindOfClass:NSString.class] ? version : nil;
}
static void add_details(MisoNews *n, const Held *h, int file, NSString *asked) {
    const struct stat it = h->it;
    [n number:it.st_mode & 07777];
    id comment = file < 0 ? nil : property_of(file, "com.apple.metadata:kMDItemFinderComment");
    id from = file < 0 ? nil : property_of(file, "com.apple.metadata:kMDItemWhereFroms");
    NSMutableArray<NSString *> *sources = [NSMutableArray new];
    if ([from isKindOfClass:NSArray.class])
        for (id one in from)
            if ([one isKindOfClass:NSString.class] && [one length]) [sources addObject:one];
    [n number:sources.count];
    uint8_t finder[32] = {0};
    if (file >= 0) fgetxattr(file, XATTR_FINDERINFO_NAME, finder, sizeof finder, 0, 0);
    [n number:S_ISLNK(it.st_mode) ? 0 : finder[9] >> 4 & 1];
    struct statfs disk;
    if (S_ISDIR(it.st_mode) && file >= 0 && fstatfs(file, &disk) == 0 && strcmp(disk.f_mntonname, asked.UTF8String) == 0) {
        add_room(n, asked);
    } else {
        [n number:0];
        [n number:0];
    }
    char room[1024];
    struct passwd user, *has_user = NULL;
    struct group group, *has_group = NULL;
    getpwuid_r(it.st_uid, &user, room, sizeof room, &has_user);
    add_text(n, has_user ? @(user.pw_name) : [NSString stringWithFormat:@"%u", it.st_uid]);
    getgrgid_r(it.st_gid, &group, room, sizeof room, &has_group);
    add_text(n, has_group ? @(group.gr_name) : [NSString stringWithFormat:@"%u", it.st_gid]);
    add_text(n, [comment isKindOfClass:NSString.class] ? comment : @"");
    NSString *target = @"";
    if (S_ISLNK(it.st_mode)) {
        char to[PATH_MAX];
        ssize_t used = readlinkat(h->folder, h->name, to, sizeof to - 1);
        to[used > 0 ? used : 0] = 0;
        target = @(to) ?: @"";
    } else if (file >= 0 && is_alias(file, &it)) target = target_of(h, asked) ?: @"";
    add_text(n, target);
    add_text(n, (S_ISDIR(it.st_mode) && file >= 0 ? version_of(file) : nil) ?: @"");
    for (NSString *one in sources) add_text(n, one);
    // Reading one that is only in iCloud would fetch it.
    bool reads = S_ISREG(it.st_mode) && !(it.st_flags & SF_DATALESS) && file >= 0;
    NSString *dimensions = reads ? dimensions_of(file, it.st_size) : nil;
    if (!dimensions) return;
    add_text(n, @"Dimensions");
    add_text(n, dimensions);
}
// The item, its mode, how many sources, whether its ending is hidden, the room of a volume or two times 0, and texts:
// owner, group, comment, target, version, the sources, and pairs of what else is known.
void files_details(uint64_t handle, uint64_t ticket, const uint8_t *path, size_t length) {
    @autoreleasepool {
        MisoFiles *f = files_of(handle);
        NSString *asked = text_of(path, length);
        later(^{
            MisoNews *n = [MisoNews kind:NEWS_DETAILS ticket:ticket];
            Held h;
            int why = hold_through(f, asked.UTF8String, &h), file = -1;
            if (!why) {
                why = item_read_at(f, n, &h, asked.UTF8String);
                // What can't be read is told without what is in it.
                int closed = why ?: open_at(h.folder, h.name, &h.it, &file);
                if (closed == ESTALE) why = closed;
                if (!why) add_details(n, &h, file, asked);
                if (file >= 0) close(file);
                let_go(&h);
            }
            why ? failed(f, ticket, why) : [f post:n];
        });
    }
}

// Holds a folder that may be reached through links, to walk through it. "." is its name there.
static int hold_folder(MisoFiles *f, NSString *path, Held *h) {
    *h = (Held){.folder = -1, .name = "."};
    int why = fence_open(f, path.UTF8String, &h->folder);
    if (why) return why;
    return fstat(h->folder, &h->it) == 0 ? 0 : errno;
}
// Counts what is in a folder. A file with two names in it counts once.
void files_measure(uint64_t handle, uint64_t ticket, const uint8_t *path, size_t length) {
    @autoreleasepool {
        MisoFiles *f = files_of(handle);
        NSString *asked = text_of(path, length);
        later(^{
            Held h;
            int why = hold_folder(f, asked, &h);
            // A single file.
            if (why == ENOTDIR) why = hold_through(f, asked.UTF8String, &h);
            if (why) {
                failed(f, ticket, why);
                return;
            }
            __block uint64_t size = 0, on_disk = 0, items = 0;
            NSMutableSet<NSNumber *> *twice = [NSMutableSet new];
            why = walk(f, &h, asked.UTF8String, true, ^(const Visit *v) {
                if (items % 256 == 0 && [f isStopped:ticket]) return ECANCELED;
                if (v->what == WALK_OUT || (v->what == WALK_BAD && v->file >= 0)) return 0;
                if (v->level > 0) items++;
                if (!v->it || S_ISDIR(v->it->st_mode)) return 0;
                if (v->it->st_nlink > 1) {
                    NSNumber *file = @(v->it->st_ino);
                    if ([twice containsObject:file]) return 0;
                    [twice addObject:file];
                }
                size += (uint64_t)v->it->st_size;
                on_disk += (uint64_t)v->it->st_blocks * 512;
                return 0;
            });
            let_go(&h);
            if ([f isStopped:ticket]) return;
            if (why) {
                failed(f, ticket, why);
                return;
            }
            MisoNews *n = [MisoNews kind:NEWS_MEASURED ticket:ticket];
            [n number:size];
            [n number:on_disk];
            [n number:items];
            [f post:n];
        });
    }
}

// Which symbol a disk has, and whether it can go: the numbers of `news.blood`.
enum { DISK_OWN, DISK_EXTERNAL, DISK_IMAGE, DISK_SERVER, DISK_EJECTS = 8 };
// Tells of every disk that a person sees. With `within`, only of those in that folder, for an app without a window.
static void tell_volumes(MisoFiles *f, NSString *within) {
    NSArray *keys = @[
        NSURLVolumeIsBrowsableKey, NSURLVolumeIsLocalKey, NSURLVolumeIsInternalKey, NSURLVolumeIsEjectableKey,
        NSURLVolumeIsRemovableKey, NSURLVolumeIsRootFileSystemKey
    ];
    MisoNews *n = [MisoNews kind:NEWS_VOLUMES ticket:0];
    NSMutableArray<NSNumber *> *whats = [NSMutableArray new];
    // Doesn't wait for a server that is away.
    struct statfs *all;
    int count = getmntinfo_r_np(&all, MNT_NOWAIT);
    for (int i = 0; i < count; i++) {
        NSString *path = @(all[i].f_mntonname);
        bool root = [path isEqualToString:@"/"];
        if (within.length ? ![path hasPrefix:[within stringByAppendingString:@"/"]]
                          : !root && (all[i].f_flags & MNT_DONTBROWSE)) continue;
        if (fence_at(f, path.UTF8String) != 0) continue;
        NSURL *url = [NSURL fileURLWithPath:path isDirectory:YES];
        bool local = all[i].f_flags & MNT_LOCAL;
        uint64_t what = root ? DISK_OWN : DISK_EXTERNAL;
        if (!local) what = DISK_SERVER;
        else {
            NSDictionary *is = [url resourceValuesForKeys:keys error:NULL];
            if (![is[NSURLVolumeIsBrowsableKey] boolValue] && !root && !within.length) continue;
            if (!root && [is[NSURLVolumeIsInternalKey] boolValue]) what = DISK_OWN;
        }
        if (item_read(f, n, path.UTF8String, false) != 0) continue;
        [whats addObject:@(what | (root ? 0 : DISK_EJECTS))];
    }
    if (count > 0) free(all);
    for (NSNumber *what in whats) [n number:what.unsignedLongLongValue];
    [f post:n];
}
// Tells of the disks now, and again when one comes or goes.
void files_volumes(uint64_t handle, const uint8_t *within, size_t length) {
    @autoreleasepool {
        MisoFiles *f = files_of(handle);
        NSString *only = text_of(within, length);
        if (!f->volumes) {
            int folder = open(only.length ? only.UTF8String : "/Volumes", O_EVTONLY | O_CLOEXEC);
            if (folder >= 0 && !fence_holds(f, folder)) {
                close(folder);
                folder = -1;
            }
            if (folder >= 0) {
                dispatch_queue_t queue = dispatch_queue_create("miso.files.volumes", DISPATCH_QUEUE_SERIAL);
                f->volumes = dispatch_source_create(DISPATCH_SOURCE_TYPE_VNODE, (uintptr_t)folder,
                                                    DISPATCH_VNODE_WRITE | DISPATCH_VNODE_LINK, queue);
                __weak MisoFiles *weak = f;
                dispatch_source_set_event_handler(f->volumes, ^{
                    MisoFiles *still = weak;
                    if (still) @autoreleasepool { tell_volumes(still, only); }
                });
                dispatch_source_set_cancel_handler(f->volumes, ^{ close(folder); });
                dispatch_resume(f->volumes);
            }
        }
        later(^{ tell_volumes(f, only); });
    }
}

// Looks for files below a folder without Spotlight: by a word in the name, by a tag, or those that were opened. For an
// app without a window, and for disks without an index.
enum { FIND_NAME, FIND_TAG, FIND_OPENED, FIND_LIMIT = 10000 };
static bool fits_words(const Visit *v, uint64_t what, NSString *text, NSArray<NSString *> *all) {
    if (what == FIND_NAME) {
        NSString *name = @(v->name);
        bool any = false;
        for (NSString *word in all) {
            if (!word.length) continue;
            any = true;
            if (![name localizedStandardContainsString:word]) return false;
        }
        return any;
    }
    int file = openat(v->folder, v->name, O_EVTONLY | O_SYMLINK | O_CLOEXEC | O_NONBLOCK);
    if (file < 0) return false;
    bool fits = false;
    if (what == FIND_TAG) {
        id tags = property_of(file, "com.apple.metadata:_kMDItemUserTags");
        if ([tags isKindOfClass:NSArray.class])
            for (id tag in tags)
                fits = fits || ([tag isKindOfClass:NSString.class] &&
                                [[tag componentsSeparatedByString:@"\n"][0] isEqualToString:text]);
    } else fits = fgetxattr(file, "com.apple.lastuseddate#PS", NULL, 0, 0, 0) > 0;
    close(file);
    return fits;
}
void files_find(uint64_t handle, uint64_t ticket, const uint8_t *folder, size_t length, uint64_t what,
                const uint8_t *words, size_t words_length) {
    @autoreleasepool {
        MisoFiles *f = files_of(handle);
        NSString *top = text_of(folder, length), *text = text_of(words, words_length);
        later(^{
            NSArray<NSString *> *all = [text componentsSeparatedByCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
            Held h;
            int why = hold_folder(f, top, &h);
            if (why) {
                failed(f, ticket, why);
                return;
            }
            __block MisoNews *n = [MisoNews kind:NEWS_LISTED ticket:ticket];
            __block uint64_t found = 0, seen = 0;
            walk(f, &h, top.UTF8String, true, ^(const Visit *v) {
                if (found >= FIND_LIMIT || (seen++ % 256 == 0 && [f isStopped:ticket])) return ECANCELED;
                if (v->what == WALK_OUT || v->what == WALK_BAD || v->level == 0) return 0;
                // Nobody looks for what is hidden, or in the parts of a package.
                if (v->name[0] == '.' || v->it->st_flags & UF_HIDDEN) return v->what == WALK_IN ? WALK_SKIP : 0;
                if (!fits_words(v, what, text, all)) return 0;
                Held one = {.folder = v->folder, .name = v->name, .it = *v->it};
                if (item_read_at(f, n, &one, v->path) == 0) found++;
                if (n->numbers.length >= 1000 * ITEM_NUMBERS * 8) {
                    [f post:n];
                    n = [MisoNews kind:NEWS_LISTED ticket:ticket];
                }
                return 0;
            });
            let_go(&h);
            n->extra = 1;
            [f post:n];
        });
    }
}

// Tells of files that somebody else found. One that is gone by now is left out.
static void tell_found(MisoFiles *f, uint64_t ticket, NSArray<NSString *> *paths) {
    MisoNews *n = [MisoNews kind:NEWS_LISTED ticket:ticket];
    for (NSString *path in paths) {
        @autoreleasepool {
            if ([f isStopped:ticket]) return;
            if (!path.length || item_read(f, n, path.UTF8String, false) != 0) continue;
            if (n->numbers.length >= 1000 * ITEM_NUMBERS * 8) {
                [f post:n];
                n = [MisoNews kind:NEWS_LISTED ticket:ticket];
            }
        }
    }
    n->extra = 1;
    [f post:n];
}
void files_known(uint64_t handle, uint64_t ticket, const uint8_t *paths, size_t length) {
    @autoreleasepool {
        MisoFiles *f = files_of(handle);
        NSArray<NSString *> *all = [text_of(paths, length) componentsSeparatedByString:@"\0"];
        later(^{ tell_found(f, ticket, all); });
    }
}
// Asks Spotlight, in one folder or on all disks. It answers once.
void files_spotlight(uint64_t handle, uint64_t ticket, const uint8_t *query, size_t length, const uint8_t *within,
                     size_t within_length) {
    @autoreleasepool {
        MisoFiles *f = files_of(handle);
        NSString *what = text_of(query, length), *folder = text_of(within, within_length);
        later(^{
            int outside = folder.length ? fence_through(f, folder.UTF8String) : 0;
            if (outside) {
                failed(f, ticket, outside);
                return;
            }
            MDQueryRef q = MDQueryCreate(NULL, (__bridge CFStringRef)what, NULL, NULL);
            if (!q) {
                failed(f, ticket, EINVAL);
                return;
            }
            NSArray<NSString *> *scope = folder.length ? @[ folder ] : fence_folders(f);
            MDQuerySetSearchScope(q, (__bridge CFArrayRef)scope, 0);
            MDQuerySetMaxCount(q, FIND_LIMIT);
            if (!MDQueryExecute(q, kMDQuerySynchronous)) {
                CFRelease(q);
                failed(f, ticket, EIO);
                return;
            }
            NSMutableArray<NSString *> *paths = [NSMutableArray new];
            for (CFIndex i = 0; i < MDQueryGetResultCount(q); i++) {
                MDItemRef item = (MDItemRef)MDQueryGetResultAtIndex(q, i);
                NSString *path = item ? CFBridgingRelease(MDItemCopyAttribute(item, kMDItemPath)) : nil;
                if (path) [paths addObject:path];
            }
            CFRelease(q);
            tell_found(f, ticket, paths);
        });
    }
}

// The folders that are the Trash of a person: that of the home, and one on each other disk. Servers have none, and one
// that is away would hold up everybody. A 0 after each. False if there is no room for them.
bool files_trashes(uint64_t handle, const uint8_t *home, size_t length, uint8_t *text, size_t room, uint64_t *used, size_t one) {
    @autoreleasepool {
        if (one != 1) return false;
        NSMutableData *out = [NSMutableData new];
        NSMutableArray<NSString *> *all = [@[ [text_of(home, length) stringByAppendingPathComponent:@".Trash"] ] mutableCopy];
        struct statfs *disks;
        int count = getmntinfo_r_np(&disks, MNT_NOWAIT);
        for (int i = 0; i < count; i++) {
            if (!(disks[i].f_flags & MNT_LOCAL) || disks[i].f_flags & MNT_DONTBROWSE) continue;
            if (fence_at(files_of(handle), disks[i].f_mntonname) != 0) continue;
            NSString *trash = [NSString stringWithFormat:@"%s/.Trashes/%u", disks[i].f_mntonname, getuid()];
            if (![trash hasPrefix:@"//"]) [all addObject:trash];
        }
        if (count > 0) free(disks);
        for (NSString *path in all) {
            // A disk can bring a link in its place, which leads to files that nobody put there.
            int real = open(path.UTF8String, O_EVTONLY | O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW_ANY);
            struct stat it;
            bool own = real >= 0 && fence_holds(files_of(handle), real) && fstat(real, &it) == 0 && it.st_uid == getuid();
            if (real >= 0) close(real);
            if (own) [out appendBytes:path.UTF8String length:strlen(path.UTF8String) + 1];
        }
        if (out.length > room) return false;
        memcpy(text, out.bytes, out.length);
        used[0] = out.length;
        return true;
    }
}

// Opens files with the app at `app`, or each with its own.
void files_open(uint64_t handle, uint64_t ticket, const uint8_t *paths, size_t length, const uint8_t *app, size_t app_length) {
    @autoreleasepool {
        MisoFiles *f = files_of(handle);
        NSArray<NSString *> *asked = [text_of(paths, length) componentsSeparatedByString:@"\0"];
        NSString *with = text_of(app, app_length);
        later(^{
            // The system would follow an alias to anywhere, so it gets only what the alias leads to.
            NSMutableArray<NSURL *> *urls = [NSMutableArray new];
            int why = 0;
            for (NSString *path in asked) {
                NSString *real = nil;
                if (!path.length || why) continue;
                why = lead(f, path, &real);
                if (real) [urls addObject:[NSURL fileURLWithPath:real]];
            }
            if (!why && with.length) why = fence_through(f, with.UTF8String);
            if (why) {
                failed(f, ticket, why);
                return;
            }
            NSWorkspaceOpenConfiguration *how = [NSWorkspaceOpenConfiguration configuration];
            void (^done)(NSError *) = ^(NSError *error) {
                error ? failed(f, ticket, EIO) : [f post:[MisoNews kind:NEWS_DONE ticket:ticket]];
            };
            if (with.length) {
                [NSWorkspace.sharedWorkspace openURLs:urls
                                 withApplicationAtURL:[NSURL fileURLWithPath:with]
                                        configuration:how
                                    completionHandler:^(NSRunningApplication *a, NSError *e) { (void)a; done(e); }];
                return;
            }
            // All that belong to one app go to it at once, so that it opens them as one.
            NSMutableDictionary<NSURL *, NSMutableArray<NSURL *> *> *by_app = [NSMutableDictionary new];
            for (NSURL *url in urls) {
                NSURL *own = [NSWorkspace.sharedWorkspace URLForApplicationToOpenURL:url];
                if (!own) {
                    failed(f, ticket, ENOEXEC);
                    return;
                }
                if (!by_app[own]) by_app[own] = [NSMutableArray new];
                [by_app[own] addObject:url];
            }
            dispatch_group_t group = dispatch_group_create();
            __block NSError *first = nil;
            for (NSURL *own in by_app) {
                dispatch_group_enter(group);
                [NSWorkspace.sharedWorkspace openURLs:by_app[own]
                                 withApplicationAtURL:own
                                        configuration:how
                                    completionHandler:^(NSRunningApplication *a, NSError *e) {
                                        (void)a;
                                        @synchronized(group) { first = first ?: e; }
                                        dispatch_group_leave(group);
                                    }];
            }
            dispatch_group_notify(group, dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ done(first); });
        });
    }
}
void files_apps(uint64_t handle, uint64_t ticket, const uint8_t *path, size_t length) {
    @autoreleasepool {
        MisoFiles *f = files_of(handle);
        NSURL *url = [NSURL fileURLWithPath:text_of(path, length)];
        later(^{
            int why = fence_through(f, url.fileSystemRepresentation);
            if (!why && access(url.path.UTF8String, F_OK) != 0) why = errno;
            if (why) {
                failed(f, ticket, why);
                return;
            }
            NSURL *usual = [NSWorkspace.sharedWorkspace URLForApplicationToOpenURL:url];
            NSMutableOrderedSet<NSURL *> *all = [NSMutableOrderedSet new];
            if (usual) [all addObject:usual];
            [all addObjectsFromArray:[NSWorkspace.sharedWorkspace URLsForApplicationsToOpenURL:url]];
            MisoNews *n = [MisoNews kind:NEWS_APPS ticket:ticket];
            n->extra = usual ? 1 : 0;
            for (NSURL *app in all) {
                add_text(n, app.path);
                // An app outside is only named.
                bool inside = fence_at(f, app.fileSystemRepresentation) == 0;
                NSString *name = inside ? [NSFileManager.defaultManager displayNameAtPath:app.path] : app.lastPathComponent;
                add_text(n, name.stringByDeletingPathExtension);
            }
            [f post:n];
        });
    }
}
void files_eject(uint64_t handle, uint64_t ticket, const uint8_t *path, size_t length) {
    @autoreleasepool {
        MisoFiles *f = files_of(handle);
        NSURL *url = [NSURL fileURLWithPath:text_of(path, length) isDirectory:YES];
        later(^{
            const char *at = url.fileSystemRepresentation;
            struct statfs disk;
            int why = fence_through(f, at);
            // The disk that a folder is on is not the one to eject.
            if (!why && statfs(at, &disk) != 0) why = errno;
            char real[PATH_MAX];
            if (!why && (!realpath(at, real) || strcmp(real, disk.f_mntonname) != 0)) why = EINVAL;
            if (why) {
                failed(f, ticket, why);
                return;
            }
            [NSFileManager.defaultManager
                unmountVolumeAtURL:url
                           options:NSFileManagerUnmountAllPartitionsAndEjectDisk | NSFileManagerUnmountWithoutUI
                 completionHandler:^(NSError *error) {
                     if (!error) [f post:[MisoNews kind:NEWS_DONE ticket:ticket]];
                     else failed(f, ticket, error.code == NSFileManagerUnmountBusyError ? EBUSY : EIO);
                 }];
        });
    }
}

// The time in seconds, and how far the person's clock is ahead of the one in Greenwich.
void files_clock(int64_t *out, size_t count) {
    if (count != 2) return;
    time_t now = time(NULL);
    struct tm here;
    localtime_r(&now, &here);
    out[0] = now;
    out[1] = here.tm_gmtoff;
}

// When a process began, or 0 if there is none, and what time it is, in microseconds.
void files_began(uint64_t process, uint64_t *out, size_t count) {
    if (count != 2) return;
    struct kinfo_proc about;
    size_t size = sizeof about;
    int which[] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, (int)process};
    memset(&about, 0, sizeof about);
    bool found = process <= INT32_MAX && sysctl(which, 4, &about, &size, NULL, 0) == 0 && size > 0;
    struct timeval began = about.kp_proc.p_starttime;
    out[0] = found ? (uint64_t)began.tv_sec * 1000000 + (uint64_t)began.tv_usec : 0;
    out[1] = clock_gettime_nsec_np(CLOCK_REALTIME) / 1000;
}
