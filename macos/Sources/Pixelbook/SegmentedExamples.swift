import AppKit
import LilCodeClient
import LilCodeUI

extension ComponentStory {
    static let segmented = ComponentStory(
        "segmented-controls", "Segmented Controls", "rectangle.split.3x1",
        "Each example uses AppKit’s NSSegmentedControl. Try selecting one option, combining several, or running an action.",
        variants: SegmentSection.supported.map(\.rawValue),
        keywords: ["picker", "segments", "capsule", "separated", "rounded", "textured"]
    ) { index in
        let section = SegmentSection.supported[index]
        let view = SegmentExamples()
        let result = ComponentExample(view, widths: 360...760, resettable: true) { _, _ in view.height }
        view.report = { [weak result] in result?.didChange($0) }
        switch section {
        case .pane:
            result.note = "Click or drag between layouts. AppKit draws the selection and handles the transition."
            let labels = ["Comfortable", "Compact"]
            let picker = SegmentPicker(labels, selected: 0, name: "Pane style")
            for (index, name) in ["rectangle.grid.2x2", "rectangle.split.2x2"].enumerated() {
                picker.setImage(NSImage(systemSymbolName: name, accessibilityDescription: nil), forSegment: index)
            }
            picker.onChange = { [weak result] in result?.didChange(labels[$0]) }
            view.addRow(picker)
        case .single:
            result.note = "Choose which threads to show. Selecting a filter clears the previous one."
            view.addRow(view.choices("Thread filter", ["All", "Unread", "Archived"]))
        case .multiple:
            result.note = "Turn text styles on and off independently."
            let control = view.icons(
                "Text formatting", ["bold", "italic", "underline", "strikethrough"],
                ["Bold", "Italic", "Underline", "Strikethrough"], mode: .selectAny)
            control.setSelected(true, forSegment: 0)
            control.setSelected(true, forSegment: 2)
            view.addRow(control)
        case .actions:
            result.note = "Zoom out, reset, or zoom in. Each button releases after the click."
            view.addRow(
                view.icons(
                    "Zoom", ["minus.magnifyingglass", "1.magnifyingglass", "plus.magnifyingglass"],
                    ["Zoom out", "Actual size", "Zoom in"], mode: .momentary))
        case .disabled:
            result.note = "The remote host is offline. The other destinations remain available."
            let control = view.choices("Destination", ["This Mac", "Remote", "Cloud"])
            control.setEnabled(false, forSegment: 1)
            view.addRow(control)
        case .sizes:
            var sizes: [(String, NSControl.ControlSize)] = [
                ("Mini", .mini), ("Small", .small), ("Regular", .regular), ("Large", .large),
            ]
            if #available(macOS 26, *) { sizes.append(("Extra large", .extraLarge)) }
            for (title, size) in sizes {
                let control = view.choices(title)
                control.controlSize = size
                view.addRow(control, title)
            }
        case .styles:
            result.note = "AppKit gives some styles the same appearance outside a toolbar."
            let styles: [(String, NSSegmentedControl.Style)] = [
                ("Automatic", .automatic), ("Rounded", .rounded), ("Round rect", .roundRect),
                ("Textured square", .texturedSquare), ("Small square", .smallSquare),
                ("Separated", .separated), ("Textured rounded", .texturedRounded), ("Capsule", .capsule),
            ]
            for (title, style) in styles {
                let control = view.choices(title)
                control.segmentStyle = style
                view.addRow(control, title)
            }
        case .shapes:
            if #available(macOS 26, *) {
                let shapes: [(String, NSControl.BorderShape)] = [
                    ("Automatic", .automatic), ("Capsule", .capsule),
                    ("Rounded rectangle", .roundedRectangle), ("Circle", .circle),
                ]
                for (title, shape) in shapes {
                    let control = view.choices(title)
                    control.borderShape = shape
                    view.addRow(control, title)
                }
            }
        }
        return result
    }
}

enum SegmentSection: String, CaseIterable {
    case pane = "Pane style"
    case single = "Single selection"
    case multiple = "Multiple selection"
    case actions = "Momentary actions"
    case disabled = "Disabled segments"
    case sizes = "Control sizes"
    case styles = "AppKit styles"
    case shapes = "Border shapes"

    static var supported: [Self] {
        if #available(macOS 26, *) { return allCases }
        return allCases.filter { $0 != .shapes }
    }
}

/// Center a single control or align the labels in a comparison at the
/// controls' natural sizes. Each native control owns its selection.
private final class SegmentExamples: Surface {
    private static let spacing: CGFloat = 14
    private var rows: [(caption: NSTextField?, control: NSView)] = []
    private var zoom = 100
    var report: (String) -> Void = { _ in }
    var height: CGFloat {
        rows.reduce(0) { $0 + max(18, $1.control.frame.height) } + Self.spacing * CGFloat(max(0, rows.count - 1))
    }

    func choices(_ name: String, _ labels: [String] = ["All", "Open", "Closed"]) -> NSSegmentedControl {
        let control = NSSegmentedControl(
            labels: labels, trackingMode: .selectOne, target: self, action: #selector(picked))
        control.setAccessibilityLabel(name)
        control.selectedSegment = 0
        return control
    }

    func icons(
        _ name: String, _ symbols: [String], _ labels: [String], mode: NSSegmentedControl.SwitchTracking
    ) -> NSSegmentedControl {
        let control = NSSegmentedControl()
        control.setAccessibilityLabel(name)
        control.trackingMode = mode
        control.controlSize = .large
        control.segmentCount = symbols.count
        control.segmentDistribution = .fillEqually
        for (i, symbol) in symbols.enumerated() {
            control.setImage(NSImage(systemSymbolName: symbol, accessibilityDescription: labels[i]), forSegment: i)
            control.setToolTip(labels[i], forSegment: i)
        }
        control.target = self
        control.action = #selector(picked)
        return control
    }

    func addRow(_ control: NSView, _ title: String? = nil) {
        let caption = title.map { Chrome.label($0, 13, color: .secondaryLabelColor) }
        if let caption { addSubview(caption) }
        addSubview(control)
        control.setFrameSize(control.fittingSize)
        rows.append((caption, control))
    }

    @objc private func picked(_ control: NSSegmentedControl) {
        if control.trackingMode == .momentary {
            switch control.selectedSegment {
            case 0: zoom = max(25, zoom - 25)
            case 1: zoom = 100
            case 2: zoom = min(400, zoom + 25)
            default: return
            }
            report("\(zoom)%")
        } else {
            let names = (0..<control.segmentCount).filter { control.isSelected(forSegment: $0) }.compactMap {
                control.toolTip(forSegment: $0) ?? control.label(forSegment: $0)
            }
            report(names.isEmpty ? "None" : names.joined(separator: ", "))
        }
    }

    override func layout() {
        super.layout()
        let labelWidth = rows.compactMap { $0.caption?.fittingSize.width }.max().map { ceil($0) + 24 } ?? 0
        let widest = rows.map { $0.control.frame.width }.max() ?? 0
        let x = floor((bounds.width - labelWidth - widest) / 2)
        var y: CGFloat = 0
        for (caption, control) in rows {
            let rowHeight = max(18, control.frame.height)
            caption?.place(x, y + (rowHeight - 18) / 2, labelWidth - 12, 18)
            control.setFrameOrigin(CGPoint(x: x + labelWidth, y: y + (rowHeight - control.frame.height) / 2))
            y += rowHeight + Self.spacing
        }
    }
}
