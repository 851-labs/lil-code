import Foundation

/// Settings never submit a choice until the user explicitly connects.
package struct AccountSetupState: Sendable {
    package enum Action {
        case back
        case provider(LocalProvider)
        case apiBilling
        case executable(LocalProvider, URL)
        case checkAgain
        case installGuide
        case signIn
        case signInRequired(LocalProvider)
        case cancelSignIn
        case finishedSignIn(AccountChoice)
        case found(LocalProvider, URL?)
        case loadAccounts
        case addAccount
        case accounts([LocalKeyAccount])
        case account(String?)
        case model(String)
        case allow(Bool)
        case connect
        case busy(String)
        case error(
            String, canStop: Bool = false, missingTool: LocalProvider? = nil, signIn: LocalProvider? = nil)
        case stopped
    }

    enum Effect {
        case detect(LocalProvider)
        case installGuide(LocalProvider)
        case signIn(AccountChoice)
        case cancelSignIn
        case loadAccounts(AccountSetupClient.Request)
        case addAccount(AccountSetupClient.Request)
        case connect(AccountChoice)
    }

    private var detected: [LocalProvider: URL]
    private var choices: [LocalProvider: URL]
    private var loadingAccounts = false
    private(set) var checkingTool = false
    var canChooseProvider: Bool { checkingTool || (progress == nil && !needsSignIn) }
    private enum SignIn { case ready, waiting, cancelling }
    private var signIn: SignIn?
    package var needsSignIn: Bool { signIn != nil }
    var showsLoginHint: Bool { needsSignIn && error == nil && progress == nil }
    package var signingIn: Bool { signIn == .waiting || signIn == .cancelling }
    package var canCancelSignIn: Bool { signIn == .waiting }
    package private(set) var provider: LocalProvider
    package private(set) var usesAPI: Bool
    package private(set) var accounts = [LocalKeyAccount]()
    package private(set) var accountID: String?
    package private(set) var model: String
    package private(set) var allowsAPI = false
    package private(set) var progress: String?
    package private(set) var error: String? {
        didSet {
            canStop = false
            notice = nil
        }
    }
    package private(set) var canStop = false
    package private(set) var notice: String?

    package init(detected: [LocalProvider: URL], selection: AccountChoice?) {
        self.detected = detected
        choices = detected
        // All tools are launch options. Keep a previous custom installation
        // when switching accounts, without carrying over API billing consent.
        if let previous = selection?.tools { choices.merge(previous) { _, saved in saved } }
        provider = selection?.provider ?? LocalProvider.allCases.first { detected[$0] != nil } ?? .codex
        usesAPI = selection?.keyAccountID != nil || !provider.supportsSubscription
        model = selection?.model ?? ""
    }

    package var executable: URL? { choices[provider] }
    package var isDetected: Bool { executable != nil && executable == detected[provider] }
    package var modelReady: Bool { provider != .opencode || LocalProvider.isOpenCodeModel(model) }
    package var canConnect: Bool {
        progress == nil && executable != nil && modelReady && (!usesAPI || (accountID != nil && allowsAPI))
    }

    private mutating func clearAccounts() {
        signIn = nil
        accounts = []
        accountID = nil
        allowsAPI = false
        error = nil
    }

    private mutating func choose(_ next: LocalProvider, api: Bool = false) {
        checkingTool = false
        progress = nil
        provider = next
        usesAPI = api || !next.supportsSubscription
        model = ""
        clearAccounts()
    }

    private var selection: AccountChoice? {
        guard canConnect, let executable else { return nil }
        return AccountChoice(
            provider: provider, executable: executable, detected: choices, keyAccountID: accountID,
            model: provider == .opencode ? model : nil)
    }

    private mutating func connect() -> Effect? {
        guard let selection else { return nil }
        progress = "Connecting to \(provider.title)…"
        error = nil
        return .connect(selection)
    }

    mutating func apply(_ action: Action) -> Effect? {
        switch action {
        case .busy(let message):
            progress = message
            error = nil
        case .signInRequired(let requested):
            guard requested == provider, !usesAPI, executable != nil, !signingIn else { return nil }
            signIn = .ready
            progress = nil
            error = nil
        case .cancelSignIn:
            guard canCancelSignIn else { return nil }
            signIn = .cancelling
            progress = "Cancelling sign-in…"
            return .cancelSignIn
        case .finishedSignIn(let choice):
            guard signIn == .waiting, choice.provider == provider, choice.isSubscription,
                choice.tools == choices
            else { return nil }
            signIn = .ready
            progress = "Connecting to \(provider.title)…"
            return .connect(choice)
        case .error(let message, let available, let missingTool, let loginProvider):
            loadingAccounts = false
            checkingTool = false
            progress = nil
            if let missingTool, missingTool == provider {
                choices[provider] = nil
                clearAccounts()
            }
            allowsAPI = false
            error = message
            canStop = available
            signIn = loginProvider == provider && !usesAPI && executable != nil ? .ready : nil
        case .stopped:
            checkingTool = false
            loadingAccounts = false
            progress = nil
            clearAccounts()
            notice =
                usesAPI
                ? "Server stopped. Load accounts again, then choose Connect."
                : "Server stopped. Choose Connect to start the bundled server."
        case .accounts(let result):
            guard loadingAccounts else { return nil }
            loadingAccounts = false
            progress = nil
            accounts = result
            if result.isEmpty {
                notice = "No \(provider.title) API accounts found. Choose Add Account to save a key."
            }
        case .found(let selected, let url):
            guard checkingTool, provider == selected else { return nil }
            checkingTool = false
            progress = nil
            if let url {
                detected[provider] = url
                choices[provider] = url
                notice = "Found \(provider.title) on this Mac."
            } else {
                error = "Couldn’t find \(provider.title). Install it or choose its native executable."
            }
        // Switching providers can supersede a passive search. Account
        // changes and interactive sign-in must finish or cancel first.
        case .provider(let next):
            guard canChooseProvider, provider != next || (usesAPI && next.supportsSubscription) else { return nil }
            choose(next)
        case .apiBilling:
            guard canChooseProvider, !usesAPI || provider != .codex else { return nil }
            choose(.codex, api: true)
        case _ where progress != nil:
            break
        case .back:
            choose(provider)
        case .connect:
            return connect()
        case .signIn:
            guard signIn == .ready, let selection, selection.isSubscription else { return nil }
            signIn = .waiting
            progress = "Finish signing in using your browser."
            error = nil
            return .signIn(selection)
        case _ where needsSignIn:
            break
        case .executable(let forProvider, let url):
            guard provider == forProvider else { return nil }
            choices[provider] = url
            clearAccounts()
        case .installGuide:
            guard executable == nil else { return nil }
            return .installGuide(provider)
        case .checkAgain:
            clearAccounts()
            checkingTool = true
            progress = "Looking for \(provider.title)…"
            return .detect(provider)
        case .loadAccounts, .addAccount:
            guard usesAPI, provider.supportsKey, executable != nil else { return nil }
            clearAccounts()
            loadingAccounts = true
            if case .addAccount = action {
                progress = "Checking the local server…"
                return .addAccount(.init(provider: provider, tools: choices))
            }
            progress = "Loading \(provider.title) API accounts…"
            return .loadAccounts(.init(provider: provider, tools: choices))
        case .account(let id):
            guard usesAPI else { return nil }
            accountID = accounts.first { $0.id == id }?.id
            allowsAPI = false
            error = nil
        case .model(let value):
            guard provider == .opencode, value != model else { return nil }
            model = value
            allowsAPI = false
        case .allow(let consent):
            allowsAPI = consent && usesAPI && accountID != nil && modelReady
        }
        return nil
    }
}
