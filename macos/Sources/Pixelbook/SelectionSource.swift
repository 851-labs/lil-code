import AppKit

extension ControlSource {
    static func segments(_ section: SegmentSection) -> String {
        switch section {
        case .pane:
            return """
                let labels = ["Comfortable", "Compact"]
                let picker = SegmentPicker(labels, selected: 0, name: "Pane style")
                let icons = ["rectangle.grid.2x2", "rectangle.split.2x2"]
                for (index, name) in icons.enumerated() {
                    let image = NSImage(systemSymbolName: name, accessibilityDescription: nil)
                    picker.setImage(image, forSegment: index)
                }
                picker.onChange = { index in print(labels[index]) }
                """
        case .single, .disabled:
            let filter = section == .single
            let titles = filter ? ["All", "Unread", "Archived"] : ["This Mac", "Remote", "Cloud"]
            return """
                let control = NSSegmentedControl(
                    labels: \(titles),
                    trackingMode: .selectOne,
                    target: nil,
                    action: nil)
                control.setAccessibilityLabel("\(filter ? "Thread filter" : "Destination")")
                control.selectedSegment = 0
                """ + (filter ? "" : "\ncontrol.setEnabled(false, forSegment: 1)")
        case .multiple, .actions:
            let format = section == .multiple
            let icons =
                format
                ? ["bold", "italic", "underline", "strikethrough"]
                : ["minus.magnifyingglass", "1.magnifyingglass", "plus.magnifyingglass"]
            let names =
                format
                ? ["Bold", "Italic", "Underline", "Strikethrough"]
                : ["Zoom out", "Actual size", "Zoom in"]
            return """
                let control = NSSegmentedControl()
                control.trackingMode = .\(format ? "selectAny" : "momentary")
                control.setAccessibilityLabel("\(format ? "Text formatting" : "Zoom")")
                control.controlSize = .large
                let symbols = \(icons)
                let names = \(names)
                control.segmentCount = symbols.count
                control.segmentDistribution = .fillEqually
                for (i, symbol) in symbols.enumerated() {
                    let image = NSImage(systemSymbolName: symbol, accessibilityDescription: names[i])
                    control.setImage(image, forSegment: i)
                    control.setToolTip(names[i], forSegment: i)
                }
                """
                    + (format
                        ? "\ncontrol.setSelected(true, forSegment: 0)\ncontrol.setSelected(true, forSegment: 2)"
                        : "")
        case .sizes:
            return """
                var sizes: [NSControl.ControlSize] = [.mini, .small, .regular, .large]
                if #available(macOS 26, *) { sizes.append(.extraLarge) }
                let controls = sizes.map { size in
                    \(comparison)
                    control.controlSize = size
                    return control
                }
                """
        case .styles:
            return """
                let styles: [NSSegmentedControl.Style] = [
                    .automatic, .rounded, .roundRect, .texturedSquare,
                    .smallSquare, .separated, .texturedRounded, .capsule,
                ]
                let controls = styles.map { style in
                    \(comparison)
                    control.segmentStyle = style
                    return control
                }
                """
        case .shapes:
            return """
                if #available(macOS 26, *) {
                    let shapes: [NSControl.BorderShape] = [.automatic, .capsule, .roundedRectangle, .circle]
                    let controls = shapes.map { shape in
                        \(comparison.replacingOccurrences(of: "\n", with: "\n    "))
                        control.borderShape = shape
                        return control
                    }
                }
                """
        }
    }

    private static let comparison = """
        let control = NSSegmentedControl(
                labels: ["All", "Open", "Closed"], trackingMode: .selectOne,
                target: nil, action: nil)
            control.selectedSegment = 0
        """

    private static let branches = """
        let branches = [
            "main", "release", "fix/keyboard-focus",
            "feature/sidebar-sections", "feature/inline-review", "feature/searchable-pickers",
            "fix/editor-selection", "fix/window-restoration", "test/streaming-replay",
        ].map {
            ComboOption($0, $0, symbol: "arrow.triangle.branch", section: "Branches")
        }
        """
    private static let hosts = """
        let hosts = [
            ComboOption("This Mac", "This Mac", symbol: "laptopcomputer", section: "Hosts"),
            ComboOption("Mac mini", "Mac mini", symbol: "macmini", section: "Hosts"),
        ]
        """

    static func combo(_ i: Int) -> String {
        switch i {
        case 0:
            return """
                let branch = ComboBox("Branch", placeholder: "Search branches…")
                let host = ComboBox("Host", placeholder: "Search hosts…", placement: .init(alignment: .trailing))
                \(branches)
                \(hosts)
                branch.update(branches, selected: "main")
                host.update(hosts, selected: "This Mac")
                branch.onSelect = { [weak branch] in branch?.update(branches, selected: $0) }
                host.onSelect = { [weak host] in host?.update(hosts, selected: $0) }
                """
        case 1:
            return """
                let alignments: [(String, Popper.Alignment)] = [
                    ("Leading", .leading), ("Center", .center), ("Trailing", .trailing),
                ]
                let choices = ["main", "feature/searchable-pickers", "release"].map {
                    ComboOption($0, $0, symbol: "arrow.triangle.branch", section: "Branches")
                }
                let pickers = alignments.map { title, alignment in
                    let box = ComboBox(title, placeholder: "Search branches…", placement: .init(alignment: alignment))
                    box.update(choices, selected: "main")
                    box.title = title
                    box.onSelect = { [weak box] id in
                        box?.update(choices, selected: id)
                        box?.title = title
                    }
                    return box
                }
                """
        case 2:
            return """
                let panel = ComboPanel(placeholder: "Search branches…")
                \(branches)
                panel.update(branches, selected: "main")
                panel.onSelect = { [weak panel] in panel?.update(branches, selected: $0) }
                """
        case 3:
            return """
                let panel = ComboPanel(placeholder: "Search projects…")
                let projects = ["lil-code", "lil-mux", "atlas", "inkwell", "website"].map {
                    ComboOption($0, $0, symbol: "folder", section: "Projects")
                }
                panel.update(projects, selected: "lil-code")
                panel.query = "lil"
                panel.onSelect = { [weak panel] in panel?.update(projects, selected: $0) }
                """
        default:
            return """
                let panel = ComboPanel(placeholder: "Search hosts…")
                \(hosts)
                panel.update(hosts, selected: "This Mac")
                panel.query = "offline"
                panel.onDismiss = { [weak panel] in panel?.query = "" }
                """
        }
    }
}
