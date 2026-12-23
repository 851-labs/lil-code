import AppKit
import Testing

@testable import LilCodeUI

@MainActor
struct NavigationListTests {
    typealias Item = NavigationItem<Int>
    typealias List = NavigationList<Int>

    private func scene() -> (NSWindow, List) {
        _ = NSApplication.shared
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 254, height: 330),
            styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let pane = MaterialPane()
        window.contentView = pane
        let list = List("Entries")
        pane.content.addSubview(list)
        list.frame = pane.bounds
        window.layoutIfNeeded()
        return (window, list)
    }

    @Test func sidebarGuttersScrollWithRowsAndPagingAccountsForTheToolbar() throws {
        let (window, list) = scene()
        defer { window.close() }
        let pane = try #require(window.contentView as? MaterialPane)
        pane.layoutSidebar(list, below: 60)
        list.apply((0..<100).map { Item($0, "Row \($0)", height: 30) }, selected: 0)
        window.layoutIfNeeded()
        #expect(list.rect(for: 0)?.minY == 60)
        #expect(list.scrollerInsets.top == 60)
        let page = try #require(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                windowNumber: window.windowNumber, context: nil, characters: "", charactersIgnoringModifiers: "",
                isARepeat: false, keyCode: 121))
        list.keyDown(with: page)
        #expect(list.selectedID == 9)
        list.reveal(99)
        let last = try #require(list.rect(for: 99))
        #expect(list.documentVisibleRect.maxY == last.maxY + 10)
        #expect(list.verticalScroller?.doubleValue == 1)
        list.reveal(11)
        let rect = try #require(list.rect(for: 11))
        #expect(rect.minY == list.documentVisibleRect.minY + 60)
        #expect(list.row(for: 9) != nil)
        list.reveal(0)
        #expect(list.documentVisibleRect.minY == 0)
    }

    @Test func liveRowsReverseInPlaceAndReduceMotionFinishesImmediately() throws {
        let (window, list) = scene()
        defer { window.close() }
        var group = Item(0, "Projects", role: .heading, height: 32)
        group.expanded = true
        let open = [group, Item(1, "Folder", symbol: "folder"), Item(2, "Next")]
        group.expanded = false
        let closed = [group, open[2]]
        list.apply(open, selected: 1)
        let first = try #require(list.row(for: 1))
        let next = try #require(list.row(for: 2))
        #expect(next.frame.minY == 59)
        list.update(closed, selected: nil, reveal: nil, at: 0)
        list.advance(to: 0.045, reduceMotion: false)
        let middle = next.frame
        let opacity = first.alphaValue
        #expect(first.superview === list.documentView)
        #expect(first.hitTest(first.frame.origin) == nil)
        #expect(middle.minY > 32 && middle.minY < 59)
        #expect(opacity > 0 && opacity < 1)
        list.update(open, selected: 1, reveal: nil, at: 0.045)
        #expect(list.row(for: 1) === first && first.alphaValue == opacity)
        #expect(next.frame == middle)
        list.advance(to: 0.06, reduceMotion: true)
        #expect(next.frame.minY == 59 && first.alphaValue == 1)
        list.update(closed, selected: nil, reveal: nil, at: 1)
        list.animationsEnabled = false
        #expect(next.frame.minY == 32 && first.superview == nil)
        #expect(!window.isVisible)
    }

    @Test(arguments: [60, 120]) func disclosureRespondsInTheClickFrame(rate: Int) throws {
        let (window, list) = scene()
        defer { window.close() }
        var heading = Item(0, "Threads", role: .heading, height: 32)
        heading.expanded = false
        list.apply([heading, Item(2, "Next")], selected: 2, animated: false)
        let next = try #require(list.row(for: 2))
        let origin = next.frame.minY
        heading.title = "Projects"
        heading.expanded = true
        list.update(
            [heading, Item(1, "New row"), Item(2, "Next")], selected: 2, reveal: nil, at: 0, framesPerSecond: rate)
        let label = try #require(
            list.row(for: 0)?.subviews.compactMap { $0 as? NSTextField }.first { $0.stringValue == "Projects" })
        #expect(label.layer?.animation(forKey: "content") == nil)
        let firstFrame = next.frame.minY
        #expect(firstFrame > origin && firstFrame < origin + 27)
        list.advance(to: 1 / Double(rate), reduceMotion: false)
        #expect(next.frame.minY > firstFrame)
        list.advance(to: 2 / Double(rate), reduceMotion: true)
        #expect(next.frame.minY == origin + 27 && list.selectedID == 2)
    }

    @Test func recycledSidebarControlsForgetThePreviousItem() throws {
        let (window, list) = scene()
        defer { window.close() }
        var item = Item(1, "Previous", symbol: "folder")
        item.expanded = true
        item.toolTip = "Old folder"
        item.subtitle = "Old subtitle"
        item.actions = [NavigationAction("pin", "Pin")]
        var next = Item(2, "Current")
        next.actions = [NavigationAction("archivebox", "Archive")]
        var invocations = [Int]()
        list.onAction = { id, _ in invocations.append(id) }
        list.onSelect = { id, _ in invocations.append(id) }
        list.onDisclosure = { invocations.append($0) }
        list.onDrag = { id, _ in invocations.append(id) }
        list.apply([item], selected: 1)
        let old = try #require(list.row(for: 1))
        let previousActions = old.accessibilityCustomActions() ?? []
        #expect(previousActions.count == 2)
        old.setHovered(true)
        list.apply([], selected: nil)
        #expect(old.superview == nil && old.beginDrag == nil)
        #expect(!old.accessibilityPerformPress())
        #expect(old.accessibilityCustomActions()?.isEmpty == true)
        #expect(old.icon.image == nil && old.toolTip == nil)
        #expect(old.subviews.compactMap { $0 as? NSTextField }.allSatisfy { $0.stringValue.isEmpty })
        list.onDrag = nil
        list.apply([next], selected: nil)
        let current = try #require(list.row(for: 2))
        #expect(current === old && list.row(for: 1) == nil)
        #expect(current.accessibilityLabel() == "Current" && current.beginDrag == nil)
        #expect(!current.isAccessibilitySelected() && !current.isAccessibilityExpanded())
        for action in previousActions { #expect(action.handler?() == false) }
        #expect(invocations.isEmpty)
        #expect(current.accessibilityPerformPress())
        #expect(current.accessibilityCustomActions()?.first?.handler?() == true)
        #expect(invocations == [2, 2])
    }

    @Test func scrollingDuringASidebarPressCannotTransferTheRelease() throws {
        let (window, list) = scene()
        defer { window.close() }
        var ids = [Int]()
        list.onDrag = { id, _ in ids.append(id) }
        list.onSelect = { id, _ in ids.append(id) }
        list.apply([Item(1, "Previous")], selected: nil)
        let old = try #require(list.row(for: 1))
        old.layoutSubtreeIfNeeded()
        let button = try #require(old.hitTest(.init(x: 120, y: 12)) as? NSButton)
        let point = button.convert(.init(x: 100, y: 12), to: nil)
        func event(_ type: NSEvent.EventType) throws -> NSEvent {
            try #require(
                NSEvent.mouseEvent(
                    with: type, location: point, modifierFlags: [],
                    timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        }
        button.mouseDown(with: try event(.leftMouseDown))
        list.apply([Item(2, "Current")], selected: nil, animated: false)
        #expect(old.superview == nil && list.row(for: 2) !== old)
        button.mouseUp(with: try event(.leftMouseUp))
        #expect(ids.isEmpty && list.selectedID == nil)
    }

    @Test func largeListRevealsItemsAndAnchorsScrolledContent() throws {
        let (window, list) = scene()
        defer { window.close() }
        let items = (0..<500).map { Item($0, "Row \($0)") }
        list.apply(items, selected: 499, reveal: 499)
        #expect(list.documentView!.subviews.count < 24)
        #expect(list.row(for: 0) == nil)
        let tail = try #require(list.row(for: 499))
        #expect(list.documentVisibleRect.contains(tail.frame))
        list.reveal(100)
        let row = try #require(list.row(for: 100))
        let baseline = row.convert(row.bounds, to: list).minY
        list.update(Array(items.dropFirst(80)), selected: 499, reveal: nil, at: 0)
        for t in stride(from: 0.0, to: 0.25, by: 1.0 / 120) {
            list.advance(to: t, reduceMotion: false)
            #expect(list.row(for: 100) === row)
            #expect(abs(row.convert(row.bounds, to: list).minY - baseline) <= 1)
        }
        #expect(list.documentView!.subviews.count < 24)
        list.apply([], selected: nil)
        #expect(list.documentView?.subviews.isEmpty == true)
        #expect(list.documentVisibleRect.minY == 0)
    }

    @Test func refreshingRowDetailsPreservesSelectionScrollAndFocus() throws {
        let (window, list) = scene()
        defer { window.close() }
        var items = (0..<100).map { Item($0, "Row \($0)") }
        items[80].detail = "Idle"
        var selected: Int?
        list.onSelect = { id, _ in selected = id }
        list.apply(items, selected: nil, animated: false)
        list.reveal(80)
        let row = try #require(list.row(for: 80))
        #expect(list.documentVisibleRect.contains(row.frame))
        #expect(row.accessibilityPerformPress())
        #expect(selected == 80 && list.selectedID == 80)
        #expect(window.firstResponder === list)
        let offset = list.documentVisibleRect.minY
        #expect(offset > 0)
        let labels = row.subviews.compactMap { $0 as? NSTextField }
        let detail = try #require(labels.first { $0.stringValue == "Idle" })

        items[80].detail = "Running"
        list.apply(items, selected: selected, animated: false)
        window.layoutIfNeeded()
        #expect(list.row(for: 80) === row)
        #expect(detail.stringValue == "Running" && !detail.isHidden)
        #expect(list.selectedID == 80 && row.isAccessibilitySelected())
        #expect(list.documentVisibleRect.minY == offset)
        #expect(window.firstResponder === list)
    }

    @Test func foldingLargeGroupsUsesOnlyOneClippedRowAndKeepsVirtualization() throws {
        let (window, list) = scene()
        defer { window.close() }
        let items = (0..<500).map { Item($0, "Row \($0)", symbol: "folder") }
        let folded = [items[0], items[499]]
        list.apply(folded, selected: 0)
        for round in 0..<4 {
            let start = Double(round)
            let rows = round.isMultiple(of: 2) ? items : folded
            list.update(rows, selected: 0, reveal: nil, at: start)
            for tick in 0...27 {
                list.advance(to: start + Double(tick) / 120, reduceMotion: false)
                let mounted = list.documentView!.subviews
                #expect(mounted.count < 24)
                if round == 0 && tick == 1 {
                    #expect(mounted.count < 8)
                    #expect(list.row(for: 499) != nil)
                }
                #expect(mounted.filter { $0.frame.height != 27 }.count <= 1)
            }
        }
        #expect(list.documentView?.subviews.count == 2)
    }

    @Test func accessibilityFollowsReorderingAndReachesUnloadedItems() throws {
        let (window, list) = scene()
        defer { window.close() }
        let items = (0..<80).map { Item($0, "Row \($0)") }
        list.apply(items, selected: 2)
        var sorted = items
        sorted.insert(sorted.remove(at: 3), at: 0)
        list.apply(sorted, selected: 1)
        let rows = try #require(list.accessibilityChildren())
        #expect(rows.count == 80)
        #expect(rows[0] as? NavigationRow<Int> === list.row(for: 3))
        #expect(list.accessibilitySelectedChildren()?.first as? NavigationRow<Int> === list.row(for: 1))
        #expect(list.accessibilityVisibleChildren()?.first as? NavigationRow<Int> === list.row(for: 3))
        #expect(list.row(for: 3)?.accessibilityChildren()?.isEmpty == true)
        #expect(list.row(for: 79) == nil)
        let last = try #require(rows.last as? NSAccessibilityElement)
        #expect(last.accessibilityLabel() == "Row 79")
        #expect(last.accessibilityPerformPress())
        #expect(list.selectedID == 79 && list.row(for: 79) != nil)
        #expect(list.documentView!.subviews.count < 24)
    }

    @Test func selectionAndHoverChangeBothRowFillsImmediatelyDuringAnimatedUpdates() throws {
        let (window, list) = scene()
        defer { window.close() }
        let items = [Item(0, "General", height: 32), Item(1, "Accounts", height: 32)]
        list.apply(items, selected: 0)
        let first = try #require(list.row(for: 0)?.highlight.layer)
        let row = try #require(list.row(for: 1))
        let layer = try #require(row.highlight.layer)
        row.layoutSubtreeIfNeeded()
        for tick in 0..<24 {
            list.update(items, selected: tick % 3 == 1 ? 1 : 0, reveal: nil, at: Double(tick) / 120)
            // Keyboard selection changes both rows without moving the pointer.
            #expect(first.animationKeys()?.isEmpty != false)
            #expect(layer.animationKeys()?.isEmpty != false)
            row.setHovered(tick.isMultiple(of: 2))
            #expect(row.highlight.layer === layer)
            #expect(layer.masksToBounds && layer.cornerRadius == 8 && layer.cornerCurve == .continuous)
            #expect(layer.animationKeys()?.isEmpty != false)
            let color = try #require(layer.backgroundColor)
            let expected: NSColor =
                tick % 3 == 1 ? .systemFill : tick.isMultiple(of: 2) ? .tertiarySystemFill : .clear
            row.effectiveAppearance.performAsCurrentDrawingAppearance {
                #expect(color == expected.cgColor)
            }
        }
        list.apply(items, selected: 1, animated: false)
        #expect(layer.animationKeys()?.isEmpty != false)
        #expect(row.accessibilityLabel() == "Accounts")
        #expect(row.subviews.allSatisfy { $0.toolTip == nil })
    }

    @Test func verticalArrowsVisitFoldersWithoutOpeningThemOrChangingTheSelectedChild() throws {
        let (window, list) = scene()
        defer { window.close() }
        var folder = Item(1, "Projects", role: .group)
        folder.expanded = true
        var notes = Item(2, "Notes")
        notes.parent = folder.id
        var calendar = Item(3, "Calendar")
        calendar.parent = folder.id
        var selected = calendar.id
        var selections = [Int]()
        func show(_ list: List) {
            var rows = [Item(0, "Folders", role: .heading), folder]
            if folder.expanded == true { rows += [notes, calendar] }
            list.apply(rows + [Item(4, "Archive")], selected: selected, animated: false)
        }
        list.onSelect = { id, _ in
            selected = id
            selections.append(id)
        }
        list.onDisclosure = { [weak list] id in
            #expect(id == folder.id)
            folder.expanded?.toggle()
            if let list { show(list) }
        }
        show(list)
        window.makeFirstResponder(list)
        func press(_ code: UInt16, _ title: String) throws {
            let event = try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                    windowNumber: window.windowNumber, context: nil, characters: "",
                    charactersIgnoringModifiers: "", isARepeat: false, keyCode: code))
            list.keyDown(with: event)
            let row = try #require(list.accessibilitySelectedChildren()?.first as? NavigationRow<Int>)
            #expect(row.accessibilityLabel() == title)
            #expect(row.isAccessibilitySelected())
        }
        try press(126, "Notes")
        try press(126, "Projects")
        try press(126, "Projects")
        #expect(folder.expanded == true && selections == [2] && list.selectedID == 2)
        try press(123, "Projects")
        #expect(folder.expanded == false)
        try press(124, "Projects")
        #expect(folder.expanded == true)
        try press(125, "Notes")
        try press(123, "Projects")
        try press(36, "Projects")
        try press(125, "Archive")
        try press(126, "Projects")
        #expect(folder.expanded == false && selections == [2, 2, 4])
    }

    @Test func disclosureSelectionAndCustomActionsAreIndependent() throws {
        let (window, list) = scene()
        defer { window.close() }
        var item = Item(0, "Thread", symbol: "folder")
        item.expanded = true
        item.indentation = 14
        item.actions = [NavigationAction("pin", "Pin")]
        var child = Item(1, "Here")
        child.parent = item.id
        var disclosures = [Int]()
        var actions = [Int]()
        var selected = [Int]()
        list.onDisclosure = { disclosures.append($0) }
        list.onAction = { id, _ in actions.append(id) }
        list.onSelect = { id, _ in selected.append(id) }
        list.apply([item, child], selected: 0)
        let row = try #require(list.row(for: 0))
        row.setHovered(true)
        row.layoutSubtreeIfNeeded()
        func click(_ x: CGFloat) throws {
            let button = try #require(row.hitTest(CGPoint(x: x, y: 13)) as? NSButton)
            button.performClick(nil)
        }
        try click(21)
        try click(112)
        try click(224)
        #expect(disclosures == [0] && selected == [0] && actions == [0])
        #expect(row.accessibilityLabel() == item.title)
        #expect(row.accessibilityCustomActions()?.count == 2)
        let action = try #require(row.hitTest(CGPoint(x: 224, y: 13)) as? NSButton)
        list.rowActionsEnabled = false
        #expect(row.accessibilityCustomActions()?.count == 1 && action.isHidden)
        action.performClick(nil)
        #expect(actions == [0] && list.row(for: 0) === row)
        list.rowActionsEnabled = true
        #expect(row.accessibilityCustomActions()?.count == 2 && !action.isHidden)
        #expect(row.accessibilityPerformPress() && selected == [0, 0])
        #expect(list.accessibilityRole() == .list)
        #expect(list.row(for: child.id)?.toolTip == nil)
        let arrow = try #require(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                windowNumber: window.windowNumber,
                context: nil, characters: "\u{f701}", charactersIgnoringModifiers: "\u{f701}",
                isARepeat: false, keyCode: 125))
        list.keyDown(with: arrow)
        #expect(selected.last == 1 && list.selectedID == 1)
        #expect(window.firstResponder === list)
    }

    @Test func optionalDragThresholdDoesNotSelectTheSourceOrChangeNormalClicks() throws {
        let (window, list) = scene()
        defer { window.close() }
        var pressed: [Int] = []
        var dragged: [Int] = []
        list.onSelect = { id, _ in pressed.append(id) }
        list.onDrag = { id, _ in dragged.append(id) }
        list.apply([Item(0, "A"), Item(1, "B")], selected: 1)
        let row = try #require(list.row(for: 0))
        row.layoutSubtreeIfNeeded()
        let button = try #require(row.hitTest(.init(x: 120, y: 12)) as? NSButton)
        func event(_ type: NSEvent.EventType, dx: CGFloat = 0) throws -> NSEvent {
            let point = button.convert(.init(x: button.bounds.midX + dx, y: button.bounds.midY), to: nil)
            return try #require(
                NSEvent.mouseEvent(
                    with: type, location: point, modifierFlags: [],
                    timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                    context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        }
        button.mouseDown(with: try event(.leftMouseDown))
        button.mouseDragged(with: try event(.leftMouseDragged, dx: 2))
        button.mouseDragged(with: try event(.leftMouseDragged, dx: 6))
        button.mouseDragged(with: try event(.leftMouseDragged, dx: 9))
        button.mouseUp(with: try event(.leftMouseUp))
        #expect(dragged == [0] && pressed.isEmpty && list.selectedID == 1)
        button.mouseDown(with: try event(.leftMouseDown))
        button.mouseDragged(with: try event(.leftMouseDragged, dx: 1))
        button.mouseUp(with: try event(.leftMouseUp, dx: 1))
        #expect(pressed == [0] && dragged == [0] && list.selectedID == 0)
        button.mouseDown(with: try event(.leftMouseDown))
        button.mouseUp(with: try event(.leftMouseUp, dx: 320))
        #expect(pressed == [0])
    }
}
