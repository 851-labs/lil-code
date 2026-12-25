// What a key press means. Included by shell_mac.m.

#ifdef UI_METAL_TEST
// Tests bring the layout to type with, so the person's own input source stays as it is.
static NSData *g_test_layout;
#endif

// The key with the layout's own answer to `flags`.
static NSString *layout_text(NSEvent *e, NSEventModifierFlags flags) {
#ifdef UI_METAL_TEST
    if (g_test_layout) {
        UInt32 dead = 0, state = (flags & NSEventModifierFlagCommand) != 0 ? cmdKey >> 8 : 0;
        UniChar out[8];
        UniCharCount n = 0;
        (void)UCKeyTranslate(g_test_layout.bytes, e.keyCode, kUCKeyActionDown, state, LMGetKbdType(),
                             kUCKeyTranslateNoDeadKeysMask, &dead, 8, &n, out);
        return [NSString stringWithCharacters:out length:n];
    }
#endif
    return [e charactersByApplyingModifiers:flags];
}

// The character that names a chord, lowercase and without Shift: Cmd+Shift+] is ']' and Option+E is 'e'.
// Cyrillic, Greek and Hebrew layouts, and Dvorak with QWERTY Command, have other letters while Command is
// down, and those are the ones that Command shortcuts go by.
static uint32_t chord_key(NSEvent *e) {
    uint32_t ch = 0u;
    if ((e.modifierFlags & NSEventModifierFlagCommand) != 0) ch = first_scalar(layout_text(e, NSEventModifierFlagCommand));
    if (ch < 32u || ch == 127u) ch = first_scalar(layout_text(e, 0));
    if (ch == 0u) ch = first_scalar(e.charactersIgnoringModifiers);
    return ch >= 'A' && ch <= 'Z' ? ch + 32u : ch;
}

#ifdef UI_METAL_TEST
void ui_shell_test_layout(NSData *layout) { g_test_layout = layout; }
#endif
