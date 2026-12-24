import AppKit
import Testing

@testable import LilCodeClient

// Parallel AppKit suites share the main actor. Observe real TextKit
// edits so time spent in another window's layout cannot exhaust a poll.
@MainActor func waitForTextEdit(_ matches: () -> Bool) async throws {
    let edits = NotificationCenter.default.notifications(named: NSTextStorage.didProcessEditingNotification)
    if matches() { return }
    for await _ in edits.map({ _ in () }) {
        if matches() { return }
    }
    try #require(matches())
}

@MainActor
struct CodeHighlightTests {
    private func color(_ row: BlockRow, at offset: Int) -> NSColor? {
        row.body.textStorage?.attribute(.foregroundColor, at: offset, effectiveRange: nil) as? NSColor
    }

    @Test func fileLabelsDriveSyntaxAndKeepExactText() {
        _ = NSApplication.shared
        let row = BlockRow()
        for (file, code) in [
            ("Sources/Welcome.SWIFT", "let greeting = \"🌱\" // e\u{301}"),
            ("lib.rs", "let greeting = \"🌱\";"),
            ("welcome.ts", "const greeting: string = \"🌱\";"),
            ("welcome.js", "const greeting = \"🌱\";"),
            ("greeting.py", "greeting = \"🌱\""),
            ("Build.sh", "echo \"🌱\""),
        ] {
            row.show(.code(file: file, source: code), expanded: false)
            #expect(row.body.string.utf8.elementsEqual(code.utf8))
            #expect(color(row, at: (code as NSString).range(of: "🌱").location) == .systemRed)
        }
        let short = "let greeting = 42 // comment"
        row.show(.code(file: "Demo.swift", source: short), expanded: false)
        #expect(color(row, at: 0) == .systemPink)
        #expect(color(row, at: 15) == .systemBlue)
        #expect(color(row, at: 20) == .secondaryLabelColor)
        for name in ["README", "Demo.txt", "Demo.adoc", "Demo.unknown"] {
            row.show(.code(file: name, source: short), expanded: false)
            #expect(color(row, at: 0) == .textColor)
            #expect(color(row, at: 15) == .textColor)
        }
    }

    @Test func changingOnlyUnicodeEncodingUpdatesTheRow() {
        _ = NSApplication.shared
        let row = BlockRow()
        let first = Block.code(file: "test.py", source: "café = 42")
        let code = "cafe\u{301} = 42"
        let next = Block.code(file: "test.py", source: code)
        #expect(first == next)
        #expect(!first.matchesForDisplay(next))
        row.show(first, expanded: false)
        row.show(next, expanded: false)
        #expect(row.body.string.utf8.elementsEqual(code.utf8))
        #expect(color(row, at: (code as NSString).range(of: "42").location) == .systemBlue)
    }

    @Test(.timeLimit(.minutes(1))) func backgroundColoringKeepsSelectionAndRejectsSupersededWork() async throws {
        _ = NSApplication.shared
        let row = BlockRow()
        let previous = String(repeating: "let previous = 1\n", count: 8000)
        row.show(.code(file: "Previous.swift", source: previous), expanded: false)
        await Task.yield()
        let code = String(repeating: "const name = \"🌱\";\n", count: 128)
        row.show(.code(file: "Current.js", source: code), expanded: false)
        let selected = (code as NSString).range(of: "🌱")
        row.body.setSelectedRange(selected)
        try await waitForTextEdit { color(row, at: selected.location) == .systemRed }
        #expect(row.body.string.utf8.elementsEqual(code.utf8))
        #expect(row.body.selectedRange() == selected)
        #expect(color(row, at: selected.location) == .systemRed)
        row.show(.code(file: "Current.js", source: previous), expanded: false)
        row.show(.reply("New text"), expanded: false)
        await Task.yield()
        #expect(row.body.string == "New text")
        #expect(color(row, at: 0) == .textColor)
    }
}
