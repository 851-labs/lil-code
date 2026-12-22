import Foundation

/// Finding an executable doesn't imply a login. Only a subscription button or
/// an explicit Connect in account options can submit a choice to the service.
struct LocalSetupState: Sendable {
    enum Action {
        case subscription(LocalProvider)
        case options(LocalProvider? = nil)
        case back
        case provider(LocalProvider)
        case apiBilling
        case executable(LocalProvider, URL)
        case checkAgain
        case installGuide
        case signIn
        case cancelSignIn
        case finishedSignIn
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
        case signIn(LocalSelection)
        case cancelSignIn
        case loadAccounts(ServiceLaunch)
        case addAccount(ServiceLaunch)
        case connect(LocalSelection)
    }

    private var detected: [LocalProvider: URL]
    private var choices: [LocalProvider: URL]
    private var loadingAccounts = false
    private var checkingTool = false
    private(set) var showsOptions = false
    private enum SignIn { case ready, waiting, cancelling }
    private var signIn: SignIn?
    var needsSignIn: Bool { signIn != nil }
    var signingIn: Bool { signIn == .waiting || signIn == .cancelling }
    var canCancelSignIn: Bool { signIn == .waiting }
    private(set) var provider: LocalProvider
    private(set) var usesAPI: Bool
    private(set) var accounts = [LocalKeyAccount]()
    private(set) var accountID: String?
    private(set) var model: String
    private(set) var allowsAPI = false
    private(set) var progress: String?
    private(set) var error: String? {
        didSet {
            canStop = false
            notice = nil
        }
    }
    private(set) var canStop = false
    private(set) var notice: String?

    init(detected: [LocalProvider: URL], selection: LocalSelection?) {
        self.detected = detected
        choices = detected
        // Both tools are launch options. Keep a previous custom installation
        // when switching accounts, without carrying over API billing consent.
        if let previous = selection?.launch { choices.merge(previous.tools) { _, saved in saved } }
        provider = selection?.provider ?? LocalProvider.allCases.first { detected[$0] != nil } ?? .codex
        usesAPI = selection?.keyAccountID != nil || !provider.supportsSubscription
        model = selection?.model ?? ""
    }

    var available: Set<LocalProvider> { Set(choices.keys) }
    var executable: URL? { choices[provider] }
    var isDetected: Bool { executable != nil && executable == detected[provider] }
    var modelReady: Bool { provider != .opencode || LocalSelection.isOpenCodeModel(model) }
    var canConnect: Bool {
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
        provider = next
        usesAPI = api || !next.supportsSubscription
        model = ""
        clearAccounts()
    }

    private var selection: LocalSelection? {
        guard canConnect, let executable else { return nil }
        return LocalSelection(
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
        case .cancelSignIn:
            guard canCancelSignIn else { return nil }
            signIn = .cancelling
            progress = "Cancelling sign-in…"
            return .cancelSignIn
        case .finishedSignIn:
            guard signIn == .waiting else { return nil }
            signIn = .ready
            progress = "Connecting to \(provider.title)…"
        case .error(let message, let available, let missingTool, let loginProvider):
            loadingAccounts = false
            checkingTool = false
            progress = nil
            if let missingTool, missingTool == provider {
                choices[provider] = nil
                clearAccounts()
                showsOptions = true
            }
            allowsAPI = false
            error = message
            canStop = available
            signIn = loginProvider == provider && !usesAPI && executable != nil ? .ready : nil
            if available || usesAPI || needsSignIn { showsOptions = true }
        case .stopped:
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
        case _ where progress != nil:
            break
        case .subscription(let next):
            guard !showsOptions, next.supportsSubscription else { return nil }
            choose(next)
            guard executable != nil else {
                showsOptions = true
                return nil
            }
            return connect()
        case .options(let next):
            guard !showsOptions else { return nil }
            showsOptions = true
            if let next { choose(next) }
        case _ where !showsOptions:
            break
        case .back:
            showsOptions = false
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
        case .provider(let next):
            guard usesAPI || provider != next else { return nil }
            choose(next)
        case .apiBilling:
            guard !usesAPI || provider != .codex else { return nil }
            choose(.codex, api: true)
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
            let launch = ServiceLaunch(tools: choices)
            if case .addAccount = action {
                progress = "Checking the local server…"
                return .addAccount(launch)
            }
            progress = "Loading \(provider.title) API accounts…"
            return .loadAccounts(launch)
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
