import MisoMacUI

/// Compare the inputs before constructing option lists. Streaming a reply,
/// typing and selecting text don't change the pickers.
struct ComposerChoices: Equatable {
    struct AccessMenu: Equatable {
        let levels: [Access]
        let selected: Access
        let project: String
        let enabled: Bool

        var options: [ComboOption] {
            levels.map { ComboOption($0.rawValue, $0.rawValue, symbol: $0.symbol) }
        }
        var help: String { selected.help(for: project) }
        func title(compact: Bool) -> String {
            compact && selected == .ask ? "Ask to edit or run" : selected.rawValue
        }
    }

    struct ModelMenu: Equatable {
        let provider: String
        let models: [String]
        let selected: String
        let enabled: Bool

        var options: [ComboOption] {
            let symbol = HarnessSymbol(provider: provider)?.rawValue ?? "cpu"
            return models.map { ComboOption($0, $0, symbol: symbol, section: provider) }
        }
        var help: String { "Choose a \(provider) model" }
        func title(compact: Bool) -> String { compact ? selected : "\(provider) · \(selected)" }
    }

    let access: AccessMenu?
    let engine: ModelMenu?
    let harness: HarnessMenu
}

struct HarnessMenu: Equatable {
    enum Catalog: Equatable {
        case workspace(accounts: [ConnectedState.Account], harnesses: [ConnectedState.Harness])
        case samples(accounts: [Account], host: Host)
    }
    enum Action: Equatable {
        case account(String)
        case harness(String)
        case manage
    }
    struct Item {
        let option: ComboOption
        let action: Action
    }

    let catalog: Catalog
    let selected: String?
    let pinned: Bool
    let enabled: Bool
    let connectingTo: String?
    let name: String
    let provider: String
    let subscription: Bool
    let model: String

    private func symbol(_ provider: String) -> String {
        HarnessSymbol(provider: provider)?.rawValue ?? "person.crop.circle"
    }
    private var billing: String { subscription ? "Subscription" : "API billing" }

    var title: String? {
        guard selected != nil else { return nil }
        if case .samples = catalog { return name }
        return "\(subscription ? provider : name) · \(billing)"
    }
    var icon: String? {
        if case .samples = catalog { return nil }
        return selected == nil ? "chevron.up.chevron.down" : symbol(provider)
    }
    var help: String {
        if case .samples = catalog { return pinned ? "This thread uses \(name)" : "Choose account" }
        return pinned
            ? "This conversation keeps its harness. Choose another to start a new chat."
            : "Choose a harness or manage accounts."
    }
    var description: String {
        guard selected != nil else { return "No harness selected" }
        if case .samples = catalog { return name }
        let prefix = name == provider ? "" : provider + " · "
        let suffix = model == "Default" ? "" : " · " + model
        return "\(prefix)\(name) · \(billing)\(suffix)"
    }
    var toolTip: String {
        if case .samples = catalog { return help }
        return selected == nil ? help : description + "\n" + help
    }

    var items: [Item] {
        let choices: [Item]
        let keywords: String
        switch catalog {
        case .workspace(let accounts, let harnesses):
            let saved = accounts.map { account in
                let billing = account.subscription ? "Subscription" : "API billing"
                let label = account.subscription ? account.provider : account.name
                let name = pinned && account.id != selected ? "New Chat with " + label : label
                let detail = account.needsConnection ? "Reconnect · " + billing : billing
                let option = ComboOption(
                    account.id, name, symbol: symbol(account.provider), detail: detail,
                    section: "Accounts", keywords: account.provider + " " + account.name)
                return Item(option: option, action: .account(account.id))
            }
            let tools = harnesses.compactMap { harness -> Item? in
                guard
                    !accounts.contains(where: {
                        $0.provider == harness.name && ($0.subscription || harness.setup == .key)
                    })
                else { return nil }
                let detail =
                    switch harness.setup {
                    case .subscription: "Connect subscription"
                    case .key: "Set up API billing"
                    case .install: "Install…"
                    }
                let name =
                    pinned && harness.setup == .subscription ? "New Chat with " + harness.name : harness.name
                let option = ComboOption(
                    "harness:" + harness.id, name, symbol: symbol(harness.name), detail: detail,
                    section: "Harnesses", keywords: "sign in " + harness.id)
                return Item(option: option, action: .harness(harness.id))
            }
            choices = saved + tools
            keywords = "settings connect sign in add key"
        case .samples(let accounts, let host):
            choices = accounts.map { account in
                let info = account.provider + (account.connected.contains(host) ? "" : " · Disconnected")
                let option = ComboOption(
                    account.id, account.name, symbol: symbol(account.provider), detail: info,
                    section: "Accounts", keywords: host.rawValue)
                return Item(option: option, action: .account(account.id))
            }
            keywords = "settings connections"
        }
        let manage = ComboOption(
            "action:manage", "Manage Accounts…", symbol: "person.crop.circle", keywords: keywords)
        return choices + [Item(option: manage, action: .manage)]
    }
}

extension ConversationModel {
    var composerChoices: ComposerChoices {
        let draft = draft
        let identity = draft.identity
        let access: ComposerChoices.AccessMenu? =
            hasProject
            ? .init(levels: accessOptions, selected: draft.access, project: projectLabel, enabled: canChooseAccess)
            : nil
        if let state = connection?.state {
            return ComposerChoices(
                access: access, engine: nil,
                harness: HarnessMenu(
                    catalog: .workspace(accounts: state.accounts, harnesses: state.harnesses),
                    selected: state.hasAccount ? state.accountID : nil, pinned: state.selected != nil,
                    enabled: !state.locked && !state.browsing && !state.connecting,
                    connectingTo: state.connectingTo,
                    name: state.accountName, provider: state.provider, subscription: state.subscription,
                    model: identity.model))
        }
        let sample = account
        return ComposerChoices(
            access: access,
            engine: .init(
                provider: identity.provider, models: sample?.models ?? [], selected: identity.model,
                enabled: !browsing),
            harness: HarnessMenu(
                catalog: .samples(accounts: accounts, host: identity.host), selected: sample?.id,
                pinned: selected != nil, enabled: selected == nil, connectingTo: nil,
                name: sample?.name ?? "Choose Harness", provider: identity.provider, subscription: false,
                model: identity.model))
    }

    /// Resolve only an option actually offered for this account and billing context.
    func chooseHarness(_ id: String, from shown: HarnessMenu, openAccounts: () -> Void) {
        guard shown.enabled, shown == composerChoices.harness,
            let item = shown.items.first(where: { $0.option.id == id })
        else { return }
        switch item.action {
        case .account(let id): perform(.account(id))
        case .harness(let id): connection?.send(.chooseHarness(id))
        case .manage:
            if connection == nil { openAccounts() } else { perform(.addAccount) }
        }
    }
}

extension Access {
    fileprivate var symbol: String {
        switch self {
        case .none: "lock"
        case .readOnly: "eye"
        case .ask: "checkmark.shield"
        }
    }

    fileprivate func help(for project: String) -> String {
        switch self {
        case .none: "No file access or commands in \(project)."
        case .readOnly: "Read files in \(project). No edits or commands."
        case .ask: "Read files in \(project). Ask before each edit or command."
        }
    }
}
