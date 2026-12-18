import AppKit
import Testing

@testable import LilCode

@MainActor
struct ComposerTests {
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
            #expect(composer.material.frame == composer.bounds)
            #expect(composer.controls.bounds.size == composer.bounds.size)
            #expect(editor.isDescendant(of: composer.controls) && !editor.drawsBackground)
            #expect(window.makeFirstResponder(editor))
            #expect(window.firstResponder === editor)
        }
    }

    @Test func nativeMenusKeepProjectDraftAndBindIdentity() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 760, height: 540))
        defer { window.close() }
        let composer = root.composer
        let editor = composer.editor
        let popups = (composer.controls.subviews + root.context.subviews).compactMap { $0 as? NSPopUpButton }
        let project = try #require(popups.first { $0.accessibilityLabel() == "Project" })
        let host = try #require(popups.first { $0.accessibilityLabel() == "Host" })
        let access = try #require(popups.first { $0.accessibilityLabel() == "Access" })
        let account = try #require(popups.first { $0.accessibilityLabel() == "Account" })
        let engine = try #require(popups.first { $0.accessibilityLabel() == "Model" })
        let location = try #require(root.context.subviews.compactMap { $0 as? NSSegmentedControl }.first)
        func choose(_ control: NSPopUpButton, _ title: String) throws {
            control.selectItem(withTitle: title)
            try #require(control.titleOfSelectedItem == title)
            try #require(control.sendAction(control.action, to: control.target))
            root.layoutSubtreeIfNeeded()
        }
        window.makeFirstResponder(editor)
        editor.insertText("Unsent", replacementRange: editor.selectedRange())
        try choose(project, "lil-mux")
        #expect(editor.string.isEmpty && model.project == "lil-mux")
        try choose(project, "lil-code")
        #expect(editor.string == "Unsent")
        location.selectedSegment = 1
        #expect(location.sendAction(location.action, to: location.target))
        #expect(model.draft.location == .worktree)
        try choose(host, "Mac mini")
        #expect(!model.available && composer.height == 132)
        var managed = false
        composer.openAccounts = { managed = true }
        try choose(account, "Manage Accounts…")
        #expect(managed && account.titleOfSelectedItem == "Work")
        try choose(account, "Personal")
        try choose(engine, "Quick")
        try choose(access, "Read only")
        #expect(model.available && model.draft.access == .readOnly)
        #expect(model.draft.identity.model == "Quick" && model.draft.identity.provider == "Claude")
        let submit = try #require(
            composer.controls.subviews.compactMap { $0 as? NSButton }.first { $0.accessibilityLabel() == "Send" })
        #expect(submit.sendAction(submit.action, to: submit.target))
        #expect(model.current?.phase == .streaming && model.current?.draft.location == .worktree)
        #expect(location.isHidden && host.isHidden && project.isHidden && !account.isEnabled)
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
        model.perform(.account("personal"))
        model.perform(.access(.readOnly))
        model.perform(.location(.worktree))
        root.layoutSubtreeIfNeeded()
        let frame = try #require(root.superview)
        for container in [root.composer.controls as NSView, root.context] {
            let controls = container.subviews.compactMap { $0 as? NSControl }.filter {
                ($0 is NSButton || $0 is NSSegmentedControl) && !$0.isHiddenOrHasHiddenAncestor
            }
            #expect(controls.count >= 3)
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
