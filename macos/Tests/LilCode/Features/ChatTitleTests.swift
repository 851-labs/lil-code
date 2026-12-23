import AppKit
import Testing

@testable import LilCodeClient

@MainActor
struct ChatTitleTests {
    private func state(project: String?, thread: String?) -> ConnectedState {
        var state = ConnectedState(
            project: project ?? "Chats", provider: "Claude Code", accountID: "a", accountName: "Claude Code",
            projectID: project.map { _ in "p" }, projectPath: project.map { "/work/\($0)" })
        if let thread {
            state.threads = [.init(id: "t", title: thread, model: "Default")]
            state.selected = "t"
        }
        return state
    }

    private func fields(in root: Content) -> [NSTextField] {
        root.window?.layoutIfNeeded()
        return root.toolbarTitle.subviews.compactMap { $0 as? NSTextField }.filter {
            !$0.isHidden && $0 !== root.changes?.title
        }
    }

    @Test func onlyProjectConversationsShowTheProjectAndSlash() throws {
        _ = NSApplication.shared
        let live = ConnectedWindow(state: state(project: "Field Notes", thread: "Route map"))
        defer { live.window.close() }
        let root = try #require(live.window.contentView as? Content)
        let labels = fields(in: root)
        try #require(labels.map(\.stringValue) == ["Field Notes", "/", "Route map"])
        #expect(live.window.title == "Field Notes / Route map — \(AppEdition.current.name)")
        let project = labels[0]
        let slash = labels[1]
        let thread = labels[2]
        #expect(project.textColor == .secondaryLabelColor && slash.textColor == .secondaryLabelColor)
        #expect(thread.textColor == .labelColor && !slash.isAccessibilityElement())
        #expect(project.toolTip == "/work/Field Notes" && project.accessibilityHelp() == project.toolTip)
        #expect(project.frame.maxX < slash.frame.minX && slash.frame.maxX < thread.frame.minX)
        #expect(slash.frame.minX - project.frame.maxX == thread.frame.minX - slash.frame.maxX)
        let baselines = labels.map { $0.frame.minY + $0.firstBaselineOffsetFromTop }
        #expect(Set(baselines).count == 1)

        live.render(state(project: "Field Notes", thread: nil))
        #expect(fields(in: root).map(\.stringValue) == ["Field Notes", "/", "New Thread"])
        live.render(state(project: nil, thread: "Route map"))
        #expect(fields(in: root).map(\.stringValue) == ["Route map"])
        #expect(thread.frame.minX == project.frame.minX && project.toolTip == nil)
        #expect(live.window.title == "Route map — \(AppEdition.current.name)")
        live.render(state(project: nil, thread: nil))
        #expect(fields(in: root).map(\.stringValue) == ["New Thread"])
    }

    @Test func simulatedToolbarFollowsTheDraftPickerAndOriginalConversation() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        model.perform(.newThread)
        let root = Content(model: model)
        let window = makeWindow(content: root, size: .init(width: 1220, height: 840))
        defer { window.close() }
        #expect(fields(in: root).map(\.stringValue) == ["New Thread"])
        model.perform(.chooseProject("atlas"))
        #expect(fields(in: root).map(\.stringValue) == ["atlas", "/", "New Thread"])
        let original = try #require(model.threads.first { $0.project == "lil-code" })
        model.perform(.select(original.id))
        #expect(fields(in: root).map(\.stringValue) == ["lil-code", "/", original.title])
        root.sidebar.newThread.invoke()
        #expect(fields(in: root).map(\.stringValue) == ["New Thread"])
    }

    @Test func longNamesShareTheSpaceBeforeTheInspector() throws {
        _ = NSApplication.shared
        let project = String(repeating: "Long project name ", count: 9)
        let thread = String(repeating: "Describe the next route ", count: 9)
        let live = ConnectedWindow(state: state(project: project, thread: thread))
        defer { live.window.close() }
        let root = try #require(live.window.contentView as? Content)
        root.preferences.panelAnimations = false
        root.toggleChanges()
        let inspector = try #require(root.changes)
        for width: CGFloat in [760, 1240, 820] {
            live.window.setContentSize(.init(width: width, height: 650))
            let labels = fields(in: root)
            try #require(labels.map(\.stringValue) == [project, "/", thread])
            let left = labels[0].convert(labels[0].bounds, to: root)
            let right = labels[2].convert(labels[2].bounds, to: root)
            #expect(left.width > 0 && right.width > left.width)
            #expect(left.minX > root.actionView.convert(root.actionView.bounds, to: root).maxX)
            #expect(left.maxX < right.minX && right.maxX <= inspector.frame.minX - 14)
            #expect(live.window.title == "\(project) / \(thread) — \(AppEdition.current.name)")

            // A native toolbar item can have a fractional origin. The labels
            // should stay at the same positions relative to the window.
            let item = root.toolbarTitle
            let origin = item.bounds.origin
            let frames = labels.map { $0.convert($0.bounds, to: root) }
            item.setBoundsOrigin(CGPoint(x: origin.x + 0.5, y: origin.y))
            item.needsLayout = true
            let shifted = fields(in: root).map { $0.convert($0.bounds, to: root) }
            #expect(shifted == frames)
            item.setBoundsOrigin(origin)
            item.needsLayout = true
        }
    }
}
