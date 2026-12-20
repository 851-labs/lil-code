import AppKit
import LilCodeClient

extension ReadingVisit {
    /// Keep snapshots, glyph inspection, link traversal and pasteboard reads away
    /// from measured gestures. All screenshots contain only the example viewport.
    func verify() async throws {
        try await Task.sleep(for: .milliseconds(450))
        if scenario == .tools {
            for action in TranscriptPlayback.Action.allCases {
                check(playback.perform(action), "Failed at \(action.rawValue)")
                try await capture(action.rawValue)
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
        if scenario == .mixed { check(playback.mountedPieces == 467, "Mixed reply lost sections") }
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
        guard let image = view.bitmapImageRepForCachingDisplay(in: view.bounds) else {
            throw ReadingError.message("Could not capture viewport")
        }
        view.cacheDisplay(in: view.bounds, to: image)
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

    private func checkCode(_ name: String) {
        guard let text = playback.code, let manager = text.layoutManager, let container = text.textContainer,
            let source = input.turns.first?.reply
        else {
            check(false, "No code view at \(name)")
            return
        }
        let expected = String(source.dropFirst("```swift\n".count).dropLast("```\n".count))
        check(text.string == expected || text.string + "\n" == expected, "Code source mismatch")
        let box = text.visibleRect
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
