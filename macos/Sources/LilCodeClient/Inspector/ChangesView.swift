import AppKit
import LilCodeUI

package final class ChangesView: MaterialPane {
    /// A window can remember which file was selected without keeping the patch or its views.
    final class Selection {
        var fileByThread: [UUID: String] = [:]
    }

    enum Row: Hashable {
        case heading(preexisting: Bool)
        case file(String)
    }
    let backdrop = ToolbarBackdrop()
    let divider = PanelDivider(.trailing)
    let title = label("Changes", 14, .labelColor, .semibold)
    package let close: ToolbarPanelButton
    static func makeToggle() -> ToolbarPanelButton {
        ToolbarPanelButton("sidebar.right", Shortcut.inspector.help("Toggle inspector"))
    }
    private let empty = label("No changes to review", 14, .secondaryLabelColor)
    let list = NavigationList<Row>("Changed files")
    private let filename = label("", 13, .labelColor, .medium)
    private let rule = NSBox()
    private let diff = Reading()
    private lazy var patch = scrollView(diff)
    private var files: [FileChange] = []
    private var thread: UUID?
    private let selection: Selection
    private var rows: [NavigationItem<Row>] = []
    private var currentFile: FileChange? {
        guard let thread else { return nil }
        return files.first { $0.id == selection.fileByThread[thread] } ?? files.first
    }
    var displayedPatch: String { diff.string }

    package convenience init() {
        self.init(selection: Selection())
    }

    init(selection: Selection, toggle: ToolbarPanelButton? = nil) {
        close = toggle ?? Self.makeToggle()
        self.selection = selection
        super.init(.inspector)
        rule.boxType = .separator
        empty.alignment = .center
        filename.lineBreakMode = .byTruncatingMiddle
        diff.setAccessibilityLabel("File patch")
        list.onSelect = { [weak self] row, _ in
            guard let self, case .file(let id) = row, id != currentFile?.id else { return }
            choose(id)
        }
        content.add(empty, list, backdrop, title, filename, rule, patch)
        if toggle == nil { content.addSubview(close) }
        rebuild()
    }
    required init?(coder: NSCoder) { nil }

    package func show(_ item: Conversation) {
        empty.stringValue = item.reviewNotice ?? "No changes to review"
        empty.toolTip = item.reviewNotice
        let changes = item.changes
        title.stringValue = changes.isEmpty ? "Changes" : item.reviewNotice ?? "Changes"
        title.toolTip = item.reviewNotice
        guard item.id != thread || changes != files else { return }
        if thread == item.id, currentFile?.preexisting == true,
            let added = changes.first(where: { !$0.preexisting && !files.contains($0) })
        {
            selection.fileByThread[item.id] = added.id
        }
        thread = item.id
        files = changes
        rebuild()
    }

    func choose(_ id: String) {
        guard let thread, files.contains(where: { $0.id == id }) else { return }
        selection.fileByThread[thread] = id
        displaySelection()
    }

    private func rebuild() {
        empty.isHidden = !files.isEmpty
        backdrop.track(files.isEmpty ? nil : list)
        for component in [list, filename, rule, patch] { component.isHidden = files.isEmpty }
        rows.removeAll(keepingCapacity: true)
        for before in [false, true] {
            let group = files.filter { $0.preexisting == before }
            guard !group.isEmpty else { continue }
            var heading = NavigationItem<Row>(
                .heading(preexisting: before), before ? "Pre-existing" : "During thread", role: .heading,
                height: 27)
            heading.toolTip =
                before ? "Present before this thread began" : "Observed during the thread, regardless of author"
            rows.append(heading)
            for change in group {
                var file = NavigationItem<Row>(.file(change.id), change.path, symbol: "doc.text")
                file.detail = "+\(change.added)  −\(change.removed)"
                file.toolTip = "\(file.title)  \(file.detail)"
                file.accessibilityLabel = "\(file.title), \(change.added) additions, \(change.removed) removals"
                file.truncatesMiddle = true
                rows.append(file)
            }
        }
        displaySelection()
    }

    private func displaySelection() {
        let file = currentFile
        let selected = file.map { Row.file($0.id) }
        list.apply(rows, selected: selected, reveal: selected)
        filename.stringValue = file?.path ?? ""
        filename.toolTip = file?.path
        diff.display(Self.coloredPatch(file?.patch ?? ""))
        diff.setSelectedRange(.init(location: 0, length: 0))
        patch.contentView.scroll(to: .zero)
        needsLayout = true
    }

    private static func coloredPatch(_ text: String) -> NSAttributedString {
        let result = NSMutableAttributedString()
        for (i, line) in text.components(separatedBy: "\n").enumerated() {
            let color: NSColor
            switch line.first {
            case "+": color = .systemGreen
            case "-": color = .systemRed
            case "@": color = .systemBlue
            default: color = .labelColor
            }
            result.append(Typeset.text((i == 0 ? "" : "\n") + line, mono: true, color: color))
        }
        let paragraph = NSMutableParagraphStyle()
        paragraph.headIndent = 24
        paragraph.lineSpacing = 4
        result.addAttribute(.paragraphStyle, value: paragraph, range: NSRange(location: 0, length: result.length))
        return result
    }

    // Keep the title clear of the fixed toggle without relaying out the
    // selected patch on every frame of a slide.
    package func positionHeader(visibleWidth: CGFloat) {
        guard title.superview === content else { return }
        title.place(16, ToolbarLayout(in: window).midY - 10, visibleWidth - 76, 22)
    }

    package override func layout() {
        super.layout()
        let w = bounds.width
        let h = bounds.height
        positionHeader(visibleWidth: min(w, (superview?.bounds.maxX ?? frame.maxX) - frame.minX))
        let bar = ToolbarLayout(in: window)
        if close.superview === content { bar.position(close, x: w - 48) }
        backdrop.place(0, 0, w, bar.height)
        empty.place(12, h / 2 - 12, w - 24, 24)
        guard !rows.isEmpty else { return }
        let listHeight = min(rows.reduce(0) { $0 + $1.height } + 8, max(50, h * 0.35))
        list.topPadding = bar.height + 4
        list.place(1, 0, w - 1, list.topPadding + listHeight)
        let top = list.frame.maxY
        rule.place(0, top, w, 1)
        filename.place(16, top + 15, w - 32, 21)
        patch.place(16, top + 47, w - 30, h - top - 65)
        let width = patch.contentSize.width
        let measured = Typeset.size(diff.attributedString(), width: width)
        diff.place(0, 0, width, max(measured.height, patch.contentSize.height))
    }
}
