// Native menus, alerts and file panels (menu_host.blood). Included at the end of shell_mac.m.
//
// A menu tracks inside a nested run loop, and the call that opens it returns only once it closes.
// So AppKit's side of blood_ui_poll runs on a stack of its own. While a menu is open, an observer of
// that run loop switches back to the caller of poll whenever an event waits or its time is up. The
// window then draws and updates as usual, and the next poll switches to the menu again. Both stacks
// are on the main thread. Each side leaves its autorelease pools balanced before it switches.

enum { UI_ANSWER_POPUP = 1u, UI_ANSWER_BAR = 2u, UI_ANSWER_DIALOG = 3u };
enum { UI_ASK_BAR = 1u, UI_ASK_ALERT = 2u, UI_ASK_FILES = 3u, UI_ASK_SHEET = 4u };

// ---- Two stacks

static struct {
    void *caller_sp, *own_sp;
    bool running;  // AppKit's stack is the current one.
    bool busy;     // A pump has started and has not returned.
    void (^pump)(void);
    uint64_t until;
} g_appkit;

#if defined(__arm64__)
// Saves what the calling convention says survives a call, then continues on the other stack.
__attribute__((naked, noinline)) static void switch_stack(void **save, void *to) {
    __asm__ volatile(
        "sub sp, sp, #160\n"
        "stp x19, x20, [sp, #0]\n"
        "stp x21, x22, [sp, #16]\n"
        "stp x23, x24, [sp, #32]\n"
        "stp x25, x26, [sp, #48]\n"
        "stp x27, x28, [sp, #64]\n"
        "stp x29, x30, [sp, #80]\n"
        "stp d8, d9, [sp, #96]\n"
        "stp d10, d11, [sp, #112]\n"
        "stp d12, d13, [sp, #128]\n"
        "stp d14, d15, [sp, #144]\n"
        "mov x9, sp\n"
        "str x9, [x0]\n"
        "mov sp, x1\n"
        "ldp x19, x20, [sp, #0]\n"
        "ldp x21, x22, [sp, #16]\n"
        "ldp x23, x24, [sp, #32]\n"
        "ldp x25, x26, [sp, #48]\n"
        "ldp x27, x28, [sp, #64]\n"
        "ldp x29, x30, [sp, #80]\n"
        "ldp d8, d9, [sp, #96]\n"
        "ldp d10, d11, [sp, #112]\n"
        "ldp d12, d13, [sp, #128]\n"
        "ldp d14, d15, [sp, #144]\n"
        "add sp, sp, #160\n"
        "ret\n");
}

static void appkit_stack_main(void) {
    for (;;) {
        // The block goes at the end of this scope, before the switch.
        {
            void (^pump)(void) = g_appkit.pump;
            g_appkit.pump = nil;
            // Nothing can be caught beyond this stack, so an exception has to be reported here.
            @try { pump(); }
            @catch (NSException *e) { NSLog(@"%@\n%@", e, e.callStackSymbols); abort(); }
        }
        g_appkit.busy = false;
        switch_stack(&g_appkit.own_sp, g_appkit.caller_sp);
    }
}

static bool make_appkit_stack(void) {
    if (g_appkit.own_sp) return true;
    size_t size = 8u << 20, guard = (size_t)getpagesize();
    uint8_t *base = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    if (base == MAP_FAILED) return false;
    (void)mprotect(base, guard, PROT_NONE);
    uint64_t *frame = (uint64_t *)(void *)(base + size - 160);
    memset(frame, 0, 160);
    frame[11] = (uint64_t)(uintptr_t)appkit_stack_main;  // x30: where the first switch returns to
    g_appkit.own_sp = frame;
    return true;
}

// Runs `pump`, or continues the one that a menu holds. Returns early only while a menu is open.
static void run_appkit_pump(uint64_t wait_ms, void (^pump)(void)) {
    if (![NSThread isMainThread] || g_appkit.running || !make_appkit_stack()) { pump(); return; }
    if (!g_appkit.busy) { g_appkit.pump = pump; g_appkit.busy = true; }
    g_appkit.until = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) + wait_ms * 1000000uLL;
    g_appkit.running = true;
    switch_stack(&g_appkit.caller_sp, g_appkit.own_sp);
    g_appkit.running = false;
}

static void yield_to_caller(void) {
    if (!g_appkit.running || tl_live_poll.in_callback) return;
    bool in_send = tl_live_poll.in_appkit_send;
    switch_stack(&g_appkit.own_sp, g_appkit.caller_sp);
    tl_live_poll.in_appkit_send = in_send;
}
#else
static void run_appkit_pump(uint64_t wait_ms, void (^pump)(void)) { (void)wait_ms; pump(); }
static void yield_to_caller(void) {}
#endif

// ---- Tracking

static uint32_t g_menus_tracking;
static CFRunLoopObserverRef g_menu_observer;
static CFRunLoopTimerRef g_menu_timer;

static uint32_t g_loop_shares;

static bool menu_is_tracking(void) { return g_menus_tracking > 0; }
static bool loop_is_shared(void) { return g_loop_shares > 0; }

// From here to `unshare_loop`, the nested run loop hands the time back to the caller of poll.
static void share_loop(void) {
    if (g_loop_shares++ > 0) return;
    g_menu_observer = CFRunLoopObserverCreateWithHandler(NULL, kCFRunLoopBeforeWaiting, true, 0, ^(CFRunLoopObserverRef o, CFRunLoopActivity a) {
        (void)o; (void)a;
        if (any_live_inbox_pending() || clock_gettime_nsec_np(CLOCK_UPTIME_RAW) >= g_appkit.until) yield_to_caller();
    });
    CFRunLoopAddObserver(CFRunLoopGetMain(), g_menu_observer, kCFRunLoopCommonModes);
    // Wakes the run loop, so a poll's time runs out even when nothing else happens.
    g_menu_timer = CFRunLoopTimerCreateWithHandler(NULL, CFAbsoluteTimeGetCurrent(), 1.0 / 60.0, 0, 0, ^(CFRunLoopTimerRef t) { (void)t; });
    CFRunLoopAddTimer(CFRunLoopGetMain(), g_menu_timer, kCFRunLoopCommonModes);
}

static void unshare_loop(void) {
    if (g_loop_shares == 0 || --g_loop_shares > 0) return;
    CFRunLoopObserverInvalidate(g_menu_observer);
    CFRelease(g_menu_observer);
    g_menu_observer = NULL;
    CFRunLoopTimerInvalidate(g_menu_timer);
    CFRelease(g_menu_timer);
    g_menu_timer = NULL;
}

static void watch_menu_tracking(void) {
    static bool watching;
    if (watching) return;
    watching = true;
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    [center addObserverForName:NSMenuDidBeginTrackingNotification object:nil queue:nil usingBlock:^(NSNotification *n) { (void)n; g_menus_tracking++; share_loop(); }];
    [center addObserverForName:NSMenuDidEndTrackingNotification object:nil queue:nil usingBlock:^(NSNotification *n) {
        (void)n;
        if (g_menus_tracking == 0) return;
        g_menus_tracking--;
        unshare_loop();
    }];
}

// Dragging the edge of a window runs a nested loop too. If the app parked the window it follows the edge from
// inside that loop (dispatch_live_modal_event). All windows go on working beside it, as they do under a menu.
static uint64_t g_resizing_host;

static void share_loop_for_resize(uint64_t host) {
    if (g_resizing_host != 0uLL) return;
    g_resizing_host = host;
    share_loop();
}

static void unshare_loop_for_resize(uint64_t host) {
    if (host == 0uLL || g_resizing_host != host) return;
    g_resizing_host = 0uLL;
    unshare_loop();
}

// ---- Presses

static bool g_control_press;

// The modifiers of a press with its button in bits 16 and 17. A Control-click is a right click.
static uint32_t press_mods(NSEvent *e) {
    uint32_t mods = translate_mods(e.modifierFlags);
    if (e.type == NSEventTypeRightMouseDown) return mods | (1u << 16);
    if (e.type == NSEventTypeOtherMouseDown) return mods | (2u << 16);
    g_control_press = (mods & 8u) != 0;
    return g_control_press ? mods | (1u << 16) : mods;
}

// A Control-click opens its menu in a window behind too, as a right click does.
static uint32_t first_press_mods(NSEvent *e, bool first) {
    uint32_t mods = press_mods(e);
    return first && !g_control_press ? mods | UI_PRESS_FIRST : mods;
}

static uint32_t release_mods(NSEvent *e) {
    if (e.type == NSEventTypeRightMouseUp) return 1u << 16;
    if (e.type == NSEventTypeOtherMouseUp) return 2u << 16;
    bool right = g_control_press;
    g_control_press = false;
    return right ? 1u << 16 : 0u;
}

static void push_button(uint64_t host, NSView *view, NSEvent *e, uint32_t kind) {
    BORROW_SHELL(s, host);
    if (!s) return;
    double inv_ui = (s->ui_scale > 0.0f) ? (1.0 / (double)s->ui_scale) : 1.0;
    NSPoint pt = [view convertPoint:e.locationInWindow fromView:nil];
    inbox_push(s, (HostEvent){
        .kind = kind,
        .mods = kind == 4u ? press_mods(e) : release_mods(e),
        .a = (int32_t)lround(pt.x * inv_ui * 16.0),
        .b = (int32_t)lround(pt.y * inv_ui * 16.0),
        .t_ns = shell_now_ns(s),
    });
}

// ---- The Edit menu, for text that Metal draws. The view's own copy:, paste: and so on send the keys.

@implementation UiMetalView (Editing)
- (BOOL)validateMenuItem:(NSMenuItem *)item {
    if (item.action == @selector(selectAll:)) return YES;
    BORROW_SHELL(s, self.shellHandle);
    if (!s) return NO;
    if (item.action == @selector(paste:) && !board_has_parcels(clipboard_board(s))) return NO;
    pthread_mutex_lock(&s->mu);
    uint32_t active = s->ime_cursor.active;
    bool editing = active != 0u;
    bool selected = s->ime_cursor.sel_end != s->ime_cursor.sel_start;
    pthread_mutex_unlock(&s->mu);
    if (item.action == @selector(undo:)) return (active & UI_IME_CAN_UNDO) != 0u;
    if (item.action == @selector(redo:)) return (active & UI_IME_CAN_REDO) != 0u;
    // Text outside an editor can be selected too, and only the app knows whether it is.
    if (item.action == @selector(copy:)) return !editing || selected;
    if (active & UI_IME_READ_ONLY) return NO;
    return editing && (selected || item.action != @selector(cut:));
}
@end

// ---- Reading the wire

typedef struct Wire { const uint8_t *at, *end; bool bad; } Wire;
static uint32_t wire_number(Wire *w, size_t bytes) {
    if (w->bad || (size_t)(w->end - w->at) < bytes) { w->bad = true; return 0; }
    uint32_t v = 0;
    for (size_t i = 0; i < bytes; i++) v |= (uint32_t)w->at[i] << (8 * i);
    w->at += bytes;
    return v;
}
static NSString *wire_text(Wire *w, size_t bytes) {
    size_t n = wire_number(w, bytes);
    if (w->bad || (size_t)(w->end - w->at) < n) { w->bad = true; return @""; }
    NSString *text = [[NSString alloc] initWithBytes:w->at length:n encoding:NSUTF8StringEncoding];
    w->at += n;
    return text ?: @"";
}

// ---- Menus

static void push_answer(uint64_t host, uint32_t kind, uint32_t id, uint32_t token) {
    {
        BORROW_SHELL(s, host);
        if (!s) return;
        inbox_push(s, (HostEvent){ .kind = UI_INBOX_EV_MENU, .mods = kind, .a = (int32_t)id, .b = (int32_t)token, .t_ns = shell_now_ns(s) });
    }
    post_wakeup_event();
}

@interface UiMenuPick : NSObject
@property uint64_t host;
@property uint32_t kind, token, number;
@property bool enabled, destructive, app_wide;
@property NSString *symbol;
@property NSColor *tint;  // Of the symbol, on the selection too.
@end
@implementation UiMenuPick
@end

// The popup that is open, or about to open.
static struct { NSMenu *menu; uint64_t host; uint32_t token; bool wanted, answered; } g_popup;

static void paint_menu_item(NSMenuItem *item, UiMenuPick *pick, bool red);

static NSWindow *host_window(uint64_t host) {
    BORROW_SHELL(s, host);
    return s ? s->window : nil;
}

// The windows of an app share its menu bar. A command goes to the one with the keyboard, or to the one that set
// the bar if none has it.
static uint64_t bar_host(UiMenuPick *pick) {
    NSWindow *key = NSApp.keyWindow;
    uint64_t host = 0uLL;
    MacShell *s __attribute__((cleanup(shell_borrow_cleanup))) = borrow_shell_for_nswindow(key.sheetParent ?: key, &host);
    return s && !s->is_panel ? host : pick.host;
}

// Whether a window has a sheet, one of macOS or one that Metal draws.
static bool has_sheet(uint64_t host) {
    BORROW_SHELL(s, host);
    return s && (s->draws_sheet || s->window.attachedSheet);
}

@interface UiMenuTarget : NSObject <NSMenuDelegate, NSMenuItemValidation>
@end
@implementation UiMenuTarget
- (void)choose:(NSMenuItem *)item {
    UiMenuPick *pick = item.representedObject;
    if (pick.kind == UI_ANSWER_POPUP) {
        if (g_popup.answered || pick.token != g_popup.token) return;
        g_popup.answered = true;
    }
    push_answer(pick.kind == UI_ANSWER_BAR ? bar_host(pick) : pick.host, pick.kind, pick.number, pick.token);
}
- (BOOL)validateMenuItem:(NSMenuItem *)item {
    UiMenuPick *pick = item.representedObject;
    if (![pick isKindOfClass:[UiMenuPick class]]) return YES;
    // A sheet has to be answered before anything else happens in its window.
    return pick.enabled && (pick.kind != UI_ANSWER_BAR || pick.app_wide || !has_sheet(bar_host(pick)));
}
// Red would be hard to read on the selection, so the chosen row takes the menu's own color.
- (void)menu:(NSMenu *)menu willHighlightItem:(NSMenuItem *)item {
    for (NSMenuItem *each in menu.itemArray) {
        UiMenuPick *pick = each.representedObject;
        if ([pick isKindOfClass:[UiMenuPick class]] && pick.destructive) paint_menu_item(each, pick, each != item);
    }
}
@end

static UiMenuTarget *menu_target(void) {
    static UiMenuTarget *target;
    if (!target) target = [[UiMenuTarget alloc] init];
    return target;
}

// One of the app's own outlines, from metal_mac.m.
NSImage *ui_outline_image(NSString *name, CGFloat points);

static NSImage *menu_symbol(NSString *name, NSColor *color) {
    if (name.length == 0) return nil;
    if ([name hasPrefix:@"/"]) {
        // Of a file or an app, in the size that the Finder's menus have. The shared image must keep its own.
        NSImage *icon = [[NSWorkspace.sharedWorkspace iconForFile:name] copy];
        icon.size = NSMakeSize(16, 16);
        return icon;
    }
    NSImage *image = [NSImage imageWithSystemSymbolName:name accessibilityDescription:nil] ?: ui_outline_image(name, 13.0);
    return color ? [image imageWithSymbolConfiguration:[NSImageSymbolConfiguration configurationWithHierarchicalColor:color]] : image;
}

static void paint_menu_item(NSMenuItem *item, UiMenuPick *pick, bool red) {
    red = red && pick.enabled;
    item.attributedTitle = red ? [[NSAttributedString alloc] initWithString:item.title attributes:@{
        NSForegroundColorAttributeName : NSColor.systemRedColor, NSFontAttributeName : [NSFont menuFontOfSize:0] }] : nil;
    item.image = menu_symbol(pick.symbol, pick.tint ?: (red ? NSColor.systemRedColor : nil));
}

// The keys of ui.tokens as AppKit writes them in a key equivalent.
static NSString *menu_key(uint32_t code) {
    static const unichar moved[] = { NSInsertFunctionKey, NSDeleteFunctionKey, NSLeftArrowFunctionKey, NSRightArrowFunctionKey, NSUpArrowFunctionKey,
        NSDownArrowFunctionKey, NSPageUpFunctionKey, NSPageDownFunctionKey, NSHomeFunctionKey, NSEndFunctionKey };
    if (code >= 57348u && code < 57358u) return [NSString stringWithCharacters:&moved[code - 57348u] length:1];
    if (code >= 57364u && code < 57376u) { unichar f = (unichar)(NSF1FunctionKey + code - 57364u); return [NSString stringWithCharacters:&f length:1]; }
    if (code == 127u) code = NSBackspaceCharacter;
    uint32_t scalar = NSSwapHostIntToLittle(code);
    return [[NSString alloc] initWithBytes:&scalar length:4 encoding:NSUTF32LittleEndianStringEncoding] ?: @"";
}

enum { kServicesTag = -17 };

static NSMenuItem *standard_item(uint32_t command) {
    static const struct { const char *title, *action, *key; bool shift, option, control, names_app; } all[] = {
        { "Undo", "undo:", "z", .shift = false },
        { "Redo", "redo:", "z", .shift = true },
        { "Cut", "cut:", "x", .shift = false },
        { "Copy", "copy:", "c", .shift = false },
        { "Paste", "paste:", "v", .shift = false },
        { "Select All", "selectAll:", "a", .shift = false },
        { "Hide ", "hide:", "h", .names_app = true },
        { "Hide Others", "hideOtherApplications:", "h", .option = true },
        { "Show All", "unhideAllApplications:", "", .shift = false },
        { "Quit ", "cmdQuit:", "q", .names_app = true },
        { "Close Window", "performClose:", "w", .shift = false },
        { "Minimize", "performMiniaturize:", "m", .shift = false },
        { "Zoom", "performZoom:", "", .shift = false },
        { "Enter Full Screen", "toggleFullScreen:", "f", .control = true },
        { "Bring All to Front", "arrangeInFront:", "", .shift = false },
        { "About ", "orderFrontStandardAboutPanel:", "", .names_app = true },
        { "Services", "submenuAction:", "", .shift = false },
    };
    if (command == 0 || command > sizeof all / sizeof *all) return nil;
    typeof(all[0]) row = all[command - 1];
    NSString *title = @(row.title);
    if (row.names_app) title = [title stringByAppendingString:app_name()];
    NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:sel_registerName(row.action) keyEquivalent:@(row.key)];
    item.keyEquivalentModifierMask = NSEventModifierFlagCommand | (row.shift ? NSEventModifierFlagShift : 0)
        | (row.option ? NSEventModifierFlagOption : 0) | (row.control ? NSEventModifierFlagControl : 0);
    if (command == 10) item.target = g_app_delegate;
    if (command == 17) {
        item.submenu = [[NSMenu alloc] initWithTitle:title];
        item.tag = kServicesTag;
    }
    return item;
}

// Reads the nodes up to the end of `w` or of this submenu.
static NSMenu *read_menu(Wire *w, NSString *title, uint64_t host, uint32_t kind, uint32_t token) {
    NSMenu *menu = [[NSMenu alloc] initWithTitle:title];
    menu.delegate = menu_target();
    while (!w->bad && w->at < w->end) {
        uint32_t tag = wire_number(w, 1);
        if (tag == 4) break;
        if (tag == 1) {
            uint32_t flags = wire_number(w, 1), number = wire_number(w, 4);
            NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:wire_text(w, 2) action:@selector(choose:) keyEquivalent:@""];
            UiMenuPick *pick = [[UiMenuPick alloc] init];
            pick.host = host; pick.kind = kind; pick.token = token; pick.number = number;
            pick.enabled = (flags & 1) != 0; pick.destructive = (flags & 16) != 0;
            pick.app_wide = (flags & 32) != 0;
            item.target = menu_target();
            item.tag = number;
            item.state = (flags & 2) ? NSControlStateValueOn : NSControlStateValueOff;
            if (flags & 4) {
                item.keyEquivalent = menu_key(wire_number(w, 4));
                uint32_t mods = wire_number(w, 2);
                item.keyEquivalentModifierMask = ((mods & 1) ? NSEventModifierFlagShift : 0) | ((mods & 2) ? NSEventModifierFlagOption : 0)
                    | ((mods & 4) ? NSEventModifierFlagControl : 0) | ((mods & 8) ? NSEventModifierFlagCommand : 0);
            }
            if (flags & 8) pick.symbol = wire_text(w, 2);
            if (flags & 64) {
                uint32_t r = wire_number(w, 1), g = wire_number(w, 1), b = wire_number(w, 1);
                pick.tint = [NSColor colorWithSRGBRed:r / 255.0 green:g / 255.0 blue:b / 255.0 alpha:1];
            }
            item.representedObject = pick;
            paint_menu_item(item, pick, pick.destructive);
            [menu addItem:item];
        } else if (tag == 2) {
            [menu addItem:[NSMenuItem separatorItem]];
        } else if (tag == 3) {
            NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:wire_text(w, 2) action:nil keyEquivalent:@""];
            item.image = menu_symbol(wire_text(w, 2), nil);
            bool names_app = kind == UI_ANSWER_BAR && title.length == 0 && menu.numberOfItems == 0;
            if (names_app) g_declared_name = item.title;
            item.submenu = read_menu(w, item.title, host, kind, token);
            [menu addItem:item];
        } else if (tag == 7) {
            NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:wire_text(w, 2) action:nil keyEquivalent:@""];
            item.submenu = read_menu(w, item.title, host, kind, token);
            item.submenu.presentationStyle = NSMenuPresentationStylePalette;
            // The app says what is checked, and macOS would otherwise check only one.
            item.submenu.selectionMode = NSMenuSelectionModeSelectAny;
            [menu addItem:item];
        } else if (tag == 5) {
            [menu addItem:[NSMenuItem sectionHeaderWithTitle:wire_text(w, 2)]];
        } else if (tag == 6) {
            NSMenuItem *item = standard_item(wire_number(w, 1));
            // Only the menu bar shows shortcuts, as with AppKit's own context menus.
            if (kind == UI_ANSWER_POPUP) item.keyEquivalent = @"";
            if (item) [menu addItem:item]; else w->bad = true;
        } else w->bad = true;
    }
    return menu;
}

static NSMenu *menu_from_wire(NSData *data, uint64_t host, uint32_t kind, uint32_t token) {
    Wire w = { .at = data.bytes, .end = (const uint8_t *)data.bytes + data.length };
    if (wire_number(&w, 1) != 2) return nil;  // MENU_WIRE_VERSION
    NSMenu *menu = read_menu(&w, @"", host, kind, token);
    return w.bad ? nil : menu;
}

static NSMenuItem *find_item(NSMenu *menu, uint32_t number) {
    for (NSMenuItem *item in menu.itemArray) {
        UiMenuPick *pick = item.representedObject;
        if ([pick isKindOfClass:[UiMenuPick class]] && pick.number == number) return item;
        NSMenuItem *inside = item.submenu ? find_item(item.submenu, number) : nil;
        if (inside) return inside;
    }
    return nil;
}

// ---- Errands: sheets and the menu bar, for the start of the next poll

@interface UiErrand : NSObject
@property uint64_t sheet;  // The window that a dialog opens on, or 0 for the menu bar.
@property (copy) void (^run)(void);
@end
@implementation UiErrand
@end

static NSMutableArray<UiErrand *> *g_errands;
static NSMutableSet<NSNumber *> *g_sheets;  // Windows with a dialog that has not answered.
static void (^g_open_popup)(void);

static void add_errand(uint64_t sheet, void (^run)(void)) {
    if (!g_errands) g_errands = [NSMutableArray array];
    UiErrand *errand = [[UiErrand alloc] init];
    errand.sheet = sheet;
    errand.run = run;
    [g_errands addObject:errand];
}

// A window shows one sheet at a time. AppKit drops a file panel asked for under another sheet.
static bool sheet_must_wait(uint64_t host) {
    NSWindow *window = host ? host_window(host) : nil;
    return window && (window.attachedSheet || [g_sheets containsObject:@(host)]);
}

static void sheet_opens(uint64_t host) {
    static id watcher;
    // The answer comes before the sheet is gone, so the next dialog waits for this.
    if (!watcher) watcher = [NSNotificationCenter.defaultCenter addObserverForName:NSWindowDidEndSheetNotification object:nil queue:nil
        usingBlock:^(NSNotification *n) { (void)n; if (g_errands.count) post_wakeup_event(); }];
    if (!g_sheets) g_sheets = [NSMutableSet set];
    [g_sheets addObject:@(host)];
}

static void sheet_answers(uint64_t host, uint32_t id, uint32_t token) {
    [g_sheets removeObject:@(host)];
    push_answer(host, UI_ANSWER_DIALOG, id, token);
}

// Runs what `ask` left behind. An open menu keeps it waiting, and an open sheet the next one.
static void run_host_errands(void) {
    for (NSUInteger i = 0; i < g_errands.count && !g_appkit.busy;) {
        @autoreleasepool {
            UiErrand *errand = g_errands[i];
            if (sheet_must_wait(errand.sheet)) { i++; continue; }
            [g_errands removeObjectAtIndex:i];
            errand.run();
        }
    }
}

// Opens the menu that is waiting and returns once it is closed. Only for AppKit's stack.
static void run_popup(void) {
    void (^open)(void) = g_open_popup;
    g_open_popup = nil;
    if (open) open();
}

// The pointer moved while the menu had it.
static void push_pointer(uint64_t host) {
    BORROW_SHELL(s, host);
    if (!s || !s->metal_view) return;
    NSPoint screen = NSEvent.mouseLocation;
    NSPoint pt = [s->metal_view convertPoint:s->window.mouseLocationOutsideOfEventStream fromView:nil];
    bool over = NSPointInRect(pt, s->metal_view.bounds) && [NSWindow windowNumberAtPoint:screen belowWindowWithWindowNumber:0] == s->window.windowNumber;
    double scale = s->ui_scale > 0.0f ? 16.0 / (double)s->ui_scale : 16.0;
    inbox_push(s, (HostEvent){ .kind = 3u, .a = over ? (int32_t)lround(pt.x * scale) : -16, .b = over ? (int32_t)lround(pt.y * scale) : -16, .t_ns = shell_now_ns(s) });
}

// A pop-up button's menu lies over it with the titles of both on one line.
static const CGFloat kPopUpTitleInset = 18.5;

static void open_popup(uint64_t host, uint32_t token, uint32_t style, NSRect at, NSData *wire) {
    NSView *view = nil;
    CGFloat scale = 1;
    {
        BORROW_SHELL(s, host);
        if (s) { view = s->metal_view; scale = s->ui_scale > 0.0f ? s->ui_scale : 1.0f; }
    }
    NSMenu *menu = view ? menu_from_wire(wire, host, UI_ANSWER_POPUP, token) : nil;
    if (menu) {
        menu.appearance = view.effectiveAppearance;
        NSPoint point = NSMakePoint(at.origin.x * scale, at.origin.y * scale);
        NSMenuItem *over = nil;
        if (style == 2) {
            for (NSMenuItem *item in menu.itemArray) if (item.state == NSControlStateValueOn) { over = item; break; }
            if (!over) over = menu.itemArray.firstObject;
            menu.minimumWidth = at.size.width * scale + 13;
            CGFloat row = 22;
            if (@available(macOS 26.0, *)) row = 24;
            point.x -= kPopUpTitleInset;
            point.y += (at.size.height * scale - row) / 2;
        }
        g_popup.menu = menu;
        (void)[menu popUpMenuPositioningItem:over atLocation:point inView:view];
        g_popup.menu = nil;
    }
    g_popup.wanted = false;
    if (!g_popup.answered) push_answer(host, UI_ANSWER_POPUP, 0, token);
    push_pointer(host);
}

uint64_t blood_ui_popup_menu(uint64_t host, uint64_t token, uint64_t style, float x, float y, float w, float h, const uint8_t *bytes, uint64_t len) {
    {
        BORROW_SHELL(s, host);
        if (!s || s->headless || !s->window || !bytes || ![NSThread isMainThread] || g_popup.wanted || loop_is_shared()) return 0;
    }
    watch_menu_tracking();
    NSData *wire = [NSData dataWithBytes:bytes length:len];
    g_popup = (typeof(g_popup)){ .host = host, .token = (uint32_t)token, .wanted = true };
    g_open_popup = ^{ open_popup(host, (uint32_t)token, (uint32_t)style, NSMakeRect(x, y, w, h), wire); };
    return 1;
}

uint64_t blood_ui_pick_menu_item(uint64_t host, uint64_t number) {
    if (![NSThread isMainThread] || !g_popup.menu || g_popup.host != host) return 0;
    NSMenuItem *item = number ? find_item(g_popup.menu, (uint32_t)number) : nil;
    if (item) [item.menu performActionForItemAtIndex:[item.menu indexOfItem:item]];
    [g_popup.menu cancelTracking];
    return 1;
}

// Closes a menu that is still open, so the window under it can go.
static void end_menu_tracking(void) {
#if defined(__arm64__)
    if (g_appkit.running || !g_appkit.busy) return;
    if (g_resizing_host != 0uLL) {
        // Letting go of the edge ends a resize.
        NSWindow *window = host_window(g_resizing_host);
        NSEvent *up = [NSEvent mouseEventWithType:NSEventTypeLeftMouseUp location:window.mouseLocationOutsideOfEventStream modifierFlags:0
            timestamp:NSProcessInfo.processInfo.systemUptime windowNumber:window.windowNumber context:nil eventNumber:0 clickCount:1 pressure:0];
        if (up) [NSApp postEvent:up atStart:YES];
    }
    [g_popup.menu cancelTrackingWithoutAnimation];
    [NSApp.mainMenu cancelTrackingWithoutAnimation];
    for (int i = 0; i < 200 && g_appkit.busy; i++) run_appkit_pump(10, ^{});
#endif
}

// ---- The menu bar

// The items whose keys belong to the text that Metal draws. The app's own items beside them do not.
static bool is_editing_item(NSMenuItem *item) {
    SEL a = item.action;
    return a == @selector(undo:) || a == @selector(redo:) || a == @selector(cut:) || a == @selector(copy:)
        || a == @selector(paste:) || a == @selector(selectAll:);
}

static void set_menu_bar(uint64_t host, uint32_t token, NSData *wire) {
    static uint64_t shown_host;
    static uint32_t shown_token;
    if (host == shown_host && token == shown_token) return;
    NSMenu *bar = menu_from_wire(wire, host, UI_ANSWER_BAR, token);
    if (!bar) return;
    shown_host = host;
    shown_token = token;
    g_edit_menu = nil;
    g_close_menu_item = nil;
    NSMenu *windows = nil, *services = nil;
    for (NSMenuItem *top in bar.itemArray) {
        for (NSMenuItem *item in top.submenu.itemArray) {
            if (item.action == @selector(copy:)) g_edit_menu = top.submenu;
            if (item.action == @selector(performClose:)) g_close_menu_item = item;
            if (item.action == @selector(performMiniaturize:)) windows = top.submenu;
            if (item.submenu && item.tag == kServicesTag) services = item.submenu;
        }
    }
    g_close_menu_tabbed = false;
    g_close_menu_desired = false;
    NSApp.mainMenu = bar;
    if (windows) NSApp.windowsMenu = windows;
    if (services) NSApp.servicesMenu = services;
}

// ---- Alerts and file panels

// The files that a person chose, by window and then by question: every window counts its questions from one.
static NSMutableDictionary<NSNumber *, NSMutableDictionary<NSNumber *, NSData *> *> *g_answers;

static void keep_answer(uint64_t host, uint32_t token, NSData *paths) {
    BORROW_SHELL(s, host);
    if (!s) return;
    if (!g_answers) g_answers = [NSMutableDictionary dictionary];
    if (!g_answers[@(host)]) g_answers[@(host)] = [NSMutableDictionary dictionary];
    g_answers[@(host)][@(token)] = paths;
}

static void forget_answers(uint64_t host) { [g_answers removeObjectForKey:@(host)]; }

#ifdef UI_METAL_TEST
void ui_shell_test_answer(uint64_t host, uint32_t token, NSData *paths) { keep_answer(host, token, paths); }
#endif

static void open_alert(uint64_t host, uint32_t token, NSData *wire) {
    Wire w = { .at = wire.bytes, .end = (const uint8_t *)wire.bytes + wire.length };
    NSAlert *alert = [[NSAlert alloc] init];
    alert.alertStyle = wire_number(&w, 1) ? NSAlertStyleCritical : NSAlertStyleWarning;
    alert.messageText = wire_text(&w, 4);
    alert.informativeText = wire_text(&w, 4);
    while (!w.bad && w.at < w.end) {
        uint32_t role = wire_number(&w, 1);
        NSButton *button = [alert addButtonWithTitle:wire_text(&w, 4)];
        if (role == 1) button.keyEquivalent = @"\033";
        button.hasDestructiveAction = role == 2;
    }
    NSWindow *window = host_window(host);
    if (w.bad || !window) { push_answer(host, UI_ANSWER_DIALOG, 0, token); return; }
    alert.window.appearance = window.effectiveAppearance;
    sheet_opens(host);
    [alert beginSheetModalForWindow:window completionHandler:^(NSModalResponse code) {
        sheet_answers(host, code >= NSAlertFirstButtonReturn ? (uint32_t)(code - NSAlertFirstButtonReturn + 1) : 0, token);
    }];
}

static void open_files(uint64_t host, uint32_t token, NSData *wire) {
    Wire w = { .at = wire.bytes, .end = (const uint8_t *)wire.bytes + wire.length };
    uint32_t flags = wire_number(&w, 1);
    NSString *message = wire_text(&w, 4), *prompt = wire_text(&w, 4), *directory = wire_text(&w, 4), *name = wire_text(&w, 4);
    NSMutableArray<UTType *> *types = [NSMutableArray array];
    while (!w.bad && w.at < w.end) {
        UTType *type = [UTType typeWithFilenameExtension:wire_text(&w, 4)];
        if (type) [types addObject:type];
    }
    NSWindow *window = host_window(host);
    if (w.bad || !window) { push_answer(host, UI_ANSWER_DIALOG, 0, token); return; }
    NSSavePanel *panel = (flags & 1) ? [NSSavePanel savePanel] : [NSOpenPanel openPanel];
    if (!(flags & 1)) {
        NSOpenPanel *open = (NSOpenPanel *)panel;
        open.canChooseFiles = (flags & 2) != 0;
        open.canChooseDirectories = (flags & 4) != 0;
        open.allowsMultipleSelection = (flags & 8) != 0;
    }
    if (message.length) panel.message = message;
    if (prompt.length) panel.prompt = prompt;
    if (directory.length) panel.directoryURL = [NSURL fileURLWithPath:directory isDirectory:YES];
    if (name.length) panel.nameFieldStringValue = name;
    if (types.count) panel.allowedContentTypes = types;
    panel.appearance = window.effectiveAppearance;
    sheet_opens(host);
    [panel beginSheetModalForWindow:window completionHandler:^(NSModalResponse code) {
        if (code == NSModalResponseOK) {
            NSArray<NSURL *> *urls = [panel isKindOfClass:[NSOpenPanel class]] ? ((NSOpenPanel *)panel).URLs : panel.URL ? @[ panel.URL ] : @[];
            NSMutableData *paths = [NSMutableData data];
            for (NSURL *url in urls) {
                NSData *path = [url.path dataUsingEncoding:NSUTF8StringEncoding];
                uint32_t n = NSSwapHostIntToLittle((uint32_t)path.length);
                [paths appendBytes:&n length:4];
                [paths appendData:path];
            }
            keep_answer(host, token, paths);
        }
        sheet_answers(host, code == NSModalResponseOK, token);
    }];
}

uint64_t blood_ui_ask(uint64_t host, uint64_t kind, uint64_t token, const uint8_t *bytes, uint64_t len) {
    {
        BORROW_SHELL(s, host);
        if (!s || s->headless || !s->window || !bytes || ![NSThread isMainThread]) return 0;
    }
    if (kind == UI_ASK_SHEET) {
        BORROW_SHELL(s, host);
        if (!s || len != 1u) return 0;
        s->draws_sheet = bytes[0] != 0u;
        return 1;
    }
    watch_menu_tracking();
    NSData *wire = [NSData dataWithBytes:bytes length:len];
    add_errand(kind == UI_ASK_BAR ? 0 : host, ^{
        if (kind == UI_ASK_BAR) set_menu_bar(host, (uint32_t)token, wire);
        else if (kind == UI_ASK_ALERT) open_alert(host, (uint32_t)token, wire);
        else if (kind == UI_ASK_FILES) open_files(host, (uint32_t)token, wire);
    });
    return 1;
}

uint64_t blood_ui_answers(uint64_t host, uint64_t token, uint8_t *out, uint64_t cap) {
    NSData *paths = g_answers[@(host)][@((uint32_t)token)];
    if (paths && cap >= paths.length) {
        memcpy(out, paths.bytes, paths.length);
        [g_answers[@(host)] removeObjectForKey:@((uint32_t)token)];
    }
    return paths.length;
}
