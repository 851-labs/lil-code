import AppKit
import LilCodeClient
import LilCodeUI

extension ComponentStory {
    static let colors = ComponentStory(
        "colors", "Colors", "paintpalette",
        "Click a row to copy its current sRGB value. Translucent colors include the alpha channel.",
        keywords: ["NSColor", "appearance", "hex", "table"]
    ) { _ in
        let table = SystemColorTable()
        let example = ComponentExample(table, widths: 280...ComponentExample.columnWidth) { [weak table] _, _ in
            table?.height ?? 0
        }
        table.copied = { [weak example] in example?.didChange("Copied " + $0) }
        return example
    }
}

final class SystemColorTable: ReferenceTable, NSTableViewDelegate {
    struct Entry {
        let name: String
        let token: String
        let color: NSColor

        init(_ name: String, _ token: String, _ color: NSColor) {
            self.name = name
            self.token = token
            self.color = color
        }
    }

    let entries: [Entry] = [
        .init("Window", "windowBackgroundColor", .windowBackgroundColor),
        .init("Control", "controlBackgroundColor", .controlBackgroundColor),
        .init("Text field", "textBackgroundColor", .textBackgroundColor),
        .init("Selection", "selectedContentBackgroundColor", .selectedContentBackgroundColor),
        .init("Fill", "systemFill", .systemFill),
        .init("Primary", "labelColor", .labelColor),
        .init("Secondary", "secondaryLabelColor", .secondaryLabelColor),
        .init("Tertiary", "tertiaryLabelColor", .tertiaryLabelColor),
        .init("Separator", "separatorColor", .separatorColor),
        .init("Accent", "controlAccentColor", .controlAccentColor),
        .init("Orange", "systemOrange", .systemOrange),
        .init("Green", "systemGreen", .systemGreen),
        .init("Red", "systemRed", .systemRed),
    ]

    init() {
        super.init("System colors", titles: ["Color", "NSColor", "sRGB"], rows: entries.count) { width in
            let compact = width < 520
            let name = compact ? width - 106 : min(230, floor(width * 0.34))
            return [name, compact ? 0 : width - name - 110, compact ? 106 : 110]
        }
        table.delegate = self
        copyValue = { [weak self] in self?.hex($0) }
        NotificationCenter.default.addObserver(
            self, selector: #selector(refresh), name: NSColor.systemColorsDidChangeNotification, object: nil)
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        refresh()
    }

    @objc private func refresh() { table.reloadData() }

    func hex(_ index: Int) -> String? {
        guard entries.indices.contains(index) else { return nil }
        var result: String?
        effectiveAppearance.performAsCurrentDrawingAppearance {
            guard let value = entries[index].color.usingColorSpace(.sRGB) else { return }
            var channels = [value.redComponent, value.greenComponent, value.blueComponent]
            if value.alphaComponent < 1 { channels.append(value.alphaComponent) }
            result = "#" + channels.map { String(format: "%02X", Int(($0 * 255).rounded())) }.joined()
        }
        return result
    }

    func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
        guard let column else { return nil }
        let item = entries[row]
        if column === table.tableColumns[0] {
            let cell = NSTableCellView()
            let sample = Swatch(item.color)
            sample.place(4, 8, 23, 23)
            let title = Chrome.label(item.name)
            title.place(38, 10, 96, 19)
            cell.textField = title
            cell.add(sample, title)
            cell.toolTip = "Copy \(item.name)"
            return cell
        }
        let isHex = column === table.tableColumns[2]
        let value = Chrome.label(
            isHex ? (hex(row) ?? "—") : item.token, color: isHex ? .labelColor : .secondaryLabelColor)
        value.font = .monospacedSystemFont(ofSize: 12, weight: .regular)
        value.alignment = isHex ? .right : .left
        value.toolTip = "NSColor." + item.token
        return cell(value, in: column)
    }
}

private final class Swatch: NSView {
    let color: NSColor
    init(_ color: NSColor) {
        self.color = color
        super.init(frame: .zero)
        setAccessibilityElement(false)
    }
    required init?(coder: NSCoder) { nil }
    override func draw(_ dirtyRect: NSRect) {
        let path = NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 6, yRadius: 6)
        color.setFill()
        path.fill()
        NSColor.separatorColor.setStroke()
        path.stroke()
    }
}
