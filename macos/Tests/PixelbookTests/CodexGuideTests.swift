import AppKit
import LilCodeUI
import Testing

@testable import LilCodeClient
@testable import Pixelbook

@MainActor
struct CodexGuideTests {
    @Test func contentsAndResetUseSevenIndependentClientViews() throws {
        _ = NSApplication.shared
        let (window, gallery) = galleryWindow(size: NSSize(width: 1220, height: 870), story: .transcript)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let all = gallery.stage.sections.compactMap { $0.example.view as? Transcript }
        let names = [
            "Completed", "Work open", "Searches open", "Rich answer", "Stopped", "Working", "Mixed calls",
        ]
        try #require(all.count == 7 && !gallery.inspectorToggle.isHidden)
        #expect(gallery.showsInspector && !gallery.inspector.isHidden)
        let contents = gallery.inspector.list
        #expect(ComponentStory.transcript.variants == names)
        #expect(contents.items.map(\.title) == names)
        #expect(gallery.toolbarControls.contains(gallery.inspectorToggle))
        for i in names.indices {
            contents.activate(i)
            gallery.layoutSubtreeIfNeeded()
            #expect(contents.selectedID == i)
            #expect(all[i].visibleRect.height >= all[i].frame.height - 1)
            #expect(all[i].streaming == (i >= 5))
            for case let view as ToolRow in all[i].views.values {
                guard let line = view.line else { continue }
                #expect(view.header.accessibilityLabel() == line.title)
                if line.title.count < 60 {
                    #expect(
                        view.header.caption.frame.width >= view.header.caption.intrinsicContentSize.width + 4,
                        "Clipped summary \(line.title)")
                }
            }
        }
        let first = all[0]
        let open = all[1]
        let searches = all[2]
        let rich = all[3]
        #expect(first.rows[1].expanded == false)
        #expect(open.rows[1].expanded == true && open.rows[3].expanded == false)
        #expect(searches.rows[1].expanded == true && searches.rows[3].expanded == true)
        #expect(searches.rows.filter { $0.parent == searches.rows[3].id }.count == 9)
        #expect(!first.follow && rich.follow && rich.latest.isHidden)
        let sources = all.prefix(4).compactMap { view -> String? in
            guard case .actions(let value) = view.rows.last?.node.body else { return nil }
            return value
        }
        #expect(sources.count == 4 && Set(sources).count == 1)
        gallery.stage.reveal(0)
        let work = try #require(first.views[first.rows[1].id] as? ToolRow)
        work.header.performClick(nil)
        #expect(first.rows[1].expanded == true)
        let group = try #require(first.views[first.rows[3].id] as? ToolRow)
        group.header.performClick(nil)
        #expect(first.rows[3].expanded == true && open.rows[3].expanded == false)
        gallery.stage.reveal(3)
        let reply = try #require(rich.views[rich.rows[2].id] as? MarkdownReply)
        let panel = try #require(reply.pieces.compactMap { $0 as? BlockRow }.first)
        #expect(panel.body.string.contains("Boardwalk") && !panel.wrapped)
        panel.wrap.performClick(nil)
        #expect(panel.wrapped)
        gallery.stage.reveal(0)
        #expect(first.rows[3].expanded == true)
        try #require(gallery.stage.sections.first?.resetButton).invoke()
        let restored = try #require(gallery.stage.sections.first?.example.view as? Transcript)
        #expect(restored !== first && restored.rows[1].expanded == false)
        gallery.choose(.playback)
        #expect(contents.items.map(\.title) == ComponentStory.playback.variants)
        #expect(gallery.showsInspector && contents.selectedID == 0)
        #expect(!window.isVisible)
    }

    @Test func stoppedAndRunningExposeRealCallsImagesAndSafeLinks() throws {
        _ = NSApplication.shared
        let (window, gallery) = galleryWindow(size: NSSize(width: 1220, height: 870), story: .transcript)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let guides = gallery.stage.sections.compactMap { $0.example.view as? Transcript }
        try #require(guides.count == 7)
        let stopped = guides[4]
        let working = guides[5]
        let mixed = guides[6]
        let header = try #require(stopped.views[stopped.rows[1].id] as? ToolRow)
        #expect(header.line?.title == "You stopped after 23h 9m 43s")
        #expect(!stopped.rows.contains { $0.id.part == .work })
        #expect(stopped.assets.destination("asset:ridge-0") == .image("ridge-0"))
        #expect(working.assets.destination("asset:ridge-0") == nil)
        for (view, expected) in [(stopped, 48), (working, 15), (mixed, 15)] {
            let strip = try #require(view.views.values.compactMap { $0 as? ImageStrip }.first)
            #expect(strip.items.count == expected)
            #expect(strip.tiles.values.allSatisfy { $0.image != nil })
            #expect(strip.tiles.count < expected)
        }
        #expect(working.footer.isHidden && mixed.footer.isHidden)
        for target in [working, mixed] {
            guard case .line(let marker) = target.rows.last?.node.body else {
                Issue.record("Missing compaction marker")
                return
            }
            #expect(
                marker.symbol == "doc.text" && marker.title == "Compacting context · This can take a few minutes")
            let group = try #require(
                target.rows.first { row in
                    guard case .line(let line) = row.node.body else { return false }
                    return line.title == "Used Fieldbook integration, read 5 files, ran 13 commands"
                })
            #expect(group.expanded == (target === mixed))
            let symbols = group.node.children.compactMap { node -> String? in
                if case .line(let label) = node.body { return label.symbol }
                return nil
            }
            #expect(symbols.first == "terminal")
            #expect(symbols.filter { $0 == "book" }.count == 5)
            #expect(symbols.filter { $0 == "terminal" }.count == 13)
            #expect(symbols.last == "puzzlepiece")
            if target === mixed {
                let file = try #require(mixed.views[group.node.children[1].id] as? ToolRow)
                #expect(!file.file.isHidden && file.file.toolTip == "MapView.swift")
                #expect(file.header.caption.font == ReplyFont.body)
                #expect(
                    file.file.attributedTitle.attribute(.font, at: 0, effectiveRange: nil) as? NSFont
                        == ReplyFont.body)
                let command = try #require(mixed.views[group.node.children[0].id] as? ToolRow)
                let before = command.frame.minY - mixed.scroll.documentVisibleRect.minY
                command.header.performClick(nil)
                #expect(mixed.views.values.contains { $0 is ToolDetail })
                #expect(before == command.frame.minY - mixed.scroll.documentVisibleRect.minY)
            }
        }
        gallery.navigator.filter("Codex mixed calls")
        #expect(gallery.navigator.firstResult?.id == "transcript")
        #expect(gallery.navigator.matchingSection(in: .transcript) == 6)
    }
}
