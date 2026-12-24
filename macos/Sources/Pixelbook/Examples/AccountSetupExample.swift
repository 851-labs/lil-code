import AppKit
import LilCodeClient
import LilCodeUI

/// One simulated workspace per example. Provider discovery, the browser,
/// billing and the file picker never leave the gallery.
@MainActor
final class AccountSetupExample {
    private let group = ExampleGroup()
    private let result = label("", 14, .secondaryLabelColor, .medium)
    private weak var example: ComponentExample?
    private var signedIn = false
    private var added: Set<LocalProvider> = []

    private static nonisolated func tool(_ provider: LocalProvider) -> URL {
        URL(filePath: "/Sample/bin/" + provider.rawValue)
    }

    private lazy var model = makeModel()

    private func makeModel() -> AccountSetupModel {
        AccountSetupModel(
            detected: [.codex: Self.tool(.codex), .opencode: Self.tool(.opencode)],
            client: AccountSetupClient(
                detect: { Self.tool($0) },
                signIn: { [weak self] _ in
                    await Task.yield()
                    guard !Task.isCancelled else { return .cancelled() }
                    self?.signedIn = true
                    return .signedIn
                },
                openGuide: { [weak self] _ in
                    self?.example?.didChange("Sample guide · Choose Check Again to find the tool")
                    return true
                },
                loadAccounts: { [weak self] request in self?.load(request.provider) },
                addAccount: { [weak self] request in
                    self?.added.insert(request.provider)
                    self?.load(request.provider)
                },
                connect: { [weak self] choice in self?.connect(choice) }))

    }

    private lazy var form = AccountSetupForm(
        send: { [weak self] action in self?.model.send(action) },
        pick: { [weak self] provider in self?.model.send(.executable(provider, Self.tool(provider))) })

    func make() -> ComponentExample {
        let sample = ComponentExample(group, widths: 500...500, resettable: true) { _, _ in 500 }
        example = sample
        sample.note =
            "Try Connect, then sign in with a sample account. All tools, sign-ins and billing are simulated."
        sample.stop = { [self] in model.close() }
        result.isHidden = true
        result.alignment = .center
        group.add(form, result)
        group.arrange = { [weak self] size in
            self?.form.frame = CGRect(origin: .zero, size: size)
            self?.result.place(12, size.height / 2 - 12, size.width - 24, 24)
        }
        model.changed = { [weak self] in
            guard let self else { return }
            form.render(model.state)
        }
        model.dismiss = { [weak self] in self?.finish("Setup dismissed") }
        form.render(model.state)
        return sample
    }

    private func load(_ provider: LocalProvider) {
        var accounts = [LocalKeyAccount(id: "personal", name: "\(provider.title) API 1")]
        if added.contains(provider) { accounts.append(.init(id: "team", name: "\(provider.title) API 2")) }
        model.send(.accounts(accounts))
    }

    private func connect(_ choice: AccountChoice) {
        if choice.isSubscription && !signedIn {
            model.send(.signInRequired(choice.provider))
            return
        }
        let billing = choice.isSubscription ? "subscription" : "API account"
        finish("Connected to the sample \(choice.provider.title) \(billing)")
    }

    private func finish(_ message: String) {
        model.close()
        form.isHidden = true
        result.stringValue = message
        result.isHidden = false
        example?.didChange(message)
    }
}
