import AppKit
import LilCodeUI

extension ComponentStory {
    package static let harnessSymbols = ComponentStory(
        "harness-symbols", "Harness symbols", "square.grid.2x2",
        "Compare the sidebar symbols at different sizes and weights. Select a resource name to copy it.",
        variants: ["All"] + HarnessSymbol.allCases.map(\.title)
    ) { variant in
        let all = HarnessSymbol.allCases
        let symbols = variant == 0 ? all : [all[variant - 1]]
        let view = SymbolBrowser(symbols)
        return ComponentExample(view, widths: 460...740) { _, _ in CGFloat(symbols.count) * 134 + 92 }
    }
}

final class SymbolBrowser: Surface {
    private let weights: [NSFont.Weight] = [.ultraLight, .regular, .bold, .black]
    private let sizes: [CGFloat] = [13, 20, 32, 48]
    private let controls = NSSegmentedControl(
        labels: ["Ultralight", "Regular", "Bold", "Black"], trackingMode: .selectOne,
        target: nil, action: nil)
    private let names: [NSTextField]
    private let resources: [NSTextField]
    private var captions = [NSTextField]()
    private var images = [[NSImageView]]()
    private let symbols: [HarnessSymbol]
    private let divider = NSBox()

    init(_ symbols: [HarnessSymbol]) {
        self.symbols = symbols
        names = symbols.map { label($0.title, 15, .labelColor, .semibold) }
        resources = symbols.map { label($0.rawValue, 11, .secondaryLabelColor) }
        super.init()
        controls.selectedSegment = 1
        controls.setAccessibilityLabel("Symbol weight")
        controls.target = self
        controls.action = #selector(updateWeight)
        divider.boxType = .separator
        divider.isHidden = symbols.count == 1
        add(controls, divider)
        for size in sizes {
            let caption = label("\(Int(size)) pt", 11, .secondaryLabelColor)
            caption.alignment = .center
            captions.append(caption)
            addSubview(caption)
        }
        for (index, symbol) in symbols.enumerated() {
            resources[index].isSelectable = true
            resources[index].font = NSFont.monospacedSystemFont(ofSize: 11, weight: .regular)
            add(names[index], resources[index])
            images.append(
                sizes.map { pointSize in
                    let view = NSImageView()
                    view.contentTintColor = .labelColor
                    view.imageScaling = .scaleNone
                    view.setAccessibilityLabel("\(symbol.title), \(Int(pointSize)) points")
                    addSubview(view)
                    return view
                })
        }
        updateWeight()
    }
    required init?(coder: NSCoder) { nil }

    @objc private func updateWeight() {
        guard weights.indices.contains(controls.selectedSegment) else { return }
        let weight = weights[controls.selectedSegment]
        for (row, symbol) in symbols.enumerated() {
            let image = symbolImage(named: symbol.rawValue)
            for (index, size) in sizes.enumerated() {
                images[row][index].image = image?.withSymbolConfiguration(.init(pointSize: size, weight: weight))
            }
        }
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        let controlSize = controls.fittingSize
        controls.place((w - controlSize.width) / 2, 14, controlSize.width, controlSize.height)
        let column = (w - 164) / CGFloat(sizes.count)
        divider.place(16, 210, w - 32, 1)
        for (row, views) in images.enumerated() {
            let center = CGFloat(row) * 134 + 143
            names[row].place(16, center - 23, 146, 21)
            resources[row].place(16, center + 2, 146, 18)
            for (i, image) in views.enumerated() {
                let x = 154 + CGFloat(i) * column
                captions[i].place(x, 62, column, 18)
                image.place(x, center - 54, column, 108)
            }
        }
    }
}
