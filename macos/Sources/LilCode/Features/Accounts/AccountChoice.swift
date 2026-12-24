import Foundation

/// A choice in Settings carries public account metadata and installed tools.
/// Credentials, persistence and the authority to start a server stay outside the feature.
package struct AccountChoice: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    package let provider: LocalProvider
    package let executable: URL
    package let tools: [LocalProvider: URL]
    package let keyAccountID: String?
    package let model: String?
    package var isSubscription: Bool { keyAccountID == nil }

    package init(
        provider: LocalProvider, executable: URL, detected: [LocalProvider: URL] = [:],
        keyAccountID: String? = nil, model: String? = nil
    ) {
        self.provider = provider
        self.executable = executable
        var tools = detected
        tools[provider] = executable
        self.tools = tools
        self.keyAccountID = keyAccountID
        self.model = model
    }

    package var description: String { "AccountChoice(\(provider.rawValue), <private>)" }
    package var debugDescription: String { description }
}
