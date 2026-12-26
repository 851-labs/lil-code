// Prints how wide AppKit makes SF Symbols at 13 points Regular, for `Symbol.info` in the kit:
//   swift scripts/symbol-width.swift chevron.up tag
import AppKit

let size = NSImage.SymbolConfiguration(pointSize: 13, weight: .regular)
for name in CommandLine.arguments.dropFirst() {
    guard let image = NSImage(systemSymbolName: name, accessibilityDescription: nil)?.withSymbolConfiguration(size)
    else {
        print("\(name): no such symbol")
        continue
    }
    print("\(name) \(image.size.width)")
}
