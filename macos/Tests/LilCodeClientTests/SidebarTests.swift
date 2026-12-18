import AppKit
import Testing

@testable import LilCodeClient
@testable import LilCodeUI

@MainActor
struct SidebarTests {
    private func choose(_ name: String, in menu: NSMenu) throws {
        let item = try #require(menu.item(withTitle: name))
        try #require(item.isEnabled)
        menu.performActionForItem(at: menu.index(of: item))
    }

    @Test func sectionEditsAreReversibleAndScopedToOneModel() throws {
        let model = ConversationModel(client: MockClient())
        let thread = model.threads[3]
        model.perform(.select(thread.id))
        model.draft.text = "Draft to preserve"
        let a = ThreadSection(id: UUID(), name: "  This week  ")
        let b = ThreadSection(id: UUID(), name: "Later")
        model.perform(.organize(.create(a, moving: thread.id)))
        model.perform(.organize(.create(b)))
        model.perform(.organize(.create(ThreadSection(id: UUID(), name: " this WEEK "))))
        model.perform(.organize(.rename(a.id, "  ")))
        #expect(model.sections.map(\.name) == ["This week", "Later"])
        #expect(model.current?.sectionID == a.id)
        model.perform(.organize(.rename(a.id, "Today")))
        model.perform(.organize(.reorder(a.id, by: 1)))
        #expect(model.sections.map(\.name) == ["Later", "Today"])
        model.perform(.organize(.pin(thread.id, true)))
        model.perform(.organize(.archive(thread.id, true)))
        #expect(model.selected == nil)
        model.perform(.organize(.archive(thread.id, false)))
        model.perform(.select(thread.id))
        #expect(model.current?.pinned == true)
        model.perform(.organize(.pin(thread.id, false)))
        #expect(model.current?.sectionID == a.id)
        model.perform(.organize(.move(thread.id, to: b.id)))
        model.perform(.organize(.move(thread.id, to: UUID())))
        #expect(model.current?.sectionID == b.id)
        model.perform(.organize(.remove(b.id)))
        #expect(model.current?.sectionID == nil)
        #expect(model.draft.text == "Draft to preserve" && model.selected == thread.id)
        #expect(ConversationModel(client: MockClient()).sections.isEmpty)
    }

    @Test func editorAndArchiveStayInSyncWhenASectionIsFolded() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1080, height: 810))
        defer { window.close() }
        let side = root.sidebar
        let thread = model.threads[3]
        let editor = root.composer.editor
        func visibleRow() -> SidebarRow? { side.rows.first { $0.item == .thread(thread.id) } }
        let today = ThreadSection(id: UUID(), name: "This week")
        side.organize(.create(today, moving: thread.id))
        model.perform(.select(thread.id))
        editor.insertText("Reply", replacementRange: editor.selectedRange())
        #expect(visibleRow()?.status == .draft)
        side.toggleProperty(.status)
        #expect(visibleRow()?.subtitle == thread.project)
        #expect(visibleRow()?.help.contains("Draft") == true)
        side.toggleProperty(.status)
        #expect(window.firstResponder === editor && editor.string == "Reply")
        editor.insertText("", replacementRange: NSRange(location: 0, length: 5))
        #expect(visibleRow()?.status == .normal)
        editor.insertText("Next turn", replacementRange: editor.selectedRange())
        side.organize(.archive(thread.id, true))
        side.toggleGroup(.custom(today.id))
        model.perform(.select(thread.id))
        #expect(visibleRow()?.archived == true && editor.string == "Next turn")
        root.composer.send()
        #expect(model.current?.archived == false && model.current?.sectionID == today.id)
        #expect(visibleRow()?.status == .streaming && visibleRow()?.archived == false)
        model.perform(.stop)
        #expect(visibleRow()?.status == .normal)
        #expect(window.firstResponder === editor && editor.string.isEmpty)
    }

    @Test func nativeMenusWorkFromProjectAndBlankSpace() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1220, height: 810))
        defer { window.close() }
        let side = root.sidebar
        let project = SidebarRow.Item.group(.project("lil-code"))
        let menu = side.contextMenu(for: project)
        for options in [menu, side.contextMenu(for: nil)] {
            #expect(options.item(withTitle: "New Section…")?.action != nil)
            #expect(options.item(withTitle: "Grouping")?.submenu != nil)
            #expect(options.item(withTitle: "Properties")?.submenu != nil)
        }
        let grouping = try #require(menu.item(withTitle: "Grouping")?.submenu)
        #expect(grouping.item(withTitle: "Project")?.state == .on)
        try choose("Host", in: grouping)
        #expect(side.arrangement.grouping == .host)
        #expect(side.rows.contains { $0.item == .group(.host(.mini)) })
        #expect(!side.rows.contains { $0.item == project })
        let hosts = side.contextMenu(for: .group(.host(.mini)))
        try choose("New Thread", in: hosts)
        #expect(model.draft.identity.host == .mini && window.firstResponder === root.composer.editor)
        let properties = try #require(hosts.item(withTitle: "Properties")?.submenu)
        try choose("Timestamp", in: properties)
        #expect(!root.preferences.showTimestamps && !side.showTimestamps)
        root.preferences.showTimestamps = true
        #expect(side.showTimestamps)
        try choose("Branch", in: properties)
        #expect(side.rows.contains { $0.subtitle.contains("main") })
        try choose("None", in: grouping)
        #expect(!side.rows.contains { if case .group(.host) = $0.item { true } else { false } })
        try choose("Project", in: grouping)
        #expect(side.rows.contains { $0.item == project })
        #expect(model.draft.identity.host == .mini)
    }

    @Test func harnessMarksRemainVisibleBesideStatusAndHost() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: .init(width: 1220, height: 840))
        defer { window.close() }
        let items = root.sidebar.list.items
        let threads = items.filter { if case .thread = $0.id { true } else { false } }
        #expect(threads.contains { $0.symbol == "HarnessClaudeCode" })
        #expect(threads.contains { $0.symbol == "HarnessCodex" && $0.indicator == "exclamationmark.bubble" })
        #expect(threads.contains { $0.indicator == "circle.fill" })
        for item in threads {
            let row = try #require(root.sidebar.list.row(for: item.id))
            #expect(row.icon.image?.isTemplate == true)
            #expect(item.accessibilityLabel?.contains(item.symbol == "HarnessCodex" ? "Codex" : "Claude") == true)
            #expect(item.toolTip == nil)
        }
    }

    @Test func disclosureAndHoverActionsHaveDistinctMouseTargets() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1220, height: 810))
        defer { window.close() }
        let frame = try #require(root.superview)
        let side = root.sidebar
        let list = side.list
        func button(_ item: SidebarRow.Item, inset: CGFloat) throws -> NSButton {
            root.layoutSubtreeIfNeeded()
            let cell = try #require(list.row(for: item))
            cell.setHovered(true)
            cell.layoutSubtreeIfNeeded()
            let point = CGPoint(x: cell.bounds.maxX - inset, y: cell.bounds.midY + 3)
            let hit = try #require(frame.hitTest(cell.convert(point, to: frame.superview)) as? NSButton)
            #expect(hit.toolTip == nil)
            return hit
        }
        let thread = model.threads[3]
        let key = SidebarRow.Item.thread(thread.id)
        let project = SidebarRow.Item.group(.project(thread.project))
        let projects = SidebarRow.Item.group(.main)
        for width in [220, 390] as [CGFloat] {
            root.divider.resize(width)
            #expect(try button(projects, inset: 28).accessibilityLabel() == "Collapse Projects")
            #expect(try button(projects, inset: 52).accessibilityLabel() == "New Section…")
            #expect(try button(project, inset: 28).accessibilityLabel() == "New thread in " + thread.project)
            #expect(try button(key, inset: 28).accessibilityLabel() == "Archive " + thread.title)
            #expect(try button(key, inset: 52).accessibilityLabel() == "Pin " + thread.title)
            let toggle = try button(project, inset: width - 29)
            #expect(toggle.accessibilityLabel() == "Collapse " + thread.project)
            let event = try #require(
                NSEvent.mouseEvent(
                    with: .rightMouseDown, location: toggle.convert(.init(x: 18, y: 12), to: nil),
                    modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
            let menu = try #require(toggle.menu(for: event))
            #expect(menu.item(withTitle: "Grouping")?.submenu != nil && menu.item(withTitle: "New Thread") != nil)
        }
        try button(projects, inset: 28).performClick(nil)
        #expect(!side.rows.contains { $0.item == project })
        try button(projects, inset: 28).performClick(nil)
        #expect(side.rows.contains { $0.item == project })
        try button(key, inset: 52).performClick(nil)
        #expect(try button(key, inset: 52).accessibilityLabel() == "Unpin " + thread.title)
        try button(key, inset: 28).performClick(nil)
        try button(.group(.archived), inset: 28).performClick(nil)
        #expect(try button(key, inset: 28).accessibilityLabel() == "Restore " + thread.title)
        try button(key, inset: 28).performClick(nil)
        #expect(model.threads.first { $0.id == thread.id }?.archived == false)
    }

    @Test func movePinAndArchiveThroughRealMenuActions() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1080, height: 810))
        defer { window.close() }
        let side = root.sidebar
        let thread = model.threads[3]
        let key = SidebarRow.Item.thread(thread.id)
        let section = ThreadSection(id: UUID(), name: "Review")
        let header = SidebarRow.Item.group(.custom(section.id))
        side.organize(.create(section))
        let move = try #require(side.contextMenu(for: key).item(withTitle: "Move to Section")?.submenu)
        try choose("Review", in: move)
        let index = try #require(side.rows.firstIndex { $0.item == header })
        #expect(side.rows[index + 1].item == key)
        try choose("Collapse", in: side.contextMenu(for: header))
        #expect(!side.rows.contains { $0.item == key })
        try choose("Expand", in: side.contextMenu(for: header))
        try choose("Pin", in: side.contextMenu(for: key))
        #expect(side.rows.filter { $0.item == key }.count == 1)
        #expect(side.rows.first { $0.item == key }?.pinned == true)
        try choose("Unpin", in: side.contextMenu(for: key))
        try choose("Archive", in: side.contextMenu(for: key))
        #expect(!side.rows.contains { $0.item == key })
        try choose("Expand", in: side.contextMenu(for: .group(.archived)))
        #expect(side.rows.first { $0.item == key }?.archived == true)
        try choose("Restore", in: side.contextMenu(for: key))
        #expect(side.rows[index + 1].item == key)
        try choose("Remove Section", in: side.contextMenu(for: header))
        #expect(model.sections.isEmpty && side.rows.contains { $0.item == key })
        let request = model.threads[2]
        #expect(side.contextMenu(for: .thread(request.id)).item(withTitle: "Archive")?.isEnabled == false)
        side.organize(.archive(request.id, true))
        #expect(!model.threads[2].archived)
    }
}
