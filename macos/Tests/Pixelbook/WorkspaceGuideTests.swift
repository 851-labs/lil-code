import AppKit
import DependenciesTestSupport
import LilCodeFixtures
import LilCodeUI
import Testing

@testable import LilCodeClient
@testable import Pixelbook

@MainActor @Suite(.dependency(\.uuid, .incrementing))
struct WorkspaceGuideTests {
    private func fixture(_ page: ComponentStory) -> (NSWindow, Gallery) {
        _ = NSApplication.shared
        return galleryWindow(size: .init(width: 1220, height: 870), story: page)
    }

    private func control<T: NSView>(_ type: T.Type, in section: GuideSection) throws -> T {
        try #require(section.example.view.subviews.compactMap { $0 as? T }.first)
    }

    private func expectReadable(_ view: NSView, in frame: NSView, bitmap: NSBitmapImageRep) {
        let scale = CGFloat(bitmap.pixelsWide) / frame.bounds.width
        let area = view.convert(view.bounds, to: frame).insetBy(dx: 10, dy: 6)
        let top = frame.isFlipped ? area.minY : frame.bounds.height - area.maxY
        // A missing row is transparent, and an unrefreshed search
        // bezel can be solid white. Both have no internal contrast.
        var low: CGFloat = 1
        var high: CGFloat = 0
        var opaque = true
        for x in stride(from: Int(area.minX * scale), to: Int(area.maxX * scale), by: 2) {
            for y in stride(from: Int(top * scale), to: Int((top + area.height) * scale), by: 2) {
                guard let color = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
                let value = color.redComponent * color.alphaComponent
                if color.alphaComponent < 0.9 { opaque = false }
                low = min(low, value)
                high = max(high, value)
            }
        }
        #expect(high - low > 0.1)
        #expect(opaque)
    }

    @Test func newThreadReviewPreservesVisibleHistoryBelowThePinnedButton() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        model.perform(.newThread)
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1220, height: 840))
        defer { window.close() }
        window.appearance = NSAppearance(named: .darkAqua)
        window.layoutIfNeeded()
        root.layoutSubtreeIfNeeded()
        let frame = try #require(root.superview)
        let list = root.sidebar.list
        let top = try #require(root.sidebar.visibleThreads.first)
        let row = try #require(list.row(for: .thread(top)))
        let position = list.documentVisibleRect
        let bitmap = try Review.snapshot(frame, sidebar: root.sidebar, list: list)
        expectReadable(row, in: frame, bitmap: bitmap)
        #expect(list.documentVisibleRect == position && !list.isHidden && !window.isVisible)
        #expect(model.selected == nil && !model.hasProject && root.changes == nil)
    }

    @Test func repeatedOffscreenReviewsKeepTheSearchFieldAndNavigationReadable() throws {
        let (window, gallery) = fixture(.transcript)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let list = gallery.navigator.list
        let frame = try #require(gallery.superview)
        // Match --review welcome, including reusing a window initially on
        // Transcript and changing appearance after several capture passes.
        window.appearance = NSAppearance(named: .aqua)
        gallery.choose(.welcome)
        for (appearance, section) in [(NSAppearance.Name.aqua, 0), (.aqua, 1), (.darkAqua, 0), (.darkAqua, 1)] {
            window.appearance = NSAppearance(named: appearance)
            gallery.stage.reveal(section)
            window.layoutIfNeeded()
            gallery.layoutSubtreeIfNeeded()
            let position = list.documentVisibleRect
            let listFrame = list.frame
            let bitmap = try GalleryReview.snapshot(gallery)
            #expect(list.documentVisibleRect == position)
            #expect(list.frame == listFrame)
            #expect(!list.isHidden)
            let row = try #require(list.row(for: ComponentStory.welcome.id))
            for view in [gallery.navigator.search, row] as [NSView] {
                expectReadable(view, in: frame, bitmap: bitmap)
            }
        }
    }

    @Test func getStartedFocusesTheRealEditorAndAcceptsTheFirstKeystroke() throws {
        let (window, gallery) = fixture(.welcome)
        window.setContentSize(CGSize(width: 1490, height: 870))
        window.layoutIfNeeded()
        defer {
            gallery.stage.clear()
            window.close()
        }
        #expect(!window.isVisible)
        #expect(Catalog.matching("onboarding").flatMap(\.leaves).map(\.id) == ["welcome"])
        #expect(gallery.inspector.list.items.map(\.title) == ComponentStory.welcome.variants)
        let ready = gallery.stage.sections[0]
        let sibling = try control(Content.self, in: gallery.stage.sections[1])
        for provider in ["codex", "claude"] {
            let view = try control(WelcomeView.self, in: ready)
            #expect(ready.preview.bounds.size == WelcomeView.size)
            #expect(view.frame == ready.preview.bounds)
            let button = view.start
            #expect(button.accessibilityLabel() == "Get Started")
            #expect(window.makeFirstResponder(button))
            if provider == "codex" {
                button.performClick(nil)
            } else {
                let enter = try #require(
                    NSEvent.keyEvent(
                        with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                        windowNumber: window.windowNumber, context: nil, characters: "\r",
                        charactersIgnoringModifiers: "\r", isARepeat: false, keyCode: 36))
                button.keyDown(with: enter)
            }
            let content = try control(Content.self, in: ready)
            #expect(ready.preview.frame.width == ComponentExample.columnWidth)
            #expect(content.frame == ready.preview.bounds)
            let editor = content.composer.editor
            #expect(window.firstResponder === editor)
            editor.insertText("A", replacementRange: editor.selectedRange())
            #expect(content.model.draft.text == "A" && sibling.composer.editor.string.isEmpty)
            let picker = content.composer.identity
            #expect(!content.model.available && picker.title == "Choose Harness")
            #expect(content.model.connection?.state.canSend == false)
            content.composer.send()
            #expect(content.model.current == nil && editor.string == "A")
            picker.choose("harness:" + provider)
            let state = try #require(content.model.connection?.state)
            #expect(state.subscription && state.accountID == provider && state.canSend)
            #expect(editor.string == "A" && window.firstResponder === editor)
            #expect(state.accounts.count == 1 && state.projects.isEmpty && state.projectID == nil)
            #expect(
                content.model.draft.access == .none && !content.context.isHidden
                    && content.context.project.title == "No Project")
            #expect(content.composer.access.isHidden && !content.composer.noProject.isHidden)
            #expect(content.composer.noProject.stringValue == "No project access")
            #expect(content.composer.identity.title.contains("Subscription"))
            content.composer.send()
            #expect(content.model.current?.entries.first?.block == .prompt("A"))
            if provider == "codex" {
                window.layoutIfNeeded()
                picker.performClick(nil)
                picker.panel.layoutSubtreeIfNeeded()
                func labels(_ view: NSView) -> [NSTextField] {
                    if let text = view as? NSTextField { return [text] }
                    return view.subviews.flatMap { labels($0) }
                }
                for title in ["New Chat with Claude Code", "Connect subscription"] {
                    let field = try #require(labels(picker.panel).first { $0.stringValue == title })
                    #expect(!field.isHiddenOrHasHiddenAncestor)
                    #expect(field.frame.width >= field.fittingSize.width)
                }
                picker.dismiss()
            }
            try #require(ready.resetButton).invoke()
            window.layoutIfNeeded()
            #expect(view.window == nil && editor.window == nil)
            #expect(try control(Content.self, in: gallery.stage.sections[1]) === sibling)
        }
    }

    @Test func compactWelcomeRevealsTheEditorAndResetsToThePanelSize() throws {
        let (window, gallery) = fixture(.welcome)
        defer {
            gallery.stage.clear()
            window.close()
        }
        window.setContentSize(CGSize(width: 820, height: 550))
        window.layoutIfNeeded()
        let ready = gallery.stage.sections[0]
        let panel = try control(WelcomeView.self, in: ready)
        let viewport = try #require(panel.enclosingScrollView)
        panel.start.performClick(nil)
        let content = try control(Content.self, in: ready)
        #expect(window.firstResponder === content.composer.editor)
        #expect(viewport.documentVisibleRect.contains(content.composer.frame))
        #expect(content.composer.visibleRect.contains(content.composer.bounds))
        #expect(content.frame == ready.preview.bounds)
        #expect(content.sidebar.toggle.visibleRect.contains(content.sidebar.toggle.bounds))
        try #require(ready.resetButton).invoke()
        window.layoutIfNeeded()
        #expect(viewport.documentVisibleRect == CGRect(origin: .zero, size: WelcomeView.size))
        #expect(try control(WelcomeView.self, in: ready).frame == ready.preview.bounds)
    }

    @Test func firstThreadDistinguishesSubscriptionAndAPISetupWithoutSelectingEither() throws {
        let (window, gallery) = fixture(.welcome)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let sections = gallery.stage.sections
        #expect(sections.count == 3)
        let content = try control(Content.self, in: sections[1])
        let picker = content.composer.identity
        #expect(picker.options.map(\.title) == ["Codex", "Claude Code", "OpenCode", "Manage Accounts…"])
        #expect(
            picker.options.prefix(3).map(\.detail) == [
                "Connect subscription", "Connect subscription", "Set up API billing",
            ])
        picker.choose("harness:opencode")
        #expect(sections[1].feedback.stringValue.contains("API key"))
        #expect(!content.model.available && picker.selectedID == nil)
    }

    @Test func resettingAnExampleDisconnectsOnlyItsOldWorkspace() throws {
        let (window, gallery) = fixture(.welcome)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let section = gallery.stage.sections[1]
        let old = try control(Content.self, in: section).model
        old.perform(.addAccount)
        #expect(section.feedback.stringValue == "Added Codex")
        try #require(section.resetButton).invoke()

        let fresh = try control(Content.self, in: section).model
        #expect(fresh !== old)
        old.perform(.addAccount)
        #expect(section.feedback.stringValue.isEmpty)
        #expect(old.connection?.state.accounts.map(\.id) == [ExampleWorkspace.codex.id])
        #expect(fresh.connection?.state.accounts.isEmpty == true)
        fresh.perform(.addAccount)
        #expect(section.feedback.stringValue == "Added Codex")
        #expect(fresh.connection?.state.accounts.map(\.id) == [ExampleWorkspace.codex.id])
    }

    @Test func sharedHistoryKeepsRepliesWithTheOriginalHarness() throws {
        let (window, gallery) = fixture(.welcome)
        defer {
            gallery.stage.clear()
            window.close()
        }
        gallery.stage.reveal(2)
        let content = try control(Content.self, in: gallery.stage.sections[2])
        window.layoutIfNeeded()
        #expect(content.sidebar.frame.width > 0)
        #expect(!content.sidebar.isHiddenOrHasHiddenAncestor)
        let editor = content.composer.editor
        let picker = content.composer.identity
        let model = content.model
        let order = model.threads.map(\.title)
        #expect(order == ["Plan a trail map", "Map shortcuts"])
        #expect(model.current?.title == order.first)
        #expect(picker.options.contains { $0.title == "New Chat with Claude Code" })
        editor.insertText("Mark the crossing.", replacementRange: editor.selectedRange())
        model.perform(.select(try #require(model.threads.last).id))
        #expect(model.current?.title == order.last && picker.selectedID == "claude")
        #expect(editor.string.isEmpty && model.threads.map(\.title) == order)
        #expect(model.threads.first?.entries.isEmpty == true)
        editor.insertText("What about shortcuts?", replacementRange: editor.selectedRange())
        picker.choose("codex")
        #expect(model.current == nil && editor.string.isEmpty)
        model.perform(.select(try #require(model.threads.first).id))
        #expect(editor.string == "Mark the crossing." && picker.selectedID == "codex")
        model.perform(.select(try #require(model.threads.last).id))
        #expect(editor.string == "What about shortcuts?" && picker.selectedID == "claude")
        let current = try #require(model.selected)
        content.sidebar.organize(.archive(current, true))
        #expect(model.current?.archived == true && !editor.isEditable && !model.canSend(editor.string))
        content.sidebar.organize(.archive(current, false), reveal: current)
        #expect(model.current?.archived == false && editor.isEditable && editor.string == "What about shortcuts?")
        #expect(picker.selectedID == "claude")
    }

    @Test func sidebarNavigatesAcrossSameNamedProjectsAndReturnsToAnEmptyDraft() throws {
        let (window, gallery) = fixture(.sidebar)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let empty = try control(Sidebar.self, in: gallery.stage.sections[0])
        #expect(empty.visibleThreads.isEmpty && empty.newThread.isEnabled)
        #expect(empty.newThread.accessibilityLabel() == "New Thread")
        let button = empty.newThread.convert(empty.newThread.bounds, to: empty)
        let toolbar = empty.toggle.convert(empty.toggle.bounds, to: empty)
        #expect(button.minY >= toolbar.maxY)
        #expect(button.maxY <= empty.list.topPadding)
        let background = empty.contextMenu(for: nil)
        #expect(background.item(withTitle: "New Section…")?.isEnabled == true)
        let grouping = try #require(background.item(withTitle: "Grouping")?.submenu)
        #expect(grouping.item(withTitle: "None")?.state == .on)

        gallery.stage.reveal(2)
        let side = try control(Sidebar.self, in: gallery.stage.sections[2])
        let model = side.model
        #expect(side.rows.contains { $0.item == .group(.project("work")) && $0.title == "Fieldbook · Work" })
        #expect(side.rows.contains { $0.item == .group(.project("home")) && $0.title == "Fieldbook · Home" })
        #expect(model.connection?.state.projectID == "work" && model.connection?.state.accountID == "codex")
        let other = try #require(model.threads.first { $0.title == "Map shortcuts" })
        side.list.activate(.thread(other.id), via: .keyboard)
        #expect(model.selected == other.id && window.firstResponder === side.list)
        #expect(model.connection?.state.projectID == "home" && model.connection?.state.accountID == "claude")
        #expect(model.current?.entries.isEmpty == false && side.arrangement.grouping == .project)
        side.groupBy(.none)
        #expect(model.selected == other.id && model.connection?.state.projectID == "home")
        side.newThread.invoke()
        #expect(model.selected == nil && model.connection?.state.projectID == nil)
        #expect(side.visibleThreads.count == 2 && empty.visibleThreads.isEmpty)
    }

    @Test func projectBarShowsOnlySupportedHostAndLocationChoices() throws {
        let (window, gallery) = fixture(.location)
        defer {
            gallery.stage.clear()
            window.close()
        }
        func bar(_ index: Int) throws -> ContextBar {
            gallery.stage.reveal(index)
            return try #require(gallery.stage.sections[index].example.view as? ContextBar)
        }
        let empty = try bar(0)
        #expect(empty.host.options.map(\.title) == ["This Mac"] && empty.project.title == "No Project")
        #expect(empty.location.isHidden && empty.branch.isHidden)
        empty.project.choose("add")
        #expect(empty.project.selectedID == "folder:work")
        #expect(!empty.location.isHidden && !empty.location.isEnabled && empty.branch.isHidden)
        let local = try bar(1)
        #expect(local.location.title == "Project folder" && local.location.isEnabled && local.branch.isHidden)
        let worktree = try bar(2)
        #expect(worktree.location.selectedID == Location.worktree.rawValue)
        #expect(!worktree.branch.isHidden && worktree.branch.isEnabled)
        #expect(try bar(3).host.options.map(\.title) == Host.allCases.map(\.rawValue))
    }

    @Test func sampleFoldersUseStableIDsAndNeverCarryPermissionsAcrossDrafts() throws {
        let (window, gallery) = fixture(.welcome)
        defer {
            gallery.stage.clear()
            window.close()
        }
        gallery.stage.reveal(1)
        let content = try control(Content.self, in: gallery.stage.sections[1])
        let folders = content.context.project
        #expect(folders.selectedID == "none" && folders.options.map(\.id) == ["none", "add", "manage"])
        let composer = content.composer
        composer.identity.choose("harness:codex")
        composer.editor.insertText("A question", replacementRange: composer.editor.selectedRange())
        folders.choose("add")
        let first = try #require(folders.selectedID)
        #expect(content.model.draft.access == .none && composer.editor.string == "A question")
        #expect(composer.access.options.map(\.id) == Access.allCases.map(\.rawValue))
        composer.access.choose(Access.ask.rawValue)
        content.context.location.choose(Location.worktree.rawValue)
        #expect(content.model.draft.access == .ask && content.model.draft.location == .worktree)
        folders.choose("add")
        let second = try #require(folders.selectedID)
        let matches = folders.options.filter { $0.title == "Fieldbook" }
        try #require(first != second && matches.count == 2)
        #expect(matches[0].detail != matches[1].detail)
        #expect(content.model.draft.access == .none && content.model.draft.location == .local)
        composer.access.choose(Access.readOnly.rawValue)
        #expect(content.model.draft.access == .readOnly && composer.editor.string == "A question")
        folders.choose(first)
        #expect(window.firstResponder === composer.editor)
        #expect(content.model.draft.access == .none && composer.editor.string == "A question")
        folders.choose(second)
        #expect(content.model.draft.access == .none && composer.editor.string == "A question")
        folders.choose("add")
        #expect(folders.title == "Chats" && folders.selectedID == "folder:chats")
        content.actions.onPress(1)
        #expect(folders.selectedID == "none" && content.changes == nil)
        #expect(composer.editor.string.isEmpty && content.model.draft.access == .none)
        #expect(composer.access.isHidden && !content.context.isHidden)
    }

    @Test func composerShowsBillingProjectScopeAndApprovalForOnlyTheRequestedTurn() throws {
        let (window, gallery) = fixture(.composer)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let sections = gallery.stage.sections
        let draft = try control(Composer.self, in: sections[1])
        let initial = draft.editor.string
        #expect(draft.access.selectedID == Access.none.rawValue)
        draft.identity.choose(ExampleWorkspace.api.id)
        #expect(draft.identity.title.contains("API billing") && draft.editor.string == initial)
        draft.identity.choose(ExampleWorkspace.codex.id)
        #expect(draft.identity.title.contains("Subscription") && draft.editor.string == initial)
        let read = try control(Composer.self, in: sections[4])
        let ask = try control(Composer.self, in: sections[5])
        #expect(read.access.selectedID == Access.readOnly.rawValue)
        #expect(ask.access.selectedID == Access.ask.rawValue)
        #expect(ask.access.toolTip?.contains(ExampleWorkspace.fieldbook.path) == true)
        let footer = try control(TurnFooter.self, in: sections[5])
        ask.send()
        #expect(!footer.isHidden && footer.primary.isEnabled)
        #expect(ask.access.selectedID == Access.none.rawValue)
        footer.secondary.performClick(nil)
        #expect(footer.isHidden)
        #expect(read.access.selectedID == Access.readOnly.rawValue && draft.editor.string == initial)
    }
}
