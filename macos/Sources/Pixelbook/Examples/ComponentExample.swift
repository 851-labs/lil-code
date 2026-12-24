import AppKit
import LilCodeClient
import LilCodeFixtures
import LilCodeUI

/// An example owns one instance of a real view. No app-global selection or
/// fixture state is needed, even if a developer opens two Pixelbook windows.
@MainActor
final class ComponentExample {
    /// Page geometry stays fixed as the user moves between stories. A demo
    /// can cap its own width inside the column, or fill it like a reference table.
    static let columnWidth: CGFloat = 820
    let view: NSView
    private let flexibleWidths: ClosedRange<CGFloat>
    /// A fixed-size panel can give way to a resizable window in the same example.
    var fixedSize: CGSize? { didSet { needsMeasurement() } }
    var widths: ClosedRange<CGFloat> {
        guard let fixedSize else { return flexibleWidths }
        return fixedSize.width...fixedSize.width
    }
    var didChange: (String) -> Void = { _ in }
    var needsMeasurement: () -> Void = {}
    var note = ""
    var source: ExampleSource?
    var toolbarPicker: ToolbarPicker?
    /// Only opt in if rebuilding this example restores meaningful state.
    /// Selection, copy feedback and code disclosure have their own controls.
    let hasResettableState: Bool
    var onFirstDisplay: (() -> Void)?
    var activate: () -> Void = {}
    var stop: () -> Void = {}
    private let measure: (CGFloat, CGFloat) -> CGFloat

    init(
        _ view: NSView, widths: ClosedRange<CGFloat> = 280...ComponentExample.columnWidth,
        resettable: Bool = false, measure: @escaping (CGFloat, CGFloat) -> CGFloat
    ) {
        self.view = view
        flexibleWidths = widths
        hasResettableState = resettable
        self.measure = measure
    }

    func height(width: CGFloat, available: CGFloat) -> CGFloat {
        fixedSize?.height ?? ceil(measure(width, available))
    }
}

/// Pixelbook code samples use the transcript’s source highlighter and the same
/// TextKit container for wrapping, selection, copying and accessibility.
@MainActor
final class ExampleSource {
    enum Language: String {
        case swift = "Swift"
        case markdown = "Markdown"
    }

    let language: Language
    let isCollapsible: Bool
    private let reading = Reading()
    var text: NSTextView { reading }

    init(_ source: String, language: Language = .swift, isCollapsible: Bool = true) {
        self.language = language
        self.isCollapsible = isCollapsible
        let colored = Typeset.code(source, language: language.rawValue.lowercased())
        let display = NSMutableAttributedString(attributedString: colored)
        // System accents are vivid on the code well. Blend toward the current
        // label color to keep the small glyphs readable in either appearance.
        var palette: [NSColor: NSColor] = [:]
        colored.enumerateAttribute(.foregroundColor, in: NSRange(location: 0, length: colored.length)) {
            value, range, _ in
            guard let color = value as? NSColor, color != .labelColor else { return }
            if palette[color] == nil {
                palette[color] = NSColor(name: nil) { appearance in
                    var tint = color
                    appearance.performAsCurrentDrawingAppearance {
                        tint = color.blended(withFraction: 0.38, of: .labelColor) ?? color
                    }
                    return tint
                }
            }
            if let tint = palette[color] { display.addAttribute(.foregroundColor, value: tint, range: range) }
        }
        reading.textStorage?.setAttributedString(display)
    }

    func height(for width: CGFloat) -> CGFloat {
        reading.measure(width: width)
    }
}

/// Each gallery variant creates a fresh, independently interactive example.
@MainActor
struct ComponentStory {
    let id: String
    let title: String
    let symbol: String
    let help: String
    let variants: [String]
    let keywords: [String]
    private let build: @MainActor (Int) -> ComponentExample

    init(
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

    func make(_ variant: Int = 0) -> ComponentExample {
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

extension ExampleWorkspace {
    /// Keep the workspace alive while its example is mounted.
    func attach(to example: ComponentExample) {
        didChange = { [weak example] message in example?.didChange(message) }
        example.stop = stop
    }
}
