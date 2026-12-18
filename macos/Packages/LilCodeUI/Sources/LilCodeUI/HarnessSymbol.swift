import AppKit

/// Custom monochrome symbols. Use the same NSImage configuration for these
/// and system symbols so weights, scale and tint follow their control.
public enum HarnessSymbol: String, CaseIterable, Sendable {
    case codex = "HarnessCodex"
    case claudeCode = "HarnessClaudeCode"

    public var title: String {
        switch self {
        case .codex: "Codex"
        case .claudeCode: "Claude Code"
        }
    }

    public init?(provider: String) {
        switch provider.lowercased() {
        case "codex": self = .codex
        case "claude", "claude code": self = .claudeCode
        default: return nil
        }
    }
}

@MainActor public func symbolImage(named name: String) -> NSImage? {
    if let symbol = HarnessSymbol(rawValue: name) {
        return Bundle.module.image(forResource: symbol.rawValue)
    }
    return NSImage(systemSymbolName: name, accessibilityDescription: nil)
}
