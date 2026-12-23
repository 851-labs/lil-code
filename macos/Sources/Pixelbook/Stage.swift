import AppKit
import LilCodeClient
import LilCodeUI

/// Component guides have one reading position. The stress test keeps one
/// live scene while the number of local streams changes.
final class Stage: Surface {
    private let page = Surface()
    private let column = Surface()
    private let title = Chrome.label("", 27, weight: .bold)
    private let introduction = Chrome.paragraph("", size: 14)
    private let streamsLabel = Chrome.label("Local streams", weight: .medium)
    let streams = NSSegmentedControl()
    private(set) var sections = [GuideSection]()
    private(set) lazy var scroll = scrollView(page)
    var toolbarHeight: CGFloat = 0 {
        didSet {
            guard toolbarHeight != oldValue else { return }
            scroll.scrollerInsets.top = toolbarHeight
            needsLayout = true
        }
    }
    private var isStress = false
    var onSectionChange: (Int) -> Void = { _ in }
    private var waitingForDisplay = false

    init() {
        super.init()
        addSubview(scroll)
        page.addSubview(column)
        streams.trackingMode = .selectOne
        streams.refusesFirstResponder = true
        streams.setAccessibilityLabel("Number of local streams")
        streams.target = self
        streams.action = #selector(changeStreams)
        column.add(title, introduction, streamsLabel, streams)
        NotificationCenter.default.addObserver(
            self, selector: #selector(viewportChanged),
            name: NSView.boundsDidChangeNotification, object: scroll.contentView)
    }
    required init?(coder: NSCoder) { nil }

    func mount(_ story: ComponentStory, section index: Int) {
        clear()
        isStress = story.id == ComponentStory.stress.id
        let style = story.previewStyle
        scroll.setAccessibilityLabel(story.title)
        title.stringValue = story.title
        title.isHidden = isStress
        introduction.stringValue = story.help
        introduction.isHidden = isStress
        streamsLabel.isHidden = !isStress
        streams.isHidden = !isStress
        if isStress {
            streams.segmentCount = StressScene.counts.count
            for (i, count) in StressScene.counts.enumerated() {
                streams.setLabel(String(count), forSegment: i)
            }
            streams.selectedSegment = index
            streams.toolTip = story.help
        }
        for i in story.variants.indices where !isStress || i == index {
            let example = story.make(i)
            let name = story.variants[i]
            let section = GuideSection(
                title: isStress || name == "Default" ? "" : name, example: example, style: style,
                source: ControlSource.example(for: story, variant: i, live: example.view))
            example.needsMeasurement = { [weak self] in self?.needsLayout = true }
            if let reset = section.resetButton {
                if isStress { column.addSubview(reset) }
                reset.invoke = { [weak self, weak section] in
                    guard let self, let section else { return }
                    if let scene = section.example.view as? StressScene {
                        scene.reset()
                    } else {
                        replaceExample(in: section, with: story.make(i))
                    }
                }
            }
            sections.append(section)
            column.addSubview(section.view)
        }
        needsLayout = true
        layoutSubtreeIfNeeded()
        reveal(isStress ? 0 : index)
        waitingForDisplay = sections.contains { $0.example.onFirstDisplay != nil }
        startVisibleExamples()
    }

    /// A keyboard reset always targets a single visible example. A field
    /// editor is shared by the window, so use its owning control for focus.
    var resetTarget: ActionButton? {
        let focus: NSView?
        if let editor = window?.firstResponder as? NSTextView, editor.isFieldEditor {
            focus = editor.delegate as? NSView
        } else {
            focus = window?.firstResponder as? NSView
        }
        var best: ActionButton?
        var height: CGFloat = 0
        for section in sections {
            // Choose a section before checking whether it can reset. A static
            // example must never pass the shortcut to one of its neighbors.
            let visible = visibleHeight(of: section.view)
            guard visible > 0 else { continue }
            if focus?.isDescendant(of: section.view) == true { return section.resetButton }
            if visible > height {
                best = section.resetButton
                height = visible
            }
        }
        return best
    }

    private func replaceExample(in section: GuideSection, with fresh: ComponentExample) {
        let y = scroll.documentVisibleRect.minY
        fresh.needsMeasurement = { [weak self] in self?.needsLayout = true }
        section.replace(with: fresh)
        needsLayout = true
        layoutSubtreeIfNeeded()
        move(to: y)
        waitingForDisplay = sections.contains { $0.example.onFirstDisplay != nil }
        startVisibleExamples()
    }

    @objc private func changeStreams() {
        guard let scene = sections.first?.example.view as? StressScene,
            StressScene.counts.indices.contains(streams.selectedSegment)
        else { return }
        scene.changeCount(to: StressScene.counts[streams.selectedSegment])
    }

    func clear() {
        waitingForDisplay = false
        for section in sections { section.stop() }
        sections.removeAll()
    }

    private let headingInset: CGFloat = 20

    private var currentSection: Int? {
        let top = scroll.documentVisibleRect.minY + headingInset
        return sections.lastIndex { $0.view.frame.minY <= top }
    }

    func reveal(_ index: Int) {
        guard sections.indices.contains(index) else { return }
        move(to: index == 0 ? 0 : sections[index].view.frame.minY - headingInset)
    }

    private func move(to y: CGFloat) {
        let limit = max(0, page.bounds.height - scroll.contentSize.height)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: min(max(y, 0), limit)))
        scroll.reflectScrolledClipView(scroll.contentView)
    }

    private func visibleHeight(of view: NSView) -> CGFloat {
        let viewport = bounds.divided(atDistance: toolbarHeight, from: .minYEdge).remainder
        return view.convert(view.visibleRect.intersection(view.bounds), to: self).intersection(viewport).height
    }

    @objc private func viewportChanged() {
        if sections.count > 1 { onSectionChange(currentSection ?? 0) }
        startVisibleExamples()
    }

    private func startVisibleExamples() {
        guard waitingForDisplay else { return }
        for section in sections where section.example.onFirstDisplay != nil {
            let view = section.example.view
            // A sliver of the next example often peeks above the bottom edge.
            guard view.bounds.height > 0,
                visibleHeight(of: view) >= min(140, view.bounds.height / 3)
            else {
                continue
            }
            let start = section.example.onFirstDisplay
            section.example.onFirstDisplay = nil
            start?()
        }
        waitingForDisplay = sections.contains { $0.example.onFirstDisplay != nil }
    }

    override func layout() {
        super.layout()
        // Keep the same heading at the same offset when the panes slide
        // or the window resizes and the examples above it reflow.
        let anchor = scroll.frame.size == bounds.size ? nil : currentSection.map { sections[$0] }
        let offset = scroll.documentVisibleRect.minY - (anchor?.view.frame.minY ?? 0)
        scroll.frame = bounds
        var viewport = scroll.contentSize
        viewport.height -= toolbarHeight
        guard viewport.width > 0, viewport.height > 0, !sections.isEmpty else { return }
        let margin = min(44, max(22, floor(viewport.width * 0.045)))
        let width = min(ComponentExample.columnWidth, max(1, floor(viewport.width - 2 * margin)))
        let left = floor((viewport.width - width) / 2)
        var y: CGFloat = 0
        if isStress {
            streamsLabel.place(0, 13, 96, 20)
            let size = streams.fittingSize
            streams.place(99, (46 - size.height) / 2, size.width, size.height)
            sections.first?.resetButton?.place(width - 34, 6, 34, 34)
            y = 48
        } else {
            title.place(0, 32, width, 36)
            y = 75
            y += Chrome.placeParagraph(introduction, at: y, width: width)
            y += 34
        }
        let available = isStress ? viewport.height - y - 14 : min(540, max(320, viewport.height - 210))
        for section in sections {
            let height = section.arrange(width: width, available: available)
            section.view.place(0, y, width, height)
            y += height + (isStress ? 14 : 32)
        }
        // Give the last section the same landing position as the others.
        let end = sections.count > 1 ? (sections.last?.view.frame.minY ?? 0) + viewport.height - headingInset : 0
        let height = max(viewport.height, end, y + (isStress ? 0 : 19))
        page.place(0, 0, viewport.width, height + toolbarHeight)
        column.place(left, toolbarHeight, width, height)
        if let anchor { move(to: anchor.view.frame.minY + offset) }
        viewportChanged()
    }
}
