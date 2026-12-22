import AppKit
import LilCodeUI
import Testing

@testable import LilCodeClient
@testable import Pixelbook

@MainActor struct WorkspaceGuideTests {
    private func fixture(_ page: ComponentStory) -> (NSWindow, Gallery) {
        _ = NSApplication.shared
        return galleryWindow(size: .init(width: 1220, height: 870), story: page)
    }

    private func control<T: NSView>(_ type: T.Type, in section: GuideSection) throws -> T {
        try #require(section.example.view.subviews.compactMap { $0 as? T }.first)
    }

    @Test func repeatedOffscreenReviewsKeepTheSearchFieldAndNavigationReadable() throws {
        let (window, gallery) = fixture(.welcome)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let list = gallery.navigator.list
        let frame = try #require(gallery.superview)
        for appearance in [NSAppearance.Name.aqua, .darkAqua, .darkAqua] {
            window.appearance = NSAppearance(named: appearance)
            window.layoutIfNeeded()
            let position = list.documentVisibleRect
            let bitmap = try GalleryReview.snapshot(gallery)
            #expect(list.documentVisibleRect == position)
            let scale = CGFloat(bitmap.pixelsWide) / frame.bounds.width
            let row = try #require(list.row(for: ComponentStory.welcome.id))
            for view in [gallery.navigator.search, row] as [NSView] {
                let area = view.convert(view.bounds, to: frame).insetBy(dx: 10, dy: 6)
                let top = frame.isFlipped ? area.minY : frame.bounds.height - area.maxY
                // A missing row is transparent, and an unrefreshed search
                // bezel can be solid white. Both have no internal contrast.
                var low: CGFloat = 1
                var high: CGFloat = 0
                for x in stride(from: Int(area.minX * scale), to: Int(area.maxX * scale), by: 2) {
                    for y in stride(from: Int(top * scale), to: Int((top + area.height) * scale), by: 2) {
                        guard let color = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
                        let value = color.redComponent * color.alphaComponent
                        low = min(low, value)
                        high = max(high, value)
                    }
                }
                #expect(high - low > 0.1)
            }
        }
    }

    @Test func oneSubscriptionActionFocusesTheRealEditorAndAcceptsTheFirstKeystroke() throws {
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
        for provider in WelcomeView.Provider.allCases {
            let view = try control(WelcomeView.self, in: ready)
            #expect(ready.preview.bounds.size == WelcomeView.size)
            #expect(view.frame == ready.preview.bounds)
            let button = provider == .codex ? view.codex : view.claude
            #expect(button.accessibilityLabel()?.contains("subscription") == true)
            #expect(window.makeFirstResponder(button))
            if provider == .codex {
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
            let state = try #require(content.model.connection?.state)
            #expect(state.subscription && state.accountID == provider.rawValue && state.canSend)
            #expect(state.accounts.count == 1 && state.projects.isEmpty && state.projectID == nil)
            #expect(content.model.draft.access == .none && content.context.isHidden)
            #expect(content.composer.access.isHidden && !content.composer.noProject.isHidden)
            #expect(content.composer.noProject.stringValue == "No project access")
            #expect(content.composer.identity.title.contains("Subscription"))
            content.composer.send()
            #expect(content.model.current?.entries.first?.block == .prompt("A"))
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
        panel.codex.performClick(nil)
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

    @Test func missingAndBusyProvidersKeepRecoverySeparateFromTheHappyPath() throws {
        let (window, gallery) = fixture(.welcome)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let sections = gallery.stage.sections
        let ready = try control(WelcomeView.self, in: sections[0])
        let missing = try control(WelcomeView.self, in: sections[2])
        let busy = try control(WelcomeView.self, in: sections[3])
        let retry = try control(WelcomeView.self, in: sections[4])
        #expect(!busy.codex.isEnabled && !busy.claude.isEnabled && !busy.more.isEnabled)
        #expect(sections[3].resetButton == nil)
        #expect(!retry.status.stringValue.isEmpty && retry.codex.isEnabled)
        #expect(ready.codex.frame == busy.codex.frame && ready.claude.frame == retry.claude.frame)
        missing.more.performClick(nil)
        #expect(sections[2].feedback.stringValue.contains("separately billed"))
        #expect(missing.codex.title != ready.codex.title)
        missing.codex.performClick(nil)
        #expect(missing.codex.title == ready.codex.title && missing.claude.title != ready.claude.title)
        #expect(missing.window === window)
        missing.codex.performClick(nil)
        #expect(try control(Content.self, in: sections[2]).model.draft.access == .none)
    }

    @Test func sampleFoldersUseStableIDsAndNeverCarryPermissionsAcrossDrafts() throws {
        let (window, gallery) = fixture(.welcome)
        defer {
            gallery.stage.clear()
            window.close()
        }
        gallery.stage.reveal(1)
        let content = try control(Content.self, in: gallery.stage.sections[1])
        let folders = try #require(content.sidebar.projects)
        #expect(folders.chats.selectedID == .chats && folders.list.items.isEmpty)
        let composer = content.composer
        composer.editor.insertText("A question", replacementRange: composer.editor.selectedRange())
        folders.addProject.performClick(nil)
        let first = try #require(content.model.connection?.state.projectID)
        #expect(content.model.draft.access == .none && composer.editor.string.isEmpty)
        #expect(composer.access.options.map(\.id) == Access.allCases.map(\.rawValue))
        composer.editor.insertText("Run the tests.", replacementRange: composer.editor.selectedRange())
        composer.access.choose(Access.ask.rawValue)
        #expect(content.model.draft.access == .ask)
        folders.addProject.performClick(nil)
        let second = try #require(content.model.connection?.state.projectID)
        try #require(first != second && folders.list.items.count == 2)
        #expect(folders.list.items[0].subtitle != folders.list.items[1].subtitle)
        #expect(content.model.draft.access == .none)
        composer.access.choose(Access.readOnly.rawValue)
        #expect(content.model.draft.access == .readOnly && composer.editor.string.isEmpty)
        folders.list.activate(.init(id: first), via: .keyboard)
        #expect(window.firstResponder === folders.list)
        #expect(content.model.draft.access == .ask && composer.editor.string == "Run the tests.")
        folders.list.activate(.init(id: second))
        #expect(content.model.draft.access == .none && composer.editor.string.isEmpty)
        folders.addProject.performClick(nil)
        let folder = try #require(folders.list.items.last)
        #expect(folder.title == "Chats" && !folder.subtitle.isEmpty)
        #expect(folders.chats.selectedID == nil && folders.list.selectedID == folder.id)
        folders.chats.activate(.chats)
        #expect(folders.chats.selectedID == .chats && folders.list.selectedID == nil)
        #expect(composer.editor.string == "A question" && content.model.draft.access == .none)
        #expect(composer.access.isHidden && content.context.isHidden)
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
        #expect(draft.identity.title.contains("API billing") && draft.editor.string.isEmpty)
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
