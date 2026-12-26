// Shared by the parts of `files.blood`'s native side. Nothing here is global: everything belongs to a `MisoFiles`.
#pragma once
#include <Foundation/Foundation.h>
#include <stdint.h>
#include <sys/mount.h>
#include <sys/stat.h>

// What a piece of news is. The same numbers are in `news.blood`.
enum {
    NEWS_LISTED = 1,   // items; `extra` is 1 for the last piece, plus 2 when a whole folder is read once more
    NEWS_CHANGED = 2,  // items, and those that are gone, which have only a path
    NEWS_WENT = 3,     // the text is the new path
    NEWS_FAILED = 4,   // `extra` is the number of what went wrong
    NEWS_FOUND = 5,    // one item
    NEWS_DETAILS = 6,  // one item, other numbers and texts: `files_details`
    NEWS_MEASURED = 7, // size, size on the disk, items
    NEWS_VOLUMES = 8,  // an item for each volume, and as many numbers: what it is
    NEWS_ROOM = 9,     // free, total
    NEWS_COPIED = 10,  // bytes and items of a job so far
    NEWS_DONE = 11,    // opened or ejected
    NEWS_APPS = 12,    // path and title of each, with a 0 after both; `extra` is 1 if the first is the usual one
    NEWS_ASKED = 13,   // nothing in it: whoever waits has something else to look at
};
// How many numbers an item has: kind, flags, size, size on the disk, four dates, disk, file, stamp, and the lengths of
// path, title, type, words, tags and target.
enum { ITEM_NUMBERS = 17 };
enum { KIND_FOLDER, KIND_FILE, KIND_PACKAGE, KIND_VOLUME, KIND_LINK_FOLDER, KIND_LINK_FILE, KIND_LINK_NOTHING, KIND_ALIAS, KIND_GONE = 99 };
enum { FLAG_HIDDEN = 1, FLAG_LOCKED = 2, FLAG_READ_ONLY = 4, FLAG_SHORT = 8, FLAG_AWAY = 16 };
// Copies are made under such a name, and nobody is shown one.
#define PART_PREFIX ".miso-copy-"
// In the app's own folder: an alias before it goes to its place. `jobs.blood` has the same.
#define ALIAS_PREFIX "Alias-"

@interface MisoNews : NSObject {
@public
    uint64_t kind, ticket, extra;
    NSMutableData *numbers, *text;
}
+ (MisoNews *)kind:(uint64_t)kind ticket:(uint64_t)ticket;
- (void)number:(uint64_t)n;
// Without a length: the texts of an item have theirs among its numbers.
- (void)chars:(const char *)text;
@end

@interface MisoFiles : NSObject {
@public
    NSCondition *rest;
    NSMutableArray<MisoNews *> *news;
    // By ticket: what is looked at, and what was told to stop.
    NSMutableDictionary<NSNumber *, id> *looks;
    NSMutableSet<NSNumber *> *stopped;
    // Of file types, by their ending.
    NSMutableDictionary<NSString *, NSArray *> *classes;
    dispatch_source_t volumes;
    // By ticket and then by path: what each original was when it was copied, for a move that deletes it afterwards.
    NSMutableDictionary<NSNumber *, NSMutableDictionary<NSString *, NSData *> *> *originals;
    // The folders to stay in, which `fence.m` knows how to read.
    NSMutableData *fence;
    // Jobs read it while they work, without the lock of the news.
    _Atomic bool over;
}
- (void)post:(MisoNews *)news;
// Ticket 0 is what has to be done in any case, like removing our own parts. It never stops.
- (bool)isStopped:(uint64_t)ticket;
@end
static inline MisoFiles *files_of(uint64_t handle) { return (__bridge MisoFiles *)(void *)(uintptr_t)handle; }
static inline NSString *text_of(const uint8_t *bytes, size_t length) {
    return [[NSString alloc] initWithBytes:bytes length:length encoding:NSUTF8StringEncoding] ?: @"";
}

// Whether an open file or folder is inside.
bool fence_holds(MisoFiles *f, int file);
// The same for a path, where a link at the end is only that link: 0, EPERM for one outside, or ENOENT.
int fence_at(MisoFiles *f, const char *path);
// And for what a link at the end leads to.
int fence_through(MisoFiles *f, const char *path);
// Opens a folder inside to read it. 0, or why not.
int fence_open(MisoFiles *f, const char *path, int *folder);
NSArray<NSString *> *fence_folders(MisoFiles *f);
// Whether something is a folder of the fence, or has one somewhere in it. It stays where it is, whoever asks.
bool fence_needs(MisoFiles *f, const struct stat *it);
// From folders with a 0 after each. nil if one of them isn't there or can't be used.
NSMutableData *fence_make(NSString *folders);
void fence_free(NSMutableData *fence);

// Something in a folder that is held open. `name` points into the path that it was made from.
typedef struct {
    int folder;
    const char *name;
    struct stat it;
} Held;
// Opens the folder of something inside and looks at it there: 0, or why not. No link may be on the way to it. Unless it
// is 0, there is nothing to let go.
int hold(MisoFiles *f, const char *path, Held *h);
// The same where links on the way are fine: they are followed once.
int hold_through(MisoFiles *f, const char *path, Held *h);
// For a place where nothing is yet, so `it` says nothing.
int hold_free(MisoFiles *f, const char *path, Held *h);
void let_go(Held *h);
// Whether the same thing is still there.
bool is_still(const Held *h);
// Opens a file, a folder or a link itself, to read it and to change what belongs to it. ESTALE if it isn't `it`.
int open_at(int folder, const char *name, const struct stat *it, int *file);
bool held_makes_up(const Held *h);
// Sets the flags also of what can't be opened. 0, or why not.
int flags_at(int folder, const char *name, uint32_t flags);
// All names in an open folder, those with "._" last. With a 0 after each.
int names_in(int folder, NSMutableArray<NSData *> *names);

// What a walk comes to: a folder before and after what is in it, anything else, or what can't be read.
enum { WALK_IN, WALK_OUT, WALK_ITEM, WALK_BAD };
// From WALK_IN: don't look into that folder.
enum { WALK_SKIP = -1 };
typedef struct {
    int what, folder;
    const char *name, *path;
    const struct stat *it;
    // The open folder.
    int file, level, why;
} Visit;
// Goes through something and all below it, never through a link. `path` is only for the words of it. With `stays`, disks
// that are mounted in there are left out. Otherwise one outside ends it. Ends with what `visit` returns unless that is 0.
int walk(MisoFiles *f, const Held *top, const char *path, bool stays, int (^visit)(const Visit *));

// Adds what is at `path` to the news. 0, or why not. `gone` puts one without anything but its path there instead.
int item_read(MisoFiles *f, MisoNews *into, const char *path, bool gone);
// The same for something that is held.
int item_read_at(MisoFiles *f, MisoNews *into, const Held *h, const char *path);
// Reads a folder and gives each piece to `piece`, which returns whether to go on. 0, or why not.
int items_read(MisoFiles *f, uint64_t ticket, const char *folder, bool (^piece)(MisoNews *));
// Free and all bytes of the volume around `path`.
void add_room(MisoNews *into, NSString *path);
// What an open file has under this name. Nil with 0 if it has none, or else nil and why it can't be read.
NSData *extra_of(int file, const char *name, int *why);
// The tags of an open file, each "Red\n6". `whole` says whether these are all: some can't be read or told.
NSArray<NSString *> *tags_of(int file, bool *whole);
// Whether what is there is one of ours, or nothing for a person.
bool item_is_ours(const char *name);

// From `pkg/disk`, which says what they do.
bool disk_makes_up(const struct statfs *volume);
uint64_t disk_number(uint64_t inode, bool is_empty, struct timespec born, bool made_up);
int disk_wanted(const uint64_t **id, size_t count);
int disk_open(const char *path, const uint64_t *id, int *folder, struct stat *it);
static inline uint64_t number_of(const struct stat *it, bool made_up) {
    return disk_number(it->st_ino, S_ISREG(it->st_mode) && it->st_size == 0, it->st_birthtimespec, made_up);
}
