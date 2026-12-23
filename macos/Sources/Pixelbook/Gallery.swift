import AppKit
import LilCodeClient
import LilCodeUI

final class Gallery: Surface {
    let navigator = Navigator()
    let stage = Stage()
    let inspector = ContentsInspector()
    let palette = CommandPalette(
        placeholder: "Search Pixelbook", label: "Pages", emptyMessage: "No matching pages")
    private let main = Chrome.windowBackground()
    private let motion = PanelMotion()
    let backdrop = ToolbarBackdrop()
    let toolbarTitle = ToolbarTitle()
    let toggle = ToolbarPanelButton("sidebar.left", Shortcut.sidebar.help("Toggle sidebar"))
    private let group = Chrome.label("", 13, color: .secondaryLabelColor, weight: .medium)
    private let arrow = NSImageView()
    private let name = Chrome.label("", 14, weight: .semibold)
    private(set) var story = ComponentStory.transcript
    private var prefersSidebar = true
    private var prefersInspector = true
    private var availableForPanes: CGFloat { max(210, bounds.width - 542) }
    private var sidebarWidth: CGFloat = 255
    private var inspectorWidth: CGFloat = 260
    private let splitter = PanelDivider(.leading)
    let inspectorDivider = PanelDivider(.trailing)
    let inspectorToggle = ToolbarPanelButton("sidebar.right", "Table of Contents")
    private let inspectorTitle = Chrome.label("Table of Contents", 14, weight: .semibold)
    private(set) var picker: ToolbarPicker?
    var toolbarControls: [NSView] { [toggle, inspectorToggle, splitter, inspectorDivider] }
    var sidebarHidden: Bool { panelSizes.x == 0 }
    var showsInspector: Bool { prefersInspector && story.hasContents }
    var inspectorAction: String { showsInspector ? "Hide Table of Contents" : "Show Table of Contents" }

    init() {
        super.init()
        motion.changed = { [weak self] in self?.needsLayout = true }
        arrow.image = Chrome.symbol("chevron.right", 10, weight: .semibold)
        toolbarTitle.add(group, arrow, name, inspectorTitle)
        toolbarTitle.arrange = { [weak self] frame in self?.layoutBreadcrumb(in: frame) }
        add(
            main, navigator, stage, backdrop, inspector, toggle, toolbarTitle, inspectorToggle,
            splitter, inspectorDivider, palette)
        backdrop.track(stage.scroll)
        inspector.list.onSelect = { [weak stage] index, _ in stage?.reveal(index) }
        stage.onSectionChange = { [weak inspector] index in inspector?.select(index) }
        palette.prioritizesTitles = true
        palette.fill = .black.withAlphaComponent(0.20)
        toggle.invoke = { [weak self] in self?.toggleSidebar() }
        inspectorToggle.invoke = { [weak self] in self?.toggleInspector() }
        splitter.reset = { [weak self] in self?.splitter.resize(255) }
        splitter.resize = { [weak self] requested in
            guard let self else { return }
            sidebarWidth = min(344, availableForPanes - panelSizes.y, max(210, requested))
            needsLayout = true
        }
        inspectorDivider.reset = { [weak self] in self?.inspectorDivider.resize(260) }
        inspectorDivider.resize = { [weak self] requested in
            guard let self else { return }
            inspectorWidth = min(360, availableForPanes - panelSizes.x, max(210, requested))
            needsLayout = true
        }
        navigator.onChoose = { [weak self] story in
            guard let self else { return }
            choose(story, section: navigator.matchingSection(in: story))
        }
    }
    required init?(coder: NSCoder) { nil }
    override var mouseDownCanMoveWindow: Bool { false }

    private func updateInspector() {
        inspectorToggle.isHidden = !story.hasContents
        inspectorToggle.toolTip = Shortcut.inspector.help(inspectorAction)
        inspectorToggle.setAccessibilityLabel(inspectorAction)
        inspectorToggle.setAccessibilityExpanded(showsInspector)
        if !showsInspector, window?.firstResponder === inspector.list {
            window?.makeFirstResponder(sidebarHidden ? nil : navigator.list)
        }
    }

    func choose(_ next: ComponentStory, section index: Int = 0) {
        guard next.variants.indices.contains(index) else { return }
        palette.dismiss()
        let samePage = next.id == story.id && !stage.sections.isEmpty
        story = next
        if !samePage {
            inspector.display(next.hasContents ? next.variants : [])
            updateInspector()
        }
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
            picker = stage.sections.first?.example.toolbarPicker
            (window as? AppWindow)?.showToolbarPicker(picker)
            needsLayout = true
        }
    }

    func toggleSidebar() {
        prefersSidebar = sidebarHidden
        if prefersSidebar && sidebarHidden && showsInspector { prefersInspector = false }
        adjustPanels()
    }
    func toggleInspector() {
        guard story.hasContents else { return }
        prefersInspector.toggle()
        adjustPanels()
        if showsInspector { window?.makeFirstResponder(inspector.list) }
    }
    private func adjustPanels() {
        updateInspector()
        motion.move(to: panelSizes, in: self, animated: true)
        needsLayout = true
        layoutSubtreeIfNeeded()
    }
    func focusSearch() {
        palette.dismiss()
        if sidebarHidden { toggleSidebar() }
        navigator.isHidden = false
        navigator.focusSearch()
    }
    func navigate(_ step: Int) {
        let items = navigator.sections.flatMap(\.leaves)
        guard !items.isEmpty else { return }
        let i = items.firstIndex { $0.id == story.id } ?? (step > 0 ? -1 : 0)
        choose(items[(i + step + items.count) % items.count])
    }
    func openPalette() {
        guard palette.isHidden else {
            palette.dismiss()
            return
        }
        for case let popper as Popper in subviews { popper.dismiss() }
        let pages = Catalog.all.map { page in
            let path = Catalog.path(page.id).dropLast().map(\.title)
            let keywords = ([page.id] + page.variants + page.keywords).joined(separator: " ")
            return PaletteAction(
                page.title, icon: page.symbol, hint: path.joined(separator: " › "), keywords: keywords
            ) { [weak self] in
                guard let self else { return }
                navigator.filter("")
                choose(page, section: page.matchingSection(for: palette.query))
            }
        }
        palette.present(pages)
    }

    // In compact windows the inspector temporarily takes the sidebar's
    // place. Keep both manual widths for when space becomes available.
    private var panelSizes: CGPoint {
        let available = availableForPanes
        let right = showsInspector ? min(inspectorWidth, available) : 0
        let left = prefersSidebar && available - right >= 210 ? min(sidebarWidth, available - right) : 0
        return CGPoint(x: left, y: right)
    }
    override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil { motion.finish() }
        super.viewWillMove(toWindow: newWindow)
    }
    override func layout() {
        super.layout()
        let w = bounds.width
        let h = bounds.height
        if motion.target != panelSizes || inLiveResize {
            motion.move(to: panelSizes, in: self, animated: false)
        }
        let left = motion.value.x.rounded()
        let right = motion.value.y.rounded()
        let fullWidth = motion.target.x > 0 ? max(left, motion.target.x) : sidebarWidth
        let fullRight = motion.target.y > 0 ? max(right, motion.target.y) : inspectorWidth
        let widthAvailable = w - left - right
        let origin = max(138, left + 14)
        let bar = ToolbarLayout(in: window)
        let top = bar.height
        main.place(left, 0, widthAvailable, h)
        navigator.isHidden = left == 0 && sidebarHidden
        navigator.place(left - fullWidth, 0, fullWidth, h)
        inspector.isHidden = right == 0 && !showsInspector
        inspector.place(w - right, 0, fullRight, h)
        splitter.isHidden = left == 0
        splitter.place(left - 4, 0, 8, h)
        inspectorDivider.isHidden = right == 0
        inspectorDivider.place(w - right - 4, 0, 8, h)
        bar.position(toggle, x: 90)
        bar.position(inspectorToggle, x: w - 48)
        let end = w - (picker?.fittingSize.width ?? 0)
        toolbarTitle.position(CGRect(x: origin, y: 0, width: max(0, end - origin), height: top), in: self)
        stage.toolbarHeight = top
        stage.place(left, 0, widthAvailable, h)
        backdrop.separator.endsAtSplitter = right > 0
        backdrop.place(left, 0, widthAvailable, top)
        palette.place(0, top, w, h - top)
    }

    private func layoutBreadcrumb(in area: CGRect) {
        // The labels share a baseline. Center the symbol in their capitals
        // and preserve half-point spacing on Retina displays.
        let gap: CGFloat = 10
        group.frame = CGRect(x: area.minX, y: area.midY - 9, width: group.fittingSize.width, height: 20)
        let baseline = group.frame.minY + group.firstBaselineOffsetFromTop
        let symbol = arrow.fittingSize
        let y = baseline - (group.font!.capHeight + symbol.height) / 2
        arrow.frame = toolbarTitle.backingAlignedRect(
            CGRect(origin: CGPoint(x: group.frame.maxX + gap, y: y), size: symbol),
            options: [.alignMinXNearest, .alignMinYOutward, .alignWidthNearest, .alignHeightNearest])
        let titleX = arrow.frame.maxX + gap
        let right = motion.value.y.rounded()
        let split = area.maxX - right
        let end = min(split - 14, area.maxX - (story.hasContents ? 60 : 27))
        name.place(titleX, area.midY - 10, end - titleX, 21)
        inspectorTitle.isHidden = right <= 76
        inspectorTitle.place(split + 16, area.midY - 10, right - 76, 21)
    }
}
