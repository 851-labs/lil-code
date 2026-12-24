import AppKit
import DependenciesTestSupport
import LilCodeUI
import Testing

@testable import LilCodeClient

@MainActor
@Suite(.dependency(\.continuousClock, ContinuousClock()), .dependency(\.uuid, .incrementing))
struct ComposerTests {
    @Test func firstMessageNeedsNoProjectOrPermissionPicker() throws {
        _ = NSApplication.shared
        var state = ConnectedState(
            project: "No project", provider: "Claude Code", accountID: "a", accountName: "Claude Code")
        state.canSend = true
        let live = ConnectedWindow(state: state)
        defer { live.window.close() }
        let root = try #require(live.window.contentView as? Content)
        let composer = root.composer
        var edits: [ConnectedState.Input] = []
        var sent: SavedDraft?
        let drafts = WindowDrafts(.init(), writer: .memory)
        let client = ConversationClient { request in
            guard request.threadID == nil, case .submit(let draft) = request.action else {
                throw ConversationFailure.invalid
            }
            return ConversationOperation(immediate: {
                sent = draft
                return ConversationReceipt(threadID: "first")
            })
        }
        live.conversations.bind(client, drafts: drafts)
        live.onIntent = { intent in
            switch intent {
            case .edit(nil, let input):
                edits.append(input)
                drafts.edit(input, in: nil, hasProject: false, canApprove: false)
            default: Issue.record("Unexpected action from a project-free conversation")
            }
        }
        #expect(!root.context.isHidden && composer.engine.isHidden && root.context.project.selectedID == "none")
        #expect(composer.access.isHidden && !composer.access.isEnabled)
        #expect(!composer.noProject.isHidden && composer.noProject.stringValue == "No project access")
        #expect(!composer.noProject.isEditable && !composer.noProject.isSelectable)
        #expect(composer.identity.title == "Claude Code · Subscription")
        #expect(composer.editor.accessibilityPlaceholderValue() == "Ask anything…")
        live.window.layoutIfNeeded()
        let frame = composer.frame
        var connecting = state
        connecting.connectingTo = "Claude Code"
        connecting.locked = true
        connecting.canSend = false
        connecting.notice = "Connecting to the local server…"
        live.render(connecting)
        live.window.layoutIfNeeded()
        #expect(composer.frame == frame)
        #expect(composer.identity.isHidden && !composer.connecting.isHidden)
        #expect(composer.connecting.stringValue == "Connecting to Claude Code…")
        #expect(composer.connecting.frame.minX > composer.noProject.frame.maxX)
        #expect(
            composer.editor.isEditable && composer.connecting.accessibilityHelp()?.contains("type now") == true)
        live.render(state)
        #expect(!composer.identity.isHidden && composer.connecting.isHidden)
        composer.access.choose(Access.ask.rawValue)
        #expect(edits.isEmpty)
        #expect(live.window.makeFirstResponder(composer.editor))
        composer.editor.insertText("Hello", replacementRange: composer.editor.selectedRange())
        composer.editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(edits == [.init(text: "Hello", access: .none)])
        #expect(sent?.text == "Hello" && sent?.requestID != nil)
        #expect(drafts.value.fresh.text.isEmpty && live.window.firstResponder === composer.editor)
    }

    @Test func projectAccessAppliesToNewAndExistingConversations() throws {
        _ = NSApplication.shared
        for subscription in [true, false] {
            var state = ConnectedState(
                project: "Sample", provider: "Codex", accountID: "a", accountName: "Codex",
                subscription: subscription, projectID: "p", projectPath: "/work/Sample")
            state.canSend = true
            state.canRequestApproval = true
            state.branches = ["HEAD", "main", "feature"]
            let live = ConnectedWindow(state: state)
            defer { live.window.close() }
            let root = try #require(live.window.contentView as? Content)
            let composer = root.composer
            let context = root.context
            var edits: [(String?, ConnectedState.Input)] = []
            live.onIntent = { intent in
                if case .edit(let id, let input) = intent { edits.append((id, input)) }
            }
            #expect(!context.isHidden && !context.project.isHidden && !context.host.isHidden)
            #expect(context.project.title == "Sample" && context.project.toolTip == "/work/Sample")
            #expect(!context.location.isHidden && !context.location.isEnabled && context.branch.isHidden)
            #expect(composer.access.isEnabled && !composer.access.isHidden)
            #expect(composer.access.selectedID == Access.none.rawValue)
            #expect(
                composer.access.options.map(\.title) == [
                    "No project access", "Read only", "Ask before edits and commands",
                ])
            #expect(composer.access.options.allSatisfy { $0.section.isEmpty })
            #expect(composer.access.toolTip?.contains("/work/Sample") == true)
            #expect(composer.identity.title == (subscription ? "Codex · Subscription" : "Codex · API billing"))
            composer.access.choose(Access.readOnly.rawValue)
            #expect(edits.last?.1.access == .readOnly && edits.last?.0 == nil)
            #expect(!context.location.isHidden && context.location.isEnabled && context.branch.isHidden)
            context.location.choose(Location.worktree.rawValue)
            #expect(!context.branch.isHidden && context.branch.isEnabled)
            for width: CGFloat in [736, 420, 300, 736] {
                context.setFrameSize(.init(width: width, height: 29))
                context.layoutSubtreeIfNeeded()
                let controls = [context.host, context.project, context.location, context.branch]
                #expect(controls.allSatisfy { context.bounds.contains($0.frame) && $0.frame.width >= 70 })
                for (left, right) in zip(controls, controls.dropFirst()) {
                    #expect((2...4).contains(right.frame.minX - left.frame.maxX))
                }
            }
            context.branch.choose("feature")
            #expect(edits.last?.1 == .init(worktree: true, base: "feature", access: .readOnly))
            composer.access.choose(Access.none.rawValue)
            #expect(edits.last?.1 == .init(access: .none))
            #expect(!context.location.isHidden && !context.location.isEnabled && context.branch.isHidden)

            var row = ConnectedState.Row(id: "thread", title: "Review notes", model: "Default")
            row.input = .init(text: "Follow up", access: .readOnly)
            state.threads = [row]
            state.selected = row.id
            live.render(state)
            #expect(context.isHidden && composer.access.isEnabled)
            #expect(composer.access.options.allSatisfy { $0.section.isEmpty })
            composer.access.choose(Access.ask.rawValue)
            #expect(edits.last?.0 == row.id && edits.last?.1 == .init(text: "Follow up", access: .ask))
            for width in [1180, 760, 960] {
                live.window.setContentSize(.init(width: CGFloat(width), height: 590))
                live.window.layoutIfNeeded()
                #expect(composer.access.frame.maxX < composer.identity.frame.minX)
                #expect(composer.access.frame.width >= composer.access.fittingSize.width.rounded(.down))
                #expect(composer.access.accessibilityValue() as? String == "Ask before edits and commands")
                #expect(composer.editor.string == "Follow up")
            }
            composer.access.choose(Access.none.rawValue)
            #expect(edits.last?.0 == row.id && edits.last?.1 == .init(text: "Follow up", access: .none))
        }
    }

    @Test func accountChangesAreExplicitEvenOnAnExistingThread() throws {
        _ = NSApplication.shared
        var state = ConnectedState(
            project: "Sample", provider: "Claude Code", accountID: "a", accountName: "Claude Code",
            projectID: "p", projectPath: "/work/Sample")
        state.accounts = [
            .init(id: "a", name: "Claude Code", provider: "Claude Code", subscription: true),
            .init(id: "b", name: "Work", provider: "Codex", subscription: false),
        ]
        var row = ConnectedState.Row(id: "thread", title: "Review notes", model: "Default")
        row.input = .init(text: "Draft", access: .ask)
        row.status = .approval(id: "once", summary: "Read notes", folder: "/work/Sample", details: "cat notes")
        state.threads = [row]
        state.selected = row.id
        state.canDecide = true
        let live = ConnectedWindow(state: state)
        defer { live.window.close() }
        let root = try #require(live.window.contentView as? Content)
        let account = root.composer.identity
        let labels = root.transcript.footer.subviews.compactMap { ($0 as? NSTextField)?.stringValue }
        #expect(labels.contains("Claude Code on this Mac requests approval"))
        #expect(
            account.options.map(\.title) == ["Claude Code", "New Chat with Work", "Manage Accounts…"])
        #expect(account.accessibilityValue() as? String == "Claude Code · Subscription")
        #expect(account.options.prefix(2).map(\.detail) == ["Subscription", "API billing"])
        var received: [String] = []
        live.onIntent = { intent in
            switch intent {
            case .chooseAccount(let id): received.append(id)
            case .addAccount: received.append("add")
            default: Issue.record("Account selection must leave the draft and approval untouched")
            }
        }
        let add = try #require(account.options.last)
        account.choose("a")
        account.choose("b")
        account.choose(add.id)
        #expect(received == ["b", "add"])
        #expect(root.composer.editor.string == "Draft" && account.selectedID == "a")
        state.locked = true
        live.render(state)
        #expect(!account.isEnabled && !root.composer.access.isEnabled && !root.composer.editor.isEditable)
        account.choose("b")
        account.choose(add.id)
        root.composer.access.choose(Access.readOnly.rawValue)
        #expect(received == ["b", "add"])
        state.locked = false
        live.render(state)
        let editor = root.composer.editor
        #expect(editor.isEditable && editor.string == "Draft")
        editor.setSelectedRange(NSRange(location: 1, length: 2))
        live.render(state)
        #expect(editor.isEditable && editor.selectedRange() == NSRange(location: 1, length: 2))
    }

    @Test func canonicallyEquivalentReplacementStillDisplaysTheSavedBytes() throws {
        _ = NSApplication.shared
        var state = ConnectedState(project: "Sample", provider: "Codex", accountID: "a", accountName: "Work")
        state.fresh.text = "caf\u{00E9}"
        let window = ConnectedWindow(state: state)
        defer { window.window.close() }
        let root = try #require(window.window.contentView as? Content)
        let editor = root.composer.editor
        let firstUndo = try #require(editor.undoManager)
        state.fresh.text = "cafe\u{0301}"
        #expect(editor.string == state.fresh.text && !editor.string.utf8.elementsEqual(state.fresh.text.utf8))
        window.render(state)
        #expect(editor.string.utf8.elementsEqual(state.fresh.text.utf8))
        #expect(editor.undoManager !== firstUndo)
    }

    @Test func replacementGrantIsolatesUndoAndUpdatesAvailableActionsInPlace() throws {
        _ = NSApplication.shared
        var state = ConnectedState(
            project: "Same folder", provider: "Codex", accountID: "account", accountName: "Account",
            projectID: "same-project")
        state.authorizationID = UUID()
        state.freshIdentity = UUID()
        state.fresh.text = "Same text"
        state.canRequestApproval = true
        let window = ConnectedWindow(state: state)
        defer { window.window.close() }
        let root = try #require(window.window.contentView as? Content)
        let editor = root.composer.editor
        let firstUndo = try #require(editor.undoManager)
        let selection = NSRange(location: 2, length: 3)
        editor.setSelectedRange(selection)
        window.render(state)
        #expect(editor.undoManager === firstUndo && editor.selectedRange() == selection)
        #expect(root.composer.access.options.contains { $0.id == Access.ask.rawValue })

        state.authorizationID = UUID()
        state.canRequestApproval = false
        window.render(state)
        #expect(editor === root.composer.editor && editor.string == "Same text")
        #expect(editor.undoManager !== firstUndo && editor.selectedRange() != selection)
        #expect(!root.composer.access.options.contains { $0.id == Access.ask.rawValue })
        #expect(!root.paletteActions().contains { $0.title == Access.ask.rawValue })
        window.onIntent = { _ in Issue.record("A restricted editor cannot request approval") }
        root.model.perform(.access(.ask))
        #expect(root.model.draft.access == .none)
    }

    @Test func emptyDraftsStillSwitchUndoHistoryWhenChoosingAProject() throws {
        _ = NSApplication.shared
        let initial = ConnectedState(project: "No project", provider: "Codex", accountID: "a", accountName: "Work")
        let live = ConnectedWindow(state: initial)
        defer { live.window.close() }
        let root = try #require(live.window.contentView as? Content)
        let editor = root.composer.editor
        let first = try #require(editor.undoManager)
        let project = ConnectedState(
            project: "Sample", provider: "Codex", accountID: "a", accountName: "Work",
            projectID: "sample", projectPath: "/Sample")
        live.render(project)
        let selected = try #require(editor.undoManager)
        #expect(editor.string.isEmpty && editor.selectedRange() == NSRange(location: 0, length: 0))
        #expect(selected !== first)
        live.render(initial)
        #expect(root.composer.editor === editor && editor.undoManager === first)
        #expect(editor.string.isEmpty && !editor.hasMarkedText())
    }

    @Test func editorHistoryIsolatedByAccountAndProjectID() throws {
        _ = NSApplication.shared
        func snapshot(account: String, project: String) -> ConnectedState {
            var state = ConnectedState(
                project: "Sample", provider: "Codex", accountID: account, accountName: "Work",
                projectID: project, projectPath: "/work/\(project)/Sample")
            state.projects = ["one", "two"].map { .init(id: $0, name: "Sample", path: "/work/\($0)/Sample") }
            state.fresh.text = "Same text"
            return state
        }
        let first = snapshot(account: "a", project: "one")
        let live = ConnectedWindow(state: first)
        defer { live.window.close() }
        let root = try #require(live.window.contentView as? Content)
        let composer = root.composer
        let editor = composer.editor
        let undo = try #require(composer.undoManager(for: editor))
        #expect(root.context.project.accessibilityValue() as? String == "/work/one/Sample")
        let selection = NSRange(location: 1, length: 2)
        editor.setSelectedRange(selection)
        for other in [snapshot(account: "a", project: "two"), snapshot(account: "b", project: "one")] {
            live.render(other)
            let path = try #require(other.projectPath)
            #expect(root.context.project.accessibilityValue() as? String == path)
            #expect(composer.access.toolTip?.contains(path) == true)
            #expect(composer.access.accessibilityHelp()?.contains(path) == true)
            #expect(composer.undoManager(for: editor) !== undo)
            #expect(editor.selectedRange() != selection)
            live.render(first)
            #expect(composer.editor === editor && composer.undoManager(for: editor) === undo)
            #expect(editor.selectedRange() == selection)
        }
    }

    @Test func materialHostsTheNativeEditorThroughThreadChanges() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1170, height: 800))
        defer { window.close() }
        let composer = root.composer
        let editor = composer.editor
        if #available(macOS 26, *) {
            let glass = try #require(composer.material as? NSGlassEffectView)
            #expect(glass.contentView === composer.controls && glass.cornerRadius == 24)
        } else {
            let fallback = try #require(composer.material as? NSVisualEffectView)
            #expect(fallback.material == .popover && fallback.blendingMode == .withinWindow)
        }
        for selection in [nil, model.threads[0].id, model.threads[1].id, nil] {
            if let selection { model.perform(.select(selection)) } else { model.perform(.new(model.project)) }
            window.layoutIfNeeded()
            #expect(root.context.isHidden == (selection != nil))
            if selection != nil {
                #expect(root.transcript.frame.maxY == composer.frame.minY - 6)
            } else {
                #expect(root.context.frame.minY == composer.frame.maxY + 7)
            }
            #expect(composer.material.frame == composer.bounds)
            #expect(composer.controls.bounds.size == composer.bounds.size)
            #expect(editor.isDescendant(of: composer.controls) && !editor.drawsBackground)
            #expect(window.makeFirstResponder(editor))
            #expect(window.firstResponder === editor)
        }
    }

    @Test func searchablePickersKeepProjectDraftAndBindIdentity() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 760, height: 540))
        defer { window.close() }
        let composer = root.composer
        let editor = composer.editor
        let popups = (composer.controls.subviews + root.context.subviews).compactMap { $0 as? ComboBox }
        #expect(popups.count == 7)
        let project = root.context.project
        let host = root.context.host
        let branch = root.context.branch
        let location = root.context.location
        let access = composer.access
        let account = composer.identity
        let engine = composer.engine
        #expect([host, project].allSatisfy { $0.placement == .init() })
        #expect([branch, location].allSatisfy { $0.placement == .init(alignment: .trailing) })
        #expect(access.placement == .init(side: .above))
        #expect([account, engine].allSatisfy { $0.placement == .init(side: .above, alignment: .trailing) })
        let sizes = popups.map { $0.panel.intrinsicContentSize }
        #expect(sizes.allSatisfy { (194...300).contains($0.width) })
        #expect(branch.panel.intrinsicContentSize.width > host.panel.intrinsicContentSize.width)
        #expect(host.panel.intrinsicContentSize.height < branch.panel.intrinsicContentSize.height)
        func choose(_ control: ComboBox, _ title: String) throws {
            let option = try #require(control.options.first { $0.title == title })
            control.choose(option.id)
            root.layoutSubtreeIfNeeded()
        }
        try choose(location, "New Worktree")
        try choose(branch, "feature/searchable-pickers")
        #expect(model.draft.branch == "feature/searchable-pickers")
        window.makeFirstResponder(editor)
        editor.insertText("Unsent", replacementRange: editor.selectedRange())
        try choose(project, "lil-mux")
        #expect(editor.string == "Unsent" && model.project == "lil-mux")
        #expect(branch.selectedID == "main")
        branch.choose("feature/searchable-pickers")
        #expect(model.draft.branch == "main")
        try choose(project, "lil-code")
        #expect(editor.string == "Unsent")
        #expect(branch.selectedID == "main" && branch.isHidden)
        let submit = try #require(
            composer.controls.subviews.compactMap { $0 as? NSButton }.first { $0.accessibilityLabel() == "Send" })
        #expect(submit.isEnabled)
        try choose(location, "New Worktree")
        #expect(model.draft.location == .worktree)
        try choose(branch, "feature/searchable-pickers")
        #expect(!submit.isEnabled)
        composer.send()
        #expect(editor.string == "Unsent" && model.selected == nil)
        try choose(host, "Mac mini")
        #expect(!model.available && composer.height == 132)
        var managed = false
        composer.openAccounts = { managed = true }
        try choose(account, "Manage Accounts…")
        #expect(managed && account.selectedID == "work")
        try choose(account, "Personal")
        try choose(engine, "Quick")
        try choose(access, "Read only")
        #expect(model.available && model.draft.access == .readOnly)
        #expect(model.draft.identity.model == "Quick" && model.draft.identity.provider == "Claude")
        #expect(submit.isEnabled)
        #expect(submit.sendAction(submit.action, to: submit.target))
        #expect(model.current?.phase == .streaming && model.current?.draft.location == .worktree)
        #expect(root.context.isHidden && !account.isEnabled)
        #expect(model.current?.submitted?.branch == "feature/searchable-pickers")
        model.perform(.branch("main"))
        #expect(model.draft.branch == "feature/searchable-pickers")
        #expect(submit.toolTip?.contains("⌃⌘.") == true)
        #expect(submit.sendAction(submit.action, to: submit.target))
        #expect(model.current?.phase == .idle)
        #expect(composer.editor === editor && !window.isVisible)
    }

    @Test func measuringTheSamePickerTracksChangesToItsLabelAndIcon() {
        _ = NSApplication.shared
        var width = Composer.PickerWidth()
        let picker = ComboBox("Project", placeholder: "Search…")
        picker.title = "No Project"
        let first = width.measure(picker)
        picker.frame.size.width = 70
        #expect(width.measure(picker) == first)
        picker.title = "Show a project with a longer name"
        #expect(width.measure(picker) > first)
        picker.image = NSImage(systemSymbolName: "folder", accessibilityDescription: nil)
        #expect(width.measure(picker) == picker.fitted)
        picker.controlSize = .small
        picker.font = .systemFont(ofSize: 16)
        #expect(width.measure(picker) == picker.fitted)
        picker.image = nil
        #expect(width.measure(picker) == picker.fitted)
    }

    @Test func compactControlsRemainReachable() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 760, height: 540))
        defer { window.close() }
        root.toggleChanges()
        model.perform(.host(.mini))
        model.perform(.branch("feature/searchable-pickers"))
        model.perform(.account("personal"))
        model.perform(.access(.readOnly))
        model.perform(.location(.worktree))
        root.layoutSubtreeIfNeeded()
        let frame = try #require(root.superview)
        for container in [root.composer.controls as NSView, root.context] {
            let controls = container.subviews.compactMap { $0 as? NSControl }.filter {
                ($0 is NSButton) && !$0.isHiddenOrHasHiddenAncestor
            }
            #expect(controls.count >= 4)
            for (i, control) in controls.enumerated() {
                #expect(container.bounds.contains(control.frame))
                #expect(control.toolTip?.isEmpty == false)
                #expect(control.accessibilityLabel()?.isEmpty == false)
                #expect(!controls.dropFirst(i + 1).contains { $0.frame.intersects(control.frame) })
                guard control.isEnabled else { continue }
                let midpoint = CGPoint(x: control.bounds.midX, y: control.bounds.midY)
                let hit = frame.hitTest(control.convert(midpoint, to: frame.superview))
                #expect(hit === control || hit?.isDescendant(of: control) == true)
            }
        }
        #expect(!window.isVisible)
    }
}
