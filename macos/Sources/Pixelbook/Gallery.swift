import AppKit
import LilCodeClient
import LilCodeUI

final class Gallery: Surface {
    let navigator = Navigator()
    let stage = Stage()
    private let side = MaterialPane()
    private let main = Chrome.windowBackground()
    private let motion = PanelMotion()
    let topRule = WindowSeparator(.horizontal)
    let toggle = GlassButton("sidebar.left", Shortcut.sidebar.help("Toggle sidebar"))
    private let group = Chrome.label("", 13, color: .secondaryLabelColor, weight: .medium)
    private let arrow = NSImageView()
    private let name = Chrome.label("", 14, weight: .semibold)
    let reset = GlassButton("arrow.counterclockwise", Shortcut.resetExample.help("Reset examples"))
    private(set) var story = ComponentStory.transcript
    private(set) var sidebarHidden = false
    private var sidebarWidth: CGFloat = 255
    private let splitter = PanelDivider(.leading)
    let jump = NSPopUpButton(frame: .zero, pullsDown: true)
    var toolbarControls: [NSView] { [toggle, jump, reset, splitter] }
    private var availableSidebar: CGFloat { min(344, max(210, bounds.width - 542)) }

    init() {
        super.init()
        motion.changed = { [weak self] in self?.needsLayout = true }
        arrow.image = Chrome.symbol("chevron.right", 10, weight: .semibold)
        side.content.addSubview(navigator)
        add(main, side, toggle, group, arrow, name, jump, reset, stage, topRule, splitter)
        reset.invoke = { [weak self] in self?.resetPreview() }
        toggle.invoke = { [weak self] in self?.toggleSidebar() }
        splitter.reset = { [weak self] in self?.splitter.resize(255) }
        splitter.resize = { [weak self] requested in
            guard let self else { return }
            sidebarWidth = min(availableSidebar, max(210, requested))
            needsLayout = true
        }
        navigator.onChoose = { [weak self] story in
            guard let self else { return }
            choose(story, section: navigator.matchingSection(in: story))
        }
    }
    required init?(coder: NSCoder) { nil }
    override var mouseDownCanMoveWindow: Bool { true }

    private func updateJumpMenu() {
        jump.removeAllItems()
        jump.isHidden = !story.hasStateMenu
        guard !jump.isHidden else { return }
        jump.addItem(withTitle: "Jump to state")
        jump.setAccessibilityLabel("Jump to \(story.title.lowercased()) state")
        jump.toolTip = "Jump to an example in \(story.title)"
        for (index, title) in story.variants.enumerated() {
            let item = NSMenuItem(title: title, action: #selector(revealState(_:)), keyEquivalent: "")
            item.tag = index
            item.target = self
            jump.menu?.addItem(item)
        }
    }

    @objc private func revealState(_ item: NSMenuItem) {
        guard story.hasStateMenu, story.variants.indices.contains(item.tag) else { return }
        stage.reveal(item.tag)
    }

    func choose(_ next: ComponentStory, section index: Int = 0) {
        guard next.variants.indices.contains(index) else { return }
        let samePage = next.id == story.id && !stage.sections.isEmpty
        story = next
        if !samePage { updateJumpMenu() }
        let path = Catalog.path(story.id)
        group.stringValue = path.dropLast().last?.title ?? ""
        name.stringValue = story.title
        navigator.select(story.id)
        window?.title = story.title + " — Pixelbook"
        needsLayout = true
        layoutSubtreeIfNeeded()
        if samePage {
            stage.reveal(index)
        } else {
            stage.mount(story, section: index)
        }
    }

    func resetPreview() {
        if let stress = stage.sections.first?.example.view as? StressScene {
            stress.reset()
        } else {
            stage.mount(story, section: 0, restoring: true)
        }
    }
    func toggleSidebar() {
        sidebarHidden.toggle()
        motion.move(to: sidebarTarget, in: self, animated: true)
        needsLayout = true
    }
    func focusSearch() {
        if sidebarHidden { toggleSidebar() }
        side.isHidden = false
        navigator.focusSearch()
    }
    func navigate(_ step: Int) {
        let items = navigator.sections.flatMap(\.leaves)
        guard !items.isEmpty else { return }
        let i = items.firstIndex { $0.id == story.id } ?? (step > 0 ? -1 : 0)
        choose(items[(i + step + items.count) % items.count])
    }
    func openPalette() {
        choose(.palette)
        stage.sections.first?.example.activate()
    }

    private var sidebarTarget: CGPoint {
        CGPoint(x: sidebarHidden ? 0 : min(sidebarWidth, availableSidebar), y: 0)
    }
    override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil { motion.finish() }
        super.viewWillMove(toWindow: newWindow)
    }
    override func layout() {
        super.layout()
        let w = bounds.width
        let h = bounds.height
        let fullWidth = min(sidebarWidth, availableSidebar)
        if motion.target != sidebarTarget || inLiveResize {
            motion.move(to: sidebarTarget, in: self, animated: false)
        }
        let left = motion.value.x.rounded()
        let widthAvailable = w - left
        let origin = max(138, left + 14)
        let bar = ToolbarLayout(in: window)
        let top = bar.height
        main.place(left, 0, widthAvailable, h)
        side.isHidden = left == 0 && sidebarHidden
        side.place(left - fullWidth, 0, fullWidth, h)
        navigator.place(0, top, fullWidth, h - top)
        splitter.isHidden = left == 0
        splitter.place(left - 4, 0, 8, h)
        bar.position(toggle, x: 90)
        let parentWidth =
            ceil((group.stringValue as NSString).size(withAttributes: [.font: group.font!]).width) + 9
        group.place(origin, bar.midY - 9, parentWidth, 20)
        arrow.place(group.frame.maxX + 4, bar.midY - 8, 12, 17)
        let size = jump.fittingSize
        jump.place(w - size.width - 61, bar.midY - size.height / 2, size.width, size.height)
        let end = jump.isHidden ? w - 54 : jump.frame.minX
        name.place(arrow.frame.maxX + 7, bar.midY - 10, max(0, end - arrow.frame.maxX - 20), 21)
        bar.position(reset, x: w - 49)
        stage.place(left, top, widthAvailable, h - top)
        topRule.place(left, top, widthAvailable, 1)
    }
}
