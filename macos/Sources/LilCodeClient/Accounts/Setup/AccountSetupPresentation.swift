import Foundation

extension AccountSetupState {
    struct Method: Equatable {
        let provider: LocalProvider
        let usesAPI: Bool

        var title: String {
            usesAPI && provider.supportsSubscription ? "\(provider.title) API" : provider.title
        }

        var action: Action {
            usesAPI && provider.supportsSubscription ? .apiBilling : .provider(provider)
        }
    }

    static let methods =
        LocalProvider.subscriptions.map { Method(provider: $0, usesAPI: false) }
        + LocalProvider.allCases.filter(\.supportsKey).map { Method(provider: $0, usesAPI: true) }

    var method: Method { Method(provider: provider, usesAPI: usesAPI) }
    var subscriptionName: String { provider == .codex ? "ChatGPT" : "Claude" }
    var loginCommand: String { provider == .codex ? "codex login" : "claude auth login --claudeai" }

    var canLoadAccounts: Bool { usesAPI && provider.supportsKey && progress == nil && executable != nil }
    var canAllowBilling: Bool { usesAPI && progress == nil && accountID != nil && modelReady }
    var offersInstallationGuide: Bool { executable == nil && !canStop }
    var connectTitle: String {
        needsSignIn || (error != nil && (!usesAPI || accountID != nil)) ? "Retry" : "Connect"
    }

    var billingSummary: String {
        if needsSignIn { return "Sign in to use your subscription on this Mac." }
        if usesAPI {
            return provider == .codex
                ? "OpenAI bills API usage separately from your ChatGPT subscription."
                : "OpenCode v2 uses a separately billed OpenAI API key."
        }
        let company = provider == .codex ? "OpenAI" : "Anthropic"
        return "Messages go to \(company) and count toward your \(subscriptionName) subscription."
    }

    var sectionTitle: String {
        if usesAPI { return "\(provider.title) API account" }
        if executable == nil { return "Get \(provider.title) for Mac" }
        return "Need to sign in with \(subscriptionName)?"
    }

    var instruction: String {
        executable == nil
            ? "Use the installation guide to get the native Apple silicon tool."
            : "Run this command in Terminal, then choose Connect."
    }

    var statusMessage: String {
        if let message = progress ?? error ?? notice { return message }
        if showsLoginHint { return "Or run \(loginCommand) in Terminal, then choose Retry." }
        if executable == nil {
            return "After installing \(provider.title), choose Check Again or select the native executable."
        }
        guard usesAPI else { return "" }
        if accounts.isEmpty {
            return "Load or add an account on this Mac’s local server. Either action can start the server."
        }
        if !modelReady { return "Enter the model to use for new chats, starting with openai/." }
        if accountID == nil { return "Choose the account to bill when you send a message." }
        return "OpenAI charges this account when you send a message."
    }
}
