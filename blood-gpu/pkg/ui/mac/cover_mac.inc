// A window that nobody can see draws nothing. Included by shell_mac.m.
//
// The app goes on as before, so its state is right at any time. Only its frames are left out, and the
// clock behind its motion slows down. When some part of the window shows again, it draws before the next
// refresh.

// How often motion goes on while the window is covered, in milliseconds.
enum { UI_COVERED_TICK_MS = 100 };

// Captures look at a window behind all others. MISO_BACKGROUND=rest is for watching it rest there.
static bool covered_windows_draw(void) {
    const char *v = getenv("MISO_BACKGROUND");
    return v && strcmp(v, "rest") != 0;
}

static void covered_tick_later(MacShell *s) {
    if (s->cover_ticks) return;
    s->cover_ticks = true;
    uint64_t host = s->handle;
    dispatch_time_t at = dispatch_time(DISPATCH_TIME_NOW, UI_COVERED_TICK_MS * (int64_t)NSEC_PER_MSEC);
    dispatch_after(at, dispatch_get_main_queue(), ^{
        BORROW_SHELL(t, host);
        if (!t) return;
        t->cover_ticks = false;
        if (!t->covered) return;
        inbox_push(t, (HostEvent){ .kind = 1u, .t_ns = shell_now_ns(t) });
        post_wakeup_event();
    });
}

// Whether to leave this frame out. `active` says that something still moves.
static bool shell_leaves_out_frame(MacShell *s, bool active) {
    if (!s->covered || !ui_shell_core_is_visible(&s->core)) return false;
    s->cover_missed = true;
    s->paced = false;
    s->link_lingers = false;
    set_display_link_active(s, false);
    if (active) covered_tick_later(s);
    return true;
}

// A caret blinks only where typing goes and where someone can see it.
static void shell_sync_caret(MacShell *s) { ui_metal_hold_caret(s->metal, s->covered || s->lost_key); }

static void shell_sync_covered(uint64_t host) {
    BORROW_SHELL(s, host);
    if (!s || s->headless || !s->window || covered_windows_draw()) return;
    bool covered = (s->window.occlusionState & NSWindowOcclusionStateVisible) == 0;
    if (covered == s->covered) return;
    s->covered = covered;
    shell_sync_caret(s);
    if (covered) { trim_later(s); return; }
    if (!s->cover_missed) return;
    s->cover_missed = false;
    pthread_mutex_lock(&s->mu);
    bool queued = shell_queue_repaint_locked(s);
    pthread_mutex_unlock(&s->mu);
    if (queued) post_wakeup_event();
}
