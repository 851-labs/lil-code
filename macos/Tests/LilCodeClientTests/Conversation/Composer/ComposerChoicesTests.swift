import AppKit
import DependenciesTestSupport
import Testing

@testable import LilCodeClient

@MainActor
@Suite(.dependency(\.uuid, .incrementing))
struct ComposerChoicesTests {
    private func workspace() -> ConnectedState {
        var state = ConnectedState(
            project: "Notes", provider: "Codex", accountID: "a", accountName: "Personal",
            projectID: "one", projectPath: "/work/left/Notes")
        state.accounts = [
            .init(id: "a", name: "Personal", provider: "Codex", subscription: true),
            .init(id: "b", name: "Team", provider: "OpenCode", subscription: false),
        ]
        state.harnesses = [
            .init(id: "codex", name: "Codex", setup: .subscription),
            .init(id: "opencode", name: "OpenCode", setup: .key),
            .init(id: "claude", name: "Claude Code", setup: .subscription),
        ]
        state.projects = [
            .init(id: "one", name: "Notes", path: "/work/left/Notes"),
            .init(id: "two", name: "Notes", path: "/work/right/Notes"),
        ]
        return state
    }

    @Test func onlyVisibleBillingSourcesCanBeChosenAndStaleChoicesAreIgnored() {
        let connection = WindowConnection(workspace())
        let model = ConversationModel(connection: connection)
        var requests: [String] = []
        connection.send = { intent in
            switch intent {
            case .chooseHarness(let harness): requests.append("connect " + harness)
            case .chooseAccount(let account): requests.append("use " + account)
            default: Issue.record("Unexpected account command")
            }
        }
        let initial = model.composerChoices.harness
        #expect(initial.items.map(\.option.id) == ["a", "b", "harness:claude", "action:manage"])
        #expect(initial.items.map(\.option.detail) == ["Subscription", "API billing", "Connect subscription", ""])
        #expect(initial.title == "Codex · Subscription")
        #expect(initial.description == "Codex · Personal · Subscription")
        func choose(_ id: String, from value: HarnessMenu) {
            model.chooseHarness(id, from: value) { Issue.record("Unexpected settings navigation") }
        }
        choose("a", from: initial)
        choose("harness:codex", from: initial)
        choose("harness:opencode", from: initial)
        #expect(requests.isEmpty)
        choose("harness:claude", from: initial)
        choose("b", from: initial)
        connection.state.accounts[0].needsConnection = true
        choose("a", from: initial)
        choose("b", from: initial)
        #expect(requests == ["connect claude", "use b"])
        let reconnect = model.composerChoices.harness
        #expect(reconnect.items.first?.option.detail == "Reconnect · Subscription")
        choose("a", from: reconnect)
        connection.state.locked = true
        choose("b", from: reconnect)
        choose("b", from: model.composerChoices.harness)
        #expect(requests == ["connect claude", "use b", "use a"])
    }

    @Test func projectMenuDistinguishesMissingAndHiddenFoldersWithoutChangingTheDraft() throws {
        let connection = WindowConnection(workspace())
        let model = ConversationModel(connection: connection)
        let preferences = DisplayPreferences()
        var requests: [String] = []
        connection.send = { intent in
            if case .chooseProject(let id) = intent {
                requests.append(id ?? "none")
            } else {
                Issue.record("Unexpected folder command")
            }
        }
        func menu() throws -> ContextChoices {
            try #require(model.contextChoices(hiddenProjects: preferences.hiddenProjects))
        }
        let original = try menu()
        #expect(original.project.selection == "folder:one")
        #expect(original.project.options.filter { $0.title == "Notes" }.map(\.detail) == ["left", "right"])
        model.toggleProjectVisibility("folder:two", from: original, preferences: preferences)
        let hidden = try menu()
        #expect(!hidden.project.options.contains { $0.id == "folder:two" })
        #expect(hidden.project.management?.contains { $0.title == "Show Notes" } == true)
        model.chooseProjectItem("folder:two", from: original, preferences: preferences)
        model.chooseProjectItem("folder:two", from: hidden, preferences: preferences)
        connection.state.locked = true
        model.toggleProjectVisibility("folder:two", from: hidden, preferences: preferences)
        #expect(preferences.hiddenProjects == ["two"])
        #expect(requests.isEmpty)
        connection.state.locked = false
        model.toggleProjectVisibility("folder:two", from: hidden, preferences: preferences)
        model.chooseProjectItem("folder:two", from: try menu(), preferences: preferences)
        #expect(requests == ["two"])
        connection.state.projects.removeFirst()
        let incomplete = try menu().project
        #expect(incomplete.options.contains { $0.id == incomplete.selection && $0.detail == "left" })
        connection.state.showArchivedConversation()
        #expect(model.contextChoices(hiddenProjects: []) == nil)
        #expect(!model.composerChoices.harness.enabled)
    }

    @Test func refreshingAnOpenPickerNeverRetargetsReturnToDifferentBilling() throws {
        _ = NSApplication.shared
        let live = ConnectedWindow(state: workspace())
        defer { live.window.close() }
        let content = try #require(live.window.contentView as? Content)
        let box = content.composer.identity
        live.window.layoutIfNeeded()
        box.performClick(nil)
        try #require(box.isAccessibilityExpanded())
        var updated = workspace()
        updated.fresh.text = "A new draft"
        live.render(updated)
        #expect(box.isAccessibilityExpanded())
        updated.accounts.reverse()
        live.render(updated)
        #expect(!box.isAccessibilityExpanded())
        #expect(box.selectedID == "a" && box.title == "Codex · Subscription")
        #expect(content.composer.editor.string == "A new draft")
    }
}
