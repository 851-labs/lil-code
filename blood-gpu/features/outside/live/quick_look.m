// Quick Look, for `quick_look.blood`. All of it runs on the main thread.
#import <AppKit/AppKit.h>
#import <Quartz/Quartz.h>
#include <stdint.h>

enum { NEWS_TURNED = 1, NEWS_PRESSED = 2, NEWS_ENDED = 3 };

@interface OutsideFile : NSObject <QLPreviewItem>
@property NSURL *url;
/// From the top left of the window. Empty when nobody knows.
@property NSRect from;
@end
@implementation OutsideFile
- (NSURL *)previewItemURL { return self.url; }
@end

/// The panel looks for whoever controls it along the responders of the window in front, so this stands behind one.
@interface OutsidePreviewer : NSResponder <QLPreviewPanelDataSource, QLPreviewPanelDelegate>
@property NSArray<OutsideFile *> *files;
@property (weak) NSWindow *window;
@property bool open;
/// Of whoever opened it last.
@property uint64_t ticket;
/// The app itself goes to another file, which is no news to it.
@property bool quiet;
@end

static NSMutableArray<NSArray<NSNumber *> *> *news;
static NSMutableArray<OutsideFile *> *noted;
static OutsidePreviewer *previewer;

static void tell(uint64_t what, uint64_t number) {
    if (!news) news = [NSMutableArray array];
    [news addObject:@[ @(previewer.ticket), @(what), @(number) ]];
    // The app's loop may be asleep.
    [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined location:NSZeroPoint modifierFlags:0 timestamp:0
        windowNumber:0 context:nil subtype:0 data1:0 data2:0] atStart:NO];
}

static QLPreviewPanel *panel_if_any(void) {
    return QLPreviewPanel.sharedPreviewPanelExists ? QLPreviewPanel.sharedPreviewPanel : nil;
}

@implementation OutsidePreviewer
- (void)standBehind:(NSWindow *)window {
    if (self.window == window) return;
    if (self.window.nextResponder == self) self.window.nextResponder = self.nextResponder;
    self.nextResponder = window.nextResponder;
    window.nextResponder = self;
    self.window = window;
}
- (void)ended {
    if (!self.open) return;
    self.open = false;
    tell(NEWS_ENDED, 0);
}
- (void)attach:(QLPreviewPanel *)panel {
    if (panel.dataSource == self) return;
    panel.dataSource = self;
    panel.delegate = self;
    [panel addObserver:self forKeyPath:@"currentPreviewItemIndex" options:0 context:NULL];
}
- (void)detach:(QLPreviewPanel *)panel {
    if (panel.dataSource != self) return;
    [panel removeObserver:self forKeyPath:@"currentPreviewItemIndex"];
    panel.dataSource = nil;
    panel.delegate = nil;
}
- (BOOL)acceptsPreviewPanelControl:(QLPreviewPanel *)panel {
    (void)panel;
    return self.open;
}
- (void)beginPreviewPanelControl:(QLPreviewPanel *)panel { [self attach:panel]; }
- (void)endPreviewPanelControl:(QLPreviewPanel *)panel {
    [self detach:panel];
    // Another window came to the front, and its files are others.
    if (panel.visible) [panel orderOut:nil];
    [self ended];
}
- (void)observeValueForKeyPath:(NSString *)path ofObject:(id)object change:(NSDictionary *)change context:(void *)context {
    (void)path;
    (void)change;
    (void)context;
    NSInteger at = ((QLPreviewPanel *)object).currentPreviewItemIndex;
    if (!self.quiet && self.open && self.files.count > 1 && at >= 0 && (NSUInteger)at < self.files.count) tell(NEWS_TURNED, (uint64_t)at);
}
- (NSInteger)numberOfPreviewItemsInPreviewPanel:(QLPreviewPanel *)panel {
    (void)panel;
    return (NSInteger)self.files.count;
}
- (id<QLPreviewItem>)previewPanel:(QLPreviewPanel *)panel previewItemAtIndex:(NSInteger)index {
    (void)panel;
    return index >= 0 && (NSUInteger)index < self.files.count ? self.files[(NSUInteger)index] : nil;
}
- (BOOL)previewPanel:(QLPreviewPanel *)panel handleEvent:(NSEvent *)event {
    (void)panel;
    // Among several files the panel goes to the next one itself.
    if (event.type != NSEventTypeKeyDown || self.files.count != 1 || event.charactersIgnoringModifiers.length != 1) return NO;
    if (event.modifierFlags & (NSEventModifierFlagCommand | NSEventModifierFlagOption | NSEventModifierFlagControl)) return NO;
    switch ([event.charactersIgnoringModifiers characterAtIndex:0]) {
    case NSLeftArrowFunctionKey: tell(NEWS_PRESSED, 0); return YES;
    case NSRightArrowFunctionKey: tell(NEWS_PRESSED, 1); return YES;
    case NSUpArrowFunctionKey: tell(NEWS_PRESSED, 2); return YES;
    case NSDownArrowFunctionKey: tell(NEWS_PRESSED, 3); return YES;
    default: return NO;
    }
}
- (NSRect)previewPanel:(QLPreviewPanel *)panel sourceFrameOnScreenForPreviewItem:(id<QLPreviewItem>)item {
    (void)panel;
    NSRect r = ((OutsideFile *)item).from;
    NSWindow *window = self.window;
    if (NSIsEmptyRect(r) || !window.visible) return NSZeroRect;
    r.origin.y = NSHeight(window.contentView.frame) - NSMaxY(r);
    return [window convertRectToScreen:[window.contentView convertRect:r toView:nil]];
}
@end

void outside_preview_add(const uint8_t *path, uint64_t len, float x, float y, float w, float h) {
    NSString *text = [[NSString alloc] initWithBytes:path length:len encoding:NSUTF8StringEncoding];
    if (!text.length) return;
    if (!noted) noted = [NSMutableArray array];
    OutsideFile *file = [OutsideFile new];
    file.url = [NSURL fileURLWithPath:text];
    file.from = NSMakeRect(x, y, w, h);
    [noted addObject:file];
}

static NSArray<OutsideFile *> *take_noted(void) {
    NSArray<OutsideFile *> *files = noted ?: @[];
    noted = nil;
    return files;
}

static void close_panel(void) {
    if (!previewer.open) return;
    // This also gives up control of the panel. Without a controller nobody would say that it ended.
    [panel_if_any() orderOut:nil];
    [previewer detach:panel_if_any()];
    [previewer ended];
}

static void put(QLPreviewPanel *panel, NSArray<OutsideFile *> *files, uint64_t at) {
    previewer.quiet = true;
    previewer.files = files;
    [panel reloadData];
    panel.currentPreviewItemIndex = (NSInteger)MIN(at, files.count - 1);
    [panel refreshCurrentPreviewItem];
    previewer.quiet = false;
}

void outside_preview_close(uint64_t ticket) {
    if (ticket == previewer.ticket) close_panel();
}

void outside_preview_turn(uint64_t ticket, uint64_t at) {
    NSArray<OutsideFile *> *files = take_noted();
    if (!previewer.open || ticket != previewer.ticket) return;
    if (files.count == 0) close_panel();
    else put(QLPreviewPanel.sharedPreviewPanel, files, at);
}

uint64_t outside_preview_show(uint64_t at) {
    NSArray<OutsideFile *> *files = take_noted();
    QLPreviewPanel *panel = QLPreviewPanel.sharedPreviewPanel;
    if (!previewer) {
        previewer = [OutsidePreviewer new];
        [NSNotificationCenter.defaultCenter addObserverForName:NSWindowWillCloseNotification object:panel queue:nil
            usingBlock:^(NSNotification *note) { (void)note; [previewer ended]; }];
    }
    NSWindow *front = NSApp.keyWindow;
    if (!front || front == panel) front = previewer.open ? previewer.window : NSApp.mainWindow;
    [previewer ended];
    previewer.ticket++;
    if (files.count == 0) {
        [panel orderOut:nil];
        return previewer.ticket;
    }
    if (front) [previewer standBehind:front];
    previewer.files = files;
    previewer.open = true;
    // A replay stays behind the person's windows, without the keyboard.
    if (getenv("MISO_BACKGROUND")) {
        [previewer attach:panel];
        [panel orderBack:nil];
    } else {
        [panel makeKeyAndOrderFront:nil];
        [previewer attach:panel];
    }
    put(panel, files, at);
    return previewer.ticket;
}

uint64_t outside_preview_next(uint64_t *out, uint64_t len) {
    NSArray<NSNumber *> *first = news.firstObject;
    if (!first || len < 3) return 0;
    for (NSUInteger i = 0; i < 3; i++) out[i] = first[i].unsignedLongLongValue;
    [news removeObjectAtIndex:0];
    return 1;
}
