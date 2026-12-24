import AppKit
import DependenciesTestSupport
import Testing

@testable import LilCodeClient
@testable import LilCodeUI

@MainActor
@Suite(.dependency(\.continuousClock, ContinuousClock()), .dependency(\.uuid, .incrementing))
struct SidebarTests {
    private func choose(_ name: String, in menu: NSMenu) throws {
        let item = try #require(menu.item(withTitle: name))
        try #require(item.isEnabled)
        menu.performActionForItem(at: menu.index(of: item))
    }

    private func connected(projectID: String? = nil) -> ConnectedState {
        let projects: [ConnectedState.Project] = [
            .init(id: "one", name: "Notes", path: "/Personal/Clients/Notes"),
            .init(id: "two", name: "Notes", path: "/Work/Clients/Notes"),
            .init(id: "three", name: "Chats", path: "/Work/Chats"),
        ]
        let active = projects.first { $0.id == projectID }
        var state = ConnectedState(
            project: active?.name ?? "No project", provider: "Codex", accountID: "one", accountName: "Home",
            projectID: active?.id, projectPath: active?.path)
        state.projects = projects
        return state
    }

    @Test func emptyWindowOffersProjectsOnlyBelowNewThread() throws {
        _ = NSApplication.shared
        var state = connected()
        state.projects = []
        let connection = WindowConnection(state)
        let root = Content(model: ConversationModel(connection: connection))
        let window = makeWindow(content: root, size: CGSize(width: 1080, height: 640))
        defer { window.close() }
        let picker = root.context.project
        #expect(picker.options.map(\.title) == ["No Project", "Add Project…", "Manage Projects…"])
        #expect(picker.selectedID == "none" && !root.context.isHidden)
        #expect(root.context.host.options.map(\.title) == ["This Mac"])
        #expect(root.context.location.isHidden && root.context.branch.isHidden)
        #expect(root.sidebar.contextMenu(for: nil).item(withTitle: "Add Project…") == nil)
        #expect(!root.paletteActions().contains { $0.title.lowercased().contains("in project") })
        let frame = try #require(root.superview)
        for width: CGFloat in [460, 760, 1080] {
            window.setContentSize(.init(width: width, height: 640))
            root.layoutSubtreeIfNeeded()
            #expect(root.context.frame.minY == root.composer.frame.maxY + 7)
            for box in [picker, root.context.host] {
                let point = NSPoint(x: box.bounds.midX, y: box.bounds.midY)
                let hit = frame.hitTest(box.convert(point, to: frame.superview))
                #expect(hit === box || hit?.isDescendant(of: box) == true)
            }
        }
        var requests = 0
        connection.send = { intent in
            if case .addProject = intent { requests += 1 } else { Issue.record("Unexpected picker action") }
        }
        picker.choose("add")
        #expect(requests == 1)
        #expect(connection.state.projectID == nil && root.model.selected == nil)
    }

    @Test func projectSelectionUsesOpaqueIDsAndPreservesThreadSelection() throws {
        _ = NSApplication.shared
        let connection = WindowConnection(connected())
        let model = ConversationModel(connection: connection)
        let root = Content(model: model)
        let window = makeWindow(content: root, size: .init(width: 1080, height: 810))
        defer { window.close() }
        let picker = root.context.project
        let notes = picker.options.filter { $0.title == "Notes" }
        #expect(notes.map(\.detail) == ["Personal/Clients", "Work/Clients"])
        #expect(notes.map(\.id) == ["folder:one", "folder:two"])
        var ids: [String] = []
        connection.send = { intent in
            if case .chooseProject(let id) = intent {
                ids.append(id ?? "none")
            } else {
                Issue.record("Unexpected request")
            }
        }
        picker.choose("folder:two")
        #expect(picker.selectedID == "none" && ids == ["two"])
        var state = connected(projectID: "two")
        model.apply(state)
        #expect(picker.selectedID == "folder:two" && picker.toolTip == "/Work/Clients/Notes")
        #expect(window.firstResponder === root.composer.editor)
        state.threads = [.init(id: "chat", title: "One project", model: "Default")]
        state.selected = "chat"
        model.apply(state)
        #expect(root.context.isHidden)
        picker.choose("folder:one")
        model.perform(.addProject)
        model.perform(.chooseProject(nil))
        #expect(ids == ["two"] && connection.state.projectID == "two" && connection.state.selected == "chat")
    }

    @Test func manageProjectsHidesOnlyFromThePickerAndCanRestoreAfterRelaunch() throws {
        _ = NSApplication.shared
        let domain = "LilCodeTest." + UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: domain))
        defer { defaults.removePersistentDomain(forName: domain) }
        let preferences = DisplayPreferences(defaults: defaults)
        let connection = WindowConnection(connected())
        let root = Content(model: ConversationModel(connection: connection), preferences: preferences)
        let window = makeWindow(content: root, size: .init(width: 760, height: 680))
        defer { window.close() }
        window.layoutIfNeeded()
        let picker = root.context.project
        picker.choose("manage")
        let popper = try #require(window.contentView?.subviews.compactMap { $0 as? Popper }.first)
        let panel = try #require(popper.content as? ComboPanel)
        #expect(popper.isPresented && panel.accessibilityLabel() == "Manage Projects")
        panel.onSelect("folder:one")
        #expect(DisplayPreferences(defaults: defaults).hiddenProjects == ["one"])
        #expect(!picker.options.contains { $0.id == "folder:one" })
        #expect(connection.state.projects.count == 3 && connection.state.projectID == nil)
        panel.onSelect("folder:one")
        #expect(picker.options.contains { $0.id == "folder:one" })
        #expect(DisplayPreferences(defaults: defaults).hiddenProjects.isEmpty)
        panel.onDismiss()
        #expect(!popper.isPresented)
    }

    @Test func lockedSnapshotKeepsActiveProjectAndDisablesAdding() throws {
        _ = NSApplication.shared
        var state = connected(projectID: "two")
        state.locked = true
        let connection = WindowConnection(state)
        let model = ConversationModel(connection: connection)
        let root = Content(model: model)
        let picker = root.context.project
        connection.send = { _ in Issue.record("A locked snapshot cannot add or select a project") }
        #expect(!picker.isEnabled && picker.selectedID == "folder:two")
        picker.choose("add")
        picker.choose("folder:one")
        state.locked = false
        state.projects.reverse()
        model.apply(state)
        #expect(picker.selectedID == "folder:two" && picker.isEnabled)
    }

    @Test func connectedSidebarKeepsSearchInTheToolbar() throws {
        _ = NSApplication.shared
        let root = Content(model: ConversationModel(connection: WindowConnection(connected())))
        let window = makeWindow(content: root, size: CGSize(width: 1080, height: 640))
        defer { window.close() }
        func containsSearch(_ view: NSView) -> Bool {
            view is NSSearchField || view.subviews.contains { containsSearch($0) }
        }
        #expect(!containsSearch(root.sidebar))
        #expect(!root.actions.isDescendant(of: root.sidebar))
        #expect(root.actions.toolTip(forSegment: 0) == Shortcut.palette.help("Open command palette"))
        root.actions.onPress(0)
        #expect(!root.palette.isHidden)
        root.palette.dismiss()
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
        #expect(model.selected == thread.id && model.browsing)
        model.perform(.organize(.archive(thread.id, false)))
        #expect(model.selected == thread.id && !model.browsing)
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

    @Test func pinnedAndArchivedSamplesKeepTheirPlaceWhenTheSectionChanges() throws {
        let model = ConversationModel(client: MockClient())
        let side = Sidebar(model: model)
        let first = model.threads[3].id
        let second = model.threads[4].id
        let third = model.threads[6].id
        let section = ThreadSection(id: UUID(), name: "Roadmap")
        func members() -> [UUID] {
            side.list.items.compactMap { item in
                guard item.parent == .group(.custom(section.id)), case .thread(let id) = item.id else {
                    return nil
                }
                return id
            }
        }
        side.organize(.create(section, moving: first))
        side.organize(.move(second, to: section.id))
        #expect(members() == [first, second])
        side.organize(.pin(first, true))
        side.organize(.move(third, to: section.id))
        #expect(members() == [second, third])
        side.organize(.pin(first, false))
        #expect(members() == [first, second, third])
        side.organize(.archive(second, true))
        side.organize(.move(third, to: section.id, before: first))
        side.organize(.archive(second, false))
        #expect(members() == [third, first, second])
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
        #expect(!editor.isEditable && !model.canChooseAccess && !model.canSend(editor.string))
        model.draft.text = "Must not overwrite an archived draft"
        root.composer.send()
        #expect(model.current?.archived == true && model.draft.text == "Next turn")
        side.organize(.archive(thread.id, false), reveal: thread.id)
        #expect(editor.isEditable && editor.string == "Next turn")
        root.composer.send()
        #expect(model.current?.archived == false && model.current?.sectionID == today.id)
        #expect(visibleRow()?.status == .streaming && visibleRow()?.archived == false)
        model.perform(.stop)
        #expect(visibleRow()?.status == .normal)
        #expect(window.firstResponder === editor && editor.string.isEmpty)
    }

    @Test func nativeMenusWorkFromProjectAndBlankSpace() async throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1220, height: 810))
        defer { window.close() }
        let side = root.sidebar
        let initial = try #require(side.contextMenu(for: nil).item(withTitle: "Grouping")?.submenu)
        #expect(initial.item(withTitle: "None")?.state == .on)
        try choose("Project", in: initial)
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
        #expect(side.rows.contains { $0.item == .group(.host(Host.mini.rawValue)) })
        #expect(!side.rows.contains { $0.item == project })
        let hosts = side.contextMenu(for: .group(.host(Host.mini.rawValue)))
        #expect(hosts.item(withTitle: "New Thread") == nil)
        root.context.host.choose(Host.mini.rawValue)
        #expect(model.draft.identity.host == .mini && window.firstResponder === root.composer.editor)
        let properties = try #require(hosts.item(withTitle: "Properties")?.submenu)
        try choose("Timestamp", in: properties)
        #expect(!root.preferences.showTimestamps && !side.showTimestamps)
        root.preferences.showTimestamps = true
        try await eventually { side.showTimestamps }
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
        side.groupBy(.project)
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
            #expect(
                side.list.items.filter { $0.id == project || $0.id == projects }.allSatisfy { $0.actions.isEmpty })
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
            #expect(menu.item(withTitle: "Grouping")?.submenu != nil && menu.item(withTitle: "New Thread") == nil)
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
        try choose("Delete Section", in: side.contextMenu(for: header))
        #expect(model.sections.isEmpty && side.rows.contains { $0.item == key })
        let request = model.threads[2]
        #expect(side.contextMenu(for: .thread(request.id)).item(withTitle: "Archive")?.isEnabled == false)
        side.organize(.archive(request.id, true))
        #expect(!model.threads[2].archived)
    }

    private func directoryState(_ count: Int = 9, group: SidebarGrouping = .none) -> ConnectedState {
        var state = connected()
        var entries: [ConversationDirectory.Entry] = []
        for i in 0..<count {
            let remote = i % 2 == 0
            let folder = i % 3 == 0 ? nil : state.projects[remote ? 0 : 1]
            let row = ConnectedState.Row(id: "t\(i)", title: "Thread \(i)", model: "Default")
            state.threads.append(row)
            entries.append(
                .init(
                    id: row.id, ownerID: remote ? "remote-id" : "mac", host: remote ? "Host 1" : "This Mac",
                    projectID: folder?.id, project: folder?.name ?? "No Project", accountID: "one",
                    provider: remote ? "Claude Code" : "Codex", canResume: !remote,
                    title: row.title, archived: i == 0, updatedAt: 0, working: false, waiting: false,
                    worktree: false))
        }
        state.directory = .init(
            deviceID: "mac", readerID: "reader", grouping: group, pinned: ["t4", "t1", "t0"],
            sections: [
                .init(id: "a", name: "Side Projects", members: ["t3", "t1", "t2"]),
                .init(id: "b", name: "Icebox", members: []),
            ], entries: entries)
        return state
    }

    @Test func choosingAFolderSuspendsRowActionsWithoutRebuildingTheSidebar() throws {
        _ = NSApplication.shared
        var state = directoryState(501)
        let connection = WindowConnection(state)
        let root = Content(model: ConversationModel(connection: connection))
        let window = makeWindow(content: root, size: .init(width: 1060, height: 780))
        defer { window.close() }
        window.layoutIfNeeded()
        let list = root.sidebar.list
        let original = list.items
        let first = try #require(original.first { !$0.actions.isEmpty })
        let row = try #require(list.row(for: first.id))
        #expect(!first.actions.isEmpty && row.accessibilityCustomActions()?.count == first.actions.count)
        state.locked = true
        state.choosingProject = true
        root.model.apply(state)
        #expect(!list.rowActionsEnabled && list.items == original && list.row(for: first.id) === row)
        #expect(row.accessibilityCustomActions()?.isEmpty == true)
        let last = try #require(original.last { !$0.actions.isEmpty })
        list.reveal(last.id)
        let scrolled = try #require(list.row(for: last.id))
        #expect(scrolled.accessibilityCustomActions()?.isEmpty == true)
        state.locked = false
        state.choosingProject = false
        root.model.apply(state)
        #expect(list.rowActionsEnabled && list.items == original && list.row(for: last.id) === scrolled)
        #expect(scrolled.accessibilityCustomActions()?.count == last.actions.count)
    }

    @Test func updatingOneConversationPreservesItsMountedRowAndGroupAcrossARegroup() throws {
        _ = NSApplication.shared
        var state = directoryState(501, group: .host)
        let root = Content(model: ConversationModel(connection: WindowConnection(state)))
        let window = makeWindow(content: root, size: .init(width: 1060, height: 780))
        defer { window.close() }
        window.layoutIfNeeded()
        let list = root.sidebar.list
        list.animationsEnabled = false
        let key = SidebarRow.Item.thread(root.model.threads[5].id)
        let item = try #require(list.items.firstIndex { $0.id == key })
        let row = try #require(list.row(for: key))
        let image = try #require(row.icon.image)
        #expect(list.items[item].parent == .group(.host("mac")))
        state.selected = "t5"
        state.threads[5].input.text = "Unfinished reply"
        state.directory?.entries["t5"]?.title = "Updated"
        root.model.apply(state)
        #expect(list.row(for: key) === row && list.selectedID == key && row.icon.image === image)
        #expect(list.items[item].parent == .group(.host("mac")))
        #expect(list.items[item].actions.first?.label == "Pin Updated")
        #expect(row.accessibilityLabel()?.contains("Updated, Codex, Draft") == true)
        #expect(row.frame.height == 41)
        state.threads[5].input.text = ""
        state.directory?.grouping = .none
        root.model.apply(state)
        let updated = try #require(list.items.first { $0.id == key })
        #expect(updated.parent == .group(.main) && updated.trailingSymbol == "laptopcomputer")
        #expect(updated.subtitle.isEmpty && list.row(for: key)?.frame.height == 27)
        #expect(list.row(for: key)?.accessibilityLabel()?.contains("Draft") == false)
    }

    @Test func groupingPreservesServerOrderAndDistinctProjectAndHostIdentities() throws {
        _ = NSApplication.shared
        var state = directoryState(group: .project)
        let connection = WindowConnection(state)
        let model = ConversationModel(connection: connection)
        let side = Sidebar(model: model)
        let labels = side.rows.map(\.title)
        #expect(
            Array(labels.prefix(8)) == [
                "Pinned", "Thread 4", "Thread 1", "Side Projects", "Thread 3", "Thread 2", "Icebox", "Projects",
            ])
        #expect(labels.contains("Notes · Personal/Clients") && labels.contains("Notes · Work/Clients"))
        #expect(labels.contains("No Project"))
        #expect(labels.last == "Archived" && !labels.contains("Thread 0"))
        #expect(side.visibleThreads.count == 8 && Set(side.visibleThreads).count == 8)
        let section = try #require(model.sections.first)
        #expect(connection.sectionID(for: section.id) == "a")
        side.toggleGroup(.archived)
        #expect(side.rows.last?.title == "Thread 0")
        state.directory?.grouping = .host
        model.apply(state)
        side.update()
        #expect(model.sections.first == section)
        #expect(side.rows.contains { $0.item == .group(.host("remote-id")) && $0.title == "Host 1" })
        #expect(side.rows.contains { $0.item == .group(.host("mac")) && $0.title == "This Mac" })
        #expect(!side.rows.contains { $0.help.contains("remote-id") })
        #expect(side.rows.first { $0.title == "Thread 4" }?.harness == "Claude Code")
        #expect(side.visibleThreads.count == 9 && Set(side.visibleThreads).count == 9)
        state.threads = [state.threads[0]]
        state.directory?.sections = []
        model.apply(state)
        side.update()
        #expect(side.rows.map(\.title) == ["Archived", "Thread 0"])
    }

    @Test func newThreadStaysAboveScrollingThreadsAndReturnsFocusToComposer() throws {
        _ = NSApplication.shared
        var state = directoryState(100)
        state.selected = "t1"
        let connection = WindowConnection(state)
        let root = Content(model: ConversationModel(connection: connection))
        let window = makeWindow(content: root, size: .init(width: 1030, height: 684))
        defer { window.close() }
        let side = root.sidebar
        let frame = try #require(root.superview)
        root.layoutSubtreeIfNeeded()
        let button = side.newThread
        let before = button.convert(button.bounds, to: side)
        #expect(before.minY >= ToolbarLayout(in: window).height && before.maxY <= side.list.topPadding)
        side.list.reveal(.thread(try #require(root.model.threads.last?.id)))
        side.list.finish()
        #expect(side.list.documentVisibleRect.minY > 0)
        #expect(button.convert(button.bounds, to: side) == before)
        #expect(button.accessibilityLabel() == "New Thread")
        let point = button.convert(.init(x: button.bounds.midX, y: button.bounds.midY), to: frame.superview)
        let hit = frame.hitTest(point)
        #expect(hit === button || hit?.isDescendant(of: button) == true)
        var requests = 0
        connection.send = { intent in
            guard case .select(nil) = intent else { return }
            requests += 1
            state.selected = nil
            root.model.apply(state)
        }
        window.makeFirstResponder(side.list)
        button.performClick(nil)
        #expect(requests == 1 && root.model.selected == nil)
        #expect(window.firstResponder === root.composer.editor)
    }

    @Test func emptySpaceMenuAndSectionEditorUseTheRealConnectedActions() throws {
        _ = NSApplication.shared
        var state = directoryState(0)
        state.directory?.sections = []
        let connection = WindowConnection(state)
        let root = Content(model: ConversationModel(connection: connection))
        let window = makeWindow(content: root, size: .init(width: 1020, height: 684))
        defer { window.close() }
        let side = root.sidebar
        let frame = try #require(root.superview)
        var edits: [SidebarEdit] = []
        connection.send = { [weak root] intent in
            guard case .organize(let edit) = intent, state.directory?.apply(edit) == true else {
                Issue.record("Expected a valid organization edit")
                return
            }
            edits.append(edit)
            root?.model.apply(state)
        }
        func menuBelowRows() throws -> NSMenu {
            root.layoutSubtreeIfNeeded()
            let location = side.convert(.init(x: 74, y: side.bounds.maxY - 24), to: nil)
            let event = try #require(
                NSEvent.mouseEvent(
                    with: .rightMouseDown, location: location, modifierFlags: [],
                    timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                    context: nil,
                    eventNumber: 0, clickCount: 1, pressure: 1))
            let hit = try #require(frame.hitTest(frame.superview?.convert(location, from: nil) ?? location))
            return try #require(hit.menu(for: event))
        }
        let menu = try menuBelowRows()
        let grouping = try #require(menu.item(withTitle: "Grouping")?.submenu)
        #expect(grouping.item(withTitle: "None")?.state == .on)
        try choose("Project", in: grouping)
        #expect(edits == [.group(.project)] && side.arrangement.grouping == .project)
        window.makeFirstResponder(root.composer.editor)
        try choose("New Section…", in: menu)
        let editor = try #require(side.editor)
        let input = try #require(editor.field.currentEditor() as? NSTextView)
        #expect(window.attachedSheet == nil && window.firstResponder === input)
        #expect(!editor.submit.isEnabled && editor.field.accessibilityLabel() == "Section name")
        input.insertText("  Side Projects  ", replacementRange: input.selectedRange())
        #expect(editor.submit.isEnabled)
        input.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(side.editor == nil && window.firstResponder === root.composer.editor)
        let section = try #require(side.model.sections.first)
        #expect(section.name == "Side Projects")
        let after = try menuBelowRows()
        #expect(after.item(withTitle: "Grouping")?.submenu?.item(withTitle: "Project")?.state == .on)
        try choose("New Section…", in: after)
        let second = try #require(side.editor)
        #expect(second === editor && second.field.stringValue.isEmpty && !second.submit.isEnabled)
        let field = try #require(second.field.currentEditor() as? NSTextView)
        field.insertText("side projects", replacementRange: field.selectedRange())
        #expect(!second.submit.isEnabled)
        field.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(side.editor === second)
        field.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        #expect(side.editor == nil && window.firstResponder === root.composer.editor)
        #expect(edits.count == 2)
        let header = SidebarRow.Item.group(.custom(section.id))
        try choose("Rename Section…", in: side.contextMenu(for: header))
        let rename = try #require(side.editor)
        #expect(rename === editor && rename.submit.title == "Rename")
        #expect(rename.field.stringValue == "Side Projects" && !rename.submit.isEnabled)
        let name = try #require(rename.field.currentEditor() as? NSTextView)
        name.insertText("Icebox", replacementRange: name.selectedRange())
        rename.submit.performClick(nil)
        #expect(side.editor == nil && side.rows.map(\.title) == ["Icebox"])
        #expect(root.model.selected == nil && root.model.draft.text.isEmpty)
    }

    @Test func dragUsesStableAnchorsAndNeverChangesAnEditorOrMovesAThreadBetweenFolders() throws {
        _ = NSApplication.shared
        var state = directoryState(80)
        state.selected = "t4"
        state.threads[4].input.text = "Keep this reply"
        let connection = WindowConnection(state)
        let root = Content(model: ConversationModel(connection: connection))
        let window = makeWindow(content: root, size: .init(width: 1070, height: 810))
        defer { window.close() }
        let side = root.sidebar
        let list = side.list
        let document = try #require(list.documentView)
        let drag = side.drag
        var edits: [SidebarEdit] = []
        connection.send = { [weak root] intent in
            guard case .organize(let edit) = intent, state.directory?.apply(edit) == true else {
                Issue.record("Drag emitted an unrelated intent")
                return
            }
            edits.append(edit)
            root?.model.apply(state)
        }
        root.layoutSubtreeIfNeeded()
        list.animationsEnabled = false
        let initial = root.model.threads
        let source = initial[5].id
        let target = initial[2].id
        let section = try #require(root.model.sections.first)
        let empty = try #require(root.model.sections.last)
        let identity = state.directory?.entries["t5"]
        let editor = root.composer.editor
        window.makeFirstResponder(editor)
        let selected = root.model.selected
        func point(_ item: SidebarRow.Item, below: Bool = false) throws -> CGPoint {
            let rect = try #require(list.rect(for: item))
            return document.convert(.init(x: rect.midX, y: rect.midY + (below ? 3 : -3)), to: side)
        }
        func move(_ item: SidebarRow.Item, below: Bool = false) throws {
            try #require(drag.begin(source))
            let location = try point(item, below: below)
            try #require(drag.update(at: location) == .move)
            try #require(drag.drop(at: location))
            #expect(drag.destination == nil && drag.source == nil)
            #expect(root.model.selected == selected && editor.string == "Keep this reply")
            #expect(window.firstResponder === editor && state.directory?.entries["t5"] == identity)
        }
        #expect(side.registeredDraggedTypes.contains(SidebarDrag.type))
        #expect(!drag.begin(initial[0].id))
        let row = try #require(list.row(for: .thread(source)))
        let original = row.convert(row.bounds, to: side)
        let preview = try #require(drag.prepare(source))
        #expect(preview.draggingFrame == original && original.width > 0 && original.height > 0)
        let marker = try #require(preview.item as? NSPasteboardItem)
        #expect(marker.types == [SidebarDrag.type])
        let token = try #require(marker.string(forType: SidebarDrag.type))
        #expect(UUID(uuidString: token) != nil && UUID(uuidString: token) != source)
        #expect(drag.source == source)
        drag.cancel()
        try move(.thread(target))
        #expect(edits.last == .place("t5", .section("a"), before: "t2"))
        #expect(state.directory?.sections[0].members == ["t3", "t1", "t5", "t2"])
        try move(.thread(target), below: true)
        #expect(state.directory?.sections[0].members.last == "t5")
        try choose("Move Up", in: side.contextMenu(for: .thread(source)))
        #expect(edits.last == .place("t5", .section("a"), before: "t2"))
        try choose("Move Down", in: side.contextMenu(for: .thread(source)))
        #expect(edits.last == .place("t5", .section("a"), before: nil))
        try move(.group(.custom(empty.id)))
        #expect(edits.last == .place("t5", .section("b"), before: nil))
        try move(.group(.pinned))
        #expect(edits.last == .place("t5", .pinned, before: "t4"))
        try move(.group(.main))
        #expect(edits.last == .place("t5", .ungrouped, before: nil))

        let count = edits.count
        try #require(drag.begin(source))
        let prior = try point(.group(.custom(section.id)))
        #expect(drag.update(at: prior) == .move)
        drag.leave()
        #expect(!drag.drop(at: prior) && edits.count == count)
        try #require(drag.begin(source))
        #expect(drag.update(at: prior) == .move)
        state.directory?.sections.removeFirst()
        root.model.apply(state)
        #expect(!drag.drop(at: prior) && edits.count == count)
        try #require(drag.begin(source))
        let bottom = CGPoint(x: 44, y: side.bounds.maxY - 2)
        let before = list.documentVisibleRect.minY
        drag.update(at: bottom)
        let firstFrame = list.documentVisibleRect.minY
        #expect(firstFrame > before)
        drag.update(at: bottom)
        #expect(list.documentVisibleRect.minY == firstFrame)
        drag.advance(by: 1.0 / 60)
        #expect(list.documentVisibleRect.minY > firstFrame)
        drag.cancel()
        let stopped = list.documentVisibleRect.minY
        drag.advance(by: 1.0 / 120)
        #expect(list.documentVisibleRect.minY == stopped)
        #expect(drag.source == nil && drag.destination == nil && edits.count == count)
        try #require(drag.begin(source))
        state.locked = true
        root.model.apply(state)
        #expect(drag.source == nil && !drag.drop(at: bottom))
        #expect(!drag.begin(source) && edits.count == count)
    }
}
