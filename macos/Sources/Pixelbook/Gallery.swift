import AppKit
import LilCodeClient
import LilCodeUI

final class Gallery: Surface {
    let navigator = Navigator()
    let stage = Stage()
    let palette = CommandPalette(
        placeholder: "Search Pixelbook", label: "Pages", emptyMessage: "No matching pages")
    private let main = Chrome.windowBackground()
    private let motion = PanelMotion()
    let backdrop = ToolbarBackdrop()
    let toggle = GlassButton("sidebar.left", Shortcut.sidebar.help("Toggle sidebar"))
    private let group = Chrome.label("", 13, color: .secondaryLabelColor, weight: .medium)
    private let arrow = NSImageView()
    private let name = Chrome.label("", 14, weight: .semibold)
    private(set) var story = ComponentStory.transcript
    private(set) var sidebarHidden = false
    private var sidebarWidth: CGFloat = 255
    private let splitter = PanelDivider(.leading)
    let jump = NSPopUpButton(frame: .zero, pullsDown: true)
    private(set) var picker: ToolbarPicker?
    var toolbarControls: [NSView] { [toggle, jump, splitter] }
    private var availableSidebar: CGFloat { min(344, max(210, bounds.width - 542)) }

    init() {
        super.init()
        motion.changed = { [weak self] in self?.needsLayout = true }
        arrow.image = Chrome.symbol("chevron.right", 10, weight: .semibold)
        add(main, navigator, stage, backdrop, toggle, group, arrow, name, jump, splitter, palette)
        backdrop.track(stage.scroll)
        palette.prioritizesTitles = true
        palette.fill = .black.withAlphaComponent(0.20)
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
    override var mouseDownCanMoveWindow: Bool { false }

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
        palette.dismiss()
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
            showPicker(stage.sections.first?.example.toolbarPicker)
        }
    }

    func toggleSidebar() {
        sidebarHidden.toggle()
        motion.move(to: sidebarTarget, in: self, animated: true)
        needsLayout = true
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
        navigator.isHidden = left == 0 && sidebarHidden
        navigator.place(left - fullWidth, 0, fullWidth, h)
        splitter.isHidden = left == 0
        splitter.place(left - 4, 0, 8, h)
        bar.position(toggle, x: 90)
        // The labels share a baseline. Center the symbol in their capitals
        // and preserve half-point spacing on Retina displays.
        let gap: CGFloat = 10
        group.frame = CGRect(x: origin, y: bar.midY - 9, width: group.fittingSize.width, height: 20)
        let baseline = group.frame.minY + group.firstBaselineOffsetFromTop
        let symbol = arrow.fittingSize
        let y = baseline - (group.font!.capHeight + symbol.height) / 2
        arrow.frame = backingAlignedRect(
            CGRect(origin: CGPoint(x: group.frame.maxX + gap, y: y), size: symbol),
            options: [.alignMinXNearest, .alignMinYOutward, .alignWidthNearest, .alignHeightNearest])
        var end = w - 14 - (picker?.fittingSize.width ?? 0)
        if !jump.isHidden {
            let size = jump.fittingSize
            jump.place(w - size.width - 16, bar.midY - size.height / 2, size.width, size.height)
            end = jump.frame.minX
        }
        let titleX = arrow.frame.maxX + gap
        name.place(titleX, bar.midY - 10, max(0, end - titleX - 13), 21)
        stage.toolbarHeight = top
        stage.place(left, 0, widthAvailable, h)
        backdrop.place(left, 0, widthAvailable, top)
        palette.place(0, top, w, h - top)
    }
}

/// A real toolbar item lets AppKit supply the glass, menu placement and
/// control metrics that a pop-up in the content view would lack.
extension Gallery: NSToolbarDelegate {
    private static let midpoint = NSToolbarItem.Identifier("PageMidpoint")
    private static let pickerID = NSToolbarItem.Identifier("PagePicker")
    private static let pickerItems: [NSToolbarItem.Identifier] = [midpoint, .flexibleSpace, pickerID]

    private func showPicker(_ next: ToolbarPicker?) {
        guard let toolbar = window?.toolbar, picker !== next || (next == nil && !toolbar.items.isEmpty) else {
            return
        }
        for index in toolbar.items.indices.reversed() { toolbar.removeItem(at: index) }
        picker = next
        if next != nil {
            // AppKit hit-tests flexible space as a draggable toolbar item. Start
            // it beyond the sidebar's entire resize range, even at minimum width.
            toolbar.centeredItemIdentifiers = [Self.midpoint]
            for (index, id) in Self.pickerItems.enumerated() {
                toolbar.insertItem(withItemIdentifier: id, at: index)
            }
        }
        needsLayout = true
    }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { [] }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        Self.pickerItems
    }

    func toolbar(
        _ toolbar: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        if id == Self.pickerID { return picker?.toolbarItem(identifier: id) }
        guard id == Self.midpoint else { return nil }
        let anchor = NSToolbarItem(itemIdentifier: id)
        anchor.isBordered = false
        anchor.view = NSView(frame: NSRect(x: 0, y: 0, width: 1, height: 1))
        anchor.view?.setAccessibilityElement(false)
        return anchor
    }
}
