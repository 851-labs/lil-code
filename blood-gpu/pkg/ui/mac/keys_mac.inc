// What a key press means. Included by shell_mac.m.

static int32_t named_key_code(unsigned short kc);
static bool is_editing_item(NSMenuItem *item);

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

static bool event_is_close_key(NSEvent *e) { return chord_key(e) == 'w'; }

// Keys a menu item or the system can have as a shortcut. The arrows, Home and their neighbors count as function
// keys to AppKit, but on their own they move around in the app.
static bool may_be_shortcut(NSEvent *e) {
    NSEventModifierFlags flags = e.modifierFlags;
    if ((flags & (NSEventModifierFlagCommand | NSEventModifierFlagControl)) != 0) return true;
    int32_t named = named_key_code(e.keyCode);
    if (named >= UI_KEY_F1 && named <= UI_KEY_F12) return e.keyCode != kVK_ContextualMenu;
    return named == 0 && (flags & NSEventModifierFlagFunction) != 0;
}

// Cmd+Z, X, C, V and A belong to the text that Metal draws, so the Edit menu doesn't get to see them. One that the
// person gave another shortcut in System Settings no longer has its own.
static bool is_editing_chord(NSEvent *e) {
    NSEventModifierFlags all = NSEventModifierFlagCommand | NSEventModifierFlagShift | NSEventModifierFlagOption
        | NSEventModifierFlagControl;
    for (NSMenuItem *item in g_edit_menu.itemArray) {
        if (!is_editing_item(item) || item.userKeyEquivalent.length > 0) continue;
        if (first_scalar(item.keyEquivalent) == chord_key(e) && item.keyEquivalentModifierMask == (e.modifierFlags & all)) {
            return true;
        }
    }
    return false;
}

// Offers a key to the menu bar and to the system's own shortcuts, such as Cmd+` for the next window. AppKit does
// that on the way to the first responder, and a key nobody took arrives at our view. With other views in the
// window only the menu bar is asked, or a web page below an overlay could take the key.
// `skip_close_key` is for a Cmd chord to a tabbed window that is not the key one: closing would take the wrong one.
static bool menu_takes_key(NSEvent *e, bool skip_close_key, bool alone) {
    if (is_editing_chord(e)) return false;
    bool command = (e.modifierFlags & NSEventModifierFlagCommand) != 0;
    if (skip_close_key && command && event_is_close_key(e)) return false;
    if (!alone || ![e.window.firstResponder isKindOfClass:UiMetalView.class]) {
        return [NSApp.mainMenu performKeyEquivalent:e];
    }
    g_key_passed_on = false;
    [NSApp sendEvent:e];
    return !g_key_passed_on;
}

#ifdef UI_METAL_TEST
void ui_shell_test_layout(NSData *layout) { g_test_layout = layout; }
#endif
