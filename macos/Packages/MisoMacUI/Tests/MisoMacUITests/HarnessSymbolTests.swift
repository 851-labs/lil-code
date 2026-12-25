import AppKit
import Testing

@testable import MisoMacUI

@MainActor struct HarnessSymbolTests {
    @Test func providerNamesResolveWithoutChangingExistingProductMarks() {
        let identifiers: [String: HarnessSymbol] = [
            "Codex": .codex, "Claude": .claudeCode, "Claude Code": .claudeCode,
            "acpRegistry": .acp, "ACP": .acp, "antigravity": .antigravity,
            "claudeAgent": .claudeAI, "cursor": .cursor, "grok-build": .cursor,
            "fx": .fx, "grok": .grok, "kiro": .kiro, "muse": .muse,
            "opencode": .openCode, "openrouter": .openRouter, "pi": .pi,
            "githubCopilot": .gitHubCopilot, "gemini": .gemini, "piAgent": .piAgent,
            "anthropic": .anthropic, "ollama": .ollama, "openai": .openAI, "openRouterWeb": .openRouterWeb,
        ]
        for (name, expected) in identifiers {
            #expect(HarnessSymbol(provider: name) == expected)
        }
        for symbol in HarnessSymbol.allCases {
            for name in [symbol.title] + symbol.aliases {
                #expect(HarnessSymbol(provider: name.uppercased()) == symbol)
            }
        }
        #expect(HarnessSymbol(provider: "Other") == nil)
        #expect(HarnessSymbol(provider: "unknown-acp") == nil)
    }

    @Test(arguments: [true, false])
    func relocatedAppsOnlySearchTheirOwnResources(hasArtwork: Bool) throws {
        let app = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID()).APP")
        let resources = app.appendingPathComponent("Contents/Resources")
        try FileManager.default.createDirectory(at: resources, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: app) }
        let info = ["CFBundlePackageType": "APPL", "CFBundleIdentifier": "com.example.test"]
        try PropertyListEncoder().encode(info).write(to: app.appendingPathComponent("Contents/Info.plist"))
        let artwork = resources.appendingPathComponent("MisoMacUI_MisoMacUI.bundle", isDirectory: true)
        if hasArtwork {
            try FileManager.default.createDirectory(at: artwork, withIntermediateDirectories: false)
        }
        let host = try #require(Bundle(url: app))
        let resolved = HarnessSymbol.resourceBundle(in: host)
        if hasArtwork {
            #expect(resolved?.bundleURL.resolvingSymlinksInPath() == artwork.resolvingSymlinksInPath())
        } else {
            #expect(resolved == nil)
        }
    }

    @Test(arguments: HarnessSymbol.allCases)
    func compiledGlyphsScaleAndInterpolate(_ symbol: HarnessSymbol) throws {
        _ = NSApplication.shared
        let image = try #require(symbolImage(named: symbol.rawValue))
        #expect(image.isTemplate)
        let weights: [NSFont.Weight] = [
            .ultraLight, .thin, .light, .regular, .medium, .semibold, .bold, .heavy, .black,
        ]
        let widths = try weights.map { weight in
            let glyph = try #require(image.withSymbolConfiguration(.init(pointSize: 48, weight: weight)))
            #expect(glyph.size.height > 0)
            return glyph.size.width
        }
        // AppKit can round adjacent weights to the same point width.
        #expect(widths == widths.sorted())
        #expect(widths[0] < widths[3] && widths[3] < widths[8])
        let small = try #require(image.withSymbolConfiguration(.init(pointSize: 13, weight: .regular)))
        #expect(small.size.width < widths[0] && small.size.width > 0)
    }

    @Test func ordinarySystemSymbolsStillLoad() {
        _ = NSApplication.shared
        #expect(symbolImage(named: "folder") != nil)
    }
}
