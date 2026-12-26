// Prints what a11y_mac.m tells VoiceOver, one element a line. pkg/ui/mac_access_tests.blood reads it.
#import <Cocoa/Cocoa.h>
static void heard(id element, NSAccessibilityNotificationName name);
#define NSAccessibilityPostNotification heard
#include "a11y_mac.m"

static void heard(id element, NSAccessibilityNotificationName name) {
    if (![element isKindOfClass:UiA11yElement.class]) return;
    printf("%llu heard %s\n", ((UiA11yElement *)element).nodeId, name.UTF8String);
}

static uint8_t words[1024];
static uint32_t used;

static uint32_t put(const char *text) {
    uint32_t len = (uint32_t)strlen(text);
    if (len > sizeof(words) - used) abort();
    memcpy(words + used, text, len);
    used += len;
    return len;
}

static UiA11yNode node(uint64_t id, uint64_t parent, uint8_t role, const char *label, const char *value, uint8_t flags) {
    UiA11yNode n = { .id = id, .parent = parent, .w = 10.0f, .h = 10.0f, .role = role, .flags = flags };
    n.label_at = used;
    n.label_len = put(label);
    n.value_at = used;
    n.value_len = put(value);
    return n;
}

static UiA11yNode placed(UiA11yNode n, uint32_t pos, uint32_t count) {
    n.pos_in_set = pos;
    n.set_size = count;
    return n;
}

static UiA11yNode pressed(UiA11yNode n) {
    n.acts = UI_A11Y_CAN_PRESS;
    return n;
}

static UiA11yNode leveled(UiA11yNode n, uint16_t level) {
    n.level = level;
    return n;
}

static void say(NSMutableString *line, NSString *name, id value) {
    if (value) [line appendFormat:@" %@=%@", name, value];
}

static void print_element(UiA11yElement *el) {
    NSMutableString *line = [NSMutableString stringWithFormat:@"%llu: %@", el.nodeId, el.accessibilityRole];
    say(line, @"sub", el.accessibilitySubrole);
    say(line, @"kind", el.accessibilityRoleDescription);
    say(line, @"title", el.accessibilityTitle);
    say(line, @"label", el.accessibilityLabel);
    say(line, @"value", el.accessibilityValue);
    say(line, @"placeholder", el.accessibilityPlaceholderValue);
    say(line, @"help", el.accessibilityHelp);
    if (@available(macOS 26.0, *)) {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
        if ([el.accessibilityAttributeNames containsObject:NSAccessibilityHeadingLevelAttribute]) {
            say(line, @"level", [el accessibilityAttributeValue:NSAccessibilityHeadingLevelAttribute]);
        }
#pragma clang diagnostic pop
    }
    if ([el isAccessibilitySelectorAllowed:@selector(isAccessibilityExpanded)]) say(line, @"open", @(el.isAccessibilityExpanded));
    if ([el isAccessibilitySelectorAllowed:@selector(accessibilityIndex)]) say(line, @"index", @(el.accessibilityIndex));
    if ([el isAccessibilitySelectorAllowed:@selector(accessibilityRowCount)]) say(line, @"rows", @(el.accessibilityRowCount));
    if ([el isAccessibilitySelectorAllowed:@selector(isAccessibilityModal)]) say(line, @"modal", @(el.isAccessibilityModal));
    if ([el isAccessibilitySelectorAllowed:@selector(accessibilityNumberOfCharacters)]) [line appendString:@" text"];
    if ([el isAccessibilitySelectorAllowed:@selector(accessibilityPerformPress)]) [line appendString:@" press"];
    if ([el isAccessibilitySelectorAllowed:@selector(accessibilityPerformIncrement)]) [line appendString:@" step"];
    NSArray<UiA11yElement *> *children = el.accessibilityChildren;
    if (children.count > 0) say(line, @"holds", [[children valueForKey:@"nodeId"] componentsJoinedByString:@","]);
    puts(line.UTF8String);
}

int main(void) {
    @autoreleasepool {
        UiA11yNode nodes[] = {
            node(1, 0, UI_A11Y_ROLE_LIST, "Threads", "", 0),
            placed(pressed(node(2, 1, UI_A11Y_ROLE_LIST_ITEM, "Fix the map", "", 0)), 3, 10),
            node(3, 0, UI_A11Y_ROLE_LIST, "Models", "", 0),
            placed(pressed(node(4, 3, UI_A11Y_ROLE_BUTTON, "Standard", "", UI_A11Y_FLAG_SELECTED)), 2, 4),
            placed(pressed(node(5, 3, UI_A11Y_ROLE_BUTTON, "Fast", "", UI_A11Y_FLAG_CHECKED)), 3, 4),
            placed(pressed(node(6, 3, UI_A11Y_ROLE_BUTTON, "Large\x1fSlower", "", UI_A11Y_FLAG_CHECKED)), 4, 4),
            leveled(node(7, 0, UI_A11Y_ROLE_HEADING, "Changes", "", 0), 2),
            placed(node(8, 0, UI_A11Y_ROLE_HEADING, "Today", "", 0), 1, 5),
            pressed(node(9, 0, UI_A11Y_ROLE_BUTTON, "Worked for 12s", "", UI_A11Y_FLAG_COLLAPSED)),
            pressed(node(10, 0, UI_A11Y_ROLE_DISCLOSURE, "Expand Maps", "", UI_A11Y_FLAG_COLLAPSED)),
            pressed(node(11, 1, UI_A11Y_ROLE_LIST_ITEM, "Maps", "", UI_A11Y_FLAG_COLLAPSED)),
            node(12, 0, UI_A11Y_ROLE_SEARCH_FIELD, "Search", "", 0),
            node(13, 0, UI_A11Y_ROLE_SECRET_FIELD, "API key\nEnter your key", "•••", 0),
            node(14, 0, UI_A11Y_ROLE_TEXT_FIELD, "Name", "Name", 0),
            node(15, 0, UI_A11Y_ROLE_LABEL, "Plain words", "", 0),
            pressed(node(16, 0, UI_A11Y_ROLE_SLIDER, "Volume", "60", 0)),
            node(17, 0, UI_A11Y_ROLE_SPLITTER, "Resize sidebar", "254", 0),
            placed(node(20, 1, UI_A11Y_ROLE_LIST_ITEM, "Answer", "Done.", UI_A11Y_FLAG_READ_ONLY), 5, 10),
            pressed(node(21, 0, UI_A11Y_ROLE_BUTTON, "New Thread", "", 0)),
            node(22, 21, UI_A11Y_ROLE_GROUP, "", "", 0),
            node(23, 22, UI_A11Y_ROLE_LABEL, "New Thread", "", 0),
            node(24, 22, UI_A11Y_ROLE_LABEL, "3 drafts", "", 0),
            node(18, 0, UI_A11Y_ROLE_DIALOG, "Preview", "", 0),
            pressed(node(19, 0, UI_A11Y_ROLE_LINK, "Notes", "", 0)),
        };
        const uint64_t count = sizeof(nodes) / sizeof(nodes[0]);
        NSView *view = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 100, 100)];
        UiMacA11y *a = ui_mac_a11y_create((__bridge void *)view, NULL, NULL);
        if (!ui_mac_a11y_update(a, nodes, count, NULL, 0, words, used, 0, false)) return 1;
        for (UiA11yElement *el in store_of(a).order) print_element(el);
        for (uint64_t i = 0; i < count; i++) {
            if (nodes[i].flags == UI_A11Y_FLAG_COLLAPSED) nodes[i].flags = UI_A11Y_FLAG_EXPANDED;
        }
        if (!ui_mac_a11y_update(a, nodes, count, NULL, 0, words, used, 0, false)) return 1;
        ui_mac_a11y_destroy(a);
    }
    return 0;
}
