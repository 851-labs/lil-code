import Foundation

package enum LocalProvider: String, CaseIterable, Codable, Sendable {
    case codex, claude, opencode

    package static let subscriptions = allCases.filter(\.supportsSubscription)
    package var supportsSubscription: Bool { self != .opencode }
    package var supportsKey: Bool { self != .claude }
    package var loginTitle: String { self == .codex ? "ChatGPT" : title }

    package var title: String {
        switch self {
        case .codex: "Codex"
        case .claude: "Claude Code"
        case .opencode: "OpenCode"
        }
    }

    package static func isOpenCodeModel(_ value: String?) -> Bool {
        guard let value, value.hasPrefix("openai/"), (8...128).contains(value.utf8.count) else { return false }
        let name = value.dropFirst(7)
        return name.first?.isLetter == true && !name.hasPrefix("sk-")
            && name.utf8.allSatisfy {
                (48...57).contains($0) || (65...90).contains($0)
                    || (97...122).contains($0) || [45, 46, 95].contains($0)
            }
    }
}

/// Only owner-provided public metadata, never a credential or a fingerprint.
package struct LocalKeyAccount: Identifiable, Equatable, Sendable {
    package let id: String
    package let name: String

    package init(id: String, name: String) {
        self.id = id
        self.name = name
    }
}
