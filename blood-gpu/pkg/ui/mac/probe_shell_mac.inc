// What a capture needs to know about a window. Included at the end of shell_mac.m.

// The number that `screencapture -l` takes, or 0.
uint64_t blood_ui_window_number(uint64_t host) {
    BORROW_SHELL(s, host);
    return s && s->window ? (uint64_t)s->window.windowNumber : 0;
}

// The most frames a second its display can show, or 0.
uint64_t blood_ui_refresh_hz(uint64_t host) {
    BORROW_SHELL(s, host);
    NSScreen *screen = s && s->window ? (s->window.screen ?: NSScreen.mainScreen) : nil;
    return screen ? (uint64_t)screen.maximumFramesPerSecond : 0;
}
