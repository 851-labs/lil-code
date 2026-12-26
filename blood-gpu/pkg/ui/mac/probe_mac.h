// Measures frames for the HUD and the bench. Off by default; then each hook is one untaken branch.
#pragma once
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>

// One frame handed to the GPU; the layout of `FrameReceipt` in `window/probe.blood`.
typedef struct UiProbeFrame {
    uint64_t seq;       // counts from 1
    uint64_t submit_ns; // when the CPU was done with it
    uint64_t shown_ns;  // when the display showed it, 0 if it never did
    uint64_t wait_ns;   // spent blocked on a free slot or drawable, not CPU work
    uint64_t gpu_ns;
    uint64_t draws;     // draw calls
} UiProbeFrame;
_Static_assert(sizeof(UiProbeFrame) == 48, "UiProbeFrame matches ui.FrameReceipt");

extern bool     g_ui_probe_on;
extern uint64_t g_ui_probe_draws;
extern uint64_t g_ui_probe_wait_ns;
// Time that a capture took, hidden from the app so that motion goes on where it stopped.
extern _Atomic uint64_t g_ui_clock_skew_ns;
// Where blood_ui_stop_clock stopped the clocks, or 0.
extern _Atomic uint64_t g_ui_clock_stopped_ns;
// Windows without a screen don't wait for pictures, as those with one never do. Otherwise each of their frames is
// complete, for a capture.
extern atomic_bool g_ui_pictures_late;

uint64_t ui_probe_clock(void);
static inline void ui_probe_draw(void) { if (__builtin_expect(g_ui_probe_on, 0)) g_ui_probe_draws++; }
static inline void ui_probe_begin(void) { if (__builtin_expect(g_ui_probe_on, 0)) { g_ui_probe_draws = 0; g_ui_probe_wait_ns = 0; } }
static inline uint64_t ui_probe_wait_begin(void) { return __builtin_expect(g_ui_probe_on, 0) ? ui_probe_clock() : 0; }
static inline void ui_probe_wait_end(uint64_t since) { if (since) g_ui_probe_wait_ns += ui_probe_clock() - since; }

#ifdef __OBJC__
#import <Metal/Metal.h>
// Call right before the command buffer is committed or the drawable presented.
void ui_probe_frame(id<MTLCommandBuffer> cb, id<MTLDrawable> drawable);
#endif
