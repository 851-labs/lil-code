import AppKit
import Testing

@testable import LilCodeClient

@MainActor
func makeSetupPanel(
    detected: [LocalProvider: URL], selection: AccountChoice? = nil,
    detect: @escaping @Sendable (LocalProvider) async -> URL? = { _ in
        Issue.record("Unexpected detection")
        return nil
    },
    signIn: @escaping @MainActor (AccountChoice) async -> AccountSetupClient.SignIn = { _ in
        Issue.record("Unexpected sign-in")
        return .failed
    },
    openGuide: @escaping (URL) -> Bool = { _ in
        Issue.record("Unexpected installation guide")
        return false
    },
    loadAccounts: @escaping (AccountSetupClient.Request) -> Void = { _ in Issue.record("Unexpected account load")
    },
    addAccount: @escaping (AccountSetupClient.Request) -> Void = { _ in Issue.record("Unexpected key sheet") },
    connect: @escaping (AccountChoice) -> Void = { _ in Issue.record("Unexpected connection") },
    onCancel: @escaping @MainActor () -> Void = {}
) -> AccountSetupPanel {
    let client = AccountSetupClient(
        detect: detect, signIn: signIn, openGuide: openGuide, loadAccounts: loadAccounts,
        addAccount: addAccount, connect: connect)
    let model = AccountSetupModel(detected: detected, selection: selection, client: client)
    return AccountSetupPanel(model: model, onCancel: onCancel)
}

@MainActor
struct AccountSetupModelTests {
    /// This test client deliberately finishes after its caller has cancelled.
    @MainActor
    private final class Search {
        var pending: [(LocalProvider, CheckedContinuation<URL?, Never>)] = []
        func run(_ provider: LocalProvider) async -> URL? {
            await withCheckedContinuation { pending.append((provider, $0)) }
        }
        func finish() {
            for (_, reply) in pending { reply.resume(returning: nil) }
            pending.removeAll()
        }
    }

    @Test func cancellingOnFirstProgressUpdateNeverLaunchesSignIn() async throws {
        _ = NSApplication.shared
        let panel = makeSetupPanel(detected: [.codex: URL(filePath: "/Example/bin/codex")])
        defer { panel.close() }
        let model = try #require(panel.model)
        model.send(.signInRequired(.codex))
        model.changed = { [weak model] in
            guard let model, model.state.canCancelSignIn else { return }
            model.send(.cancelSignIn)
        }
        model.send(.signIn)
        let task = try #require(model.operation)
        await task.value
        #expect(task.isCancelled && model.operation == nil)
        #expect(model.state.needsSignIn && !model.state.signingIn)
        #expect(model.state.error == "Sign-in canceled.")
    }

    @Test func switchingOnFirstProgressUpdateNeverLaunchesTheOldSearch() async throws {
        _ = NSApplication.shared
        let panel = makeSetupPanel(detected: [:])
        defer { panel.close() }
        let model = try #require(panel.model)
        var search: Task<Void, Never>?
        model.changed = { [weak model] in
            guard let model, model.state.checkingTool else { return }
            search = model.operation
            model.send(.provider(.claude))
        }
        model.send(.checkAgain)
        let task = try #require(search)
        await task.value
        #expect(task.isCancelled && model.operation == nil)
        #expect(model.state.provider == .claude && model.state.progress == nil)
    }

    @Test func closingDuringDetectionCancelsWorkAndIgnoresItsLateReply() async throws {
        _ = NSApplication.shared
        let search = Search()
        defer { search.finish() }
        let panel = makeSetupPanel(detected: [:], detect: { await search.run($0) })
        let model = try #require(panel.model)
        model.send(.checkAgain)
        let task = try #require(model.operation)
        try await eventually { !search.pending.isEmpty }
        let text = panel.form.status.stringValue
        panel.close()
        #expect(task.isCancelled && model.operation == nil)
        search.pending.removeFirst().1.resume(returning: URL(filePath: "/Example/bin/codex"))
        await task.value
        model.send(.connect)
        #expect(model.state.executable == nil && panel.form.status.stringValue == text)
        #expect(!panel.window.isVisible)
    }

    @Test func changingProviderTwiceRejectsTheFirstResultEvenForTheSameProvider() async throws {
        _ = NSApplication.shared
        let search = Search()
        let panel = makeSetupPanel(detected: [:], detect: { await search.run($0) })
        defer {
            panel.close()
            search.finish()
        }
        let model = try #require(panel.model)
        let form = panel.form
        form.executable.check.performClick(nil)
        let first = try #require(model.operation)
        try await eventually { search.pending.count == 1 }
        try #require(form.providers.isEnabled)
        form.providers.selectedSegment = 1
        #expect(form.providers.sendAction(form.providers.action, to: form.providers.target))
        #expect(model.state.provider == .claude && first.isCancelled)
        model.send(.provider(.codex))
        model.send(.checkAgain)
        let second = try #require(model.operation)
        try await eventually { search.pending.count == 2 }
        #expect(search.pending.map(\.0) == [.codex, .codex])
        search.pending.removeFirst().1.resume(returning: URL(filePath: "/Example/old/codex"))
        await first.value
        #expect(model.state.executable == nil && !form.connect.isEnabled)
        #expect(model.operation == second && !second.isCancelled)
        let current = URL(filePath: "/Example/current/codex")
        search.pending.removeFirst().1.resume(returning: current)
        await second.value
        #expect(model.state.executable == current && form.connect.isEnabled)
        #expect(model.operation == nil)
    }

    @Test func closeWhileSigningInNeverConnectsOrReopensTheWindow() async throws {
        _ = NSApplication.shared
        var pending: CheckedContinuation<AccountSetupClient.SignIn, Never>?
        var cancelled = 0
        let panel = makeSetupPanel(
            detected: [.codex: URL(filePath: "/Example/bin/codex")],
            signIn: { _ in await withCheckedContinuation { pending = $0 } },
            onCancel: { cancelled += 1 })
        defer {
            panel.close()
            pending?.resume(returning: .cancelled())
        }
        panel.requireSignIn(.codex)
        panel.form.signIn.performClick(nil)
        let task = try #require(panel.model?.operation)
        try await eventually { pending != nil }
        panel.window.performClose(nil)
        #expect(task.isCancelled && cancelled == 1)
        pending?.resume(returning: .signedIn)
        pending = nil
        await task.value
        #expect(!panel.window.isVisible && cancelled == 1)
    }

    @Test func modelCanHandleSignInWithoutConstructingAView() async throws {
        let url = URL(filePath: "/Example/bin/codex")
        var requests = [AccountChoice]()
        let client = AccountSetupClient(
            detect: { _ in
                Issue.record("Unexpected search")
                return nil
            },
            signIn: { _ in .signedIn },
            openGuide: { _ in
                Issue.record("Unexpected guide")
                return false
            },
            loadAccounts: { _ in Issue.record("Unexpected account load") },
            addAccount: { _ in Issue.record("Unexpected key sheet") },
            connect: { requests.append($0) })
        let model = AccountSetupModel(detected: [.codex: url], client: client)
        model.send(.signIn)
        #expect(model.operation == nil)
        model.send(.signInRequired(.codex))
        model.send(.signIn)
        model.send(.provider(.claude))
        await model.operation?.value
        #expect(requests == [.init(provider: .codex, executable: url)])
        #expect(model.state.progress == "Connecting to Codex…")
        model.close()
    }
}
