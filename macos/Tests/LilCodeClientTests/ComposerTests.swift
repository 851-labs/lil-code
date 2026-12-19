import AppKit
import LilCodeUI
import Testing

@testable import LilCodeClient

@MainActor
struct ComposerTests {
    @Test func subscriptionAccessStaysVisibleAcrossLayoutAndApprovalChanges() throws {
        _ = NSApplication.shared
        for coding in [true, false] {
            var state = ConnectedState(
                project: "Sample", provider: "Claude Code", accountID: "a", accountName: "Claude Code",
                coding: coding, subscription: true)
            state.fresh.edit = coding
            state.canSend = true
            let live = ConnectedWindow(state: state)
            defer { live.window.close() }
            let root = try #require(live.window.contentView as? Content)
            let composer = root.composer
            let mode = composer.subscriptionMode
            for width in [1180, 710, 960] {
                live.window.setContentSize(.init(width: CGFloat(width), height: 590))
                live.window.layoutIfNeeded()
                #expect(!mode.isHidden && !mode.isEditable && !mode.isSelectable)
                #expect(composer.access.isHidden && !composer.access.isEnabled)
                #expect(mode.stringValue == (coding ? "Project Coding" : "Local Chat"))
                #expect(mode.frame.width >= mode.fittingSize.width.rounded(.down))
                #expect(mode.frame.maxX < composer.identity.frame.minX)
            }
            var row = ConnectedState.Row(id: "thread", title: "Review notes", model: "Default")
            row.input = state.fresh
            row.status = .approval(id: "once", summary: "Read notes", folder: "/project", details: "cat notes")
            state.threads = [row]
            state.selected = row.id
            state.canDecide = true
            live.render(state)
            live.window.layoutIfNeeded()
            let labels = root.transcript.footer.subviews.compactMap { ($0 as? NSTextField)?.stringValue }
            #expect(labels.contains("Claude Code on this Mac requests approval"))
            #expect(composer.identity.toolTip == "Claude Code subscription on this Mac")
            #expect(mode.stringValue == (coding ? "Project Coding" : "Local Chat"))
        }
    }

    @Test func apiBillingKeepsItsAccessPicker() throws {
        _ = NSApplication.shared
        var state = ConnectedState(
            project: "Sample", provider: "Codex", accountID: "a", accountName: "Example API",
            coding: true, subscription: false)
        state.fresh.edit = true
        let live = ConnectedWindow(state: state)
        defer { live.window.close() }
        let root = try #require(live.window.contentView as? Content)
        live.window.layoutIfNeeded()
        #expect(root.composer.subscriptionMode.isHidden)
        #expect(!root.composer.access.isHidden && root.composer.access.isEnabled)
        #expect(root.composer.access.title == "Read and edit")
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
                #expect(root.context.frame.maxY == composer.frame.minY - 7)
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
        #expect([project, branch, location].allSatisfy { $0.placement == .init() })
        #expect(host.placement == .init(alignment: .trailing))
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
        try choose(branch, "feature/searchable-pickers")
        #expect(model.draft.branch == "feature/searchable-pickers")
        window.makeFirstResponder(editor)
        editor.insertText("Unsent", replacementRange: editor.selectedRange())
        try choose(project, "lil-mux")
        #expect(editor.string.isEmpty && model.project == "lil-mux")
        #expect(branch.selectedID == "main")
        branch.choose("feature/searchable-pickers")
        #expect(model.draft.branch == "main")
        try choose(project, "lil-code")
        #expect(editor.string == "Unsent")
        #expect(branch.selectedID == "feature/searchable-pickers")
        try choose(location, "New Worktree")
        #expect(model.draft.location == .worktree)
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
        let submit = try #require(
            composer.controls.subviews.compactMap { $0 as? NSButton }.first { $0.accessibilityLabel() == "Send" })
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
