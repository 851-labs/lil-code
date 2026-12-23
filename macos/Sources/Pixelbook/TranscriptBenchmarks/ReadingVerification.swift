import AppKit
import LilCodeClient

extension ReadingVisit {
    /// Keep snapshots, glyph inspection, link traversal and pasteboard reads away
    /// from measured gestures. All screenshots contain only the example viewport.
    func verify() async throws {
        try await Task.sleep(for: .milliseconds(450))
        if scenario == .tools {
            for action in TranscriptPlayback.Action.allCases {
                if action == .pan48 || action == .pan15 {
                    let editor = playback.editor
                    check(playback.window.makeFirstResponder(editor), "Composer could not take focus")
                    editor.insertText("Keep this selection", replacementRange: editor.selectedRange())
                    if editor.string.utf16.count >= 9 {
                        editor.setSelectedRange(NSRange(location: 5, length: 4))
                    } else {
                        check(false, "The composer did not accept the sample selection")
                    }
                }
                check(playback.perform(action), "Failed at \(action.rawValue)")
                try await capture(action.rawValue)
                if action == .images48 || action == .images15 {
                    check(playback.window.firstResponder === playback.editor, "Image loading moved keyboard focus")
                    check(
                        playback.editor.selectedRange() == NSRange(location: 5, length: 4),
                        "Image loading moved the composer selection")
                }
            }
            return
        }
        for (label, fraction) in [
            ("end", 1.0), ("three-quarters", 0.75), ("middle", 0.5), ("quarter", 0.25), ("start", 0.0),
        ] {
            playback.move(to: playback.range * fraction)
            try await capture(label)
            if scenario == .code || scenario == .unicode { checkCode(label) }
        }
        if scenario == .mixed {
            check(playback.totalPieces == 467, "Mixed reply lost sections")
            check((1..<32).contains(playback.mountedPieces), "Mixed reply mounted offscreen sections")
        }
        if scenario == .blocks { checkLinks() }
        if scenario == .unicode || scenario == .longLine {
            check(playback.panCode(), "Horizontal code scrolling was unavailable")
            try await capture("horizontal")
            check(playback.toggleWrap(), "Code could not wrap")
            try await capture("wrapped")
            check(playback.toggleWrap(), "Unable to unwrap")
        }
        playback.jumpToMiddle()
        try await capture("jump")
        if scenario == .code { checkCode("jump") }
        if scenario == .mixed { check(playback.showsPiece(233), "Jump missed section 234") }
        if [.chat, .history, .massive].contains(scenario) {
            check(playback.inspect().first == input.turns.count, "Jump missed the middle prompt")
        }
        if [.chat, .history, .blocks].contains(scenario) { checkNavigation() }
        playback.window.setContentSize(NSSize(width: 800, height: 800))
        try await capture("narrow")
        playback.window.setContentSize(NSSize(width: 1180, height: 800))
        try await capture("restored")
    }

    private func capture(_ name: String) async throws {
        playback.window.layoutIfNeeded()
        _ = try await clock.present()
        try await Task.sleep(for: .milliseconds(90))
        let view = playback.viewport
        let state = playback.inspect()
        check(!state.blank && !state.wrong, "Incorrect content at \(name)")
        if [.short, .chat, .history, .massive].contains(scenario) {
            let replies = playback.visibleReplyStarts
            check(!replies.isEmpty, "No visible answer at \(name)")
            for (index, text) in replies {
                let i = index / 2
                let label =
                    input.turns.count < 5000
                    ? "Change \(i) fixes "
                    : i.isMultiple(of: 5) ? "Summary for file \(i)" : "File \(i) is ready."
                check(text.hasPrefix(label), "Incorrect reply for message \(index) at \(name)")
            }
            result.values["checkedReplies", default: 0] += Double(replies.count)
        }
        let bounds = playback.readingBounds
        guard let image = view.bitmapImageRepForCachingDisplay(in: bounds) else {
            throw ReadingError.message("Could not capture viewport")
        }
        view.cacheDisplay(in: bounds, to: image)
        // The native transcript inherits the window's backdrop. Composite it here
        // so exported samples are readable in both dark and light image viewers.
        if let context = NSGraphicsContext(bitmapImageRep: image)?.cgContext {
            context.setBlendMode(.destinationOver)
            context.setFillColor(gray: 1, alpha: 1)
            context.fill(CGRect(x: 0, y: 0, width: image.pixelsWide, height: image.pixelsHigh))
        }
        guard let png = image.representation(using: .png, properties: [:]) else {
            throw ReadingError.message("Could not encode viewport")
        }
        try png.write(to: request.directory.appendingPathComponent(name + ".png"), options: .withoutOverwriting)
        result.values["snapshots", default: 0] += 1
        result.values[name + "Offset"] = playback.offset
        result.values[name + "Entry"] = state.first.map(Double.init)
    }

    /// Inspect AppKit's exposed navigation order without toggling VoiceOver or
    /// changing system settings. VoiceOver may also apply its own grouping.
    private func checkNavigation() {
        let visible = playback.textViews.filter { !playback.visibleRect(of: $0).isEmpty }
        var ordered = [NSTextView]()
        var seen = Set<ObjectIdentifier>()
        func inspect(_ view: NSView) {
            guard seen.insert(ObjectIdentifier(view)).inserted else { return }
            if let text = view as? NSTextView, visible.contains(where: { $0 === text }) {
                ordered.append(text)
                return
            }
            let children =
                view.accessibilityChildrenInNavigationOrder()?.compactMap { $0 as? NSView }
                ?? view.accessibilityChildren()?.compactMap { $0 as? NSView } ?? []
            for child in children { inspect(child) }
        }
        inspect(playback.viewport)
        result.values["visibleTextViews"] = Double(visible.count)
        result.values["accessibleTextViews"] = Double(ordered.count)
        if ordered.count != visible.count || !zip(ordered, visible).allSatisfy({ $0 === $1 }) {
            result.warnings.append("Check the order of visible text with VoiceOver")
        }
    }

    private func checkCode(_ name: String) {
        guard let text = playback.code, let manager = text.layoutManager, let container = text.textContainer,
            let source = input.turns.first?.reply
        else {
            check(false, "No code view at \(name)")
            return
        }
        let expected = String(source.dropFirst("```swift\n".count).dropLast("```\n".count))
        check(text.string == expected || text.string + "\n" == expected, "Code source mismatch")
        let box = playback.visibleRect(of: text)
        let glyphs = manager.glyphRange(forBoundingRect: box, in: container)
        let chars = manager.characterRange(forGlyphRange: glyphs, actualGlyphRange: nil)
        let hit = text.characterIndexForInsertion(at: CGPoint(x: 20, y: box.midY))
        result.values[name + "Start"] = Double(chars.location)
        result.values[name + "End"] = Double(NSMaxRange(chars))
        check(chars.length > 0 && NSLocationInRange(hit, chars), "Incorrect visible character range at \(name)")
        if scenario == .code {
            check(hasCodeColor, "Syntax colors missing")
            let visible = (text.string as NSString).substring(with: chars)
            if name == "start" { check(visible.contains("value1 ="), "Missing first line") }
            if name == "jump" { check(visible.contains("value5000 ="), "Missing middle line") }
            if name == "end" { check(visible.contains("value10000 ="), "Missing last line") }
        }
        guard name == "middle" else { return }
        let sourceText = expected as NSString
        let range = sourceText.rangeOfComposedCharacterSequences(
            for: NSRange(
                location: max(0, chars.location - 32),
                length: min(chars.length + 64, sourceText.length - max(0, chars.location - 32))))
        text.setSelectedRange(range)
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        check(
            text.writeSelection(to: board, types: text.writablePasteboardTypes)
                && board.string(forType: .string) == sourceText.substring(with: range),
            "Copy across the viewport changed the text")
        text.setSelectedRange(NSRange(location: 0, length: 0))
    }

    private func checkLinks() {
        guard let text = playback.textViews.first, let storage = text.textStorage else {
            check(false, "Missing text for link inspection")
            return
        }
        let range = (text.string as NSString).range(of: "the guide")
        guard range.location != NSNotFound else {
            check(false, "Missing link label")
            return
        }
        let url = storage.attribute(.link, at: range.location, effectiveRange: nil)
        check(url.map { String(describing: $0) } == "https://example.org/guide", "Incorrect reference destination")
        text.setSelectedRange(NSRange(location: 0, length: 0))
        if let tab = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
            windowNumber: playback.window.windowNumber, context: nil, characters: "\t",
            charactersIgnoringModifiers: "\t",
            isARepeat: false, keyCode: 48)
        {
            text.keyDown(with: tab)
        }
        check(text.selectedRange() == range, "Tab skipped the first link")
    }
}
