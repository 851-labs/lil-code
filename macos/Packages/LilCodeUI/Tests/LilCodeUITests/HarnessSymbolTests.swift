import AppKit
import Testing

@testable import LilCodeUI

@MainActor struct HarnessSymbolTests {
    @Test func compiledGlyphsScaleAndInterpolate() throws {
        _ = NSApplication.shared
        for symbol in HarnessSymbol.allCases {
            let image = try #require(symbolImage(named: symbol.rawValue))
            #expect(image.isTemplate)
            let widths = try [NSFont.Weight.ultraLight, .regular, .black].map { weight in
                let configured = try #require(image.withSymbolConfiguration(.init(pointSize: 36, weight: weight)))
                return configured.size.width
            }
            #expect(widths[0] < widths[1] && widths[1] < widths[2])
            let small = try #require(image.withSymbolConfiguration(.init(pointSize: 13, weight: .regular)))
            #expect(small.size.width < widths[0] && small.size.width > 0)
        }
        #expect(HarnessSymbol(provider: "Claude") == .claudeCode)
        #expect(HarnessSymbol(provider: "Other") == nil)
        #expect(symbolImage(named: "folder") != nil)
    }
}
