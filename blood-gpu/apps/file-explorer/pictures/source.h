// What both makers of pictures get. A name is "file-MAKER:one:LOOK:KIND:STAMP:PATH". With "any" instead of "one" only the
// ending of the path counts.
#pragma once
#import <AppKit/AppKit.h>
#include "../../../pkg/ui/mac/ui_pictures.h"

typedef enum { LOOK_ICON, LOOK_THUMBNAIL, LOOK_PREVIEW } Look;
typedef enum { KIND_FILE, KIND_FOLDER, KIND_PACKAGE } Kind;

@interface FileJob : NSObject {
@public
    UiPictureJob job;
    Look look;
    Kind kind;
    bool any;  // of the kind, not of one file
    bool has_icon;
    bool styled;  // a folder with a color or a symbol
    NSString *path;
    uint32_t width, height;
    float scale;
    id thumbnail;  // the request that runs
    bool cancelled;
}
@end

/// Paints something that depends on nothing but the name.
void file_sample_paint(CGContextRef c, FileJob *j);
