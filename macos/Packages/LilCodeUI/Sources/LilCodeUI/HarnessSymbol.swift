import AppKit

/// Artwork available to the app and Pixelbook, independent of which harnesses can run.
/// Use the same NSImage configuration as system symbols for weight, scale and tint.
public enum HarnessSymbol: String, CaseIterable, Sendable {
    case codex = "HarnessCodex"
    case claudeCode = "HarnessClaudeCode"
    case openCode = "HarnessOpenCode"
    case acp = "HarnessACP"
    case cursor = "HarnessCursor"
    case grok = "HarnessGrok"
    case antigravity = "HarnessAntigravity"
    case gemini = "HarnessGemini"
    case gitHubCopilot = "HarnessGitHubCopilot"
    case kiro = "HarnessKiro"
    case fx = "HarnessFX"
    case muse = "HarnessMuse"
    case pi = "HarnessPi"
    case piAgent = "HarnessPiAgent"
    case openAI = "HarnessOpenAI"
    case claudeAI = "HarnessClaudeAI"
    case anthropic = "HarnessAnthropic"
    case ollama = "HarnessOllama"
    case openRouter = "HarnessOpenRouter"
    case openRouterWeb = "HarnessOpenRouterWeb"

    public var title: String {
        switch self {
        case .codex: "Codex"
        case .claudeCode: "Claude Code"
        case .openCode: "OpenCode"
        case .acp: "ACP Registry"
        case .cursor: "Cursor / Grok Build"
        case .grok: "Grok"
        case .antigravity: "Antigravity"
        case .gemini: "Gemini CLI"
        case .gitHubCopilot: "GitHub Copilot"
        case .kiro: "Kiro"
        case .fx: "fx"
        case .muse: "Muse Code"
        case .pi: "Pi"
        case .piAgent: "Pi Agent"
        case .openAI: "OpenAI"
        case .claudeAI: "Claude AI"
        case .anthropic: "Anthropic"
        case .ollama: "Ollama"
        case .openRouter: "OpenRouter"
        case .openRouterWeb: "OpenRouter (web)"
        }
    }

    /// Keep the app's Codex and Claude Code marks. T3's provider picker also
    /// uses the OpenAI knot and the Claude star, available separately here.
    public var aliases: [String] {
        switch self {
        case .codex: ["codex-acp"]
        case .claudeCode: ["Claude", "claude-acp"]
        case .claudeAI: ["claudeAgent"]
        case .openCode: ["opencode-v2"]
        case .acp: ["ACP"]
        case .cursor: ["Cursor", "Grok Build"]
        case .gemini: ["Gemini"]
        case .gitHubCopilot: ["Copilot"]
        case .muse: ["Muse"]
        case .pi: ["pi-acp"]
        case .antigravity: ["antigravity-acp"]
        case .openRouterWeb: ["openRouterWeb"]
        default: []
        }
    }

    // Some SwiftPM versions search the app root and then the original build
    // directory, trapping if neither exists. Installed apps only use their
    // own Contents/Resources, even when a damaged bundle is missing artwork.
    static func resourceBundle(in host: Bundle) -> Bundle? {
        guard host.bundleURL.pathExtension.lowercased() == "app" else { return .module }
        return host.url(forResource: "LilCodeUI_LilCodeUI", withExtension: "bundle")
            .flatMap(Bundle.init(url:))
    }

    fileprivate static let artwork = resourceBundle(in: .main)

    private static func key(_ name: String) -> String {
        name.lowercased().filter { $0 != " " && $0 != "-" && $0 != "_" }
    }

    private static let providers = Dictionary(
        uniqueKeysWithValues: allCases.flatMap { symbol in
            ([symbol.title] + symbol.aliases).map { (key($0), symbol) }
        })

    public init?(provider: String) {
        guard let symbol = Self.providers[Self.key(provider)] else { return nil }
        self = symbol
    }
}

@MainActor public func symbolImage(named name: String) -> NSImage? {
    if let symbol = HarnessSymbol(rawValue: name) {
        return HarnessSymbol.artwork?.image(forResource: symbol.rawValue)
    }
    return NSImage(systemSymbolName: name, accessibilityDescription: nil)
}
