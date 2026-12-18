import AppKit
import LilCode

final class Gallery: Panel {
    let navigator = Navigator()
    let stage = Stage()
    private let side = Panel()
    private let material = PanelBackdrop()
    private let main = Chrome.windowBackground()
    private let motion = PanelMotion()
    private let logo = NSImageView()
    private let appName = Chrome.label("Playground", 14, weight: .semibold)
    private let separator = Chrome.separator()
    private let topRule = Chrome.separator()
    private let lowerRule = Chrome.separator()
    let toggle = GlassButton("sidebar.left", "Toggle sidebar  ⌃⌘S")
    private let group = Chrome.label("", 13, color: .secondaryLabelColor, weight: .medium)
    private let arrow = NSImageView()
    private let name = Chrome.label("", 14, weight: .semibold)
    let dots = GlassButton("circle.grid.3x3.fill", "Toggle the canvas grid  ⌘G")
    let reset = GlassButton("arrow.counterclockwise", "Reset example  ⌘R")
    private let exampleTitle = Chrome.label("Variant", 12, color: .secondaryLabelColor, weight: .medium)
    let variants = NSSegmentedControl()
    private let widthTitle = Chrome.label("Width", 12, color: .secondaryLabelColor, weight: .medium)
    let width = NSSlider()
    private let measurement = Chrome.label("", 12, color: .labelColor, weight: .medium)
    let fit = NSButton()
    private let infoSymbol = NSImageView()
    let info = Chrome.label("", 12, color: .secondaryLabelColor)
    private var actionTimeout: Task<Void, Never>?
    private(set) var story = ComponentStory.transcript
    private(set) var variant = 0
    private(set) var sidebarHidden = false
    private var sidebarWidth: CGFloat = 255
    private let splitter = SideGrip()
    var toolbarControls: [NSView] { [toggle, dots, reset, splitter] }
    private var availableSidebar: CGFloat { min(344, max(210, bounds.width - 542)) }

    override init() {
        super.init()
        motion.changed = { [weak self] in self?.needsLayout = true }
        logo.image = Chrome.symbol("square.stack.3d.up.fill", 15, weight: .semibold)
        arrow.image = Chrome.symbol("chevron.right", 10, weight: .semibold)
        side.mount(material, logo, appName, navigator)
        mount(
            main, side, separator, topRule, lowerRule, toggle, group, arrow, name, dots, reset,
            stage, exampleTitle, variants, widthTitle, width, measurement, fit, infoSymbol, info, splitter)
        measurement.font = .monospacedDigitSystemFont(ofSize: 12, weight: .medium)
        measurement.alignment = .right
        variants.controlSize = .regular
        variants.segmentStyle = .automatic
        variants.trackingMode = .selectOne
        variants.setAccessibilityLabel("Example variant")
        variants.target = self
        variants.action = #selector(variantChanged)
        width.setAccessibilityLabel("Preview width in points")
        width.controlSize = .small
        width.isContinuous = true
        width.target = self
        width.action = #selector(widthChanged)
        width.toolTip = "Adjust the preview width"
        dots.setButtonType(.pushOnPushOff)
        dots.state = stage.showsGrid ? .on : .off
        dots.invoke = { [weak self] in self?.toggleGrid() }
        reset.invoke = { [weak self] in self?.resetPreview() }
        fit.title = ""
        fit.image = NSImage(systemSymbolName: "arrow.left.and.right", accessibilityDescription: "Fit preview")
        fit.imagePosition = .imageOnly
        fit.setButtonType(.pushOnPushOff)
        fit.target = self
        fit.action = #selector(fitPreview)
        fit.toolTip = "Fit preview to available width  ⌘0"
        fit.setAccessibilityLabel("Fit preview to available width")
        toggle.invoke = { [weak self] in self?.toggleSidebar() }
        splitter.drag = { [weak self] requested in
            guard let self else { return }
            sidebarWidth = min(availableSidebar, max(210, requested))
            needsLayout = true
        }
        navigator.onChoose = { [weak self] story in self?.choose(story) }
        stage.widthChanged = { [weak self] in self?.syncSlider() }
        stage.event = { [weak self] message in self?.report(message) }
    }
    required init?(coder: NSCoder) { nil }
    override var mouseDownCanMoveWindow: Bool { true }

    func choose(_ next: ComponentStory, variant index: Int = 0) {
        guard next.variants.indices.contains(index) else { return }
        let changed = next.id != story.id
        story = next
        variant = index
        let path = Catalog.path(story.id)
        group.stringValue = path.dropLast().last?.title ?? ""
        name.stringValue = story.title
        navigator.select(story.id)
        variants.segmentCount = story.variants.count
        for (i, text) in story.variants.enumerated() {
            variants.setLabel(text, forSegment: i)
            variants.setWidth(0, forSegment: i)
        }
        variants.selectedSegment = index
        variants.sizeToFit()
        variants.isHidden = story.variants.count == 1
        exampleTitle.isHidden = variants.isHidden
        variants.isEnabled = !variants.isHidden
        load(resetWidth: changed)
    }

    private func load(resetWidth: Bool) {
        actionTimeout?.cancel()
        showTip()
        needsLayout = true
        layoutSubtreeIfNeeded()
        stage.mount(story, variant: variant, resetWidth: resetWidth)
        window?.title = story.title + " — Lil Code Playground"
    }

    func resetPreview() { load(resetWidth: false) }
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
    func toggleGrid() {
        stage.showsGrid.toggle()
        dots.state = stage.showsGrid ? .on : .off
    }
    func navigate(_ step: Int) {
        let items = navigator.sections.flatMap(\.leaves)
        guard !items.isEmpty else { return }
        let i = items.firstIndex { $0.id == story.id } ?? (step > 0 ? -1 : 0)
        choose(items[(i + step + items.count) % items.count])
    }
    func openPalette() {
        if story.id != "palette" { choose(.palette) } else { stage.sample?.activate() }
    }

    @objc private func fitPreview() { stage.setWidth(nil) }
    @objc private func variantChanged() { choose(story, variant: variants.selectedSegment) }
    @objc private func widthChanged() { stage.setWidth(CGFloat(width.doubleValue)) }

    private func syncSlider() {
        width.minValue = Double(stage.range.lowerBound)
        width.maxValue = Double(stage.range.upperBound)
        width.doubleValue = Double(stage.contentWidth)
        width.isEnabled = width.minValue != width.maxValue
        fit.state = stage.fits ? .on : .off
        measurement.stringValue = "\(Int(stage.contentWidth)) pt"
        measurement.setAccessibilityLabel("Preview width \(Int(stage.contentWidth)) points")
    }

    private func showTip() {
        infoSymbol.image = Chrome.symbol("info.circle", 12)
        info.stringValue = story.help
        info.textColor = .secondaryLabelColor
        info.toolTip = story.help
    }

    private func report(_ message: String) {
        infoSymbol.image = Chrome.symbol("checkmark.circle", 12, weight: .medium)
        info.stringValue = message
        info.toolTip = message
        info.textColor = .labelColor
        actionTimeout?.cancel()
        actionTimeout = Task { [weak self] in
            try? await Task.sleep(for: .seconds(2.5))
            if !Task.isCancelled { self?.showTip() }
        }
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
        let origin = max(90, left + 10)
        let top: CGFloat = 53
        let footer = h - 87
        main.at(left, 0, widthAvailable, h)
        side.isHidden = left == 0 && sidebarHidden
        side.at(left - fullWidth, 0, fullWidth, h)
        material.frame = side.bounds
        let center = max(87, (fullWidth - 108 + 62) / 2)
        logo.at(center, 16, 20, 20)
        appName.at(center + 25, 16, fullWidth - center - 28, 21)
        navigator.at(0, top, fullWidth, h - top)
        separator.isHidden = left == 0
        separator.at(left - 1, 0, 1, h)
        splitter.isHidden = left == 0
        splitter.at(left - 4, 0, 8, h)
        toggle.at(origin, 8, 36, 36)
        let parentWidth =
            ceil((group.stringValue as NSString).size(withAttributes: [.font: group.font!]).width) + 9
        group.at(origin + 46, 17, parentWidth, 20)
        arrow.at(group.frame.maxX + 4, 18, 12, 17)
        name.at(arrow.frame.maxX + 7, 16, max(0, w - arrow.frame.maxX - 117), 21)
        reset.at(w - 49, 8, 36, 36)
        dots.at(w - 91, 8, 36, 36)
        topRule.at(left, top - 1, widthAvailable, 1)
        lowerRule.at(left, footer, widthAvailable, 1)
        stage.at(left, top, widthAvailable, footer - top)
        let y = footer + 13
        let compact = widthAvailable < 730
        widthTitle.isHidden = compact
        exampleTitle.isHidden = compact || variants.isHidden
        fit.at(w - 51, y + (27 - fit.fittingSize.height) / 2, 34, fit.fittingSize.height)
        measurement.at(w - 116, y + 4, 58, 18)
        let desired = ceil(variants.fittingSize.width)
        let sliderWidth = min(156, max(60, widthAvailable - desired - (compact ? 163 : 274)))
        width.at(w - 126 - sliderWidth, y + 4, sliderWidth, 19)
        widthTitle.at(width.frame.minX - 50, y + 4, 44, 18)
        exampleTitle.at(left + 21, y + 4, 51, 18)
        let start = left + (compact ? 20 : 79)
        let stop = width.frame.minX - (compact ? 12 : 68)
        let variantHeight = variants.fittingSize.height
        variants.at(start, y + (27 - variantHeight) / 2, min(desired + 3, stop - start), variantHeight)
        infoSymbol.at(left + 22, footer + 53, 15, 16)
        info.at(left + 43, footer + 52, widthAvailable - 62, 18)
    }
}

private final class SideGrip: NSView {
    var drag: (CGFloat) -> Void = { _ in }
    private var offset: CGFloat = 0
    override var mouseDownCanMoveWindow: Bool { false }
    override func resetCursorRects() { addCursorRect(bounds, cursor: .resizeLeftRight) }
    override func mouseDown(with event: NSEvent) {
        offset = event.locationInWindow.x - frame.midX
        if event.clickCount == 2 { drag(255) }
    }
    override func mouseDragged(with event: NSEvent) { drag((event.locationInWindow.x - offset).rounded()) }
}
