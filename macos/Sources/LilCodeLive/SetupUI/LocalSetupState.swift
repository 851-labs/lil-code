import Foundation

/// A saved location is a suggestion. Consent belongs to the chosen project,
/// type of access and account. Only an explicit Connect can submit them.
struct LocalSetupState: Sendable {
    enum Mode: Int { case chat, coding }
    enum Action {
        case mode(Mode)
        case provider(LocalProvider)
        case apiBilling
        case executable(LocalProvider, URL)
        case project(URL)
        case loadAccounts
        case addAccount
        case accounts([LocalKeyAccount])
        case account(String?)
        case trust(Bool)
        case allow(Bool)
        case connect
        case busy(String)
        case error(String, canStop: Bool = false)
        case stopped
    }

    enum Effect {
        case loadAccounts(ServiceLaunch)
        case addAccount(ServiceLaunch)
        case connect(LocalSelection)
    }

    private let detected: [LocalProvider: URL]
    private var choices: [LocalProvider: URL]
    private var signedInProvider: LocalProvider
    private(set) var usesAPI: Bool
    private var loadingAccounts = false
    private(set) var mode: Mode
    private(set) var project: URL?
    private(set) var accounts = [LocalKeyAccount]()
    private(set) var accountID: String?
    private(set) var trustsProject = false
    private(set) var allowsProvider = false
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
        // Both native paths are part of the running helper’s launch options.
        // Switching accounts must preserve a previously chosen installation.
        let previous = selection?.launch
        if let codex = previous?.codex { choices[.codex] = codex }
        if let claude = previous?.claude { choices[.claude] = claude }
        mode = selection?.mode.isCoding == true ? .coding : .chat
        usesAPI = selection?.mode == .apiProject
        signedInProvider = selection?.provider ?? LocalProvider.allCases.first { detected[$0] != nil } ?? .codex
        project = selection?.project
    }

    var provider: LocalProvider { usesAPI ? .codex : signedInProvider }
    var executable: URL? { choices[provider] }
    var isDetected: Bool { executable != nil && executable == detected[provider] }
    var canAllow: Bool { executable != nil && (!usesAPI || accountID != nil) }
    var canConnect: Bool { progress == nil && project != nil && trustsProject && canAllow && allowsProvider }

    private mutating func clearAccounts() {
        accounts = []
        accountID = nil
        allowsProvider = false
        error = nil
    }

    mutating func apply(_ action: Action) -> Effect? {
        switch action {
        case .busy(let message):
            progress = message
            error = nil
        case .error(let message, let available):
            loadingAccounts = false
            progress = nil
            error = message
            canStop = available
        case .stopped:
            loadingAccounts = false
            progress = nil
            error = nil
            if usesAPI {
                clearAccounts()
                notice = "Server stopped. Load accounts again, then choose Connect."
            } else {
                notice = "Server stopped. Choose Connect to start the bundled server."
            }
        case .accounts(let result):
            guard loadingAccounts else { return nil }
            loadingAccounts = false
            progress = nil
            if result.isEmpty {
                error = "No Codex API accounts found. Choose Add Account to save a key."
            } else {
                accounts = result
            }
        case _ where progress != nil:
            break
        case .mode(let next):
            guard mode != next else { return nil }
            mode = next
            usesAPI = false
            trustsProject = false
            clearAccounts()
        case .provider(let next):
            guard usesAPI || provider != next else { return nil }
            usesAPI = false
            signedInProvider = next
            if mode == .coding { trustsProject = false }
            clearAccounts()
        case .apiBilling:
            guard mode == .coding, !usesAPI else { return nil }
            usesAPI = true
            trustsProject = false
            clearAccounts()
        case .executable(let forProvider, let url):
            guard provider == forProvider else { return nil }
            choices[provider] = url
            clearAccounts()
        case .project(let url):
            project = url
            if mode == .coding { allowsProvider = false }
            trustsProject = false
            error = nil
        case .loadAccounts:
            guard usesAPI, let executable else { return nil }
            clearAccounts()
            loadingAccounts = true
            progress = "Loading Codex API accounts…"
            return .loadAccounts(
                ServiceLaunch(codex: executable, claude: choices[.claude], providerNetwork: true))
        case .addAccount:
            guard usesAPI, let executable else { return nil }
            clearAccounts()
            trustsProject = false
            loadingAccounts = true
            progress = "Checking the local server…"
            return .addAccount(
                ServiceLaunch(codex: executable, claude: choices[.claude], providerNetwork: true))
        case .account(let id):
            guard usesAPI else { return nil }
            accountID = accounts.first { $0.id == id }?.id
            allowsProvider = false
            error = nil
        case .trust(let consent):
            trustsProject = consent && project != nil
        case .allow(let consent):
            allowsProvider = consent && canAllow
        case .connect:
            guard canConnect, let executable, let project else { return nil }
            progress = "Connecting to \(provider.title)…"
            error = nil
            return .connect(
                LocalSelection(
                    provider: provider, executable: executable, project: project, detected: choices,
                    keyAccountID: accountID, projectSubscription: mode == .coding && !usesAPI))
        }
        return nil
    }
}
