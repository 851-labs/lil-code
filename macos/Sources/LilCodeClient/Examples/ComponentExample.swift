import AppKit
import LilCodeUI

/// An example owns one instance of a real view. No app-global selection or
/// fixture state is needed, even if a developer opens two playground windows.
@MainActor
package final class ComponentExample {
    package let view: NSView
    package let widths: ClosedRange<CGFloat>
    package var didChange: (String) -> Void = { _ in }
    package var needsMeasurement: () -> Void = {}
    package var note = ""
    package var onFirstDisplay: (() -> Void)?
    package var activate: () -> Void = {}
    package var stop: () -> Void = {}
    private let measure: (CGFloat, CGFloat) -> CGFloat

    package init(
        _ view: NSView, widths: ClosedRange<CGFloat> = 280...850,
        measure: @escaping (CGFloat, CGFloat) -> CGFloat
    ) {
        self.view = view
        self.widths = widths
        self.measure = measure
    }

    package func height(width: CGFloat, available: CGFloat) -> CGFloat {
        ceil(measure(width, available))
    }
}

/// Package-only examples keep internal models and AppKit subclasses out of
/// the browser. Each variant is a fresh, independently interactive fixture.
@MainActor
package struct ComponentStory {
    package let id: String
    package let title: String
    package let symbol: String
    package let help: String
    package let variants: [String]
    package let keywords: [String]
    private let build: @MainActor (Int) -> ComponentExample

    package init(
        _ id: String, _ title: String, _ symbol: String, _ help: String,
        variants: [String] = ["Default"], keywords: [String] = [],
        build: @escaping @MainActor (Int) -> ComponentExample
    ) {
        precondition(!variants.isEmpty)
        self.id = id
        self.title = title
        self.symbol = symbol
        self.help = help
        self.variants = variants
        self.keywords = keywords
        self.build = build
    }

    package func make(_ variant: Int = 0) -> ComponentExample {
        precondition(variants.indices.contains(variant))
        return build(variant)
    }
}

/// Layout for small groups of production controls that are useful side by side.
final class ExampleGroup: Surface {
    var arrange: (CGSize) -> Void = { _ in }
    override func layout() {
        super.layout()
        arrange(bounds.size)
    }
}
