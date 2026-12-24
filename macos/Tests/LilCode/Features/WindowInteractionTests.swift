import AppKit
import LilCodeUI
import Testing

@testable import LilCodeClient

@MainActor
struct WindowInteractionTests {
    private final class ActionWindow: AppWindow {
        var requested = TitleBarAction.zoom
        var actions: [TitleBarAction] = []
        var drags: [NSEvent] = []
        override func performDrag(with event: NSEvent) { drags.append(event) }
        override var titleBarAction: TitleBarAction { requested }
        override func performZoom(_ sender: Any?) { actions.append(.zoom) }
        override func performMiniaturize(_ sender: Any?) { actions.append(.minimize) }
    }

    private func mouse(
        in view: NSView, x: CGFloat, y: CGFloat, count: Int = 2,
        type: NSEvent.EventType = .leftMouseDown, flags: NSEvent.ModifierFlags = []
    ) throws -> NSEvent {
        let window = try #require(view.window)
        let location = view.convert(.init(x: x, y: y), to: nil)
        return try #require(
            NSEvent.mouseEvent(
                with: type, location: location, modifierFlags: flags,
                timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: count, pressure: 1))
    }

    @Test func threadActionsOpenCommandsAndResumeTheProjectDraft() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: .init(width: 1050, height: 720))
        defer { window.close() }
        let editor = root.composer.editor
        window.makeFirstResponder(editor)
        let thread = try #require(model.threads.first { $0.project == model.project })
        root.startDraft()
        editor.insertText("Unsent draft", replacementRange: editor.selectedRange())
        model.perform(.select(thread.id))
        #expect(root.sidebar.list.selectedID == .thread(thread.id))
        #expect(root.sidebar.rows.first?.item == .group(.pinned))
        #expect(!root.sidebar.rows.contains { $0.title == "New thread" })
        let control = root.actions
        #expect(control.segmentCount == 2)
        #expect(control.isEnabled)
        if #available(macOS 26, *) {
            let toggle = try #require(root.sidebar.toggle.symbolConfiguration)
            let foreground = toggle.applying(.init(paletteColors: [.textColor]))
            for index in 0..<control.segmentCount {
                #expect(control.isEnabled(forSegment: index))
                #expect(control.image(forSegment: index)?.symbolConfiguration == foreground)
            }
        }
        #expect(control.toolTip(forSegment: 0) == Shortcut.palette.help("Open command palette"))
        #expect(control.toolTip(forSegment: 1) == Shortcut.newThread.help("New thread"))
        // Keep the native accessibility children and dispatch each segment's
        // target-action directly. AppKit's simulated press starts window-server
        // event tracking, which can stop Swift Testing's main run loop.
        let segments = try #require(control.cell?.accessibilityChildren() as? [NSAccessibilityProtocol])
        try #require(segments.count == 2)
        #expect(control.trackingMode == .momentary)
        func press(_ index: Int) {
            // Momentary cells only expose selectedSegment during event tracking.
            control.trackingMode = .selectOne
            defer { control.trackingMode = .momentary }
            #expect(segments[index].isAccessibilityEnabled())
            control.setSelected(true, forSegment: index)
            #expect(control.sendAction(control.action, to: control.target))
            control.setSelected(false, forSegment: index)
        }
        press(0)
        #expect(!root.palette.isHidden && model.selected == thread.id)
        root.palette.dismiss()
        press(1)
        #expect(model.selected == nil && root.sidebar.list.selectedID == nil)
        #expect(window.firstResponder === editor && editor.string == "Unsent draft")
        root.navigate(-1)
        #expect(model.selected == thread.id)
        root.navigate(1)
        #expect(model.selected == nil && editor.string == "Unsent draft")
    }

    @Test func doubleClickUsesAppKitWindowActionsWithoutChangingSystemDefaults() throws {
        _ = NSApplication.shared
        let window = ActionWindow(
            contentRect: NSRect(x: 0, y: 0, width: 900, height: 600),
            styleMask: [.titled, .resizable, .closable, .miniaturizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.titlebarAppearsTransparent = true
        let content = Surface()
        window.contentView = content
        window.layoutIfNeeded()
        let press = try mouse(in: content, x: 420, y: 32, count: 1)
        window.sendEvent(press)
        #expect(window.drags == [press])
        let doubleClick = try mouse(in: content, x: 420, y: 32)
        #expect(window.isTitleBarPress(doubleClick))
        for (key, expected) in [
            ("Zoom", AppWindow.TitleBarAction.zoom), ("Fill", .zoom), ("Maximize", .zoom),
            ("Minimize", .minimize), ("None", .none),
        ] {
            window.requested = .init(preference: key, legacyMinimize: true)
            #expect(window.requested == expected)
            window.sendEvent(doubleClick)
        }
        #expect(window.actions == [.zoom, .zoom, .zoom, .minimize])
        #expect(AppWindow.TitleBarAction(preference: nil, legacyMinimize: true) == .minimize)
        #expect(AppWindow.TitleBarAction(preference: nil, legacyMinimize: false) == .zoom)
        #expect(!window.isVisible)
    }

    @Test func headerBackgroundExcludesControlHitsAndPalette() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = try #require(makeWindow(content: root, size: .init(width: 1220, height: 830)) as? AppWindow)
        defer { window.close() }
        model.perform(.select(model.threads[0].id))
        root.toggleChanges()
        let inspector = try #require(root.changes)
        window.layoutIfNeeded()
        #expect(try window.isTitleBarPress(mouse(in: root, x: 570, y: 26)))
        #expect(try window.isTitleBarPress(mouse(in: root, x: 1100, y: 30)))
        #expect(!window.isMovableByWindowBackground && !root.mouseDownCanMoveWindow)
        #expect(try window.isTitleBarPress(mouse(in: root, x: 570, y: 26, count: 1)))
        #expect(try !window.isTitleBarPress(mouse(in: root, x: 570, y: 570, count: 1)))
        #expect(try !window.isTitleBarPress(mouse(in: root, x: 570, y: 26, flags: [.control])))
        #expect(try !window.isTitleBarPress(mouse(in: root, x: 570, y: 54)))
        let close = try #require(window.standardWindowButton(.closeButton))
        for view in [
            root.sidebar.toggle, root.actions, inspector.close, close,
            root.divider, inspector.divider,
        ] as [NSView] {
            let event = try mouse(in: view, x: view.bounds.midX, y: min(26, view.bounds.midY))
            #expect(!window.isTitleBarPress(event))
            #expect(
                try !window.isTitleBarPress(
                    mouse(in: view, x: view.bounds.midX, y: min(26, view.bounds.midY), count: 1)))
        }
        root.toggleCommands()
        #expect(try !window.isTitleBarPress(mouse(in: root, x: 570, y: 26)))
        let settings = SettingsContent(model: model, preferences: root.preferences)
        let preferences = try #require(makeSettingsWindow(content: settings) as? AppWindow)
        defer { preferences.close() }
        #expect(!preferences.isMovableByWindowBackground && !settings.mouseDownCanMoveWindow)
        #expect(try preferences.isTitleBarPress(mouse(in: settings, x: 420, y: 26)))
        #expect(try !preferences.isTitleBarPress(mouse(in: settings, x: 230, y: 26)))
    }

    @Test func toolbarRestoresTheArrowAboveTextWithoutOverridingTheDividerOrPalette() throws {
        _ = NSApplication.shared
        let original = NSCursor.current
        let root = Content(model: ConversationModel(client: MockClient()))
        let window = makeWindow(content: root, size: .init(width: 1050, height: 720))
        defer {
            window.close()
            original.set()
        }
        let text = Reading(markdown: true)
        text.string = String(repeating: "Text behind the title\n", count: 8)
        let bar = root.backdrop
        root.addSubview(text, positioned: .below, relativeTo: bar)
        text.place(bar.frame.minX + 20, 0, 300, 150)
        window.layoutIfNeeded()
        #expect(bar.trackingAreas.contains { $0.options.contains([.cursorUpdate, .inVisibleRect]) })
        func update(_ x: CGFloat, _ y: CGFloat) throws {
            let event = try #require(
                NSEvent.enterExitEvent(
                    with: .cursorUpdate, location: root.convert(.init(x: x, y: y), to: nil), modifierFlags: [],
                    timestamp: 1, windowNumber: window.windowNumber, context: nil, eventNumber: 1,
                    trackingNumber: 0, userData: nil))
            bar.cursorUpdate(with: event)
            text.cursorUpdate(with: event)
        }
        let x = text.frame.minX + 8
        try update(x, bar.frame.maxY + 1)
        #expect(NSCursor.current == .iBeam)
        try update(x, bar.frame.maxY - 1)
        #expect(NSCursor.current == .arrow)
        NSCursor.pointingHand.set()
        try update(x, bar.frame.midY)
        #expect(NSCursor.current == .arrow)
        NSCursor.resizeLeftRight.set()
        try update(root.divider.frame.midX + 1, bar.frame.midY)
        #expect(NSCursor.current == .resizeLeftRight)
        root.toggleCommands()
        NSCursor.iBeam.set()
        try update(x, bar.frame.midY)
        #expect(NSCursor.current == .iBeam)
    }

    @Test func scrollInputStartsBelowTheToolbar() throws {
        final class DocumentScroll: NSScrollView {
            var events = 0
            override func scrollWheel(with event: NSEvent) { events += 1 }
        }
        _ = NSApplication.shared
        let window = AppWindow(
            contentRect: NSRect(x: 0, y: 0, width: 700, height: 400),
            styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let pane = Surface()
        let scroll = DocumentScroll()
        let title = ToolbarBackdrop()
        window.configureToolbar("ScrollTest", title: ToolbarTitle(), backdrops: [title])
        window.contentView = pane
        pane.add(scroll, title)
        scroll.frame = pane.bounds
        title.track(scroll)
        // AppKit dispatches pointer events only to ordered windows.
        window.alphaValue = 0
        window.orderBack(nil)
        let height = ToolbarLayout(in: window).height
        title.place(0, 0, pane.bounds.width, height)
        window.layoutIfNeeded()
        let screenHeight = try #require(NSScreen.screens.first).frame.height
        func scrollAt(_ y: CGFloat, phases: [NSEvent.Phase]) throws -> Int {
            let before = scroll.events
            let point = pane.convert(CGPoint(x: pane.bounds.midX, y: y), to: nil)
            for phase in phases {
                let delta: Int32 = phase.isEmpty ? 32 : -32
                let wheel = try #require(
                    CGEvent(
                        scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1,
                        wheel1: phase == .ended ? 0 : delta, wheel2: 0, wheel3: 0))
                // The unposted CGEvent has no associated window. Give AppKit
                // local coordinates with the Quartz y-axis flipped.
                wheel.location = CGPoint(x: point.x, y: screenHeight - point.y)
                wheel.setIntegerValueField(.scrollWheelEventScrollPhase, value: Int64(phase.rawValue))
                let event = try #require(NSEvent(cgEvent: wheel))
                try #require(event.locationInWindow == point)
                window.sendEvent(event)
            }
            return scroll.events - before
        }
        let wheel: [NSEvent.Phase] = [[]]
        let gesture: [NSEvent.Phase] = [.began, .changed, .ended]
        for phases in [wheel, gesture] {
            #expect(try scrollAt(height / 2, phases: phases) == 0)
            #expect(try scrollAt(height - 1, phases: phases) == 0)
            #expect(try scrollAt(height + 1, phases: phases) > 0)
        }
    }

    private func hover(_ divider: PanelDivider, at point: NSPoint, inside: Bool) throws {
        let window = try #require(divider.window)
        let event = try #require(
            NSEvent.enterExitEvent(
                with: inside ? .mouseEntered : .mouseExited, location: point, modifierFlags: [],
                timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                trackingNumber: 0, userData: nil))
        if inside { divider.mouseEntered(with: event) } else { divider.mouseExited(with: event) }
    }

    @Test func bothDividersResizeThroughTheToolbarWithoutMovingTheWindow() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let size = CGSize(width: 1220, height: 830)
        let window = try #require(makeWindow(content: root, size: size) as? AppWindow)
        defer { window.close() }
        model.perform(.select(model.threads[0].id))
        root.toggleChanges()
        let inspector = try #require(root.changes)
        window.alphaValue = 0
        window.orderBack(nil)
        // Ordering can shrink a window to the screen width. Restore the test
        // size so both panels have room for the full 30-point drag.
        window.setContentSize(size)
        window.layoutIfNeeded()
        try #require(root.bounds.width == size.width)
        let top = ToolbarLayout(in: window).height
        let frame = try #require(root.superview)
        let original = window.frame
        for divider in [root.divider, inspector.divider] {
            let initial = divider.frame.midX
            let delta: CGFloat = divider === root.divider ? 30 : -30
            #expect(!divider.mouseDownCanMoveWindow)
            #expect(divider.toolTip != nil)
            divider.updateTrackingAreas()
            let grip = try #require(divider.trackingAreas.first { $0.owner === divider })
            #expect(grip.options.contains([.activeAlways, .mouseEnteredAndExited]))
            #expect(grip.rect == CGRect(x: 0, y: 0, width: divider.bounds.width, height: top))
            for y in [top / 2, top - 1, top, top + 120] {
                let press = try mouse(in: divider, x: 2, y: y, count: 1)
                let drag = try mouse(
                    in: divider, x: 2 + delta, y: y < top ? 150 : 12, count: 1, type: .leftMouseDragged)
                let release = try mouse(
                    in: divider, x: 2 + delta, y: y < top ? 150 : 12, count: 1, type: .leftMouseUp)
                try #require(frame.hitTest(frame.convert(press.locationInWindow, from: nil)) === divider)
                try #require(!window.isTitleBarPress(press))
                #expect(divider.acceptsFirstMouse(for: press))
                let inToolbar = grip.rect.contains(divider.convert(press.locationInWindow, from: nil))
                if inToolbar { try hover(divider, at: press.locationInWindow, inside: true) }
                #expect(window.isMovable == !inToolbar)
                window.sendEvent(press)
                if inToolbar { try hover(divider, at: drag.locationInWindow, inside: false) }
                window.sendEvent(drag)
                #expect(window.isMovable == !inToolbar)
                window.sendEvent(release)
                #expect(window.isMovable)
                window.layoutIfNeeded()
                #expect(divider.frame.midX == initial + delta)
                divider.mouseDragged(
                    with: try mouse(in: divider, x: 2 + delta, y: y, count: 1, type: .leftMouseDragged))
                #expect(divider.frame.midX == initial + delta)
                let reset = try mouse(in: divider, x: 4, y: y)
                try #require(!window.isTitleBarPress(reset))
                window.sendEvent(reset)
                window.sendEvent(try mouse(in: divider, x: 4, y: y, type: .leftMouseUp))
                root.motion.finish()
                window.layoutIfNeeded()
                #expect(divider.frame.midX == initial)
                #expect(window.frame == original)
            }
        }
    }

    @Test func interruptedGripRestoresOnlyMovementItDisabled() throws {
        _ = NSApplication.shared
        let root = Content(model: ConversationModel(client: MockClient()))
        let window = makeWindow(content: root, size: .init(width: 1120, height: 760))
        defer { window.close() }
        let divider = root.divider
        let press = try mouse(in: divider, x: divider.bounds.midX, y: 20, count: 1)
        window.isMovable = false
        try hover(divider, at: press.locationInWindow, inside: true)
        try hover(divider, at: press.locationInWindow, inside: false)
        #expect(!window.isMovable)
        window.isMovable = true
        let overlay = Surface()
        overlay.frame = divider.frame
        root.addSubview(overlay)
        try hover(divider, at: press.locationInWindow, inside: true)
        #expect(window.isMovable)
        overlay.removeFromSuperview()
        if #available(macOS 26, *) {
            try hover(divider, at: press.locationInWindow, inside: true)
            divider.mouseDown(with: press)
            try hover(divider, at: .zero, inside: false)
            #expect(!window.isMovable)
            divider.mouseCancelled(with: press)
            #expect(window.isMovable)
        }
        try hover(divider, at: press.locationInWindow, inside: true)
        #expect(!window.isMovable)
        divider.isHidden = true
        #expect(window.isMovable)
        divider.isHidden = false
        try hover(divider, at: press.locationInWindow, inside: true)
        #expect(!window.isMovable)
        divider.removeFromSuperview()
        #expect(window.isMovable)
    }

    @Test func toolbarClickDismissesCommandsWithoutNavigatingOrTogglingTheSidebar() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: .init(width: 1100, height: 710))
        defer { window.close() }
        let id = model.threads[0].id
        model.perform(.select(id))
        let width = root.motion.target.x
        for control in [root.sidebar.toggle, root.actions] as [NSView] {
            window.makeFirstResponder(root.composer.editor)
            root.toggleCommands()
            let press = try mouse(in: control, x: 18, y: 18, count: 1)
            window.sendEvent(press)
            #expect(root.palette.isHidden && window.firstResponder === root.composer.editor)
            #expect(model.selected == id && root.motion.target.x == width)
        }
    }

    @Test func resizeInspectorAndResetIndependentOfSidebar() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let size = CGSize(width: 1300, height: 830)
        let window = makeWindow(content: root, size: size)
        defer { window.close() }
        model.perform(.select(model.threads[0].id))
        root.toggleChanges()
        let inspector = try #require(root.changes)
        inspector.choose(MockClient.existing.id)
        let editor = root.composer.editor
        window.makeFirstResponder(editor)
        editor.insertText("Resize during a draft", replacementRange: editor.selectedRange())
        let selection = NSRange(location: 3, length: 5)
        editor.setSelectedRange(selection)
        let divider = inspector.divider
        let sidebar = root.sidebar.frame.width
        let preferred = inspector.frame.width
        let frame = try #require(root.superview)
        let atEdge = divider.convert(NSPoint(x: 2, y: 300), to: frame.superview)
        #expect(frame.hitTest(atEdge) === divider)
        #expect(!divider.mouseDownCanMoveWindow)
        #expect(divider.accessibilityRole() == .splitter)
        func drag(_ distance: CGFloat) throws {
            // Start off-center to ensure a drag doesn't jump to the pointer.
            let down = try mouse(in: divider, x: 2, y: 300, count: 1)
            let move = try mouse(in: divider, x: 2 + distance, y: 300, count: 1, type: .leftMouseDragged)
            divider.mouseDown(with: down)
            divider.mouseDragged(with: move)
        }
        try drag(-100)
        #expect(inspector.frame.width == preferred + 100)
        #expect(root.sidebar.frame.width == sidebar)
        #expect(divider.frame.midX == inspector.frame.minX)
        root.toggleChanges()
        #expect(divider.isHidden)
        root.toggleChanges()
        #expect(inspector.frame.width == preferred + 100)
        window.setContentSize(window.minSize)
        root.layoutSubtreeIfNeeded()
        #expect(inspector.frame.width == 300 && root.sidebar.isHidden)
        #expect(root.composer.frame.width >= 392)
        window.setContentSize(size)
        root.layoutSubtreeIfNeeded()
        #expect(inspector.frame.width == preferred + 100)
        #expect(inspector.displayedPatch == MockClient.existing.patch)
        try drag(1200)
        #expect(inspector.frame.width == 280)
        try drag(-1200)
        #expect(root.composer.frame.width >= 410)
        #expect(root.sidebar.frame.width == sidebar)
        divider.mouseDown(with: try mouse(in: divider, x: 4, y: 300))
        #expect(inspector.frame.width == preferred)
        #expect(root.sidebar.frame.width == sidebar)
        #expect(inspector.displayedPatch == MockClient.existing.patch)
        #expect(window.firstResponder === editor)
        #expect(editor.string == "Resize during a draft" && editor.selectedRange() == selection)
        #expect(!window.isVisible)
    }
}
