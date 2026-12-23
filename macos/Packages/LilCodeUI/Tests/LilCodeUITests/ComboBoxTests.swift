import AppKit
import Testing

@testable import LilCodeUI

@MainActor
struct ComboBoxTests {
    private let options = [
        ComboOption("a", "Main", symbol: "folder", detail: "Café", section: "Branches", keywords: "default"),
        ComboOption("b", "Release", section: "Branches"),
        ComboOption("c", "Main", section: "Worktrees"),
    ]

    private func host(_ panel: ComboPanel, size: NSSize = .init(width: 320, height: 240)) -> NSWindow {
        let window = NSWindow(
            contentRect: .init(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = panel
        window.layoutIfNeeded()
        panel.focusSearch()
        return window
    }

    @Test func filteredControlsReturnWithTheNewCheckmarkAndAction() throws {
        _ = NSApplication.shared
        let panel = ComboPanel(placeholder: "Choose project")
        panel.update(options, selected: "a")
        let window = host(panel)
        defer { window.close() }
        let prior = try #require(panel.list.row(for: .option("c")))
        var presses = [String]()
        panel.onSelect = { presses.append($0) }
        panel.query = "Release"
        #expect(!prior.accessibilityPerformPress())
        #expect(!prior.isAccessibilityElement() && prior.isHidden)
        panel.update([ComboOption("new", "New project", symbol: "folder", detail: "This Mac")], selected: "new")
        panel.reset()
        window.layoutIfNeeded()
        let fresh = try #require(panel.list.row(for: .option("new")))
        #expect(fresh.accessibilityLabel() == "New project, This Mac, Current value")
        #expect(
            fresh.subviews.compactMap { $0 as? NSImageView }.contains {
                $0 !== fresh.icon && !$0.isHidden && $0.image != nil
            })
        #expect(fresh.accessibilityPerformPress())
        #expect(presses == ["new"])
    }

    @Test func selectionUsesIDsAndLeavesTheDisplayIndependent() throws {
        _ = NSApplication.shared
        let box = ComboBox("Branch", placeholder: "Search branches…")
        var selections = [String]()
        box.onSelect = { selections.append($0) }
        box.update(options, selected: "a")
        #expect(box.showsBorderOnlyWhileMouseInside)
        #expect(box.image != nil && box.imagePosition == .imageLeading)
        #expect(box.title == "Main" && box.selectedID == "a")
        box.title = "M"
        box.image = nil
        #expect(box.options == options && box.imagePosition == .noImage)
        let panel = box.panel
        let window = host(panel)
        defer { window.close() }
        #expect(panel.list.items.filter { $0.role == .heading }.map(\.title) == ["Branches", "Worktrees"])
        #expect(panel.list.items.filter { $0.trailingSymbol == "checkmark" }.map(\.id) == [.option("a")])
        let heading = try #require(panel.list.row(for: .heading("a")))
        #expect(!heading.accessibilityPerformPress())
        let row = try #require(panel.list.row(for: .option("c")))
        #expect(row.accessibilityPerformPress())
        #expect(selections == ["c"])
        box.update(options, selected: "gone")
        #expect(box.selectedID == nil && box.title == "Branch")
        #expect(panel.list.items.allSatisfy { $0.trailingSymbol.isEmpty })
        box.choose("gone")
        box.isEnabled = false
        box.choose("a")
        #expect(selections == ["c"])
    }

    @Test func nativeSearchAndKeyboardDoNotCommitMarkedText() throws {
        _ = NSApplication.shared
        let panel = ComboPanel(placeholder: "Search branches or worktrees…")
        panel.update(options, selected: "c")
        var selections = [String]()
        var dismissed = false
        panel.onSelect = { selections.append($0) }
        panel.onDismiss = { dismissed = true }
        let window = host(panel)
        defer { window.close() }
        let editor = try #require(panel.field.currentEditor() as? NSTextView)
        #expect(editor === window.firstResponder)
        #expect(panel.field.focusRingType == .none && panel.field.isBezeled)
        #expect(panel.fill == .clear && panel.surface.contents.fill == .clear)
        #expect(panel.surface.panel.frame == panel.bounds)
        #expect(panel.field.isDescendant(of: panel.surface.panel))
        #expect(panel.list.isDescendant(of: panel.surface.panel) && !panel.list.drawsBackground)
        if #available(macOS 26, *) {
            let glass = try #require(panel.surface.panel as? NSGlassEffectView)
            #expect(glass.contentView === panel.surface.contents)
            #expect(glass.cornerRadius == panel.field.frame.midY)
        } else {
            let effect = try #require(panel.surface.panel as? NSVisualEffectView)
            #expect(effect.material == .popover && effect.blendingMode == .withinWindow)
        }
        #expect((panel.field.cell as? NSSearchFieldCell)?.searchButtonCell != nil)
        #expect(panel.list.selectedID == .option("c"))
        let frame = panel.field.frame
        let size = panel.intrinsicContentSize
        editor.insertText("default CAFE", replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(panel.list.selectedID == .option("a"))
        #expect(panel.list.items.count == 2)
        panel.query = "work main"
        #expect(panel.list.selectedID == .option("c"))
        panel.query = "unknown"
        #expect(panel.list.isHidden && panel.list.items.isEmpty)
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(selections.isEmpty)
        panel.query = "main"
        window.layoutIfNeeded()
        #expect(panel.field.frame == frame && panel.intrinsicContentSize == size)
        editor.doCommand(by: #selector(NSResponder.moveDown(_:)))
        #expect(panel.list.selectedID == .option("c"))
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(selections == ["c"])
        editor.setMarkedText(
            "も", selectedRange: NSRange(location: 1, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(editor.hasMarkedText())
        for command in [
            #selector(NSResponder.cancelOperation(_:)), #selector(NSResponder.insertNewline(_:)),
            #selector(NSResponder.moveUp(_:)),
        ] {
            #expect(!panel.control(panel.field, textView: editor, doCommandBy: command))
        }
        #expect(!dismissed && selections == ["c"])
        editor.unmarkText()
        editor.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        #expect(dismissed)
        #expect(!window.isVisible)
    }

    @Test func menuPointerSkipsHeadingsAndKeepsTheCheckedValueUntilReturn() throws {
        _ = NSApplication.shared
        let panel = ComboPanel(placeholder: "Search branches…")
        panel.update(options, selected: "a")
        var chosen = [String]()
        panel.onSelect = { chosen.append($0) }
        let window = host(panel)
        defer { window.close() }
        let editor = try #require(panel.field.currentEditor() as? NSTextView)
        let first = try #require(panel.list.row(for: .option("a")))
        let next = try #require(panel.list.row(for: .option("b")))
        let header = try #require(panel.list.row(for: .heading("a")))
        let check = try #require(
            first.subviews.compactMap { $0 as? NSImageView }.first { !$0.isHidden && $0 !== first.icon })
        #expect(check.contentTintColor == .selectedMenuItemTextColor)
        func point(_ row: NSView) throws {
            let e = try #require(
                NSEvent.mouseEvent(
                    with: .mouseMoved,
                    location: row.convert(.init(x: 60, y: 11), to: nil),
                    modifierFlags: [], timestamp: 1, windowNumber: window.windowNumber,
                    context: nil, eventNumber: 1, clickCount: 0, pressure: 0))
            row.mouseMoved(with: e)
        }
        try point(header)
        #expect(panel.list.selectedID == .option("a"))
        try point(next)
        #expect(panel.list.selectedID == .option("b") && chosen.isEmpty)
        next.effectiveAppearance.performAsCurrentDrawingAppearance {
            #expect(next.highlight.layer?.backgroundColor == NSColor.controlAccentColor.cgColor)
        }
        #expect(!check.isHidden && check.contentTintColor == .secondaryLabelColor)
        #expect(editor === window.firstResponder && panel.list.frame.maxY == panel.bounds.maxY)
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(chosen == ["b"])
    }

    @Test func compactMenuFitsItsContentAndShowsWholeRows() throws {
        _ = NSApplication.shared
        let panel = ComboPanel(placeholder: "Search hosts…")
        panel.update(options, selected: "a")
        let compact = panel.intrinsicContentSize
        #expect(compact.width == 194)
        let window = host(panel, size: compact)
        defer { window.close() }
        #expect(panel.field.frame.minX == panel.list.style.inset)
        #expect(panel.field.frame.height == ceil(panel.field.fittingSize.height))
        #expect(panel.list.items.allSatisfy { $0.height == 28 })
        let last = try #require(panel.list.rect(for: .option("c")))
        #expect(panel.list.documentVisibleRect.maxY == last.maxY + panel.list.bottomPadding)
        let medium = ComboOption("b", "feature/searchable-pickers", symbol: "arrow.triangle.branch")
        panel.update([medium], selected: "b")
        let branch = panel.intrinsicContentSize
        #expect(branch.width > compact.width && branch.width < 300)
        #expect(branch.height < compact.height)
        panel.update([medium], selected: nil)
        #expect(panel.intrinsicContentSize == branch)
        let long = String(repeating: "very-long-path/", count: 8) + "end"
        panel.update((0..<40).map { ComboOption("\($0)", long + "\($0)") }, selected: "0")
        #expect(panel.intrinsicContentSize.width == 300)
        #expect(panel.list.items.allSatisfy { $0.truncatesMiddle })
        let viewport = CGRect(x: 0, y: 0, width: 212, height: 225)
        let anchor = CGRect(x: 32, y: 8, width: 64, height: 26)
        let frame = try #require(
            Popper.Placement().frame(relativeTo: anchor, in: viewport, sizeThatFits: panel.sizeFitting))
        #expect(frame.minX == 8 && frame.minY == anchor.maxY + 4)
        let small = frame.size
        window.setContentSize(small)
        window.layoutIfNeeded()
        #expect(small.width <= 196 && small.height <= 179)
        #expect(
            (panel.list.contentSize.height - panel.list.bottomPadding).truncatingRemainder(dividingBy: 28) == 0)
        #expect(panel.list.contentSize.height >= 28)
        panel.query = "no match"
        #expect(panel.intrinsicContentSize.width == 300)
    }

    @Test func menuOnlyBouncesWhenTheResultsOverflow() throws {
        _ = NSApplication.shared
        let panel = ComboPanel(placeholder: "Search branches…")
        panel.update(options, selected: "c")
        let size = panel.intrinsicContentSize
        let window = host(panel, size: size)
        defer { window.close() }
        let list = panel.list
        #expect(list.horizontalScrollElasticity == .none && list.verticalScrollElasticity == .none)
        window.setContentSize(NSSize(width: size.width, height: size.height - list.verticalLineScroll))
        window.layoutIfNeeded()
        #expect(list.verticalScrollElasticity == .automatic && list.horizontalScrollElasticity == .none)
        #expect(list.documentVisibleRect.minY > 0)
        panel.query = "Worktrees"
        #expect(list.verticalScrollElasticity == .none && list.documentVisibleRect.minY == 0)
        panel.query = ""
        #expect(list.verticalScrollElasticity == .automatic && list.documentVisibleRect.minY > 0)
        window.setContentSize(size)
        window.layoutIfNeeded()
        #expect(list.verticalScrollElasticity == .none && list.documentVisibleRect.minY == 0)
    }

    @Test func lastHighlightFollowsTheLowerCornersOfTheMenu() throws {
        _ = NSApplication.shared
        let panel = ComboPanel(placeholder: "Search branches…")
        panel.update(options, selected: "c")
        let size = panel.intrinsicContentSize
        let window = host(panel, size: size)
        defer { window.close() }
        let list = panel.list
        let first = try #require(list.row(for: .option("a")))
        #expect(first.highlight.layer?.mask == nil)
        func checkCorners() throws {
            window.layoutIfNeeded()
            let last = try #require(list.row(for: .option("c")))
            let rect = last.highlight.convert(last.highlight.bounds, to: panel)
            let inset = list.style.inset
            #expect(rect.minX == inset && panel.bounds.maxX - rect.maxX == inset)
            #expect(panel.bounds.maxY - rect.maxY == inset)
            let layer = try #require(last.highlight.layer)
            let mask = try #require(layer.mask)
            #expect(layer.cornerRadius == first.highlight.layer?.cornerRadius)
            #expect(mask.frame == last.highlight.bounds)
            #expect(mask.maskedCorners == [.layerMinXMinYCorner, .layerMaxXMinYCorner])
            #expect(mask.cornerRadius + inset == panel.field.frame.midY)
        }
        try checkCorners()
        panel.query = "Worktrees"
        window.layoutIfNeeded()
        #expect(list.row(for: .option("c"))?.highlight.layer?.mask == nil)
        panel.query = ""
        window.setContentSize(NSSize(width: size.width + 40, height: size.height - list.verticalLineScroll))
        try checkCorners()
    }

    @Test func embeddedResultsPassScrollGesturesToThePageWhenAllChoicesFit() throws {
        final class Page: NSScrollView {
            var gestures = 0
            override func scrollWheel(with event: NSEvent) { gestures += 1 }
        }

        _ = NSApplication.shared
        let panel = ComboPanel(placeholder: "Search branches…")
        panel.update(options, selected: "a")
        let page = Page(frame: CGRect(x: 0, y: 0, width: 440, height: 360))
        let document = Surface()
        document.place(0, 0, 440, 720)
        page.documentView = document
        let preview = scrollView(panel)
        document.addSubview(preview)
        preview.frame = CGRect(origin: .zero, size: panel.intrinsicContentSize)
        panel.frame = preview.bounds
        page.layoutSubtreeIfNeeded()

        let delta = try #require(
            CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: -60, wheel2: 0, wheel3: 0))
        let event = try #require(NSEvent(cgEvent: delta))
        panel.list.scrollWheel(with: event)
        #expect(page.gestures == 1)

        panel.update((0..<30).map { ComboOption("\($0)", "Item \($0)") }, selected: "0")
        panel.list.scrollWheel(with: event)
        #expect(page.gestures == 1)
        panel.query = "Item 28"
        panel.list.scrollWheel(with: event)
        #expect(page.gestures == 2)

        preview.setFrameSize(NSSize(width: panel.bounds.width, height: 90))
        preview.layoutSubtreeIfNeeded()
        panel.list.scrollWheel(with: event)
        #expect(page.gestures == 2)
    }

    @Test func searchScrollsToTheActiveRowAndKeepsTheHighlightAcrossRefresh() throws {
        _ = NSApplication.shared
        let panel = ComboPanel(placeholder: "Search models…")
        let choices = (0..<150).map { ComboOption("id\($0)", "Item \($0)", section: "Models") }
        panel.update(choices, selected: "id149")
        let size = panel.sizeFitting(NSSize(width: 209, height: 164))
        #expect(size.width <= 209 && size.height <= 164)
        let window = host(panel, size: size)
        defer { window.close() }
        let editor = try #require(panel.field.currentEditor() as? NSTextView)
        let last = try #require(panel.list.rect(for: .option("id149")))
        #expect(panel.list.documentVisibleRect.contains(last))
        #expect(panel.list.documentVisibleRect.maxY - last.maxY == panel.list.bottomPadding)
        #expect(panel.list.row(for: .option("id0")) == nil)
        editor.doCommand(by: #selector(NSResponder.moveDown(_:)))
        #expect(panel.list.selectedID == .option("id0"))
        #expect(panel.list.documentVisibleRect.minY == 0)
        panel.query = "item 1"
        editor.doCommand(by: #selector(NSResponder.moveDown(_:)))
        #expect(panel.list.selectedID == .option("id10"))
        panel.update(choices.reversed(), selected: "id11")
        #expect(panel.list.selectedID == .option("id10"))
        panel.reset()
        #expect(panel.query.isEmpty && panel.list.selectedID == .option("id11"))
    }
}
