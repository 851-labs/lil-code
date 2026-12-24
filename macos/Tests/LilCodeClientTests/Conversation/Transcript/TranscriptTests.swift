import AppKit
import Testing

@testable import LilCodeClient

struct HeightTests {
    @Test func updatesAndLookup() {
        var heights = RowHeights()
        var expected = [CGFloat]()
        for i in 1...400 {
            let h = CGFloat(1 + i % 27)
            heights.append(h)
            expected.append(h)
            if i % 3 == 0 {
                heights.set(80, at: i / 3)
                expected[i / 3] = 80
            }
        }
        var y: CGFloat = 0
        for (index, height) in expected.enumerated() {
            #expect(heights.top(of: index) == y)
            #expect(heights.index(at: y) == index)
            #expect(heights.index(at: y + height - 0.1) == index)
            y += height
        }
        #expect(heights.index(at: y) == 400)
        #expect(heights.total == y)
    }
}

@MainActor
struct TranscriptTests {
    @Test func smallUpwardScrollStopsFollowingUntilReturningToTheBottom() throws {
        _ = NSApplication.shared
        var item = Conversation(project: "Sample", title: "History")
        item.entries = (0..<60).map { Entry(.reply("Reply \($0)")) }
        let transcript = Transcript()
        let host = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 840, height: 520), styleMask: [.titled],
            backing: .buffered, defer: false)
        host.isReleasedWhenClosed = false
        defer { host.close() }
        host.contentView = transcript
        transcript.layoutSubtreeIfNeeded()
        transcript.show(item)
        let scroll = transcript.scroll
        let start = scroll.documentVisibleRect.minY
        try #require(start > 200 && transcript.follow)
        scroll.contentView.scroll(to: .init(x: 0, y: start - 2))
        #expect(!transcript.follow && !transcript.latest.isHidden)
        #expect(abs(scroll.documentVisibleRect.minY - (start - 2)) < 0.5)
        let id = try #require(transcript.anchor?.id)
        item.entries.append(Entry(.reply("One more response")))
        transcript.show(item)
        #expect(!transcript.follow && transcript.anchor?.id == id)
        scroll.contentView.scroll(
            to: .init(x: 0, y: transcript.canvas.bounds.height - scroll.documentVisibleRect.height))
        #expect(transcript.follow && transcript.latest.isHidden)
    }

    @Test func scrollAndSelectionStayPutWhileReading() throws {
        _ = NSApplication.shared
        let client = ControlledClient()
        var item = Conversation(project: "lil-code", title: "History")
        item.entries = (0..<10000).map { index in
            index % 5 == 0
                ? Entry(.code(file: "ThreadList.swift", source: MockClient.snippet))
                : Entry(.reply("Result \(index) " + String(repeating: "Example output. ", count: index % 12 + 1)))
        }
        client.history = [item]
        let model = ConversationModel(client: client)
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1190, height: 780))
        model.perform(.select(item.id))
        let transcript = root.transcript
        let scroll = transcript.scroll
        #expect(transcript.follow)
        #expect(transcript.mountedCount < 30)
        let previous = transcript.canvas.subviews.compactMap { $0 as? BlockRow }
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 12000))
        #expect(!transcript.follow)
        let anchor = try #require(transcript.anchor)
        let visible = transcript.canvas.subviews.compactMap { $0 as? BlockRow }
        #expect(previous.allSatisfy { $0.superview == nil })
        let row = try #require(visible.first { $0.frame.intersects(scroll.documentVisibleRect) })
        let text = row.body
        window.makeFirstResponder(text)
        text.setSelectedRange(.init(location: 0, length: 4))
        item.entries.append(Entry(.reply("Fresh text")))
        transcript.show(item)
        #expect(transcript.anchor?.id == anchor.id)
        #expect(transcript.anchor?.offset == anchor.offset)
        #expect(window.firstResponder === text)
        #expect(text.selectedRange().length == 4)
        #expect(row.superview != nil)
        window.setContentSize(CGSize(width: 820, height: 634))
        root.layoutSubtreeIfNeeded()
        #expect(transcript.anchor?.id == anchor.id)
        #expect(transcript.anchor?.offset == anchor.offset)
        #expect(text.selectedRange().length == 4)
        item.entries.insert(Entry(.reply("Older message")), at: 0)
        transcript.show(item)
        #expect(transcript.anchor?.id == anchor.id)
        transcript.toLatest()
        #expect(transcript.follow)
        #expect(abs(scroll.documentVisibleRect.maxY - transcript.canvas.bounds.maxY) < 1)
        item.entries.append(Entry(.reply("Another response")))
        transcript.show(item)
        #expect(abs(scroll.documentVisibleRect.maxY - transcript.canvas.bounds.maxY) < 1)
        #expect(!window.isVisible)
    }
}
