// The harness marks of the Mac app, for symbol names macOS does not know. Drawn like an SF Symbol: 100 units
// are one point size at the small scale, and y 0 is the baseline. Symbols come at the medium one, which is larger.
//
// The outlines adapt the Codex and Claude Code vectors of Lobe Icons, MIT License, Copyright (c) 2023 LobeHub.
// Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
// documentation files (the "Software"), to deal in the Software without restriction, including without limitation
// the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and
// to permit persons to whom the Software is furnished to do so, subject to the following conditions: The above
// copyright notice and this permission notice shall be included in all copies or substantial portions of the
// Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT
// LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
// SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
// OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
// DEALINGS IN THE SOFTWARE.
typedef struct { const char *name; double width; const char *path; } HarnessMark;
static const HarnessMark harness_marks[] = {
    { "HarnessCodex", 92, "M32.627 -74.668C35.918 -76.021 39.501 -76.509 43.034 -76.086C47.589 -75.563 51.648 -73.626 55.211 -70.278C55.309 -70.185 55.446 -70.148 55.577 -70.179C60.388 -71.361 65.014 -70.944 69.452 -68.928L69.667 -68.826L70.193 -68.566C74.83 -66.164 78.154 -62.518 80.163 -57.639C81.113 -55.32 81.591 -52.897 81.602 -50.376C81.669 -48.498 81.462 -46.621 80.987 -44.803C80.939 -44.615 80.991 -44.415 81.123 -44.273C83.809 -41.55 85.677 -38.128 86.515 -34.396C87.83 -27.901 86.481 -22.045 82.473 -16.834L81.851 -16.083C79.197 -13.043 75.713 -10.845 71.827 -9.758C71.654 -9.709 71.517 -9.579 71.458 -9.41C70.586 -6.895 69.712 -4.749 68.085 -2.604C63.989 2.801 57.965 5.808 51.18 5.77C45.771 5.743 40.977 3.765 36.795 -0.161C36.667 -0.279 36.485 -0.321 36.317 -0.27C34.547 0.3 32.764 0.382 30.837 0.362C27.758 0.337 24.726 -0.39 21.971 -1.763C19.087 -3.194 16.576 -5.277 14.638 -7.848C13.945 -8.767 13.258 -9.632 12.756 -10.653C12.063 -12.062 11.497 -13.529 11.065 -15.037C10.156 -18.465 10.136 -22.068 11.006 -25.506C11.035 -25.587 11.044 -25.673 11.034 -25.759C11.017 -25.843 10.972 -25.92 10.907 -25.977C8.801 -28.108 7.191 -30.676 6.192 -33.501C5.531 -35.24 5.147 -37.072 5.055 -38.93C4.889 -41.376 5.106 -43.834 5.697 -46.214C7.234 -51.284 10.169 -55.261 14.502 -58.149C15.465 -58.791 16.381 -59.29 17.242 -59.645C18.219 -60.055 19.2 -60.397 20.184 -60.684C20.327 -60.726 20.439 -60.838 20.481 -60.981C21.227 -63.663 22.51 -66.166 24.253 -68.337C26.576 -71.228 29.368 -73.339 32.627 -74.668ZM29.88 -47.847C29.086 -49.237 27.315 -49.72 25.925 -48.925C24.536 -48.131 24.053 -46.36 24.847 -44.97L30.635 -34.84L24.868 -25.109C24.133 -23.739 24.609 -22.034 25.947 -21.242C27.285 -20.45 29.009 -20.854 29.856 -22.157L36.485 -33.337C37.017 -34.234 37.026 -35.348 36.508 -36.255L29.88 -47.847ZM48.487 -26.527C46.955 -26.436 45.759 -25.167 45.759 -23.632C45.759 -22.097 46.955 -20.827 48.487 -20.736L65.051 -20.736C66.597 -20.811 67.811 -22.086 67.811 -23.633C67.811 -25.181 66.597 -26.456 65.051 -26.531L48.487 -26.531L48.487 -26.527Z" },
    { "HarnessClaudeCode", 106, "M88.992 -41.434L101 -41.434L101 -29.026L89 -29.026L89 -16.913L83.052 -16.913L83.052 -5.23L77 -5.23L77 -16.913L71.052 -16.913L71.052 -5.23L65 -5.23L65 -16.913L41 -16.913L41 -5.23L34.952 -5.23L34.952 -16.913L29 -16.913L29 -5.23L22.948 -5.23L22.948 -16.913L17 -16.913L17 -29.029L5 -29.029L5 -41.43L17 -41.43L17 -65.23L88.992 -65.23L88.992 -41.434ZM29 -41.434L34.952 -41.434L34.952 -52.822L29 -52.822L29 -41.434ZM71.04 -41.434L77 -41.434L77 -52.822L71.04 -52.822L71.04 -41.434Z" },
};

/// The mark called `name` at `pt` points, or nil.
static NSImage *harness_mark_image(NSString *name, CGFloat pt) {
    for (size_t i = 0; i < sizeof harness_marks / sizeof harness_marks[0]; i++) {
        const HarnessMark *k = &harness_marks[i];
        if (strcmp(name.UTF8String, k->name) != 0) continue;
        NSString *svg = [NSString stringWithFormat:@"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"%g\" height=\"110\" viewBox=\"0 -90 %g 110\"><path d=\"%s\"/></svg>", k->width, k->width, k->path];
        NSImage *img = [[NSImage alloc] initWithData:[svg dataUsingEncoding:NSUTF8StringEncoding]];
        img.size = NSMakeSize(k->width / 100.0 * 1.28 * pt, 1.1 * 1.28 * pt);
        return img;
    }
    return nil;
}
