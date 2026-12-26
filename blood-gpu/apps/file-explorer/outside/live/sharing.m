// The share sheet, for `sharing.blood`. All of it runs on the main thread.
#import <AppKit/AppKit.h>
#include <stdint.h>
#include "wake.h"

static NSMutableArray<NSNumber *> *ends;
static NSMutableArray<NSURL *> *noted;

/// One offer. It ends once, whatever macOS says afterwards.
@interface OutsideOffer : NSObject <NSSharingServicePickerDelegate>
@property NSSharingServicePicker *picker;
@property uint64_t ticket;
@property bool over;
@end
@implementation OutsideOffer
- (void)endChosen:(bool)chosen {
    if (self.over) return;
    self.over = true;
    if (!ends) ends = [NSMutableArray array];
    [ends addObject:@(self.ticket << 1 | (chosen ? 1u : 0u))];
    outside_wake();
}
- (void)sharingServicePicker:(NSSharingServicePicker *)picker didChooseSharingService:(NSSharingService *)service {
    (void)picker;
    [self endChosen:service != nil];
}
@end

// The last one. The picker holds its delegate weakly.
static OutsideOffer *offer;

void outside_share_add(const uint8_t *path, uint64_t len) {
    NSString *text = [[NSString alloc] initWithBytes:path length:len encoding:NSUTF8StringEncoding];
    if (!text.length) return;
    if (!noted) noted = [NSMutableArray array];
    [noted addObject:[NSURL fileURLWithPath:text]];
}

uint64_t outside_share_offer(float x, float y, float w, float h) {
    static uint64_t last;
    NSArray<NSURL *> *files = noted ?: @[];
    noted = nil;
    OutsideOffer *before = offer;
    // It ends first, so that the answers come in order.
    [before endChosen:false];
    [before.picker close];
    offer = [OutsideOffer new];
    offer.ticket = ++last;
    NSView *view = NSApp.keyWindow.contentView;
    if (files.count == 0 || !view) {
        [offer endChosen:false];
        return offer.ticket;
    }
    offer.picker = [[NSSharingServicePicker alloc] initWithItems:files];
    offer.picker.delegate = offer;
    // The place comes from the top left of the window.
    NSRect at = NSMakeRect(x, view.flipped ? y : NSHeight(view.bounds) - y - h, MAX(w, 1), MAX(h, 1));
    [offer.picker showRelativeToRect:at ofView:view preferredEdge:view.flipped ? NSRectEdgeMaxY : NSRectEdgeMinY];
    return offer.ticket;
}

uint64_t outside_share_next(void) {
    uint64_t first = ends.firstObject.unsignedLongLongValue;
    if (ends.count) [ends removeObjectAtIndex:0];
    return first;
}
