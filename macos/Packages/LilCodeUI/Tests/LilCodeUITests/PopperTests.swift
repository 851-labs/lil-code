import AppKit
import Testing

@testable import LilCodeUI

@MainActor
struct PopperTests {
    private let viewport = CGRect(x: 12, y: 20, width: 620, height: 480)
    private let anchor = CGRect(x: 260, y: 220, width: 90, height: 26)
    private let menu = CGSize(width: 204, height: 120)

    @Test func alignmentFollowsTheTriggerAndLayoutDirection() throws {
        for (alignment, ltr, rtl) in [
            (Popper.Alignment.leading, anchor.minX, anchor.maxX - menu.width),
            (.center, anchor.midX - menu.width / 2, anchor.midX - menu.width / 2),
            (.trailing, anchor.maxX - menu.width, anchor.minX),
        ] {
            for (direction, x) in [(NSUserInterfaceLayoutDirection.leftToRight, ltr), (.rightToLeft, rtl)] {
                let below = Popper.Placement(alignment: alignment)
                let above = Popper.Placement(side: .above, alignment: alignment, gap: 6)
                let first = try #require(
                    below.frame(relativeTo: anchor, in: viewport, direction: direction) { _ in menu })
                let second = try #require(
                    above.frame(relativeTo: anchor, in: viewport, direction: direction) { _ in menu })
                #expect(first.minX == x && second.minX == x)
                #expect(first.maxY == anchor.minY - 4)
                #expect(second.minY == anchor.maxY + 6)
                #expect(first.size == menu && second.size == menu)
            }
        }
    }

    @Test func collisionsShiftAtBothEdgesAndFlipToTheRoomierSide() throws {
        let corner = CGRect(x: viewport.maxX - 60, y: viewport.minY + 10, width: 60, height: 26)
        let right = try #require(Popper.Placement().frame(relativeTo: corner, in: viewport) { _ in menu })
        #expect(right.maxX == viewport.maxX - 8)
        #expect(right.minY == corner.maxY + 4 && right.size == menu)

        let opposite = CGRect(x: viewport.minX + 5, y: viewport.maxY - 40, width: 48, height: 26)
        let align = Popper.Placement(side: .above, alignment: .trailing, gap: 3, inset: 10)
        let left = try #require(align.frame(relativeTo: opposite, in: viewport) { _ in menu })
        #expect(left.minX == viewport.minX + 10 && left.maxY == opposite.minY - 3)

        let menuTooLarge = CGSize(width: 900, height: 800)
        let large = try #require(Popper.Placement().frame(relativeTo: anchor, in: viewport) { _ in menuTooLarge })
        #expect(large.width == viewport.width - 16)
        #expect(large.minY == anchor.maxY + 4 && large.maxY == viewport.maxY - 8)
        #expect(Popper.Placement().frame(relativeTo: .zero, in: viewport) { _ in menu } == nil)
        #expect(Popper.Placement().frame(relativeTo: anchor, in: anchor) { _ in menu } == nil)
        #expect(Popper.Placement().frame(relativeTo: anchor, in: viewport) { _ in .zero } == nil)
    }

    private func window(with root: NSView) -> NSWindow {
        _ = NSApplication.shared
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 620, height: 480),
            styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = root
        window.layoutIfNeeded()
        return window
    }

    @Test func genericContentTracksNestedTriggersWithoutUsingTheirClippingBounds() throws {
        _ = NSApplication.shared
        for root in [Surface(), NSView()] as [NSView] {
            let host = window(with: root)
            defer { host.close() }
            let nested = Surface()
            nested.place(195, 190, 96, 34)
            nested.clipsToBounds = true
            let button = NSButton()
            nested.addSubview(button)
            button.place(4, 4, 80, 26)
            root.addSubview(nested)
            let content = NSTextField(labelWithString: "This is wider than the button")
            let popper = Popper(content: content)
            var dismissed = 0
            popper.onDismiss = { dismissed += 1 }
            #expect(popper.present(relativeTo: button))
            #expect(popper.superview === root && popper.window === host)
            let target = button.convert(button.bounds, to: nil)
            let menu = popper.convert(popper.bounds, to: nil)
            #expect(menu.width > nested.frame.width)
            #expect(menu.maxY == target.minY - 4 && menu.minX == target.minX)
            #expect(content.frame == popper.bounds)

            nested.setFrameOrigin(CGPoint(x: 266, y: 140))
            #expect(popper.frame.minX == 270)
            popper.placement.alignment = .trailing
            #expect(popper.frame.maxX == 350)
            nested.isHidden = true
            popper.reposition()
            #expect(!popper.isPresented && dismissed == 1)
            #expect(!popper.present(relativeTo: button))
            popper.dismiss()
            #expect(dismissed == 1)
        }
    }

    @Test func instantOpenAndInterruptibleFadeReleaseInputBeforeRemoval() async throws {
        _ = NSApplication.shared
        let root = Surface()
        let host = window(with: root)
        defer { host.close() }
        let trigger = NSButton()
        let editor = NSSearchField()
        let original = NSTextField()
        root.add(trigger, original)
        trigger.place(80, 62, 90, 28)
        original.place(180, 62, 96, 28)
        host.makeFirstResponder(original)
        let menu = Popper(content: editor, sizeThatFits: { _ in .init(width: 204, height: 56) })
        var closes = 0
        menu.onDismiss = { closes += 1 }
        #expect(menu.present(relativeTo: trigger))
        #expect(menu.alphaValue == 1 && menu.layer?.animation(forKey: "dismiss") == nil)
        host.makeFirstResponder(editor)
        menu.dismiss(animated: true)
        let fade = try #require(menu.layer?.animation(forKey: "dismiss") as? CABasicAnimation)
        #expect(fade.duration == 0.24 && fade.keyPath == "opacity")
        #expect(!menu.isPresented && closes == 1)
        #expect(menu.hitTest(CGPoint(x: menu.frame.midX, y: menu.frame.midY)) == nil)
        #expect(original.currentEditor() === host.firstResponder)
        #expect(menu.accessibilityChildren()?.isEmpty == true)
        #expect(menu.present(relativeTo: trigger))
        #expect(menu.alphaValue == 1 && menu.layer?.animation(forKey: "dismiss") == nil)
        try await Task.sleep(for: .milliseconds(320))
        #expect(menu.isPresented && menu.window === host && closes == 1)
        menu.dismiss(animated: true)
        try await Task.sleep(for: .milliseconds(360))
        #expect(menu.window == nil && closes == 2)
        #expect(menu.present(relativeTo: trigger))
        menu.dismiss(animated: false)
        #expect(menu.superview == nil && closes == 3)
    }

    @Test func comboFiltersInPlaceAndRestoresThePriorEditorOnEscapeOrSelection() throws {
        _ = NSApplication.shared
        let root = Surface()
        let host = window(with: root)
        defer { host.close() }
        let original = NSTextView()
        original.string = "untouched draft"
        let box = ComboBox("Branch", placeholder: "Find…", placement: .init(side: .above))
        root.add(original, box)
        original.place(140, 120, 280, 80)
        box.place(180, 415, 96, 26)
        box.update([ComboOption("one", "One"), ComboOption("two", "Two")], selected: "two")
        var choices = [String]()
        box.onSelect = { choices.append($0) }
        host.makeFirstResponder(original)
        original.setSelectedRange(NSRange(location: 2, length: 3))
        #expect(box.sendAction(box.action, to: box.target))
        let menu = try #require(box.panel.superview as? Popper)
        let editor = try #require(box.panel.field.currentEditor() as? NSTextView)
        #expect(editor === host.firstResponder && box.isAccessibilityExpanded())
        #expect(menu.frame.maxY == box.frame.minY - 4 && menu.frame.minX == box.frame.minX)
        let frame = menu.frame
        editor.insertText("unknown", replacementRange: NSRange(location: NSNotFound, length: 0))
        menu.reposition()
        #expect(box.panel.list.isHidden && menu.frame == frame)
        editor.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        #expect(host.firstResponder === original && !box.isAccessibilityExpanded())
        #expect(original.selectedRange() == NSRange(location: 2, length: 3))
        #expect(choices.isEmpty && !menu.isPresented)

        #expect(box.sendAction(box.action, to: box.target))
        #expect(box.panel.query.isEmpty && box.panel.list.selectedID == .option("two"))
        let second = try #require(box.panel.field.currentEditor() as? NSTextView)
        second.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(choices == ["two"] && original.string == "untouched draft")
        #expect(host.firstResponder === original && box.panel.window == nil)
    }

    @Test func paddingContainsPointerEventsAndKeepsSearchAndOptionsInteractive() throws {
        final class CoveredText: NSTextView {
            var events = [NSEvent.EventType]()
            override func mouseDown(with event: NSEvent) { events.append(event.type) }
            override func mouseDragged(with event: NSEvent) { events.append(event.type) }
            override func mouseUp(with event: NSEvent) { events.append(event.type) }
            override func rightMouseDown(with event: NSEvent) { events.append(event.type) }
            override func otherMouseDown(with event: NSEvent) { events.append(event.type) }
            override func scrollWheel(with event: NSEvent) { events.append(event.type) }
            override func cursorUpdate(with event: NSEvent) { events.append(event.type) }
        }
        let root = Surface()
        let host = window(with: root)
        let previousCursor = NSCursor.current
        defer {
            previousCursor.set()
            host.close()
        }
        let text = CoveredText(frame: root.bounds)
        text.string = "Existing selection"
        text.isEditable = false
        let box = ComboBox("Branch", placeholder: "Find…", placement: .init(side: .above))
        root.add(text, box)
        box.place(170, 400, 100, 26)
        box.update([ComboOption("one", "One"), ComboOption("two", "Two")], selected: "one")
        var chosen: String?
        box.onSelect = { chosen = $0 }
        try #require(box.sendAction(box.action, to: box.target))
        host.layoutIfNeeded()
        let panel = box.panel
        let frame = try #require(root.superview)
        func hit(at point: NSPoint) -> NSView? {
            frame.hitTest(panel.convert(point, to: frame.superview))
        }
        func cursor(at point: NSPoint) -> NSEvent? {
            NSEvent.enterExitEvent(
                with: .cursorUpdate, location: panel.convert(point, to: nil), modifierFlags: [], timestamp: 1,
                windowNumber: host.windowNumber, context: nil, eventNumber: 1, trackingNumber: 0, userData: nil)
        }

        // Use AppKit's actual hit in the gap under the field, then let the
        // responders handle the event. Hit testing alone misses fall-through.
        let gap = NSPoint(x: 9, y: panel.field.frame.maxY + 1)
        let location = panel.convert(gap, to: nil)
        let target = try #require(hit(at: gap))
        #expect(target.isDescendant(of: panel))
        func press(_ type: NSEvent.EventType) -> NSEvent? {
            NSEvent.mouseEvent(
                with: type, location: location, modifierFlags: [], timestamp: 1,
                windowNumber: host.windowNumber, context: nil, eventNumber: 1, clickCount: 2, pressure: 1)
        }
        target.mouseDown(with: try #require(press(.leftMouseDown)))
        target.mouseDragged(with: try #require(press(.leftMouseDragged)))
        target.mouseUp(with: try #require(press(.leftMouseUp)))
        target.rightMouseDown(with: try #require(press(.rightMouseDown)))
        target.otherMouseDown(with: try #require(press(.otherMouseDown)))
        let wheel = try #require(
            CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: 60, wheel2: 0, wheel3: 0))
        let screen = host.convertPoint(toScreen: location)
        wheel.location = NSPoint(x: screen.x, y: try #require(NSScreen.screens.first).frame.height - screen.y)
        target.scrollWheel(with: try #require(NSEvent(cgEvent: wheel)))
        NSCursor.iBeam.set()
        target.cursorUpdate(with: try #require(cursor(at: gap)))
        #expect(text.events.isEmpty)
        #expect(NSCursor.current == .arrow)
        #expect(panel.field.currentEditor() === host.firstResponder && box.isAccessibilityExpanded())
        let field = panel.field.frame
        let fieldCenter = NSPoint(x: field.midX, y: field.midY)
        let fieldHit = try #require(hit(at: fieldCenter))
        #expect(fieldHit.isDescendant(of: panel.field))
        fieldHit.cursorUpdate(with: try #require(cursor(at: fieldCenter)))
        #expect(NSCursor.current == .iBeam)
        let row = try #require(panel.list.row(for: .option("two")))
        let center = row.convert(NSPoint(x: row.bounds.midX, y: row.bounds.midY), to: panel)
        let button = try #require(hit(at: center) as? NSButton)
        try #require(button.sendAction(button.action, to: button.target))
        #expect(chosen == "two" && !box.isAccessibilityExpanded())
        #expect(text.receivesHover(at: location))
    }

    @Test func persistentPickersReopenInPlaceAndLeaveWithTheirControls() async throws {
        _ = NSApplication.shared
        let root = Surface()
        let host = window(with: root)
        defer { host.close() }
        let first = ComboBox("Project", placeholder: "Search…", keepsMenuInWindow: true)
        let second = ComboBox("Branch", placeholder: "Search…", keepsMenuInWindow: true)
        let editor = NSTextView()
        root.add(editor, first, second)
        editor.place(120, 350, 260, 80)
        first.place(80, 70, 120, 26)
        second.place(210, 70, 120, 26)
        let options = [ComboOption("a", "First"), ComboOption("b", "Second")]
        first.update(options, selected: "a")
        second.update(options, selected: "b")
        var calls: [String] = []
        first.onSelect = { calls.append($0) }
        host.makeFirstResponder(editor)

        #expect(first.sendAction(first.action, to: first.target))
        let menu = try #require(first.panel.superview as? Popper)
        first.panel.query = "second"
        menu.dismiss(animated: true)
        #expect(host.firstResponder === editor)
        #expect(second.sendAction(second.action, to: second.target))
        #expect(menu.isHidden && !menu.isPresented && menu.superview === root)
        #expect(menu.accessibilityChildren()?.isEmpty == true)
        #expect(menu.hitTest(CGPoint(x: menu.frame.midX, y: menu.frame.midY)) == nil)
        first.panel.onSelect("b")
        #expect(calls.isEmpty)
        first.setFrameOrigin(.init(x: 140, y: 60))
        first.update(options, selected: "b")
        #expect(first.sendAction(first.action, to: first.target))
        #expect(!second.isAccessibilityExpanded() && second.panel.isHiddenOrHasHiddenAncestor)
        #expect(!menu.isHidden && menu.isPresented && menu === first.panel.superview)
        #expect(first.panel.field.currentEditor() === host.firstResponder)
        #expect(first.panel.query.isEmpty && first.panel.list.selectedID == .option("b"))
        #expect(menu.frame.minX == first.frame.minX && menu.alphaValue == 1)
        try await Task.sleep(for: .milliseconds(320))
        #expect(menu.isPresented && !menu.isHidden && menu.layer?.animation(forKey: "dismiss") == nil)
        first.panel.onSelect("a")
        #expect(calls == ["a"] && !first.isAccessibilityExpanded())
        #expect(host.firstResponder === editor)
        first.removeFromSuperview()
        second.removeFromSuperview()
        #expect(first.panel.window == nil && second.panel.window == nil)
        #expect(root.subviews.compactMap { $0 as? Popper }.isEmpty)
    }

    @Test func closingPickerKeepsTheOldFrameUntilReopeningOnTheNewOptions() throws {
        _ = NSApplication.shared
        let root = Surface()
        let host = window(with: root)
        defer { host.close() }
        let button = ComboBox("Project", placeholder: "Search…", keepsMenuInWindow: true)
        root.addSubview(button)
        button.place(80, 70, 140, 26)
        button.update([ComboOption("old", "Old project")], selected: "old")
        var chosen = [String]()
        button.onSelect = { chosen.append($0) }
        #expect(button.sendAction(button.action, to: button.target))
        let panel = button.panel
        let menu = try #require(panel.superview as? Popper)
        let old = try #require(panel.list.row(for: .option("old")))
        menu.dismiss(animated: true)
        button.update([ComboOption("new", "New project")], selected: "new")
        #expect(button.title == "New project" && button.selectedID == "new")
        #expect(panel.list.row(for: .option("old")) === old)
        panel.onSelect("old")
        #expect(chosen.isEmpty && menu.accessibilityChildren()?.isEmpty == true)

        #expect(button.sendAction(button.action, to: button.target))
        #expect(panel.list.selectedID == .option("new") && panel.list.row(for: .option("old")) == nil)
        panel.onSelect("old")
        #expect(chosen.isEmpty && menu.isPresented)
        panel.onSelect("new")
        #expect(chosen == ["new"] && !menu.isPresented)
    }

    @Test func projectManagementReusesTheMenuAndKeepsFolderActionsSeparate() throws {
        _ = NSApplication.shared
        let root = Surface()
        let host = window(with: root)
        defer { host.close() }
        let box = ComboBox("Project", placeholder: "Search projects…")
        root.addSubview(box)
        box.place(120, 60, 150, 26)
        let options = [ComboOption("a", "App"), ComboOption("manage", "Manage Projects…")]
        var actions = [String]()
        var hidden = false
        box.onSelect = { actions.append("choose " + $0) }
        box.submenu = { id in
            guard id == "manage" else { return nil }
            return .init(
                title: "Manage Projects", help: "Show or hide",
                options: [ComboOption("a", hidden ? "Show App" : "Hide App")]
            ) { id in
                actions.append("manage " + id)
                hidden.toggle()
            }
        }
        box.update(options, selected: "a")
        #expect(box.sendAction(box.action, to: box.target))
        let panel = box.panel
        let menu = try #require(panel.superview as? Popper)
        panel.query = "manage"
        let selectParent = panel.onSelect
        selectParent("manage")
        #expect(menu.isPresented && menu.content === panel && panel.superview === menu)
        #expect(panel.query.isEmpty && panel.accessibilityLabel() == "Manage Projects")
        #expect(panel.list.items.first?.title == "Hide App")
        #expect(box.title == "App" && box.selectedID == "a")
        selectParent("a")
        let selectChild = panel.onSelect
        selectChild("a")
        box.update(options, selected: "a")
        #expect(panel.list.items.first?.title == "Show App")
        #expect(actions == ["manage a"])
        panel.query = "app"
        panel.onDismiss()
        selectChild("a")
        #expect(box.sendAction(box.action, to: box.target))
        #expect(box.panel === panel && panel.query.isEmpty)
        #expect(panel.accessibilityLabel() != "Manage Projects")
        #expect(panel.list.items.first?.title == "App")
        selectChild("a")
        panel.onSelect("a")
        #expect(actions == ["manage a", "choose a"])
        #expect(!box.isAccessibilityExpanded())

        box.choose("manage")
        box.update([options[0]], selected: "a")
        #expect(!box.isAccessibilityExpanded())
        panel.onSelect("a")
        #expect(actions == ["manage a", "choose a"])
    }

    @Test func scrollingTracksTheButtonUntilItLeavesTheVisibleDocument() throws {
        _ = NSApplication.shared
        let root = Surface()
        let host = window(with: root)
        defer { host.close() }
        let scroll = NSScrollView()
        let page = Surface()
        let box = ComboBox("Branch", placeholder: "Find…")
        root.addSubview(scroll)
        scroll.place(50, 80, 420, 200)
        page.place(0, 0, 420, 800)
        page.addSubview(box)
        box.place(90, 100, 90, 26)
        scroll.documentView = page
        host.layoutIfNeeded()

        func scrollPage(to y: CGFloat) {
            scroll.contentView.scroll(to: CGPoint(x: 0, y: y))
            scroll.reflectScrolledClipView(scroll.contentView)
        }
        scrollPage(to: 0)
        #expect(box.sendAction(box.action, to: box.target))
        let menu = try #require(box.panel.superview as? Popper)
        let first = menu.frame
        scrollPage(to: 60)
        #expect(menu.isPresented && menu.frame == first.offsetBy(dx: 0, dy: -60))
        #expect(menu.frame.minY == box.convert(box.bounds, to: root).maxY + 4)
        scrollPage(to: 150)
        #expect(!menu.isPresented && !box.isAccessibilityExpanded())
        #expect(box.panel.window == nil)
        #expect(!menu.present(relativeTo: box))
    }

    @Test func outsideClicksDismissBeforeDispatchAndEscapeIsConsumed() throws {
        _ = NSApplication.shared
        let root = Surface()
        let host = window(with: root)
        defer { host.close() }
        let box = ComboBox("Host", placeholder: "Find…")
        root.addSubview(box)
        box.place(160, 80, 100, 26)
        #expect(box.sendAction(box.action, to: box.target))
        let menu = try #require(box.panel.superview as? Popper)

        func click(_ view: NSView) throws -> NSEvent {
            let point = CGPoint(x: view.bounds.midX, y: view.bounds.midY)
            return try #require(
                NSEvent.mouseEvent(
                    with: .leftMouseDown, location: view.convert(point, to: nil), modifierFlags: [],
                    timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: host.windowNumber,
                    context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        }
        for target in [box, box.panel.field] as [NSView] {
            let event = try click(target)
            #expect(menu.handle(event) === event && menu.isPresented)
        }
        let outside = try click(root)
        #expect(menu.handle(outside) === outside)
        #expect(!menu.isPresented && !box.isAccessibilityExpanded())

        #expect(box.sendAction(box.action, to: box.target))
        let reopened = try #require(box.panel.superview as? Popper)
        let escape = try #require(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: host.windowNumber,
                context: nil, characters: "\u{1B}", charactersIgnoringModifiers: "\u{1B}",
                isARepeat: false, keyCode: 53))
        #expect(reopened.handle(escape) == nil)
        #expect(!reopened.isPresented && !box.isAccessibilityExpanded())
    }

    @Test func movingFocusOutOfTheSearchDoesNotStealItBack() throws {
        _ = NSApplication.shared
        let root = Surface()
        let host = window(with: root)
        defer { host.close() }
        let original = NSTextView()
        let other = NSSearchField()
        let box = ComboBox("Model", placeholder: "Find…")
        root.add(original, other, box)
        original.place(60, 240, 220, 100)
        other.place(240, 60, 160, 24)
        box.place(60, 60, 90, 26)
        host.makeFirstResponder(original)
        #expect(box.sendAction(box.action, to: box.target))
        let search = try #require(box.panel.field.currentEditor())
        NotificationCenter.default.post(name: NSWindow.didUpdateNotification, object: host)
        #expect(search === host.firstResponder && box.isAccessibilityExpanded())
        #expect(host.makeFirstResponder(other))
        NotificationCenter.default.post(name: NSWindow.didUpdateNotification, object: host)
        #expect(!box.isAccessibilityExpanded() && box.panel.window == nil)
        #expect(other.currentEditor() === host.firstResponder && host.firstResponder !== original)
    }

    @Test func onlyOneMenuPerWindowAndNoOrphansAfterDismissal() throws {
        _ = NSApplication.shared
        let root = Surface()
        let host = window(with: root)
        defer { host.close() }
        let a = ComboBox("First", placeholder: "Search…")
        let b = ComboBox("Second", placeholder: "Search…")
        root.add(a, b)
        a.place(48, 70, 90, 26)
        b.place(160, 70, 90, 26)
        func toggle(_ box: ComboBox) {
            _ = box.sendAction(box.action, to: box.target)
        }
        toggle(a)
        #expect(a.panel.superview is Popper)
        toggle(b)
        #expect(!a.isAccessibilityExpanded() && b.isAccessibilityExpanded())
        #expect(a.panel.window == nil && b.panel.window === host)
        #expect(root.subviews.compactMap { $0 as? Popper }.count == 1)
        toggle(b)
        #expect(!b.isAccessibilityExpanded())
        toggle(a)
        a.isEnabled = false
        #expect(!a.isAccessibilityExpanded() && a.panel.window == nil)
        toggle(b)
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: host)
        #expect(!b.isAccessibilityExpanded())
        toggle(b)
        b.removeFromSuperview()
        #expect(b.panel.window == nil && root.subviews.compactMap { $0 as? Popper }.isEmpty)
    }
}
