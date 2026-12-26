// Pictures that somebody else makes in its own time (`ui_picture_source`). Included by pictures_mac.inc.

/// How long a window without a screen waits for a picture. It draws each frame once, so none may come later.
#define PICTURE_WAIT_NS (10uLL * NSEC_PER_SEC)

@interface UiJob : NSObject {
@public
    UiMetal *m;  // only while the pictures aren't closed
    UiPictures *all;
    UiPicture *picture;
    id<MTLDevice> device;
    float scale;
    dispatch_semaphore_t done;
}
@end
@implementation UiJob
@end

void ui_picture_source(const char *prefix, UiPictureSource ask) {
    if (picture_source_count < PICTURE_SOURCES) {
        picture_sources[picture_source_count].prefix = prefix;
        picture_sources[picture_source_count++].ask = ask;
    }
}

static int picture_source_of(const char *name) {
    for (uint32_t i = 0; i < picture_source_count; i++) {
        if (strncmp(name, picture_sources[i].prefix, strlen(picture_sources[i].prefix)) == 0) return (int)i;
    }
    return -1;
}

/// Under the lock of the pictures. A window on another screen asks again, and shows what it has until then.
static void picture_ask(UiMetal *m, UiPicture *p, NSString *name) {
    p->asked = true;
    p->scale = m->scale;
    UiJob *job = [UiJob new];
    job->m = m;
    job->all = m->pictures;
    job->picture = p;
    job->device = m->device;
    job->scale = m->scale;
    job->done = m->headless ? dispatch_semaphore_create(0) : nil;
    if (job->done) [m->pictures->waited addObject:job];
    // View.picture counts two pixels to a point.
    uint32_t w = MAX(1u, (uint32_t)lroundf(p->width * m->scale / 2.0f)), h = MAX(1u, (uint32_t)lroundf(p->height * m->scale / 2.0f));
    picture_sources[p->source].ask(CFBridgingRetain(job), name.UTF8String, w, h, m->scale);
}

/// Waits for what this frame asked for, in a window without a screen. Without the lock, which the answers need.
static void pictures_wait(UiPictures *all) {
    NSArray<UiJob *> *jobs = [all->waited copy];
    [all->waited removeAllObjects];
    for (UiJob *job in jobs) dispatch_semaphore_wait(job->done, dispatch_time(DISPATCH_TIME_NOW, (int64_t)PICTURE_WAIT_NS));
}

bool ui_picture_wanted(UiPictureJob job) {
    UiJob *j = (__bridge UiJob *)job;
    @synchronized(j->all) { return !j->all->closed && j->picture->scale == j->scale && j->picture->frame + 1 >= j->all->frame; }
}

static uint64_t picture_hash(CGContextRef c) {
    const uint64_t *at = CGBitmapContextGetData(c);
    size_t n = CGBitmapContextGetBytesPerRow(c) * CGBitmapContextGetHeight(c) / 8u;
    uint64_t hash = 0x9E3779B97F4A7C15uLL ^ (CGBitmapContextGetWidth(c) << 32 | CGBitmapContextGetHeight(c));
    for (size_t i = 0; i < n; i++) {
        hash = (hash ^ at[i]) * 0xFF51AFD7ED558CCDuLL;
        hash ^= hash >> 32;
    }
    return hash;
}

void ui_picture_give(UiPictureJob job, CGContextRef bitmap) {
    UiJob *j = (__bridge UiJob *)job;
    NSNumber *hash = @(picture_hash(bitmap));
    UiPixels *pixels = nil;
    @synchronized(j->all) {
        if (j->all->closed) return;
        pixels = [j->all->shared objectForKey:hash];
    }
    if (!pixels) {
        id<MTLTexture> texture = picture_upload(j->device, bitmap);
        if (!texture) return;
        pixels = picture_pixels(j->all, texture);
    }
    @synchronized(j->all) {
        if (j->all->closed || j->picture->scale != j->scale) return;
        [j->all->shared setObject:pixels forKey:hash];
        j->picture->pixels = pixels;
        j->picture->before = nil;
    }
    if (j->done) return;
    dispatch_async(j->all->arrivals, ^{
        bool closed;
        @synchronized(j->all) { closed = j->all->closed; }
        if (!closed && !atomic_load(&j->m->icon_shutdown)) picture_arrived(j->m);
    });
}

void ui_picture_end(UiPictureJob job) {
    UiJob *j = CFBridgingRelease(job);
    if (j->done) dispatch_semaphore_signal(j->done);
}

void ui_picture_lapse(UiPictureJob job) {
    UiJob *j = CFBridgingRelease(job);
    @synchronized(j->all) { if (j->picture->scale == j->scale) j->picture->asked = false; }
    if (j->done) dispatch_semaphore_signal(j->done);
}
