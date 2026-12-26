// Reads what a browser shows of a file. Folders are read in one go with all of it, which is many times faster than to
// ask for each file, on a server above all.
#include "files.h"
#include <AppKit/AppKit.h>
#include <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <sys/attr.h>
#include <sys/vnode.h>
#include <sys/xattr.h>
#include <unistd.h>

enum { PIECE = 1000, PIECE_TEXT = 512 * 1024 };
// So many files are looked at by one thread.
enum { AT_ONCE = 64 };
// `stat` leaves the birth of an unknown date before 1970, and dates go as numbers without a sign.
static const int64_t DATE_FROM = 1ll << 40;

typedef struct {
    const char *name;
    dev_t disk;
    uint64_t file;
    fsobj_type_t type;
    struct timespec created, modified, changed, added;
    uint32_t flags, mode, access, mount, more;
    uint8_t finder[32];
    off_t size, on_disk;
    int error;
} Fact;

static struct attrlist wanted(bool in_bulk) {
    return (struct attrlist){
        .bitmapcount = ATTR_BIT_MAP_COUNT,
        .commonattr = ATTR_CMN_RETURNED_ATTRS | (in_bulk ? ATTR_CMN_ERROR : 0) | ATTR_CMN_NAME | ATTR_CMN_DEVID |
                      ATTR_CMN_OBJTYPE | ATTR_CMN_CRTIME | ATTR_CMN_MODTIME | ATTR_CMN_CHGTIME | ATTR_CMN_FNDRINFO |
                      ATTR_CMN_ACCESSMASK | ATTR_CMN_FLAGS | ATTR_CMN_USERACCESS | ATTR_CMN_FILEID | ATTR_CMN_ADDEDTIME,
        .dirattr = ATTR_DIR_MOUNTSTATUS,
        .fileattr = ATTR_FILE_TOTALSIZE | ATTR_FILE_ALLOCSIZE,
        .forkattr = ATTR_CMNEXT_EXT_FLAGS,
    };
}
#define TAKE(bits, bit, field)                                                                                         \
    if ((bits) & (bit)) {                                                                                              \
        memcpy(&(field), at, sizeof(field));                                                                           \
        at += sizeof(field);                                                                                           \
    }
// What a disk doesn't know is left out, so the bits say what is there. They come in the order of their values, except
// for the failure.
static Fact fact_of(const char *entry) {
    Fact f = {.access = W_OK | R_OK};
    const char *at = entry + sizeof(uint32_t);
    attribute_set_t has;
    memcpy(&has, at, sizeof has);
    at += sizeof has;
    TAKE(has.commonattr, ATTR_CMN_ERROR, f.error);
    if (has.commonattr & ATTR_CMN_NAME) {
        attrreference_t name;
        memcpy(&name, at, sizeof name);
        f.name = at + name.attr_dataoffset;
        at += sizeof name;
    }
    TAKE(has.commonattr, ATTR_CMN_DEVID, f.disk);
    TAKE(has.commonattr, ATTR_CMN_OBJTYPE, f.type);
    TAKE(has.commonattr, ATTR_CMN_CRTIME, f.created);
    TAKE(has.commonattr, ATTR_CMN_MODTIME, f.modified);
    TAKE(has.commonattr, ATTR_CMN_CHGTIME, f.changed);
    TAKE(has.commonattr, ATTR_CMN_FNDRINFO, f.finder);
    TAKE(has.commonattr, ATTR_CMN_ACCESSMASK, f.mode);
    TAKE(has.commonattr, ATTR_CMN_FLAGS, f.flags);
    TAKE(has.commonattr, ATTR_CMN_USERACCESS, f.access);
    TAKE(has.commonattr, ATTR_CMN_FILEID, f.file);
    TAKE(has.commonattr, ATTR_CMN_ADDEDTIME, f.added);
    TAKE(has.dirattr, ATTR_DIR_MOUNTSTATUS, f.mount);
    TAKE(has.fileattr, ATTR_FILE_TOTALSIZE, f.size);
    TAKE(has.fileattr, ATTR_FILE_ALLOCSIZE, f.on_disk);
    TAKE(has.forkattr, ATTR_CMNEXT_EXT_FLAGS, f.more);
    return f;
}

bool item_is_ours(const char *name) { return strncmp(name, PART_PREFIX, strlen(PART_PREFIX)) == 0; }

static NSString *capital(NSString *s) {
    if (s.length == 0) return s;
    return [[s substringToIndex:1].localizedUppercaseString stringByAppendingString:[s substringFromIndex:1]];
}
// The type, its words, and whether a folder with this ending is shown as one file.
static NSArray *class_of(MisoFiles *f, const char *name, bool folder, bool runs) {
    const char *dot = strrchr(name, '.');
    NSString *ending = dot && dot != name && dot[1] ? [@(dot + 1) lowercaseString] : @"";
    NSString *key = [NSString stringWithFormat:@"%d%d%@", folder, runs && !ending.length, ending ?: @""];
    @synchronized(f->classes) {
        NSArray *known = f->classes[key];
        if (known) return known;
    }
    UTType *type = !ending.length ? nil
                                  : [UTType typeWithFilenameExtension:ending
                                                     conformingToType:folder ? UTTypeDirectory : UTTypeData];
    if (type.isDynamic) type = nil;
    bool package = folder && [type conformsToType:UTTypePackage];
    NSString *words = capital(type.localizedDescription ?: @"");
    NSArray *made;
    if (folder && !package) made = @[ @"public.folder", @"Folder", @NO ];
    else if (type) made = @[ type.identifier, words.length ? words : @"Document", @(package) ];
    else if (runs && !ending.length) made = @[ @"public.unix-executable", @"Unix Executable File", @NO ];
    else made = @[ @"public.data", @"Document", @NO ];
    @synchronized(f->classes) {
        // A folder of files that each have an ending of their own shouldn't stay in memory.
        if (f->classes.count > 5000) [f->classes removeAllObjects];
        f->classes[key] = made;
    }
    return made;
}
static const char *const TAGS = "com.apple.metadata:_kMDItemUserTags", *const USED = "com.apple.lastuseddate#PS";
// Which of the two a file has. Most have neither, and one question is quicker than two.
static void extras_of(int file, bool *tags, bool *used) {
    char names[4096];
    ssize_t n = flistxattr(file, names, sizeof names, 0);
    // Too many to list, so each is asked for.
    *tags = *used = n < 0 && errno == ERANGE;
    for (ssize_t i = 0; i < n; i += (ssize_t)strlen(names + i) + 1) {
        *tags = *tags || strcmp(names + i, TAGS) == 0;
        *used = *used || strcmp(names + i, USED) == 0;
    }
}
NSData *extra_of(int file, const char *name, int *why) {
    *why = 0;
    // It can grow between the two questions.
    for (int i = 0; i < 10; i++) {
        ssize_t size = fgetxattr(file, name, NULL, 0, 0, 0);
        if (size == 0 || (size < 0 && errno == ENOATTR)) return nil;
        if (size < 0 || size > 1 << 20) {
            *why = size < 0 ? errno : EFBIG;
            return nil;
        }
        NSMutableData *data = [NSMutableData dataWithLength:(NSUInteger)size];
        size = fgetxattr(file, name, data.mutableBytes, data.length, 0, 0);
        if (size > 0) {
            data.length = (NSUInteger)size;
            return data;
        }
        if (size < 0 && errno != ERANGE && errno != ENOATTR) break;
    }
    *why = errno ?: EIO;
    return nil;
}
NSArray<NSString *> *tags_of(int file, bool *whole) {
    int why;
    NSData *data = extra_of(file, TAGS, &why);
    NSMutableArray<NSString *> *out = [NSMutableArray new];
    *whole = !why;
    if (!data) return out;
    NSArray *tags = [NSPropertyListSerialization propertyListWithData:data options:0 format:NULL error:NULL];
    if (![tags isKindOfClass:NSArray.class]) {
        *whole = false;
        return out;
    }
    for (NSString *tag in tags) {
        // Any program can write half a character, which has no UTF-8, or a 0, which ends a tag here.
        const char *text = [tag isKindOfClass:NSString.class] ? tag.UTF8String : NULL;
        bool told = text && strlen(text) == [tag lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
        if (told) [out addObject:tag];
        // More than a name and a color is nothing that could be written again.
        *whole = *whole && told && text[0] && [tag componentsSeparatedByString:@"\n"].count <= 2;
    }
    return out;
}
// Each tag with a 0 after it.
static void add_tags(MisoNews *into, int file) {
    bool whole;
    for (NSString *tag in tags_of(file, &whole)) {
        const char *text = tag.UTF8String;
        [into->text appendBytes:text length:strlen(text) + 1];
    }
}
static uint64_t mix(uint64_t h, uint64_t v) {
    h ^= v + 0x9e3779b97f4a7c15ull + (h << 6) + (h >> 2);
    return h * 0xff51afd7ed558ccdull;
}
static uint64_t date(struct timespec t) { return (uint64_t)((int64_t)t.tv_sec + DATE_FROM); }

// What a link leads to. One that leads out leads nowhere.
static uint64_t link_kind(MisoFiles *f, int folder, const char *name, const char *path) {
    struct stat target;
    int file = openat(folder, name, O_EVTONLY | O_CLOEXEC | O_NONBLOCK);
    if (file < 0 || fstat(file, &target) != 0) {
        if (file >= 0) close(file);
        return KIND_LINK_NOTHING;
    }
    bool is_dir = S_ISDIR(target.st_mode), inside = is_dir ? fence_holds(f, file) : fence_through(f, path) == 0;
    close(file);
    return !inside ? KIND_LINK_NOTHING : is_dir ? KIND_LINK_FOLDER : KIND_LINK_FILE;
}
// `at` is its name in the open folder, `path` and `name` are what is told.
static void add_item(MisoFiles *f, MisoNews *into, int folder, const char *at, const char *path, const char *name,
                     const Fact *it, bool made_up) {
    bool is_dir = it->type == VDIR, is_link = it->type == VLNK;
    bool extras = !(it->more & EF_NO_XATTRS);
    uint16_t finder = (uint16_t)(it->finder[8] << 8 | it->finder[9]);
    NSArray *class = class_of(f, name, is_dir, !is_dir && (it->mode & 0111));
    uint64_t kind = KIND_FILE;
    if (is_dir && (it->mount & DIR_MNTSTATUS_MNTPOINT || strcmp(path, "/") == 0)) kind = KIND_VOLUME;
    else if (is_dir) kind = [class[2] boolValue] || finder & 0x2000 ? KIND_PACKAGE : KIND_FOLDER;
    else if (is_link) {
        kind = link_kind(f, folder, at, path);
    } else if (finder & 0x8000) kind = KIND_ALIAS;

    uint64_t flags = 0;
    if (name[0] == '.' || it->flags & UF_HIDDEN || finder & 0x4000) flags |= FLAG_HIDDEN;
    if (it->flags & (UF_IMMUTABLE | SF_IMMUTABLE)) flags |= FLAG_LOCKED;
    if (!(it->access & W_OK)) flags |= FLAG_READ_ONLY;
    if (it->flags & SF_DATALESS) flags |= FLAG_AWAY;

    // Most names are shown as they are. The system knows the others.
    NSString *shown = nil;
    bool own_name = kind == KIND_PACKAGE || kind == KIND_VOLUME || finder & 0x0010;
    if (kind == KIND_FOLDER) {
        char mark[PATH_MAX];
        const char *end = strrchr(name, '.');
        own_name = own_name || (end && strcmp(end, ".localized") == 0) ||
                   (snprintf(mark, sizeof mark, "%s/.localized", at) < (int)sizeof mark &&
                    faccessat(folder, mark, F_OK, AT_SYMLINK_NOFOLLOW) == 0);
    }
    if (own_name) shown = [NSFileManager.defaultManager displayNameAtPath:@(path)];
    char title[1024];
    if (!shown.length) {
        size_t n = strlcpy(title, name, sizeof title);
        for (size_t i = 0; i < n && i < sizeof title; i++)
            if (title[i] == ':') title[i] = '/';
    } else strlcpy(title, shown.UTF8String, sizeof title);
    if (kind != KIND_FOLDER && kind != KIND_VOLUME && strlen(title) < strlen(name)) flags |= FLAG_SHORT;

    struct timespec opened = {0};
    // Not to read it, which could fetch one that is only in iCloud.
    int file = extras && (is_dir || is_link || it->type == VREG)
                   ? openat(folder, at, O_EVTONLY | O_SYMLINK | O_CLOEXEC | O_NONBLOCK) : -1;
    bool has_tags = false, was_used = false;
    if (file >= 0) extras_of(file, &has_tags, &was_used);
    // Without it, nobody knows when that was.
    int unread;
    NSData *used = was_used ? extra_of(file, USED, &unread) : nil;
    if (used.length >= sizeof opened) memcpy(&opened, used.bytes, sizeof opened);

    uint64_t stamp = mix(mix(0, (uint64_t)it->modified.tv_sec), (uint64_t)it->modified.tv_nsec);
    stamp = mix(mix(stamp, (uint64_t)it->changed.tv_sec), (uint64_t)it->changed.tv_nsec);
    stamp = mix(mix(stamp, (uint64_t)it->size), it->file);

    NSString *words = kind == KIND_VOLUME ? @"Volume" : is_link || kind == KIND_ALIAS ? @"Alias" : class[1];
    NSString *uti = kind == KIND_VOLUME ? @"public.volume" : is_link ? @"public.symlink"
                  : kind == KIND_ALIAS  ? @"com.apple.alias-file" : class[0];
    [into number:kind];
    [into number:flags];
    [into number:is_dir ? 0 : (uint64_t)it->size + 1];
    [into number:is_dir ? 0 : (uint64_t)it->on_disk + 1];
    [into number:date(it->created)];
    [into number:date(it->modified)];
    [into number:date(it->added)];
    [into number:date(opened)];
    [into number:(uint64_t)(uint32_t)it->disk];
    [into number:disk_number(it->file, it->type == VREG && it->size == 0, it->created, made_up)];
    [into number:stamp];
    const char *texts[] = {path, title, uti.UTF8String, words.UTF8String};
    for (int i = 0; i < 4; i++) {
        [into number:strlen(texts[i])];
        [into chars:texts[i]];
    }
    size_t before = into->text.length;
    if (file >= 0) {
        if (has_tags) add_tags(into, file);
        close(file);
    }
    [into number:into->text.length - before];
    [into number:0];
}
static void add_gone(MisoNews *into, const char *path) {
    [into number:KIND_GONE];
    for (int i = 1; i < 11; i++) [into number:0];
    [into number:strlen(path)];
    for (int i = 12; i < ITEM_NUMBERS; i++) [into number:0];
    [into chars:path];
}

int item_read_at(MisoFiles *f, MisoNews *into, const Held *h, const char *path) {
    char room[4096] __attribute__((aligned(8)));
    struct attrlist list = wanted(false);
    if (getattrlistat(h->folder, h->name, &list, room, sizeof room, FSOPT_NOFOLLOW | FSOPT_ATTR_CMN_EXTENDED) != 0) return errno;
    Fact it = fact_of(room);
    bool made_up = held_makes_up(h);
    const char *asked = strrchr(path, '/') ? strrchr(path, '/') + 1 : path;
    // "/" has the name of its volume.
    if (!it.name || !*asked) {
        add_item(f, into, h->folder, h->name, path, *asked ? asked : "/", &it, made_up);
        return 0;
    }
    // The disk doesn't tell capitals apart, and knows how the name is written. That of a volume is not that of its folder.
    char real[PATH_MAX];
    bool same = strcasecmp(asked, it.name) == 0 && !(it.mount & DIR_MNTSTATUS_MNTPOINT);
    if (!same || snprintf(real, sizeof real, "%.*s%s", (int)(asked - path), path, it.name) >= (int)sizeof real) {
        strlcpy(real, path, sizeof real);
    }
    add_item(f, into, h->folder, h->name, real, strrchr(real, '/') + 1, &it, made_up);
    return 0;
}
int item_read(MisoFiles *f, MisoNews *into, const char *path, bool gone) {
    if (gone) {
        add_gone(into, path);
        return 0;
    }
    Held h;
    int why = hold_through(f, path, &h);
    if (why) return why;
    why = item_read_at(f, into, &h, path);
    let_go(&h);
    return why;
}

// The same for `jobs.blood`, which can't wait for news. Fills in how long the text is, also with E2BIG, when it needs
// more room.
int32_t files_item(uint64_t handle, const uint8_t *path, size_t length, uint64_t *numbers, size_t count, uint8_t *text,
                   size_t room, uint64_t *used, size_t one) {
    @autoreleasepool {
        MisoNews *n = [MisoNews kind:NEWS_FOUND ticket:0];
        int why = item_read(files_of(handle), n, text_of(path, length).UTF8String, false);
        if (why) return why;
        if (count != ITEM_NUMBERS || one != 1) return EINVAL;
        used[0] = n->text.length;
        if (n->text.length > room) return E2BIG;
        memcpy(numbers, n->numbers.bytes, n->numbers.length);
        memcpy(text, n->text.bytes, n->text.length);
        return 0;
    }
}

// The volume and number of what is at a path, and nothing else of it. 0, or why not.
int32_t files_id(uint64_t handle, const uint8_t *path, size_t length, uint64_t *id, size_t count) {
    @autoreleasepool {
        const char *at = text_of(path, length).UTF8String;
        Held h;
        if (count != 2) return EINVAL;
        int why = hold_through(files_of(handle), at, &h);
        if (why) return why;
        id[0] = (uint64_t)(uint32_t)h.it.st_dev;
        id[1] = number_of(&h.it, held_makes_up(&h));
        let_go(&h);
        return 0;
    }
}

// Those of `facts` that are shown, in their order. Each is opened for its tags, which takes longest, so several threads
// do it.
static NSArray<MisoNews *> *look_at_all(MisoFiles *f, int dir, const char *folder, const Fact *facts, size_t count,
                                        bool made_up) {
    size_t parts = (count + AT_ONCE - 1) / AT_ONCE;
    NSMutableArray<MisoNews *> *all = [NSMutableArray new];
    for (size_t i = 0; i < parts; i++) [all addObject:[MisoNews kind:0 ticket:0]];
    const char *start = strcmp(folder, "/") == 0 ? "" : folder;
    // Named, so that it is on the heap before the threads get it. --tsan calls the copying of an unnamed one a race.
    void (^look)(size_t) = ^(size_t part) {
        @autoreleasepool {
            for (size_t i = part * AT_ONCE; i < count && i < (part + 1) * AT_ONCE; i++) {
                char path[PATH_MAX];
                if (snprintf(path, sizeof path, "%s/%s", start, facts[i].name) >= (int)sizeof path) continue;
                add_item(f, all[part], dir, facts[i].name, path, facts[i].name, &facts[i], made_up);
            }
        }
    };
    dispatch_apply(parts, DISPATCH_APPLY_AUTO, look);
    return all;
}
int items_read(MisoFiles *f, uint64_t ticket, const char *folder, bool (^piece)(MisoNews *)) {
    int dir;
    int outside = fence_open(f, folder, &dir);
    if (outside) return outside;
    struct statfs volume;
    bool made_up = fstatfs(dir, &volume) == 0 && disk_makes_up(&volume);
    struct attrlist list = wanted(true);
    size_t room = 256 * 1024;
    char *buffer = malloc(room);
    MisoNews *into = [MisoNews kind:NEWS_LISTED ticket:ticket];
    int why = 0;
    while (!why) {
        @autoreleasepool {
            int count = getattrlistbulk(dir, &list, buffer, room, FSOPT_ATTR_CMN_EXTENDED);
            if (count < 0) why = errno;
            if (count <= 0) break;
            NSMutableData *facts = [NSMutableData new];
            const char *entry = buffer;
            for (int i = 0; i < count; i++) {
                uint32_t length;
                memcpy(&length, entry, sizeof length);
                Fact it = fact_of(entry);
                entry += length;
                // One that can't be read is shown with its name alone.
                if (it.name && !item_is_ours(it.name)) [facts appendBytes:&it length:sizeof it];
            }
            for (MisoNews *part in look_at_all(f, dir, folder, facts.bytes, facts.length / sizeof(Fact), made_up)) {
                if (into->numbers.length >= PIECE * ITEM_NUMBERS * 8 || into->text.length >= PIECE_TEXT) {
                    if (!piece(into)) {
                        why = ECANCELED;
                        break;
                    }
                    into = [MisoNews kind:NEWS_LISTED ticket:ticket];
                }
                [into->numbers appendData:part->numbers];
                [into->text appendData:part->text];
            }
        }
        if (!why && [f isStopped:ticket]) why = ECANCELED;
    }
    free(buffer);
    close(dir);
    if (why == 0) piece(into);
    return why;
}
