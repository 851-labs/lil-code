import AppKit
import Testing

@testable import LilCodeClient
@testable import LilCodeUI

@MainActor
struct SettingsTests {
    private func views<T: NSView>(_ type: T.Type, in root: NSView) -> [T] {
        root.subviews.flatMap { child -> [T] in
            if let match = child as? T { return [match] }
            return views(type, in: child)
        }
    }

    @Test func localPreferencesRoundTripOnlyWhenRequested() throws {
        let name = "LilCodeClientTests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let settings = DisplayPreferences(defaults: defaults)
        #expect(settings.panelAnimations && settings.showTimestamps)
        settings.panelAnimations = false
        settings.panelAnimations = false
        settings.showTimestamps = false
        let reloaded = DisplayPreferences(defaults: defaults)
        #expect(!reloaded.panelAnimations && !reloaded.showTimestamps)
        let sample = DisplayPreferences()
        #expect(sample.panelAnimations && sample.showTimestamps)
        #expect(defaults.persistentDomain(forName: name)?.count == 2)
    }

    @Test func onlyWindowsOfTheSameWorkspaceShareDisplaySettings() async throws {
        _ = NSApplication.shared
        let workspace = MockWorkspace()
        let first = Application(workspace: workspace)
        let second = Application(workspace: workspace)
        let separate = Application()
        let size = CGSize(width: 1080, height: 720)
        for app in [first, second, separate] { app.prepare(size: size) }
        defer {
            for app in [first, second, separate] { app.window.close() }
        }
        let editor = second.root.composer.editor
        second.window.makeFirstResponder(editor)
        editor.insertText("Keep my draft", replacementRange: editor.selectedRange())
        let selection = NSRange(location: 5, length: 2)
        editor.setSelectedRange(selection)
        let settings = second.settings.content
        let controls = try #require(views(SettingsGeneral.self, in: settings).first)
        let third = separate.root.sidebar
        #expect(first.preferences === second.preferences && first.preferences !== separate.preferences)
        first.root.sidebar.toggleProperty(.timestamp)
        first.preferences.panelAnimations = false
        try await eventually {
            !second.root.sidebar.showTimestamps && !second.root.sidebar.list.animationsEnabled
                && controls.timestamps.state == .off && controls.animationSwitch.state == .off
        }
        #expect(third.showTimestamps && third.list.animationsEnabled)
        controls.timestamps.state = .on
        #expect(controls.timestamps.sendAction(controls.timestamps.action, to: controls.timestamps.target))
        try await eventually { first.root.sidebar.showTimestamps && second.root.sidebar.showTimestamps }
        // Multiple mutations in one actor turn must use the final values.
        second.preferences.showTimestamps = false
        second.preferences.showTimestamps = true
        second.preferences.panelAnimations = true
        try await eventually { first.root.sidebar.list.animationsEnabled && controls.animationSwitch.state == .on }
        #expect(first.root.sidebar.showTimestamps && controls.timestamps.state == .on)
        #expect(editor === second.root.composer.editor && second.window.firstResponder === editor)
        #expect(editor.string == "Keep my draft" && editor.selectedRange() == selection)
        #expect(first.model.draft.text.isEmpty && separate.model.draft.text.isEmpty)

        editor.setMarkedText(
            "に", selectedRange: .init(location: 1, length: 0),
            replacementRange: .init(location: NSNotFound, length: 0))
        try #require(editor.hasMarkedText())
        let marked = editor.markedRange()
        first.root.sidebar.toggleProperty(.timestamp)
        try await eventually { !second.root.sidebar.showTimestamps }
        #expect(editor.hasMarkedText() && editor.markedRange() == marked)
        #expect(second.window.firstResponder === editor)
        editor.unmarkText()
    }

    @Test func switchesUpdateTheSameWindowAndKeepTheDraft() async throws {
        _ = NSApplication.shared
        let app = Application()
        app.prepare(size: CGSize(width: 1150, height: 820))
        defer { app.window.close() }
        let editor = app.root.composer.editor
        app.window.makeFirstResponder(editor)
        editor.insertText("Draft before Settings", replacementRange: editor.selectedRange())
        editor.setSelectedRange(NSRange(location: 6, length: 6))
        app.root.openSettings(.general)
        let content = app.settings.content
        let window = try #require(app.settings.window)
        #expect(!window.isVisible && !app.window.isVisible)
        #expect(window.isOpaque && window.backgroundColor == .windowBackgroundColor)
        #expect(content.bounds.size == CGSize(width: 900, height: 612))
        let sidebar = try #require(views(MaterialPane.self, in: content).first)
        #expect(sidebar.frame.width == 188 && sidebar.content.bounds == sidebar.bounds)
        let general = try #require(views(SettingsGeneral.self, in: content).first)
        let thread = app.model.threads[0]
        #expect(app.root.sidebar.timestamp(for: thread) == "8m")
        for control in [general.animationSwitch, general.timestamps] {
            #expect(control.controlSize == .small)
            #expect(control.state == .on)
            #expect(!control.visibleRect.isEmpty)
            control.state = .off
            #expect(control.sendAction(control.action, to: control.target))
        }
        try await eventually { !app.preferences.panelAnimations && !app.root.sidebar.showTimestamps }
        #expect(app.root.sidebar.timestamp(for: thread).isEmpty)
        let manage = try #require(views(NSButton.self, in: general).first { $0.toolTip == "Manage accounts" })
        manage.performClick(nil)
        #expect(content.section == .accounts)
        app.settings.close()
        app.root.openSettings(.general)
        #expect(window === app.settings.window)
        #expect(general.timestamps.state == .off)
        #expect(editor === app.root.composer.editor)
        #expect(editor.string == app.model.draft.text && editor.string == "Draft before Settings")
        #expect(editor.selectedRange() == NSRange(location: 6, length: 6))
    }

    @Test func keyboardHistoryAndCompactLayout() throws {
        _ = NSApplication.shared
        let content = SettingsContent(
            model: ConversationModel(client: MockClient()), preferences: DisplayPreferences())
        let window = makeSettingsWindow(content: content)
        defer { window.close() }
        func press(_ characters: String, code: UInt16, flags: NSEvent.ModifierFlags = .command) throws {
            let event = try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: flags,
                    timestamp: 0, windowNumber: window.windowNumber, context: nil, characters: characters,
                    charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code))
            #expect(window.performKeyEquivalent(with: event))
        }
        window.setContentSize(window.minSize)
        content.layoutSubtreeIfNeeded()
        let sidebar = content.sidebar
        let history = try #require(
            window.toolbar?.items.compactMap(\.view).flatMap { item in
                (item as? ToolbarHistoryButtons).map { [$0] } ?? views(ToolbarHistoryButtons.self, in: item)
            }.first)
        #expect(sidebar.items.map(\.id) == SettingsSection.allCases)
        #expect(sidebar.selectedID == .general)
        #expect(window.initialFirstResponder === sidebar)
        #expect(window.makeFirstResponder(sidebar))
        #expect(history.segmentCount == 2)
        let position = history.convert(history.bounds, to: content)
        if #available(macOS 26, *) {
            #expect(position.minX == sidebar.frame.width + 8)
            #expect(position.size == CGSize(width: 73, height: 36))
            #expect(history.frame == history.superview?.bounds)
        }
        #expect(position.midY == ToolbarLayout(in: window).midY)
        let heading = try #require(content.toolbarTitle.subviews.compactMap { $0 as? NSTextField }.first)
        let headingRect = heading.convert(heading.bounds, to: content)
        #expect(headingRect.minX == position.maxX + 10 && headingRect.midY == position.midY)
        #expect(history.toolTip(forSegment: 0) == "Back  ⌘[")
        #expect(history.toolTip(forSegment: 1) == "Forward  ⌘]")
        #expect(!history.isEnabled(forSegment: 0) && !history.isEnabled(forSegment: 1))
        try press("2", code: 19)
        #expect(content.section == .accounts)
        try press("\t", code: 48, flags: [.control])
        #expect(content.section == .shortcuts)
        let shortcuts = try #require(views(SettingsShortcuts.self, in: content).first)
        #expect(shortcuts.frame.height >= shortcuts.requiredHeight(width: shortcuts.bounds.width))
        let scroll = try #require(shortcuts.enclosingScrollView)
        #expect(scroll.hasVerticalScroller && scroll.frame.minY == 0)
        #expect(shortcuts.frame.minY == content.backdrop.frame.maxY)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: 75))
        #expect(scroll.documentVisibleRect.minY > 0)
        if #available(macOS 26, *) {
            #expect(!window.titlebarAppearsTransparent && content.backdrop.usesSystemScrollEdge)
            #expect(window.toolbar?.visibleItems?.last?.view === content.toolbarTitle)
            #expect(content.backdrop.frost.isHidden)
        } else {
            #expect(!content.backdrop.frost.isHidden)
        }
        try press("[", code: 33)
        #expect(content.backdrop.frost.isHidden && scroll.documentVisibleRect.minY == 0)
        #expect(content.section == .accounts && sidebar.selectedID == .accounts)
        #expect(history.isEnabled(forSegment: 0) && history.isEnabled(forSegment: 1))
        for x in [1, history.bounds.width / 4, 3 * history.bounds.width / 4, history.bounds.maxX - 1] {
            let frame = try #require(content.superview)
            let p = history.convert(CGPoint(x: x, y: history.bounds.midY), to: frame.superview)
            let hit = try #require(frame.hitTest(p))
            #expect(hit === history || hit.isDescendant(of: history))
        }
        try press("]", code: 30)
        #expect(content.section == .shortcuts)
        // Momentary segments only report their index while AppKit is tracking a press.
        let segments = try #require(history.cell?.accessibilityChildren())
        #expect(segments.count == 2)
        #expect(segments.allSatisfy { $0 is NSAccessibilityProtocol })
        content.navigate(-1)
        #expect(content.section == .accounts)
        try press("1", code: 18)
        #expect(content.section == .general && !history.isEnabled(forSegment: 1))
        try press("\t", code: 48, flags: [.control, .shift])
        #expect(content.section == .shortcuts)
        let arrow = try #require(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [],
                timestamp: 0, windowNumber: window.windowNumber, context: nil, characters: "\u{f700}",
                charactersIgnoringModifiers: "\u{f700}", isARepeat: false, keyCode: 126))
        sidebar.keyDown(with: arrow)
        #expect(content.section == .accounts && sidebar.selectedID == .accounts)
        sidebar.activate(.general)
        #expect(content.section == .general && window.firstResponder === sidebar)
        #expect(!window.isVisible)
    }

    @Test func accountActionsStayOnTheSelectedHost() throws {
        _ = NSApplication.shared
        let app = Application()
        app.prepare(size: CGSize(width: 1120, height: 800))
        defer { app.window.close() }
        app.model.perform(.host(.mini))
        #expect(!app.model.available)
        app.root.composer.openAccounts()
        let content = app.settings.content
        let window = try #require(app.settings.window)
        window.setContentSize(window.minSize)
        content.layoutSubtreeIfNeeded()
        let page = try #require(views(AccountsView.self, in: content).first)
        let host = try #require(views(NSSegmentedControl.self, in: page).first)
        #expect(content.section == .accounts && host.selectedSegment == 1)
        let connect = try #require(views(NSButton.self, in: page).first { $0.title == "Connect" })
        #expect(!connect.visibleRect.isEmpty)
        connect.performClick(nil)
        #expect(app.model.available && connect.title == "Disconnect")
        host.selectedSegment = 0
        #expect(host.sendAction(host.action, to: host.target))
        connect.performClick(nil)
        #expect(app.model.available && host.selectedSegment == 0)
        #expect(app.model.accounts.first?.connected == [.mini])
        app.root.composer.openAccounts()
        #expect(host.selectedSegment == 1)
        #expect(!window.isVisible)
    }
}
