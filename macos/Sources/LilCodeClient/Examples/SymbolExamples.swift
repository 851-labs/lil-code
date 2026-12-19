import AppKit
import LilCodeUI

extension ComponentStory {
    package static let symbols = ComponentStory(
        "symbols", "Symbols", "square.grid.2x2",
        "Compare harness artwork at different sizes and weights. Select a resource name to copy it.",
        variants: ["Harnesses"],
        keywords: ["harness-symbols"] + HarnessSymbol.allCases.flatMap { [$0.title, $0.rawValue] + $0.aliases }
    ) { _ in
        let items = HarnessSymbol.allCases.map { SymbolBrowser.Entry(name: $0.title, resource: $0.rawValue) }
        let view = SymbolBrowser(items)
        let example = ComponentExample(view, widths: 460...ComponentExample.columnWidth) { _, _ in view.height }
        example.hasResettableState = true
        return example
    }
}

/// One matrix per symbol family. Each row uses the same resource and font
/// configuration that controls use in the app.
final class SymbolBrowser: Surface {
    struct Entry {
        let name: String
        let resource: String
    }

    private let weights: [NSFont.Weight] = [.ultraLight, .regular, .bold, .black]
    private let sizes: [CGFloat] = [13, 20, 32, 48]
    private let controls = SegmentPicker(
        ["Ultralight", "Regular", "Bold", "Black"], selected: 1, name: "Symbol weight")
    private let weightLabel = label("Weight", 13, .secondaryLabelColor)
    private let names: [NSTextField]
    private let resources: [NSTextField]
    private var captions = [NSTextField]()
    private var images = [[NSImageView]]()
    private let symbols: [Entry]
    private var dividers = [NSBox]()
    private let rowHeight: CGFloat = 78
    var height: CGFloat { 80 + CGFloat(symbols.count) * rowHeight }

    init(_ symbols: [Entry]) {
        self.symbols = symbols
        names = symbols.map { label($0.name, 14, .labelColor, .semibold) }
        resources = symbols.map { label($0.resource, 12, .secondaryLabelColor) }
        super.init()
        controls.onChange = { [weak self] index in self?.updateWeight(index) }
        add(weightLabel, controls)
        for size in sizes {
            let caption = label("\(Int(size)) pt", 12, .secondaryLabelColor)
            caption.alignment = .center
            captions.append(caption)
            addSubview(caption)
        }
        for (index, symbol) in symbols.enumerated() {
            let resource = resources[index]
            resource.isSelectable = true
            resource.font = .monospacedSystemFont(ofSize: 12, weight: .regular)
            let divider = NSBox()
            divider.boxType = .separator
            dividers.append(divider)
            add(names[index], resource, divider)
            images.append(
                sizes.map { pointSize in
                    let view = NSImageView()
                    view.contentTintColor = .labelColor
                    view.imageScaling = .scaleNone
                    view.setAccessibilityLabel("\(symbol.name), \(Int(pointSize)) points")
                    addSubview(view)
                    return view
                })
        }
        updateWeight(controls.selectedSegment)
    }
    required init?(coder: NSCoder) { nil }

    private func updateWeight(_ index: Int) {
        let weight = weights[index]
        for (row, symbol) in symbols.enumerated() {
            let image = symbolImage(named: symbol.resource)
            for (index, size) in sizes.enumerated() {
                images[row][index].image = image?.withSymbolConfiguration(.init(pointSize: size, weight: weight))
            }
        }
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        let controlSize = controls.intrinsicContentSize
        weightLabel.place(0, 7, 56, 20)
        controls.place(60, (34 - controlSize.height) / 2, controlSize.width, controlSize.height)
        let nameWidth: CGFloat = 164
        // Leave room for wide marks such as ACP at 48 pt in Black.
        let space = w - nameWidth
        let column = min(space / CGFloat(sizes.count), (space - 88) / CGFloat(sizes.count - 1))
        for (index, caption) in captions.enumerated() {
            let x = nameWidth + CGFloat(index) * column
            caption.place(x, 48, index == captions.count - 1 ? w - x : column, 18)
        }
        for (row, views) in images.enumerated() {
            let top = 80 + CGFloat(row) * rowHeight
            let center = top + rowHeight / 2
            dividers[row].place(0, top, w, 1)
            names[row].place(0, center - 21, nameWidth, 21)
            resources[row].place(0, center + 3, nameWidth, 18)
            for (i, image) in views.enumerated() {
                image.place(captions[i].frame.minX, top, captions[i].frame.width, rowHeight)
            }
        }
    }
}
