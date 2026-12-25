import AppKit
import Testing

@testable import MisoMacUI

@MainActor
struct CommandPaletteTests {
    private func scene() -> (NSWindow, CommandPalette, NSSearchField) {
        _ = NSApplication.shared
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 820, height: 550),
            styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let root = Surface()
        let other = NSSearchField()
        let palette = CommandPalette()
        window.contentView = root
        root.add(other, palette)
        other.place(12, 12, 180, other.fittingSize.height)
        palette.frame = root.bounds
        window.makeFirstResponder(other)
        return (window, palette, other)
    }

    private func descendants(_ view: NSView) -> [NSView] {
        [view] + view.subviews.flatMap { descendants($0) }
    }

    @Test func reopeningAndFilteringReuseControlsWithoutKeepingPriorActions() throws {
        let (window, palette, _) = scene()
        defer { window.close() }
        var selected: [Int] = []
        palette.present(
            (0..<30).map { i in
                PaletteAction("Previous \(i)", icon: "folder", hint: "⌘K") { selected.append(-1) }
            })
        window.layoutIfNeeded()
        let old = try #require(palette.list.row(for: 0))
        let document = try #require(palette.list.documentView)
        let original = Set(document.subviews.map(ObjectIdentifier.init))
        palette.dismiss()
        #expect(!old.accessibilityPerformPress())
        #expect(old.isHidden && !old.isAccessibilityElement())
        #expect(palette.list.items.isEmpty && selected.isEmpty)
        #expect(
            !descendants(document).compactMap { $0 as? NSTextField }.contains {
                $0.stringValue.contains("Previous")
            })
        for visit in 1...8 {
            palette.present(
                (0..<30).map { i in
                    PaletteAction("Current \(i)", icon: "doc") { selected.append(visit * 100 + i) }
                })
            window.layoutIfNeeded()
            let first = try #require(palette.list.row(for: 0))
            #expect(original.contains(ObjectIdentifier(first)))
            #expect(first.isAccessibilityElement() && first.accessibilityLabel() == "Current 0")
            palette.filter("Current 20")
            let match = try #require(palette.list.row(for: 20))
            #expect(match.accessibilityPerformPress())
            #expect(selected.last == visit * 100 + 20 && selected.count == visit)
        }
        #expect(document.subviews.count <= 14)
    }

    @Test func concentricCornersAndStableSearchWhenFiltering() throws {
        let (window, palette, other) = scene()
        defer { window.close() }
        let items = (0..<15).map { PaletteAction("Command \($0)", icon: "folder", hint: "⌘K") {} }
        for size in [CGSize(width: 365, height: 330), CGSize(width: 820, height: 550)] {
            palette.setFrameSize(size)
            palette.present(items)
            window.layoutIfNeeded()
            let field = palette.field
            let panel = palette.panel
            let start = field.convert(field.bounds, to: palette)
            let inset = field.frame.minX
            #expect(inset > 0 && field.frame.minY == inset)
            #expect(field.frame.maxX == panel.bounds.width - inset)
            #expect(field.focusRingType == .none && other.focusRingType != .none)
            #expect(field.currentEditor() === window.firstResponder)
            #expect(palette.bounds.contains(panel.frame))
            if #available(macOS 26, *) {
                let glass = try #require(panel as? NSGlassEffectView)
                #expect(glass.cornerRadius == inset + field.bounds.height / 2)
            } else {
                #expect(panel.layer?.cornerRadius == inset + field.bounds.height / 2)
            }
            for query in ["Command 14", "not found", ""] {
                palette.filter(query)
                window.layoutIfNeeded()
                #expect(field.convert(field.bounds, to: palette) == start)
                #expect((field.cell as? NSSearchFieldCell)?.cancelButtonCell == nil)
                #expect(palette.results.count == (query.isEmpty ? items.count : query == "not found" ? 0 : 1))
                #expect(!descendants(panel).contains { $0.toolTip?.contains("Dismiss commands") == true })
                for row in palette.list.documentView?.subviews ?? [] {
                    #expect(descendants(row).allSatisfy { $0.toolTip == nil })
                    if row.isHidden {
                        #expect(!row.isAccessibilityElement())
                        #expect(row.accessibilityLabel()?.isEmpty != false)
                    } else {
                        #expect(row.accessibilityLabel()?.isEmpty == false)
                    }
                }
            }
            palette.dismiss()
            #expect(other.currentEditor() === window.firstResponder)
        }
        #expect(!window.isVisible)
    }

    @Test func wholeRowsReachThePanelEdgeAndTheLastResultSurvivesResizing() throws {
        let (window, palette, _) = scene()
        defer { window.close() }
        let items = (0..<32).map { PaletteAction("Command \($0)", icon: "folder") {} }
        palette.present(items)
        let list = palette.list
        let rowHeight = try #require(list.items.first?.height)
        for height: CGFloat in [540, 330, 302, 244, 175, 328, 550] {
            palette.setFrameSize(CGSize(width: 780, height: height))
            window.layoutIfNeeded()
            #expect(palette.panel.frame.width == 400)
            #expect(palette.bounds.contains(palette.panel.frame))
            #expect(list.frame.maxY == palette.panel.bounds.maxY)
            #expect((list.contentSize.height - list.bottomPadding).truncatingRemainder(dividingBy: rowHeight) == 0)
            if palette.selected == 0 { palette.move(-1) }
            let last = try #require(list.rect(for: items.count - 1))
            #expect(list.documentVisibleRect.contains(last))
            #expect(list.documentVisibleRect.maxY - last.maxY == list.bottomPadding)
            let row = try #require(list.row(for: items.count - 1))
            #expect(row.visibleRect == row.bounds)
        }
        palette.move(1)
        #expect(list.documentVisibleRect.minY == 0)
        palette.move(-1)
        palette.filter("Command 31")
        window.layoutIfNeeded()
        let only = try #require(list.row(for: 31))
        #expect(list.selectedID == 31 && list.documentVisibleRect.minY == 0)
        #expect(only.visibleRect == only.bounds && list.frame.height == rowHeight + list.bottomPadding)
        palette.filter("")
        window.layoutIfNeeded()
        #expect(list.selectedID == 0 && list.documentVisibleRect.minY == 0)
    }

    @Test func scrollingSettlesOnWholeCommandsOnlyAfterTheGestureEnds() throws {
        let (window, palette, _) = scene()
        defer { window.close() }
        palette.present((0..<24).map { PaletteAction("Command \($0)", icon: "folder") {} })
        window.layoutIfNeeded()
        let list = palette.list
        let stride = try #require(list.items.first?.height)
        for offset: CGFloat in [9, 19, 57, 125.5, 191, 493] {
            NotificationCenter.default.post(name: NSScrollView.willStartLiveScrollNotification, object: list)
            list.contentView.scroll(to: CGPoint(x: 0, y: offset))
            list.reflectScrolledClipView(list.contentView)
            #expect(abs(list.documentVisibleRect.minY - offset) < 1)
            NotificationCenter.default.post(name: NSScrollView.didEndLiveScrollNotification, object: list)
            let top = list.documentVisibleRect.minY
            let bottom = list.documentVisibleRect.maxY - list.bottomPadding
            #expect(top == (offset / stride).rounded() * stride)
            #expect(bottom.truncatingRemainder(dividingBy: stride) == 0)
            #expect(palette.selected == 0)
        }
        palette.filter("Command 23")
        window.layoutIfNeeded()
        #expect(list.documentVisibleRect.minY == 0 && list.selectedID == 23)
    }

    @Test func pointingHighlightsWithTheSystemAccentWithoutStealingSearchOrCommitting() throws {
        let (window, palette, _) = scene()
        defer { window.close() }
        var executed = [Int]()
        let items = (0..<15).map { id in
            PaletteAction("Action \(id)", icon: "folder", hint: "⌘K", keywords: id % 2 == 0 ? "even" : "") {
                executed.append(id)
            }
        }
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            window.appearance = NSAppearance(named: appearance)
            palette.present(items, query: "even")
            window.layoutIfNeeded()
            let row = try #require(palette.list.row(for: 4))
            let editor = try #require(palette.field.currentEditor() as? NSTextView)
            let move = try #require(
                NSEvent.mouseEvent(
                    with: .mouseMoved,
                    location: row.convert(.init(x: 50, y: 15), to: nil),
                    modifierFlags: [], timestamp: 1, windowNumber: window.windowNumber,
                    context: nil, eventNumber: 1, clickCount: 0, pressure: 0))
            executed.removeAll()
            row.mouseMoved(with: move)
            #expect(palette.selected == 2 && palette.list.selectedID == 4 && executed.isEmpty)
            #expect(window.firstResponder === editor)
            row.effectiveAppearance.performAsCurrentDrawingAppearance {
                #expect(row.highlight.layer?.backgroundColor == NSColor.controlAccentColor.cgColor)
            }
            #expect(row.icon.contentTintColor == .selectedMenuItemTextColor)
            let labels = row.subviews.compactMap { $0 as? NSTextField }.filter { !$0.stringValue.isEmpty }
            #expect(labels.count == 2 && labels.allSatisfy { $0.textColor == .selectedMenuItemTextColor })
            editor.doCommand(by: #selector(NSResponder.moveDown(_:)))
            row.updateTrackingAreas()
            #expect(palette.list.selectedID == 6 && palette.selected == 3)
            #expect(row.icon.contentTintColor == .secondaryLabelColor)
            #expect(labels.allSatisfy { $0.textColor != .selectedMenuItemTextColor })
            row.mouseMoved(with: move)
            editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
            #expect(palette.isHidden && executed == [4])
        }
    }

    @Test func outsideClicksCancelAndResultsActOnTheirOriginalIndex() throws {
        let (window, palette, other) = scene()
        defer { window.close() }
        var chosen = [Int]()
        let actions = (0..<10).map { n in
            PaletteAction("Command \(n)", icon: "folder", keywords: n == 6 ? "files" : "") {
                chosen.append(n)
            }
        }
        palette.present(actions)
        let event = try #require(
            NSEvent.mouseEvent(
                with: .leftMouseDown, location: palette.convert(.init(x: 5, y: 5), to: nil),
                modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
                eventNumber: 1, clickCount: 1, pressure: 1))
        palette.mouseDown(with: event)
        #expect(palette.isHidden && chosen.isEmpty)
        #expect(other.currentEditor() === window.firstResponder)
        palette.present(actions, query: "files")
        #expect(palette.results.count == 1)
        let row = try #require(palette.list.row(for: 6))
        #expect(row.accessibilityPerformPress())
        #expect(palette.isHidden && chosen == [6])
        #expect(other.currentEditor() === window.firstResponder)
    }
}
