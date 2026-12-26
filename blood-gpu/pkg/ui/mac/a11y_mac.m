// Native macOS accessibility cache (pkg/ui/mac/a11y_mac.m):
// Bridges incremental ui.engine.Access / TreeUpdate diffs (UiA11yNode) to persistent
// NSAccessibilityElement objects without touching mut App state during VoiceOver queries.
// Works headless when ns_view_or_null == NULL (zero display wakes or AppKit windows).
#if !__has_feature(objc_arc)
#error "pkg/ui/mac requires -fobjc-arc"
#endif
#import <Cocoa/Cocoa.h>
#include <limits.h>
#include <math.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>
#include "ui_abi.h"

typedef struct {
    int32_t x;
    int32_t y;
    int32_t w;
    int32_t h;
} UiCursorRect;
_Static_assert(sizeof(UiCursorRect) == 16, "UiCursorRect must have no padding");

#define A11Y_MAX_PARENT_DEPTH 128u

@class UiA11yStore;
@class UiA11yElement;

// macOS 26 has a role and a level attribute for headings. Before it, WebKit's form is the one that VoiceOver
// steps through: the same role by name, with the level as the value. The access tests force it.
static bool heading_has_level_attribute(void) {
#ifdef UI_A11Y_TEST_OLD_HEADINGS
    return false;
#else
    if (@available(macOS 26.0, *)) return true;
    return false;
#endif
}

static NSAccessibilityRole ns_role_for(uint8_t role) {
    switch (role) {
        case UI_A11Y_ROLE_GROUP:       return NSAccessibilityGroupRole;
        case UI_A11Y_ROLE_GRID:        return NSAccessibilityGridRole;
        case UI_A11Y_ROLE_SCROLL_VIEW: return NSAccessibilityScrollAreaRole;
        case UI_A11Y_ROLE_LIST:        return NSAccessibilityListRole;
        case UI_A11Y_ROLE_LIST_ITEM:   return NSAccessibilityRowRole;
        case UI_A11Y_ROLE_HEADING:     return @"AXHeading";
        case UI_A11Y_ROLE_LABEL:       return NSAccessibilityStaticTextRole;
        case UI_A11Y_ROLE_BUTTON:      return NSAccessibilityButtonRole;
        case UI_A11Y_ROLE_TEXT_FIELD:
        case UI_A11Y_ROLE_SEARCH_FIELD:
        case UI_A11Y_ROLE_SECRET_FIELD: return NSAccessibilityTextFieldRole;
        case UI_A11Y_ROLE_SWITCH:      return NSAccessibilityCheckBoxRole;
        case UI_A11Y_ROLE_DIALOG:      return NSAccessibilityGroupRole;
        case UI_A11Y_ROLE_EMBED:       return NSAccessibilityGroupRole;
        case UI_A11Y_ROLE_CHECK_BOX:   return NSAccessibilityCheckBoxRole;
        case UI_A11Y_ROLE_RADIO:       return NSAccessibilityRadioButtonRole;
        case UI_A11Y_ROLE_RADIO_GROUP: return NSAccessibilityRadioGroupRole;
        case UI_A11Y_ROLE_SLIDER:      return NSAccessibilitySliderRole;
        case UI_A11Y_ROLE_POP_UP:      return NSAccessibilityPopUpButtonRole;
        case UI_A11Y_ROLE_LINK:        return NSAccessibilityLinkRole;
        case UI_A11Y_ROLE_PROGRESS:    return NSAccessibilityProgressIndicatorRole;
        case UI_A11Y_ROLE_DISCLOSURE:  return NSAccessibilityDisclosureTriangleRole;
        case UI_A11Y_ROLE_TEXT_AREA:   return NSAccessibilityTextAreaRole;
        case UI_A11Y_ROLE_SPLITTER:    return NSAccessibilitySplitterRole;
        case UI_A11Y_ROLE_IMAGE:       return NSAccessibilityImageRole;
        default:                       return NSAccessibilityGroupRole;
    }
}

// A field of one line, of any kind.
static bool is_line_field(uint8_t role) {
    return role == UI_A11Y_ROLE_TEXT_FIELD || role == UI_A11Y_ROLE_SEARCH_FIELD || role == UI_A11Y_ROLE_SECRET_FIELD;
}

static NSString *utf8_slice(const uint8_t *bytes, uint64_t total, uint32_t at, uint32_t len) {
    if (!bytes || len == 0u) return @"";
    uint64_t start = (uint64_t)at;
    uint64_t span = (uint64_t)len;
    if (start > total || span > total - start) return @"";
    NSString *s = [[NSString alloc] initWithBytes:bytes + start
                                           length:(NSUInteger)span
                                         encoding:NSUTF8StringEncoding];
    if (!s) {
        // Invalid UTF-8 bytes fall back to lossy ASCII '?' replacement rather than returning nil.
        NSMutableString *safe = [NSMutableString stringWithCapacity:(NSUInteger)span];
        for (uint64_t i = 0; i < span; i++) {
            uint8_t b = bytes[start + i];
            unichar ch = (b < 128u) ? (unichar)b : (unichar)'?';
            [safe appendFormat:@"%C", ch];
        }
        return safe;
    }
    return s;
}

// What a table has around the node of a row, as in NSTableView: a cell in each row, and one column.
typedef enum { UI_A11Y_PART_ROW, UI_A11Y_PART_CELL, UI_A11Y_PART_COLUMN } UiA11yPartKind;
@interface UiA11yPart : NSAccessibilityElement
@property (nonatomic, weak) UiA11yElement *owner;
@property (nonatomic, assign) UiA11yPartKind kind;
@end

@interface UiA11yElement : NSAccessibilityElement <NSAccessibilityCustomRotorItemSearchDelegate>
@property (nonatomic, strong) NSMutableDictionary<NSNumber *, UiA11yPart *> *parts;
@property (nonatomic, weak)   UiA11yStore *store;
@property (nonatomic, assign) uint64_t     nodeId;
@property (nonatomic, assign) uint64_t     parentId;
@property (nonatomic, assign) uint8_t      roleRaw;
@property (nonatomic, assign) uint8_t      flagsRaw;
@property (nonatomic, assign) BOOL         canPress;
@property (nonatomic, assign) uint16_t     headingLevel;
@property (nonatomic, assign) float        relX;
@property (nonatomic, assign) float        relY;
@property (nonatomic, assign) float        relW;
@property (nonatomic, assign) float        relH;
@property (nonatomic, assign) uint32_t     posInSet;
@property (nonatomic, assign) uint32_t     setSize;
@property (nonatomic, copy)   NSString    *labelText;
@property (nonatomic, copy)   NSString    *valueText;
@property (nonatomic, copy)   NSString    *helpText;
@property (nonatomic, assign) NSUInteger   orderIndex;
@property (nonatomic, assign) uint64_t     seenSeq;
@property (nonatomic, assign) uint64_t     addedSeq;
@property (nonatomic, assign) uint8_t      visitState;
@property (nonatomic, strong) NSMutableArray<UiA11yElement *> *childList;
- (void)invalidateElement;
- (UiA11yPart *)part:(UiA11yPartKind)kind;
- (UiA11yElement *)exposedParent;
- (BOOL)isRow;
- (BOOL)isItemRow;
- (id)rowElement;
- (NSArray *)rowElements;
- (NSArray *)exposedChildren;
- (NSString *)spokenLabel;
- (id)spokenValue;
- (NSString *)spokenHelp;
- (BOOL)presses;
- (BOOL)hasMenu;
- (BOOL)isPlainGroup;
- (void)addExposedTo:(NSMutableArray<UiA11yElement *> *)out;
@end

@interface UiA11yStore : NSObject
@property (nonatomic, weak)   NSView *hostView;
@property (nonatomic, assign) UiA11yActionCb actionCb;
@property (nonatomic, assign) void *actionCtx;
@property (nonatomic, assign) float uiScale;
@property (nonatomic, assign) uint64_t focusId;
@property (nonatomic, assign) uint64_t updateSeq;
@property (nonatomic, strong) NSMutableDictionary<NSNumber *, UiA11yElement *> *byId;
@property (nonatomic, strong) NSMutableArray<UiA11yElement *> *order;
@property (nonatomic, strong) NSMutableArray<UiA11yElement *> *roots;
@property (nonatomic, strong) NSMutableSet<UiA11yElement *> *textFields;
- (NSRect)viewFrameForElement:(UiA11yElement *)el;
- (NSRect)screenFrameForElement:(UiA11yElement *)el;
- (void)emitAction:(uint32_t)action nodeId:(uint64_t)nodeId;
- (void)rebuildLinks;
@end

@implementation UiA11yPart

- (NSAccessibilityRole)accessibilityRole {
    switch (self.kind) {
        case UI_A11Y_PART_ROW:    return NSAccessibilityRowRole;
        case UI_A11Y_PART_CELL:   return NSAccessibilityCellRole;
        case UI_A11Y_PART_COLUMN: return NSAccessibilityColumnRole;
    }
}
- (NSAccessibilitySubrole)accessibilitySubrole {
    return self.kind == UI_A11Y_PART_ROW ? NSAccessibilityTableRowSubrole : nil;
}
- (NSString *)accessibilityRoleDescription {
    return NSAccessibilityRoleDescription(self.accessibilityRole, self.accessibilitySubrole);
}
// The cell of a heading holds the heading, which has its own words. The cell of any other row has the row's.
- (BOOL)speaks { return self.kind == UI_A11Y_PART_CELL && self.owner.isItemRow; }
- (NSString *)accessibilityLabel { return self.speaks ? self.owner.spokenLabel : nil; }
- (id)accessibilityValue { return self.speaks ? self.owner.spokenValue : nil; }
- (NSString *)accessibilityHelp { return self.speaks ? self.owner.spokenHelp : nil; }
- (NSRect)accessibilityFrame { return self.owner.accessibilityFrame; }
- (BOOL)isAccessibilityEnabled { return self.owner.isAccessibilityEnabled; }
- (BOOL)isAccessibilitySelected { return self.kind != UI_A11Y_PART_COLUMN && self.owner.isAccessibilitySelected; }
- (BOOL)isAccessibilityFocused { return self.speaks && self.owner.isAccessibilityFocused; }
- (void)setAccessibilityFocused:(BOOL)focused { if (self.speaks) self.owner.accessibilityFocused = focused; }
- (id)accessibilityParent {
    if (self.kind == UI_A11Y_PART_CELL) return self.owner.rowElement;
    return self.kind == UI_A11Y_PART_ROW ? self.owner.exposedParent : self.owner;
}
- (NSArray *)accessibilityChildren {
    UiA11yElement *owner = self.owner;
    if (!owner || self.kind == UI_A11Y_PART_COLUMN) return @[];
    if (self.kind == UI_A11Y_PART_ROW) return @[[owner part:UI_A11Y_PART_CELL]];
    return owner.isItemRow ? owner.exposedChildren : @[owner];
}
- (NSArray *)accessibilityVisibleChildren { return self.kind == UI_A11Y_PART_ROW ? self.accessibilityChildren : nil; }
- (NSArray *)accessibilityRows {
    if (self.kind != UI_A11Y_PART_COLUMN) return nil;
    NSMutableArray *cells = [NSMutableArray array];
    for (id row in self.owner.rowElements) [cells addObjectsFromArray:[row accessibilityChildren]];
    return cells;
}
- (NSArray *)accessibilityVisibleRows { return self.accessibilityRows; }
- (NSInteger)accessibilityIndex { return self.kind == UI_A11Y_PART_ROW ? self.owner.accessibilityIndex : 0; }
- (NSRange)accessibilityRowIndexRange { return NSMakeRange((NSUInteger)self.owner.accessibilityIndex, 1); }
- (NSRange)accessibilityColumnIndexRange { return NSMakeRange(0, 1); }
- (NSArray<NSAccessibilityCustomAction *> *)accessibilityCustomActions {
    return self.speaks ? self.owner.accessibilityCustomActions : nil;
}
- (BOOL)accessibilityPerformPress { return self.speaks && self.owner.accessibilityPerformPress; }
- (BOOL)accessibilityPerformShowMenu { return self.speaks && self.owner.accessibilityPerformShowMenu; }
- (BOOL)isAccessibilitySelectorAllowed:(SEL)selector {
    bool cell = self.kind == UI_A11Y_PART_CELL;
    if (selector == @selector(accessibilityPerformPress)) return self.speaks && self.owner.presses;
    if (selector == @selector(accessibilityPerformShowMenu)) return self.speaks && self.owner.hasMenu;
    if (selector == @selector(accessibilityIndex)) return !cell;
    if (selector == @selector(accessibilityRowIndexRange) || selector == @selector(accessibilityColumnIndexRange) ||
        selector == @selector(isAccessibilityEnabled)) return cell;
    if (selector == @selector(isAccessibilityFocused) || selector == @selector(setAccessibilityFocused:) ||
        selector == @selector(accessibilityLabel) || selector == @selector(accessibilityValue) ||
        selector == @selector(accessibilityHelp) || selector == @selector(accessibilityCustomActions)) {
        return self.speaks;
    }
    if (selector == @selector(accessibilityRows) || selector == @selector(accessibilityVisibleRows)) {
        return self.kind == UI_A11Y_PART_COLUMN;
    }
    if (selector == @selector(accessibilityVisibleChildren)) return self.kind == UI_A11Y_PART_ROW;
    // AppKit would allow all the rest.
    return selector == @selector(isAccessibilityElement) || selector == @selector(isAccessibilitySelected) ||
        selector == @selector(accessibilityRole) || selector == @selector(accessibilitySubrole) ||
        selector == @selector(accessibilityRoleDescription) || selector == @selector(accessibilityFrame) ||
        selector == @selector(accessibilityActivationPoint) || selector == @selector(accessibilityParent) ||
        selector == @selector(accessibilityWindow) || selector == @selector(accessibilityTopLevelUIElement) ||
        selector == @selector(accessibilityChildren) || selector == @selector(accessibilityChildrenInNavigationOrder);
}

@end

@implementation UiA11yElement

- (UiA11yPart *)part:(UiA11yPartKind)kind {
    if (!self.parts) self.parts = [NSMutableDictionary dictionary];
    UiA11yPart *part = self.parts[@(kind)];
    if (!part) {
        part = [UiA11yPart new];
        part.owner = self;
        part.kind = kind;
        self.parts[@(kind)] = part;
    }
    return part;
}

// A list with numbered rows is a table, which is where VoiceOver reads a row's place from.
- (BOOL)isTable {
    if (self.roleRaw != UI_A11Y_ROLE_LIST) return NO;
    for (UiA11yElement *child in self.childList) {
        if (child.roleRaw == UI_A11Y_ROLE_LIST_ITEM && child.hasPlace) return YES;
    }
    return NO;
}
- (BOOL)isRow {
    if (!self.hasPlace || (self.roleRaw != UI_A11Y_ROLE_LIST_ITEM && self.roleRaw != UI_A11Y_ROLE_HEADING)) return NO;
    return self.store.byId[@(self.parentId)].isTable;
}
// A row that leaves its words to its cell.
- (BOOL)isItemRow { return self.roleRaw == UI_A11Y_ROLE_LIST_ITEM && self.isRow; }
// A heading among the rows has a row around it.
- (id)rowElement { return self.roleRaw == UI_A11Y_ROLE_HEADING ? [self part:UI_A11Y_PART_ROW] : self; }
// Only the rows that are drawn. `accessibilityRowCount` and each row's index count the others too.
- (NSArray *)rowElements {
    NSMutableArray<UiA11yElement *> *rows = [NSMutableArray array];
    for (UiA11yElement *child in self.childList) if (child.isRow) [rows addObject:child];
    [rows sortUsingComparator:^NSComparisonResult(UiA11yElement *a, UiA11yElement *b) {
        return [@(a.posInSet) compare:@(b.posInSet)];
    }];
    NSMutableArray *out = [NSMutableArray arrayWithCapacity:rows.count];
    for (UiA11yElement *row in rows) [out addObject:row.rowElement];
    return out;
}
- (NSArray *)accessibilityRows { return self.isTable ? self.rowElements : nil; }
- (NSArray *)accessibilityVisibleRows { return self.accessibilityRows; }
- (NSArray *)accessibilitySelectedRows {
    NSMutableArray *rows = [NSMutableArray array];
    for (id row in self.accessibilityRows) if ([row isAccessibilitySelected]) [rows addObject:row];
    return self.isTable ? rows : nil;
}
- (NSArray *)accessibilityColumns { return self.isTable ? @[[self part:UI_A11Y_PART_COLUMN]] : nil; }
- (NSArray *)accessibilityVisibleColumns { return self.accessibilityColumns; }
- (NSArray *)accessibilitySelectedColumns { return self.isTable ? @[] : nil; }
- (NSArray *)accessibilitySelectedCells {
    NSMutableArray *cells = [NSMutableArray array];
    for (id row in self.accessibilitySelectedRows) [cells addObjectsFromArray:[row accessibilityChildren]];
    return self.isTable ? cells : nil;
}
- (id)accessibilityCellForColumn:(NSInteger)column row:(NSInteger)row {
    if (column != 0) return nil;
    for (id each in self.accessibilityRows) {
        if ([each accessibilityIndex] == row) return [each accessibilityChildren].firstObject;
    }
    return nil;
}

- (instancetype)initWithNodeId:(uint64_t)nid store:(UiA11yStore *)store {
    self = [super init];
    if (self) {
        _nodeId = nid;
        _store = store;
        _labelText = @"";
        _valueText = @"";
        _childList = [NSMutableArray array];
    }
    return self;
}

// Whether this is text that the control around it already says as its name or value.
- (BOOL)repeatsControl {
    if (self.roleRaw != UI_A11Y_ROLE_LABEL || self.valueText.length > 0) return NO;
    UiA11yElement *el = self.store.byId[@(self.parentId)];
    for (uint32_t depth = 0u; el && depth < A11Y_MAX_PARENT_DEPTH; depth++) {
        switch (el.roleRaw) {
            case UI_A11Y_ROLE_BUTTON:
            case UI_A11Y_ROLE_POP_UP:
            case UI_A11Y_ROLE_LINK:
            case UI_A11Y_ROLE_DISCLOSURE:
                return [el.labelText isEqualToString:self.labelText] || [el.valueText isEqualToString:self.labelText];
            case UI_A11Y_ROLE_GROUP: break;
            default:                 return NO;
        }
        el = el.parentId != 0uLL ? self.store.byId[@(el.parentId)] : nil;
    }
    return NO;
}

// A box that only lays things out says nothing, nor does text without words or with those of its control. Its
// children count as its parent's.
- (BOOL)isPlainGroup {
    if (self.repeatsControl) return YES;
    return (self.roleRaw == UI_A11Y_ROLE_GROUP || self.roleRaw == UI_A11Y_ROLE_LABEL) && self.labelText.length == 0 && self.valueText.length == 0
        && (self.flagsRaw & (UI_A11Y_FLAG_HAS_MENU | UI_A11Y_FLAG_MENU_BUTTON)) == 0u && !self.isAccessibilityFocused;
}

- (void)addExposedTo:(NSMutableArray<UiA11yElement *> *)out {
    if (!self.isPlainGroup) { [out addObject:self]; return; }
    for (UiA11yElement *child in self.childList) [child addExposedTo:out];
}

- (BOOL)isAccessibilityElement {
    return !self.isPlainGroup;
}

- (NSAccessibilityRole)accessibilityRole {
    if (self.isTable) return NSAccessibilityTableRole;
    if (self.isPopUpButton) return NSAccessibilityPopUpButtonRole;
    if (self.roleRaw == UI_A11Y_ROLE_BUTTON && (self.flagsRaw & UI_A11Y_FLAG_MENU_BUTTON) != 0u) return NSAccessibilityMenuButtonRole;
    return ns_role_for(self.roleRaw);
}

- (BOOL)isPopUpButton {
    const uint8_t both = UI_A11Y_FLAG_HAS_MENU | UI_A11Y_FLAG_MENU_BUTTON;
    return self.roleRaw == UI_A11Y_ROLE_BUTTON && (self.flagsRaw & both) == both;
}

// The choice of a pop-up button is its value, and is its label too unless the app gave both.
- (BOOL)labelIsChoice {
    return self.isPopUpButton && (self.valueText.length == 0 || [self.valueText isEqualToString:self.labelText]);
}

- (NSAccessibilitySubrole)accessibilitySubrole {
    if (self.roleRaw == UI_A11Y_ROLE_LIST_ITEM) return NSAccessibilityTableRowSubrole;
    if (self.roleRaw == UI_A11Y_ROLE_DIALOG) return NSAccessibilityDialogSubrole;
    if (self.roleRaw == UI_A11Y_ROLE_SWITCH) return NSAccessibilitySwitchSubrole;
    if (self.roleRaw == UI_A11Y_ROLE_SEARCH_FIELD) return NSAccessibilitySearchFieldSubrole;
    if (self.roleRaw == UI_A11Y_ROLE_SECRET_FIELD) return NSAccessibilitySecureTextFieldSubrole;
    return nil;
}

- (NSString *)accessibilityRoleDescription {
    if (self.roleRaw == UI_A11Y_ROLE_HEADING) return @"heading";
    if (self.roleRaw == UI_A11Y_ROLE_DIALOG) return @"dialog";
    return NSAccessibilityRoleDescription(self.accessibilityRole, self.accessibilitySubrole);
}

- (BOOL)hasPlace { return self.setSize > 0u && self.posInSet > 0u; }

// "3 of 10" for a menu's row, which is a button and has no index. What is in any other list has one.
- (NSString *)placeText {
    if (!self.hasPlace || self.roleRaw != UI_A11Y_ROLE_BUTTON) return nil;
    return [NSString stringWithFormat:@"%u of %u", self.posInSet, self.setSize];
}

// Avoid duplicate VoiceOver speech: buttons speak via accessibilityTitle, static text
// speaks via accessibilityValue when valueText is empty, and matching
// labelText/valueText pairs are exposed only once.
- (NSString *)accessibilityLabel { return self.isItemRow ? nil : self.spokenLabel; }
- (NSString *)spokenLabel {
    if (self.labelText.length == 0) return nil;
    // The label of something to type in carries its placeholder on a second line.
    if (self.isText) return [self.labelText componentsSeparatedByString:@"\n"].firstObject;
    if (self.roleRaw == UI_A11Y_ROLE_BUTTON) return nil;
    // A switch speaks its label through accessibilityTitle and its state through the @0/@1 value.
    if (self.roleRaw == UI_A11Y_ROLE_SWITCH) return nil;
    if (self.roleRaw == UI_A11Y_ROLE_LABEL && self.valueText.length == 0) return nil;
    if (self.valueText.length > 0 && [self.labelText isEqualToString:self.valueText]) return nil;
    return self.labelText;
}

- (NSString *)accessibilityTitle {
    if (self.labelIsChoice) return nil;
    if ((self.roleRaw == UI_A11Y_ROLE_BUTTON || self.roleRaw == UI_A11Y_ROLE_SWITCH) &&
        self.labelText.length > 0) {
        return self.labelText;
    }
    return nil;
}

// The level of a heading has no property, only the attribute. AppKit asks for it here.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
#pragma clang diagnostic ignored "-Wdeprecated-implementations"
- (BOOL)hasLevel { return self.roleRaw == UI_A11Y_ROLE_HEADING && self.headingLevel > 0u; }
- (NSArray<NSAccessibilityAttributeName> *)accessibilityAttributeNames {
    NSArray *names = [super accessibilityAttributeNames];
    if (@available(macOS 26.0, *)) {
        if (self.hasLevel && heading_has_level_attribute()) return [names arrayByAddingObject:NSAccessibilityHeadingLevelAttribute];
    }
    return names;
}
- (id)accessibilityAttributeValue:(NSAccessibilityAttributeName)name {
    if (@available(macOS 26.0, *)) {
        if (self.hasLevel && heading_has_level_attribute() && [name isEqualToString:NSAccessibilityHeadingLevelAttribute]) return @(self.headingLevel);
    }
    return [super accessibilityAttributeValue:name];
}
#pragma clang diagnostic pop

// The place goes here when the value is taken.
- (NSString *)accessibilityHelp { return self.isItemRow ? nil : self.spokenHelp; }
- (NSString *)spokenHelp {
    NSString *place = self.ownValue ? self.placeText : nil;
    if (!place) return self.helpText;
    return self.helpText.length > 0 ? [NSString stringWithFormat:@"%@, %@", self.helpText, place] : place;
}

- (id)accessibilityValue { return self.isItemRow ? nil : self.spokenValue; }
- (id)spokenValue {
    return self.ownValue ?: self.placeText;
}

- (id)ownValue {
    if (self.labelIsChoice) return self.labelText;
    if (self.roleRaw == UI_A11Y_ROLE_HEADING) return self.hasLevel && !heading_has_level_attribute() ? @(self.headingLevel) : nil;
    // A check box value is always an explicit NSNumber: 0 = off, 1 = on, 2 = mixed.
    if (self.roleRaw == UI_A11Y_ROLE_SWITCH || self.roleRaw == UI_A11Y_ROLE_CHECK_BOX) {
        if ((self.flagsRaw & UI_A11Y_FLAG_CHECKED) != 0u) return @1;
        if ([self.valueText isEqualToString:@"mixed"]) return @2;
        return @0;
    }
    if (self.valueText.length > 0) {
        if (self.roleRaw == UI_A11Y_ROLE_BUTTON && [self.valueText isEqualToString:self.labelText]) {
            return (self.flagsRaw & UI_A11Y_FLAG_CHECKED) != 0u ? @1 : nil;
        }
        // A range is a number to VoiceOver, from 0 to 100. So is the place of a splitter, in points.
        if (self.isRange || self.roleRaw == UI_A11Y_ROLE_SPLITTER) {
            return @(self.valueText.doubleValue);
        }
        return self.valueText;
    }
    if (self.roleRaw == UI_A11Y_ROLE_RADIO || self.roleRaw == UI_A11Y_ROLE_DISCLOSURE) {
        return (self.flagsRaw & (UI_A11Y_FLAG_CHECKED | UI_A11Y_FLAG_SELECTED | UI_A11Y_FLAG_EXPANDED)) != 0u ? @1 : @0;
    }
    if (self.roleRaw == UI_A11Y_ROLE_LABEL) {
        return self.labelText.length > 0 ? self.labelText : nil;
    }
    if ((self.flagsRaw & UI_A11Y_FLAG_CHECKED) != 0u) return @1;
    return nil;
}

// The OS may retain a removed object across a later reuse of the same id.
- (void)invalidateElement {
    self.store = nil;
    self.flagsRaw = UI_A11Y_FLAG_DISABLED;
    [self.childList removeAllObjects];
}

- (BOOL)isAccessibilityEnabled {
    return (self.flagsRaw & UI_A11Y_FLAG_DISABLED) == 0u;
}

- (BOOL)isAccessibilitySelected {
    return (self.flagsRaw & UI_A11Y_FLAG_SELECTED) != 0u;
}

- (BOOL)opens {
    return (self.flagsRaw & (UI_A11Y_FLAG_EXPANDED | UI_A11Y_FLAG_COLLAPSED)) != 0u;
}

- (BOOL)isAccessibilityExpanded {
    return (self.flagsRaw & UI_A11Y_FLAG_EXPANDED) != 0u;
}

- (BOOL)isAccessibilityFocused {
    UiA11yStore *st = self.store;
    return st != nil && st.focusId == self.nodeId && self.nodeId != 0uLL;
}

- (NSInteger)accessibilityNumberOfCharacters {
    return (NSInteger)self.valueText.length;
}

- (NSString *)accessibilityPlaceholderValue {
    NSRange line = [self.labelText rangeOfString:@"\n"];
    if (!self.isText || line.location == NSNotFound) return nil;
    return [self.labelText substringFromIndex:NSMaxRange(line)];
}

// VoiceOver reads the letters and words that the caret passes through these. Its lines are the
// text's own, without the wrapping.
- (BOOL)isText { return self.roleRaw == UI_A11Y_ROLE_TEXT_AREA || is_line_field(self.roleRaw); }
- (NSString *)accessibilityStringForRange:(NSRange)range {
    if (![self isText] || range.location > self.valueText.length) return nil;
    return [self.valueText substringWithRange:NSMakeRange(range.location, MIN(range.length, self.valueText.length - range.location))];
}
- (NSAttributedString *)accessibilityAttributedStringForRange:(NSRange)range {
    NSString *text = [self accessibilityStringForRange:range];
    return text ? [[NSAttributedString alloc] initWithString:text] : nil;
}
- (NSRange)accessibilityVisibleCharacterRange {
    NSRange seen = self.editor ? [self.editor visibleText] : NSMakeRange(NSNotFound, 0);
    return seen.location == NSNotFound ? NSMakeRange(0, self.valueText.length) : NSIntersectionRange(seen, NSMakeRange(0, self.valueText.length));
}
// The view that edits this text while it has the keyboard.
- (NSView<UiTextGeometry> *)editor {
    NSView *view = self.store.hostView;
    if (self.roleRaw != UI_A11Y_ROLE_TEXT_AREA || !self.isAccessibilityEnabled || !self.isAccessibilityFocused) return nil;
    return [view conformsToProtocol:@protocol(UiTextGeometry)] ? (NSView<UiTextGeometry> *)view : nil;
}
- (NSRect)accessibilityFrameForRange:(NSRange)range {
    NSRect r;
    return [self.editor screenRect:&r ofText:range lines:UINT32_MAX] ? r : NSZeroRect;
}
- (NSRange)accessibilityRangeForPosition:(NSPoint)point {
    NSUInteger at = self.editor ? [(id<NSTextInputClient>)self.editor characterIndexForPoint:point] : NSNotFound;
    return at < self.valueText.length ? [self.valueText rangeOfComposedCharacterSequenceAtIndex:at] : NSMakeRange(NSNotFound, 0);
}
- (void)setAccessibilitySelectedTextRange:(NSRange)range {
    if (range.location <= self.valueText.length && range.length <= self.valueText.length - range.location) [self.editor selectText:range];
}
- (void)setAccessibilitySelectedText:(NSString *)text {
    NSRange r = [self accessibilitySelectedTextRange];
    if (r.location != NSNotFound) [self.editor replaceText:r with:text ?: @""];
}
- (void)setAccessibilityValue:(id)value {
    NSString *text = [value isKindOfClass:NSAttributedString.class] ? [value string] : value;
    if ([text isKindOfClass:NSString.class]) [self.editor replaceText:NSMakeRange(0, self.valueText.length) with:text];
}
- (NSInteger)accessibilityLineForIndex:(NSInteger)index {
    NSInteger line = 0;
    NSUInteger end = MIN((NSUInteger)MAX(index, 0), self.valueText.length);
    for (NSUInteger i = 0; i < end; i++) if ([self.valueText characterAtIndex:i] == '\n') line++;
    return line;
}
- (NSRange)accessibilityRangeForLine:(NSInteger)line {
    if (![self isText] || line < 0) return NSMakeRange(NSNotFound, 0);
    NSUInteger from = 0;
    for (; line > 0; line--) {
        NSRange hit = [self.valueText rangeOfString:@"\n" options:0 range:NSMakeRange(from, self.valueText.length - from)];
        if (hit.location == NSNotFound) return NSMakeRange(NSNotFound, 0);
        from = NSMaxRange(hit);
    }
    return [self.valueText lineRangeForRange:NSMakeRange(from, 0)];
}
- (NSInteger)accessibilityInsertionPointLineNumber {
    NSRange r = [self accessibilitySelectedTextRange];
    return r.location == NSNotFound ? 0 : [self accessibilityLineForIndex:(NSInteger)r.location];
}

- (NSRange)accessibilitySelectedTextRange {
    NSView *view = self.store.hostView;
    if (![self isText] || !self.isAccessibilityFocused ||
        ![view conformsToProtocol:@protocol(NSTextInputClient)]) return NSMakeRange(NSNotFound, 0);
    NSRange r = [(id<NSTextInputClient>)view selectedRange];
    // The host value excludes a marked, provisional replacement.
    if (r.location > self.valueText.length) return NSMakeRange(NSNotFound, 0);
    return NSMakeRange(r.location, MIN(r.length, self.valueText.length - r.location));
}

- (NSString *)accessibilitySelectedText {
    NSRange r = [self accessibilitySelectedTextRange];
    return r.location == NSNotFound ? nil : [self.valueText substringWithRange:r];
}

- (void)setAccessibilityFocused:(BOOL)focused {
    if (!focused) return;
    UiA11yStore *st = self.store;
    if (st) [st emitAction:UI_A11Y_ACT_FOCUS nodeId:self.nodeId];
}

- (NSInteger)accessibilityIndex {
    return self.posInSet > 0u ? (NSInteger)(self.posInSet - 1u) : 0;
}

- (NSInteger)accessibilityRowCount {
    if (self.roleRaw == UI_A11Y_ROLE_LIST && self.childList.count > 0) {
        for (UiA11yElement *child in self.childList) {
            if (child.setSize > 0u) return (NSInteger)child.setSize;
        }
        return (NSInteger)self.childList.count;
    }
    return 0;
}

- (NSArray *)accessibilitySelectedChildren {
    return [[self accessibilityChildren] filteredArrayUsingPredicate:
        [NSPredicate predicateWithBlock:^BOOL(id child, NSDictionary *bindings) {
            (void)bindings;
            return [child isAccessibilitySelected];
        }]];
}

- (id)accessibilityParent {
    if (self.isRow && self.roleRaw == UI_A11Y_ROLE_HEADING) return [self part:UI_A11Y_PART_CELL];
    UiA11yElement *parent = self.exposedParent;
    if (parent) return parent.isItemRow ? [parent part:UI_A11Y_PART_CELL] : parent;
    return self.store.hostView;
}

- (UiA11yElement *)exposedParent {
    UiA11yStore *st = self.store;
    if (!st) return nil;
    UiA11yElement *el = self;
    for (uint32_t depth = 0u; el.parentId != 0uLL && depth < A11Y_MAX_PARENT_DEPTH; depth++) {
        UiA11yElement *p = st.byId[@(el.parentId)];
        if (!p || p == el) break;
        if (!p.isPlainGroup) return p;
        el = p;
    }
    return nil;
}

- (NSArray *)accessibilityChildren {
    if (self.isItemRow) return @[[self part:UI_A11Y_PART_CELL]];
    if (!self.isTable) return self.exposedChildren;
    NSMutableArray *out = [NSMutableArray array];
    for (UiA11yElement *child in self.exposedChildren) [out addObject:child.isRow ? child.rowElement : child];
    [out addObject:[self part:UI_A11Y_PART_COLUMN]];
    return out;
}

- (NSArray *)accessibilityVisibleChildren { return self.isItemRow ? self.accessibilityChildren : nil; }

- (NSArray *)exposedChildren {
    NSMutableArray<UiA11yElement *> *out = [NSMutableArray arrayWithCapacity:self.childList.count];
    for (UiA11yElement *child in self.childList) [child addExposedTo:out];
    return out;
}

- (NSRect)accessibilityFrame {
    UiA11yStore *st = self.store;
    return st ? [st screenFrameForElement:self] : NSZeroRect;
}

- (BOOL)isRange { return self.roleRaw == UI_A11Y_ROLE_SLIDER || self.roleRaw == UI_A11Y_ROLE_PROGRESS; }
- (id)accessibilityMinValue { return [self isRange] ? @0 : nil; }
- (id)accessibilityMaxValue { return [self isRange] ? @100 : nil; }

// A slider's value, or a splitter to the right and to the left.
- (BOOL)steps { return self.roleRaw == UI_A11Y_ROLE_SLIDER || self.roleRaw == UI_A11Y_ROLE_SPLITTER; }
- (BOOL)step:(uint32_t)action {
    if (!self.steps || !self.isAccessibilityEnabled || !self.store) return NO;
    [self.store emitAction:action nodeId:self.nodeId];
    return YES;
}
- (BOOL)accessibilityPerformIncrement { return [self step:UI_A11Y_ACT_MORE]; }
- (BOOL)accessibilityPerformDecrement { return [self step:UI_A11Y_ACT_LESS]; }

- (BOOL)accessibilityPerformPress {
    if ((self.flagsRaw & UI_A11Y_FLAG_DISABLED) != 0u) return NO;
    UiA11yStore *st = self.store;
    if (!st) return NO;
    [st emitAction:UI_A11Y_ACT_PRESS nodeId:self.nodeId];
    return YES;
}

// The buttons that a row shows under the pointer, such as Pin and Archive, as actions of the row itself.
- (void)addActionsTo:(NSMutableArray<NSAccessibilityCustomAction *> *)out {
    for (UiA11yElement *child in self.childList) {
        if (child.roleRaw == UI_A11Y_ROLE_LIST_ITEM || child.roleRaw == UI_A11Y_ROLE_LIST) continue;
        if (child.roleRaw != UI_A11Y_ROLE_BUTTON || child.labelText.length == 0 || !child.isAccessibilityEnabled) {
            [child addActionsTo:out];
            continue;
        }
        __weak UiA11yElement *button = child;
        [out addObject:[[NSAccessibilityCustomAction alloc] initWithName:child.labelText handler:^BOOL {
            return [button accessibilityPerformPress];
        }]];
    }
}
- (NSArray<NSAccessibilityCustomAction *> *)accessibilityCustomActions {
    if (self.roleRaw != UI_A11Y_ROLE_LIST_ITEM) return nil;
    NSMutableArray<NSAccessibilityCustomAction *> *out = [NSMutableArray array];
    [self addActionsTo:out];
    return out.count > 0 ? out : nil;
}

// A list with stops has a rotor for them and one for the headings inside it. Rows out of sight are not in the
// tree, so both end at the rows that are drawn.
- (void)addStopsTo:(NSMutableArray<UiA11yElement *> *)out role:(uint8_t)role {
    for (UiA11yElement *child in self.childList) {
        if (child.roleRaw == role && child.headingLevel > 0u) [out addObject:child];
        [child addStopsTo:out role:role];
    }
}
- (NSArray<UiA11yElement *> *)stopsOfRole:(uint8_t)role {
    NSMutableArray<UiA11yElement *> *out = [NSMutableArray array];
    [self addStopsTo:out role:role];
    return out;
}
- (NSArray<NSAccessibilityCustomRotor *> *)accessibilityCustomRotors {
    if (self.roleRaw != UI_A11Y_ROLE_LIST || [self stopsOfRole:UI_A11Y_ROLE_LIST_ITEM].count == 0) return @[];
    return @[
        [[NSAccessibilityCustomRotor alloc] initWithLabel:self.labelText itemSearchDelegate:self],
        [[NSAccessibilityCustomRotor alloc] initWithRotorType:NSAccessibilityCustomRotorTypeHeading itemSearchDelegate:self],
    ];
}
- (NSAccessibilityCustomRotorItemResult *)rotor:(NSAccessibilityCustomRotor *)rotor
                      resultForSearchParameters:(NSAccessibilityCustomRotorSearchParameters *)search {
    bool headings = rotor.type == NSAccessibilityCustomRotorTypeHeading;
    NSArray<UiA11yElement *> *stops = [self stopsOfRole:headings ? UI_A11Y_ROLE_HEADING : UI_A11Y_ROLE_LIST_ITEM];
    bool down = search.searchDirection == NSAccessibilityCustomRotorSearchDirectionNext;
    id at = search.currentItem.targetElement;
    UiA11yElement *from = [at isKindOfClass:UiA11yPart.class] ? ((UiA11yPart *)at).owner : at;
    // From something between two stops the search goes by the order of the tree.
    bool known = [from isKindOfClass:UiA11yElement.class] && from.store == self.store;
    UiA11yElement *hit = nil;
    for (UiA11yElement *stop in down ? stops : stops.reverseObjectEnumerator.allObjects) {
        if (known && (down ? stop.orderIndex <= from.orderIndex : stop.orderIndex >= from.orderIndex)) continue;
        NSString *said = headings ? stop.labelText : stop.valueText;
        if (search.filterString.length > 0 && ![said localizedCaseInsensitiveContainsString:search.filterString]) continue;
        hit = stop;
        break;
    }
    if (!hit) return nil;
    id target = hit.isItemRow ? (id)[hit part:UI_A11Y_PART_CELL] : (id)hit;
    return [[NSAccessibilityCustomRotorItemResult alloc] initWithTargetElement:target];
}

// Whether a right click here opens a menu: this element's own, or that of one around it.
- (BOOL)hasMenu {
    UiA11yElement *el = self;
    for (uint32_t depth = 0u; el && depth < A11Y_MAX_PARENT_DEPTH; depth++) {
        if ((el.flagsRaw & UI_A11Y_FLAG_DISABLED) != 0u) return NO;
        if ((el.flagsRaw & (UI_A11Y_FLAG_HAS_MENU | UI_A11Y_FLAG_MENU_BUTTON)) != 0u) return YES;
        el = el.parentId != 0uLL ? el.store.byId[@(el.parentId)] : nil;
    }
    return NO;
}

// A slider and a group of radio buttons have a click, but a press of the whole says nothing. Text takes the
// keyboard.
- (BOOL)presses {
    if (self.isText) return YES;
    return self.canPress && self.roleRaw != UI_A11Y_ROLE_SLIDER && self.roleRaw != UI_A11Y_ROLE_RADIO_GROUP;
}

- (BOOL)isAccessibilityModal { return self.roleRaw == UI_A11Y_ROLE_DIALOG; }

// VoiceOver offers the actions and reads the states that are allowed here, so each kind has only its own.
- (BOOL)isAccessibilitySelectorAllowed:(SEL)selector {
    if (selector == @selector(accessibilityPerformPress)) return self.presses;
    if (selector == @selector(accessibilityPerformIncrement) || selector == @selector(accessibilityPerformDecrement)) return self.steps;
    if (selector == @selector(isAccessibilityModal)) return self.roleRaw == UI_A11Y_ROLE_DIALOG;
    if (selector == @selector(isAccessibilitySelected)) {
        return self.roleRaw == UI_A11Y_ROLE_LIST_ITEM || self.hasPlace || self.isAccessibilitySelected;
    }
    if (selector == @selector(accessibilitySelectedChildren)) return self.roleRaw == UI_A11Y_ROLE_LIST && !self.isTable;
    if (selector == @selector(accessibilityRows) || selector == @selector(accessibilityVisibleRows) ||
        selector == @selector(accessibilitySelectedRows) || selector == @selector(accessibilityColumns) ||
        selector == @selector(accessibilityVisibleColumns) || selector == @selector(accessibilitySelectedColumns) ||
        selector == @selector(accessibilitySelectedCells) ||
        selector == @selector(accessibilityCellForColumn:row:)) return self.isTable;
    if (selector == @selector(isAccessibilityEnabled)) return !self.isItemRow;
    if (selector == @selector(accessibilityVisibleChildren)) return self.isItemRow;
    // Of a cell.
    if (selector == @selector(accessibilityRowIndexRange) ||
        selector == @selector(accessibilityColumnIndexRange)) return NO;
    if (selector == @selector(accessibilityNumberOfCharacters) || selector == @selector(accessibilitySelectedText) ||
        selector == @selector(accessibilitySelectedTextRange) || selector == @selector(accessibilityVisibleCharacterRange) ||
        selector == @selector(accessibilityInsertionPointLineNumber)) return self.isText;
    if (selector == @selector(accessibilityPerformShowMenu)) return self.hasMenu;
    if (selector == @selector(isAccessibilityExpanded)) return self.opens;
    if (selector == @selector(accessibilityIndex)) {
        return self.hasPlace && self.roleRaw != UI_A11Y_ROLE_BUTTON && (!self.isRow || self.isItemRow);
    }
    if (selector == @selector(accessibilityRowCount)) return self.roleRaw == UI_A11Y_ROLE_LIST;
    if (selector == @selector(setAccessibilityValue:) || selector == @selector(setAccessibilitySelectedText:) ||
        selector == @selector(setAccessibilitySelectedTextRange:)) return self.editor != nil;
    return [super isAccessibilitySelectorAllowed:selector];
}

// VoiceOver's "open the shortcut menu".
- (BOOL)accessibilityPerformShowMenu {
    UiA11yStore *st = self.store;
    if (!st || !self.hasMenu) return NO;
    [st emitAction:UI_A11Y_ACT_MENU nodeId:self.nodeId];
    return YES;
}

- (id)accessibilityHitTest:(NSPoint)point {
    NSArray<UiA11yElement *> *kids = self.childList;
    for (NSInteger i = (NSInteger)kids.count - 1; i >= 0; i--) {
        UiA11yElement *child = kids[(NSUInteger)i];
        id hit = [child accessibilityHitTest:point];
        if (hit) return hit;
    }
    if (self.isPlainGroup || !NSPointInRect(point, [self accessibilityFrame])) return nil;
    return self.isItemRow ? [self part:UI_A11Y_PART_CELL] : self;
}

@end

static uint64_t next_update_seq(UiA11yStore *st) {
    st.updateSeq += 1uLL;
    if (st.updateSeq == 0uLL) {
        for (UiA11yElement *el in st.byId.allValues) {
            el.seenSeq = 0uLL;
            el.addedSeq = 0uLL;
        }
        st.updateSeq = 1uLL;
    }
    return st.updateSeq;
}

// AppKit names one for rows, and a disclosure triangle has its state as its value. WebKit sends the last to
// VoiceOver for any other element.
static NSAccessibilityNotificationName opened_notification(UiA11yElement *el) {
    if (el.roleRaw == UI_A11Y_ROLE_DISCLOSURE) return NSAccessibilityValueChangedNotification;
    if (el.roleRaw != UI_A11Y_ROLE_LIST_ITEM) return @"AXExpandedChanged";
    return el.isAccessibilityExpanded ? NSAccessibilityRowExpandedNotification : NSAccessibilityRowCollapsedNotification;
}

@implementation UiA11yStore

- (instancetype)initWithView:(NSView *)view cb:(UiA11yActionCb)cb ctx:(void *)ctx {
    self = [super init];
    if (self) {
        _hostView = view;
        _actionCb = cb;
        _actionCtx = ctx;
        _uiScale = 1.0f;
        _focusId = 0uLL;
        _updateSeq = 0uLL;
        _byId = [NSMutableDictionary dictionary];
        _order = [NSMutableArray array];
        _roots = [NSMutableArray array];
        _textFields = [NSMutableSet set];
    }
    return self;
}

- (NSRect)viewFrameForElement:(UiA11yElement *)el {
    double ax = isfinite(el.relX) ? (double)el.relX : 0.0;
    double ay = isfinite(el.relY) ? (double)el.relY : 0.0;
    uint64_t pid = el.parentId;
    uint32_t depth = 0u;
    while (pid != 0uLL && depth < A11Y_MAX_PARENT_DEPTH) {
        UiA11yElement *p = self.byId[@(pid)];
        if (!p || p == el) break;
        if (isfinite(p.relX)) ax += (double)p.relX;
        if (isfinite(p.relY)) ay += (double)p.relY;
        pid = p.parentId;
        depth++;
    }
    double rw = (isfinite(el.relW) && el.relW > 0.0f) ? (double)el.relW : 0.0;
    double rh = (isfinite(el.relH) && el.relH > 0.0f) ? (double)el.relH : 0.0;
    double sc = (isfinite(self.uiScale) && self.uiScale > 0.0f) ? (double)self.uiScale : 1.0;
    return NSMakeRect(ax * sc, ay * sc, rw * sc, rh * sc);
}

- (NSRect)screenFrameForElement:(UiA11yElement *)el {
    NSRect vr = [self viewFrameForElement:el];
    NSView *view = self.hostView;
    if (!view || !view.window) return vr;
    NSRect wr = [view convertRect:vr toView:nil];
    return [view.window convertRectToScreen:wr];
}

- (void)emitAction:(uint32_t)action nodeId:(uint64_t)nodeId {
    if (self.actionCb && nodeId != 0uLL) {
        self.actionCb(self.actionCtx, action, nodeId);
    }
}

// Blood normally sends a forest in declaration order. A parent on the active path
// must precede its child, which proves acyclicity without a second walk. The order
// array retains every element while we replace child lists. A partial update may
// legitimately put a parent later (or omit it); rebuild from scratch in that case.
- (BOOL)linkPreorder {
    UiA11yElement *path[A11Y_MAX_PARENT_DEPTH];
    NSUInteger depth = 0;
    [self.roots removeAllObjects];
    for (UiA11yElement *el in self.order) {
        uint64_t parent = el.parentId;
        if (!parent) {
            depth = 0;
        } else {
            while (depth && path[depth - 1].nodeId != parent) depth--;
            if (!depth) return NO;
        }
        if (depth == A11Y_MAX_PARENT_DEPTH) return NO;
        [el.childList removeAllObjects];
        if (depth) [path[depth - 1].childList addObject:el];
        else [self.roots addObject:el];
        path[depth++] = el;
    }
    return YES;
}

- (void)rebuildLinks {
    if ([self linkPreorder]) return;
    [self.roots removeAllObjects];
    for (UiA11yElement *el in self.order) {
        [el.childList removeAllObjects];
        el.visitState = 0u;
    }
    // O(N) 3-color parent-chain cycle detection (0 = unvisited, 1 = active path, 2 = acyclic).
    // Clears parentId on the broken edge so accessibilityParent and screenFrameForElement: never loop,
    // while leaving unresolved (not-yet-inserted) parentIds intact for future incremental updates.
    NSMutableArray<UiA11yElement *> *path = [NSMutableArray array];
    for (UiA11yElement *start in self.order) {
        UiA11yElement *cur = start;
        if (cur.visitState == 2u) continue;
        [path removeAllObjects];
        while (cur && cur.visitState == 0u) {
            cur.visitState = 1u;
            [path addObject:cur];
            cur = (cur.parentId != 0uLL) ? self.byId[@(cur.parentId)] : nil;
        }
        if (cur && cur.visitState == 1u) {
            cur.parentId = 0uLL;
        }
        for (UiA11yElement *visited in path) {
            visited.visitState = 2u;
        }
    }
    // Link children in strict declaration order (never hash-sorted by nodeId).
    for (UiA11yElement *el in self.order) {
        UiA11yElement *p = (el.parentId != 0uLL) ? self.byId[@(el.parentId)] : nil;
        if (p && p != el) {
            [p.childList addObject:el];
        } else {
            [self.roots addObject:el];
        }
    }
}

@end

struct UiMacA11y {
    // Retained UiA11yStore via CFBridgingRetain so no ARC strong pointers sit inside calloc memory.
    void         *store_ref;
    atomic_bool   cursor_override;
    bool          cursor_scale_dirty;
    UiCursorRect *cursor_rects;
    size_t        cursor_rect_count;
    size_t        cursor_rect_cap;
};

static inline UiA11yStore *store_of(UiMacA11y *a) {
    return (a && a->store_ref) ? (__bridge UiA11yStore *)a->store_ref : nil;
}

static inline int32_t clamp_round_pt(double v) {
    if (!isfinite(v)) return 0;
    if (v <= -1.0e9) return -1000000000;
    if (v >= 1.0e9) return 1000000000;
    return (int32_t)llround(v);
}

static bool quantize_cursor_rect(NSRect rect, NSRect visible, UiCursorRect *out) {
    NSRect inter = NSIntersectionRect(rect, visible);
    if (NSIsEmptyRect(inter)) return false;
    double r_left = (double)inter.origin.x;
    double r_top = (double)inter.origin.y;
    double r_right = r_left + (double)inter.size.width;
    double r_bottom = r_top + (double)inter.size.height;
    if (!isfinite(r_left) || !isfinite(r_top) || !isfinite(r_right) || !isfinite(r_bottom)) return false;
    int32_t q_left = clamp_round_pt(r_left);
    int32_t q_top = clamp_round_pt(r_top);
    int32_t q_right = clamp_round_pt(r_right);
    int32_t q_bottom = clamp_round_pt(r_bottom);
    if (q_right <= q_left || q_bottom <= q_top) return false;
    out->x = q_left;
    out->y = q_top;
    out->w = q_right - q_left;
    out->h = q_bottom - q_top;
    return true;
}

static int cmp_cursor_rect(const void *pa, const void *pb) {
    const UiCursorRect *ra = (const UiCursorRect *)pa;
    const UiCursorRect *rb = (const UiCursorRect *)pb;
    if (ra->y != rb->y) return ra->y < rb->y ? -1 : 1;
    if (ra->x != rb->x) return ra->x < rb->x ? -1 : 1;
    if (ra->h != rb->h) return ra->h < rb->h ? -1 : 1;
    if (ra->w != rb->w) return ra->w < rb->w ? -1 : 1;
    return 0;
}

// Recomputes the canonical quantized set of visible enabled text-field cursor rects in view
// coordinates. Returns true when the set changed relative to the last stored snapshot.
static bool store_cursor_rects(UiMacA11y *a, UiA11yStore *st, NSView *view, bool apply_to_view) {
    NSUInteger max_n = st.textFields.count;
    UiCursorRect stack_buf[16];
    UiCursorRect *heap_buf = NULL;
    UiCursorRect *buf = stack_buf;
    if (max_n > 16u) {
        if ((size_t)max_n > SIZE_MAX / sizeof(UiCursorRect)) return false;
        heap_buf = malloc((size_t)max_n * sizeof(UiCursorRect));
        if (!heap_buf) return false;
        buf = heap_buf;
    }
    size_t count = 0u;
    NSRect visible = view.visibleRect;
    if (max_n > 0u && !NSIsEmptyRect(visible)) {
        for (UiA11yElement *el in st.textFields) {
            if (!is_line_field(el.roleRaw) || !el.isAccessibilityEnabled) continue;
            UiCursorRect q;
            if (quantize_cursor_rect([st viewFrameForElement:el], visible, &q)) {
                buf[count++] = q;
            }
        }
    }
    if (count > 1u) {
        qsort(buf, count, sizeof(UiCursorRect), cmp_cursor_rect);
        size_t uniq = 1u;
        for (size_t i = 1u; i < count; i++) {
            if (memcmp(&buf[uniq - 1u], &buf[i], sizeof(UiCursorRect)) != 0) {
                buf[uniq++] = buf[i];
            }
        }
        count = uniq;
    }
    bool changed = (count != a->cursor_rect_count) ||
        (count > 0u && memcmp(buf, a->cursor_rects, count * sizeof(UiCursorRect)) != 0);
    if (changed) {
        if (count > a->cursor_rect_cap) {
            UiCursorRect *grown = realloc(a->cursor_rects, count * sizeof(UiCursorRect));
            if (grown) {
                a->cursor_rects = grown;
                a->cursor_rect_cap = count;
            } else {
                a->cursor_rect_count = 0u;
            }
        }
        if (count <= a->cursor_rect_cap) {
            if (count > 0u) memcpy(a->cursor_rects, buf, count * sizeof(UiCursorRect));
            a->cursor_rect_count = count;
        }
    }
    a->cursor_scale_dirty = false;
    if (apply_to_view) {
        for (size_t i = 0u; i < count; i++) {
            NSRect r = NSMakeRect((CGFloat)buf[i].x, (CGFloat)buf[i].y, (CGFloat)buf[i].w, (CGFloat)buf[i].h);
            [view addCursorRect:r cursor:NSCursor.IBeamCursor];
        }
    }
    free(heap_buf);
    return changed;
}

UiMacA11y *ui_mac_a11y_create(void *ns_view_or_null, UiA11yActionCb cb, void *ctx) {
    UiMacA11y *a = calloc(1, sizeof(UiMacA11y));
    if (!a) return NULL;
    @autoreleasepool {
        NSView *view = ns_view_or_null ? (__bridge NSView *)ns_view_or_null : nil;
        UiA11yStore *st = [[UiA11yStore alloc] initWithView:view cb:cb ctx:ctx];
        a->store_ref = (void *)CFBridgingRetain(st);
    }
    return a;
}

void ui_mac_a11y_set_ui_scale(UiMacA11y *a, float ui_scale) {
    UiA11yStore *st = store_of(a);
    if (!st || !isfinite(ui_scale) || !(ui_scale > 0.0f)) return;
    if (st.uiScale != ui_scale) {
        st.uiScale = ui_scale;
        a->cursor_scale_dirty = true;
    }
}

bool ui_mac_a11y_update(
    UiMacA11y *a,
    const UiA11yNode *nodes, uint64_t node_count,
    const uint64_t *removed, uint64_t removed_count,
    const uint8_t *text_bytes, uint64_t text_len,
    uint64_t focus_id, bool focus_changed
) {
    UiA11yStore *st = store_of(a);
    if (!st) return false;
    if (node_count > 0 && !nodes) return false;
    if (removed_count > 0 && !removed) return false;
    @autoreleasepool {
        uint64_t prev_focus = st.focusId;
        UiA11yElement *prev_focus_el = (prev_focus != 0uLL) ? st.byId[@(prev_focus)] : nil;
        bool structure_changed = false;
        bool bounds_changed = false;
        bool field_bounds_changed = false;
        bool ancestor_geometry_changed = false;
        NSMutableIndexSet *deleted = nil;
        for (uint64_t i = 0; i < removed_count; i++) {
            NSNumber *key = @(removed[i]);
            UiA11yElement *el = st.byId[key];
            if (el) {
                if (is_line_field(el.roleRaw)) {
                    field_bounds_changed = true;
                    [st.textFields removeObject:el];
                } else {
                    ancestor_geometry_changed = true;
                }
                if (!deleted) deleted = [NSMutableIndexSet indexSet];
                [deleted addIndex:el.orderIndex];
                [el invalidateElement];
                [st.byId removeObjectForKey:key];
                structure_changed = true;
            }
            if (st.focusId == removed[i]) st.focusId = 0uLL;
        }
        if (deleted) {
            NSMutableArray<UiA11yElement *> *order = st.order;
            [order removeObjectsAtIndexes:deleted];
            for (NSUInteger i = deleted.firstIndex; i < order.count; i++) order[i].orderIndex = i;
        }

        NSView *view = st.hostView;
        NSMutableArray<UiA11yElement *> *title_changed_els = nil;
        NSMutableArray<UiA11yElement *> *value_changed_els = nil;
        NSMutableArray<UiA11yElement *> *selected_els = nil;
        NSMutableArray<UiA11yElement *> *opened_els = nil;
        uint64_t seq = next_update_seq(st);
        NSUInteger distinct_count = 0;
        bool has_new = false;
        bool existing_reordered = false;
        bool full_reordered = false;
        NSUInteger prev_existing_idx = 0;
        bool have_prev_existing = false;
        NSUInteger prev_any_idx = 0;
        bool have_prev_any = false;

        for (uint64_t i = 0; i < node_count; i++) {
            const UiA11yNode *n = &nodes[i];
            if (n->id == 0uLL) continue;
            NSNumber *key = @(n->id);
            UiA11yElement *el = st.byId[key];
            bool is_new = (el == nil);
            if (is_new) {
                has_new = true;
                el = [[UiA11yElement alloc] initWithNodeId:n->id store:st];
                el.orderIndex = st.order.count;
                el.addedSeq = seq;
                st.byId[key] = el;
                [st.order addObject:el];
                structure_changed = true;
            } else if (el.parentId != n->parent) {
                structure_changed = true;
            }
            if (el.seenSeq != seq) {
                el.seenSeq = seq;
                distinct_count++;
                NSUInteger idx = el.orderIndex;
                if (!is_new) {
                    if (have_prev_existing && idx < prev_existing_idx) existing_reordered = true;
                    prev_existing_idx = idx;
                    have_prev_existing = true;
                }
                if (have_prev_any && idx < prev_any_idx) full_reordered = true;
                prev_any_idx = idx;
                have_prev_any = true;
            }
            NSString *next_label = utf8_slice(text_bytes, text_len, n->label_at, n->label_len);
            // `View.describe_help` puts the help after the name.
            NSRange help = [next_label rangeOfString:@"\x1f"];
            NSString *next_help = help.location == NSNotFound ? nil : [next_label substringFromIndex:NSMaxRange(help)];
            if (next_help) next_label = [next_label substringToIndex:help.location];
            NSString *next_value = utf8_slice(text_bytes, text_len, n->value_at, n->value_len);
            if (view && (n->flags & UI_A11Y_FLAG_SELECTED) && (is_new || !(el.flagsRaw & UI_A11Y_FLAG_SELECTED))) {
                if (!selected_els) selected_els = [NSMutableArray array];
                [selected_els addObject:el];
            }
            if (!is_new) {
                if (el.relX != n->x || el.relY != n->y || el.relW != n->w || el.relH != n->h ||
                    el.roleRaw != n->role) {
                    bounds_changed = true;
                }
                if (view) {
                    bool label_diff = ![el.labelText isEqualToString:next_label];
                    bool value_diff = ![el.valueText isEqualToString:next_value];
                    bool checked_diff = ((el.flagsRaw ^ n->flags) & UI_A11Y_FLAG_CHECKED) != 0u;
                    if ((n->role == UI_A11Y_ROLE_BUTTON || n->role == UI_A11Y_ROLE_SWITCH ||
                         n->role == UI_A11Y_ROLE_HEADING) && label_diff) {
                        if (!title_changed_els) title_changed_els = [NSMutableArray array];
                        [title_changed_els addObject:el];
                    }
                    if (((el.flagsRaw ^ n->flags) & UI_A11Y_FLAG_EXPANDED) != 0u) {
                        if (!opened_els) opened_els = [NSMutableArray array];
                        [opened_els addObject:el];
                    }
                    bool static_text_diff = n->role == UI_A11Y_ROLE_LABEL && label_diff && next_value.length == 0;
                    if (value_diff || checked_diff || static_text_diff) {
                        if (!value_changed_els) value_changed_els = [NSMutableArray array];
                        [value_changed_els addObject:el];
                    }
                }
            }
            bool was_field = !is_new && is_line_field(el.roleRaw);
            bool is_field = is_line_field(n->role);
            if (was_field || is_field) {
                bool disabled_diff = !is_new && (((el.flagsRaw ^ n->flags) & UI_A11Y_FLAG_DISABLED) != 0u);
                bool geom_diff = is_new || el.parentId != n->parent ||
                    el.relX != n->x || el.relY != n->y || el.relW != n->w || el.relH != n->h;
                if (was_field != is_field || disabled_diff || geom_diff) {
                    field_bounds_changed = true;
                }
                if (is_field && !was_field) [st.textFields addObject:el];
                else if (!is_field && was_field) [st.textFields removeObject:el];
            } else if (is_new || el.parentId != n->parent || el.relX != n->x || el.relY != n->y) {
                ancestor_geometry_changed = true;
            }
            el.parentId = n->parent;
            el.roleRaw = n->role;
            el.flagsRaw = n->flags;
            el.canPress = (n->acts & UI_A11Y_CAN_PRESS) != 0u;
            el.headingLevel = n->level;
            el.relX = n->x;
            el.relY = n->y;
            el.relW = n->w;
            el.relH = n->h;
            el.posInSet = n->pos_in_set;
            el.setSize = n->set_size;
            el.labelText = next_label;
            el.valueText = next_value;
            el.helpText = next_help;
        }

        if (distinct_count == st.order.count && full_reordered) {
            uint64_t rseq = next_update_seq(st);
            NSMutableArray<UiA11yElement *> *rebuilt = [NSMutableArray arrayWithCapacity:st.order.count];
            for (uint64_t i = 0; i < node_count; i++) {
                if (nodes[i].id == 0uLL) continue;
                NSNumber *k = @(nodes[i].id);
                UiA11yElement *el = st.byId[k];
                if (!el || el.seenSeq == rseq) continue;
                el.seenSeq = rseq;
                el.orderIndex = rebuilt.count;
                [rebuilt addObject:el];
            }
            st.order = rebuilt;
            structure_changed = true;
        } else if (existing_reordered || full_reordered) {
            if (existing_reordered) {
                NSMutableArray<NSNumber *> *slots = [NSMutableArray array];
                for (NSUInteger idx = 0; idx < st.order.count; idx++) {
                    UiA11yElement *el = st.order[idx];
                    if (el && el.seenSeq == seq && el.addedSeq != seq) {
                        [slots addObject:@(idx)];
                    }
                }
                uint64_t eseq = next_update_seq(st);
                NSUInteger out_pos = 0;
                for (uint64_t i = 0; i < node_count && out_pos < slots.count; i++) {
                    if (nodes[i].id == 0uLL) continue;
                    NSNumber *k = @(nodes[i].id);
                    UiA11yElement *el = st.byId[k];
                    if (!el || el.addedSeq == seq || el.seenSeq == eseq) continue;
                    el.seenSeq = eseq;
                    NSUInteger slot = slots[out_pos++].unsignedIntegerValue;
                    st.order[slot] = el;
                    el.orderIndex = slot;
                }
            }
            if (has_new && full_reordered) {
                uint64_t nseq = next_update_seq(st);
                NSMutableDictionary<NSNumber *, NSMutableArray<UiA11yElement *> *> *before = [NSMutableDictionary dictionary];
                NSMutableArray<UiA11yElement *> *pending_new = [NSMutableArray array];
                for (uint64_t i = 0; i < node_count; i++) {
                    if (nodes[i].id == 0uLL) continue;
                    NSNumber *k = @(nodes[i].id);
                    UiA11yElement *el = st.byId[k];
                    if (!el || el.seenSeq == nseq) continue;
                    el.seenSeq = nseq;
                    if (el.addedSeq == seq) {
                        [pending_new addObject:el];
                    } else if (pending_new.count > 0) {
                        before[k] = pending_new;
                        pending_new = [NSMutableArray array];
                    }
                }
                NSMutableArray<UiA11yElement *> *rebuilt = [NSMutableArray arrayWithCapacity:st.order.count];
                for (UiA11yElement *el in st.order) {
                    if (el.addedSeq == seq) continue;
                    for (UiA11yElement *added in before[@(el.nodeId)]) {
                        added.orderIndex = rebuilt.count;
                        [rebuilt addObject:added];
                    }
                    el.orderIndex = rebuilt.count;
                    [rebuilt addObject:el];
                }
                for (UiA11yElement *added in pending_new) {
                    added.orderIndex = rebuilt.count;
                    [rebuilt addObject:added];
                }
                st.order = rebuilt;
            }
            structure_changed = true;
        }

        if (structure_changed) [st rebuildLinks];
        if (!view || !view.window) {
            a->cursor_rect_count = 0u;
        } else if (!atomic_load_explicit(&a->cursor_override, memory_order_acquire) &&
                   (field_bounds_changed || a->cursor_scale_dirty ||
                    (ancestor_geometry_changed && st.textFields.count > 0u))) {
            if (store_cursor_rects(a, st, view, false)) {
                [view.window invalidateCursorRectsForView:view];
            }
        }

        uint64_t next_focus = st.focusId;
        if (focus_changed) {
            next_focus = (focus_id != 0uLL && st.byId[@(focus_id)] != nil) ? focus_id : 0uLL;
        }
        st.focusId = next_focus;
        UiA11yElement *next_focus_el = (next_focus != 0uLL) ? st.byId[@(next_focus)] : nil;
        bool did_focus_change = (next_focus != prev_focus) || (next_focus_el != prev_focus_el);

        if (view) {
            if (structure_changed || bounds_changed) {
                NSAccessibilityPostNotification(view, NSAccessibilityLayoutChangedNotification);
            }
            for (UiA11yElement *tel in title_changed_els) {
                NSAccessibilityPostNotification(tel, NSAccessibilityTitleChangedNotification);
            }
            for (UiA11yElement *vel in value_changed_els) {
                id teller = vel.isItemRow ? (id)[vel part:UI_A11Y_PART_CELL] : (id)vel;
                NSAccessibilityPostNotification(teller, NSAccessibilityValueChangedNotification);
            }
            for (UiA11yElement *oel in opened_els) {
                NSAccessibilityPostNotification(oel, opened_notification(oel));
            }
            // The arrow keys of a search move the selection of a list that doesn't have the focus.
            for (UiA11yElement *sel in selected_els) {
                NSAccessibilityNotificationName changed = NSAccessibilitySelectedChildrenChangedNotification;
                if (sel.isRow) changed = NSAccessibilitySelectedRowsChangedNotification;
                NSAccessibilityPostNotification(sel.accessibilityParent, changed);
            }
            if (did_focus_change) {
                id target = next_focus_el ? (id)next_focus_el : (id)view;
                NSAccessibilityPostNotification(target, NSAccessibilityFocusedUIElementChangedNotification);
            }
        }
    }
    return true;
}

bool ui_mac_a11y_announce(UiMacA11y *a, const uint8_t *text, uint64_t text_len, bool polite) {
    UiA11yStore *st = store_of(a);
    if (!st || !text || text_len == 0u) return false;
    bool posted = false;
    @autoreleasepool {
        uint32_t clamped = text_len > UINT32_MAX ? UINT32_MAX : (uint32_t)text_len;
        NSString *msg = utf8_slice(text, text_len, 0u, clamped);
        if (msg.length == 0) return false;
        NSView *view = st.hostView;
        if (view && view.window) {
            NSAccessibilityPriorityLevel prio = polite
                ? NSAccessibilityPriorityMedium
                : NSAccessibilityPriorityHigh;
            NSDictionary *info = @{
                NSAccessibilityAnnouncementKey: msg,
                NSAccessibilityPriorityKey: @(prio),
            };
            NSAccessibilityPostNotificationWithUserInfo(
                view.window,
                NSAccessibilityAnnouncementRequestedNotification,
                info
            );
            posted = true;
        }
    }
    return posted;
}

// Cursor rects follow the same committed bounds as accessibility hit testing.
// No global NSCursor changes, even during a modal tracking loop.
void ui_mac_a11y_reset_cursor_rects(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    NSView *view = st.hostView;
    if (!view || !view.window) return;
    (void)store_cursor_rects(a, st, view, true);
}

void ui_mac_a11y_set_cursor_override(UiMacA11y *a, bool active) {
    if (!a) return;
    atomic_store_explicit(&a->cursor_override, active, memory_order_release);
}

void ui_mac_a11y_sync_cursor_rects(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    if (!st) return;
    NSView *view = st.hostView;
    if (!view || !view.window) {
        a->cursor_rect_count = 0u;
        return;
    }
    (void)store_cursor_rects(a, st, view, false);
}

void *ui_mac_a11y_root_children(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    if (!st) return NULL;
    // The tree is built once per question, and lives as long as the answer to it.
    NSMutableArray<UiA11yElement *> *out = [NSMutableArray arrayWithCapacity:st.roots.count];
    for (UiA11yElement *el in st.roots) [el addExposedTo:out];
    return (__bridge void *)CFBridgingRelease(CFBridgingRetain(out));
}

void *ui_mac_a11y_focused_element(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    if (!st || st.focusId == 0uLL) return NULL;
    UiA11yElement *el = st.byId[@(st.focusId)];
    return el ? (__bridge void *)el : NULL;
}

void *ui_mac_a11y_focused_text(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    UiA11yElement *el = st.focusId != 0uLL ? st.byId[@(st.focusId)] : nil;
    return el.roleRaw == UI_A11Y_ROLE_TEXT_AREA ? (__bridge void *)el.valueText : NULL;
}

void *ui_mac_a11y_hit_test(UiMacA11y *a, float screen_x, float screen_y) {
    UiA11yStore *st = store_of(a);
    if (!st) return NULL;
    NSPoint pt = NSMakePoint((CGFloat)screen_x, (CGFloat)screen_y);
    NSArray<UiA11yElement *> *roots = st.roots;
    for (NSInteger i = (NSInteger)roots.count - 1; i >= 0; i--) {
        UiA11yElement *r = roots[(NSUInteger)i];
        id hit = [r accessibilityHitTest:pt];
        if (hit) return (__bridge void *)hit;
    }
    return NULL;
}

uint64_t ui_mac_a11y_node_count(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    return st ? (uint64_t)st.byId.count : 0uLL;
}

void ui_mac_a11y_detach(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    if (!st) return;
    st.hostView = nil;
    st.actionCb = NULL;
    st.actionCtx = NULL;
    a->cursor_rect_count = 0u;
}

void ui_mac_a11y_destroy(UiMacA11y *a) {
    if (!a) return;
    @autoreleasepool {
        if (a->store_ref) {
            UiA11yStore *st = (UiA11yStore *)CFBridgingRelease(a->store_ref);
            a->store_ref = NULL;
            st.hostView = nil;
            st.actionCb = NULL;
            st.actionCtx = NULL;
            for (UiA11yElement *el in st.order) {
                [el invalidateElement];
            }
            [st.textFields removeAllObjects];
            [st.roots removeAllObjects];
            [st.order removeAllObjects];
            [st.byId removeAllObjects];
        }
    }
    free(a->cursor_rects);
    free(a);
}
