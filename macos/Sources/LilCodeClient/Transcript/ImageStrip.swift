import AppKit
import LilCodeUI

private final class StripFade: NSView {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
    override func draw(_ dirtyRect: NSRect) {
        let background = NSColor.textBackgroundColor
        NSGradient(starting: background.withAlphaComponent(0), ending: background)?.draw(in: bounds, angle: 0)
    }
}

final class Thumbnail: NSButton {
    var move: (UInt16) -> Void = { _ in }
    var open: () -> Void = {}

    init(_ asset: ViewedImage, image: NSImage?, index: Int, total: Int) {
        super.init(frame: .zero)
        title = ""
        self.image = image
        imagePosition = .imageOnly
        isBordered = false
        isEnabled = image != nil
        let suffix = image == nil ? ", preview unavailable" : ""
        toolTip = asset.name + suffix
        setAccessibilityLabel("\(asset.name), \(index + 1) of \(total)\(suffix)")
        target = self
        action = #selector(activate)
    }
    required init?(coder: NSCoder) { nil }

    @objc private func activate() { open() }
    override func keyDown(with event: NSEvent) {
        switch event.keyCode {
        case 123, 124, 115, 119: move(event.keyCode)
        case 36, 76: performClick(nil)
        default: super.keyDown(with: event)
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        let outline = NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 10, yRadius: 10)
        NSGraphicsContext.saveGraphicsState()
        outline.addClip()
        NSColor.quaternaryLabelColor.setFill()
        bounds.fill()
        if let image {
            image.draw(
                in: bounds, from: .zero, operation: .sourceOver, fraction: isHighlighted ? 0.65 : 1,
                respectFlipped: true, hints: nil)
        } else {
            let rect = NSRect(x: bounds.midX - 10, y: bounds.midY - 9, width: 20, height: 18)
            NSImage(systemSymbolName: "photo", accessibilityDescription: nil)?.draw(in: rect)
        }
        NSGraphicsContext.restoreGraphicsState()
        NSColor.separatorColor.setStroke()
        outline.stroke()
    }
}

/// Widths are available before pixels. Only visible tiles and one small
/// prefetch margin are mounted, regardless of the number of calls in a run.
final class ImageStrip: Surface {
    let scroll = HorizontalTranscriptScroll()
    private let track = Surface()
    private let fade = StripFade()
    private var assets = TranscriptAssets()
    private(set) var items: [ViewedImage] = []
    private var frames = [CGRect]()
    private(set) var tiles: [Int: Thumbnail] = [:]
    private var restoring = false
    var moved: (CGFloat) -> Void = { _ in }
    var preview: (ViewedImage, NSImage, Thumbnail) -> Void = { _, _, _ in }

    init() {
        super.init()
        scroll.drawsBackground = false
        scroll.hasHorizontalScroller = true
        scroll.autohidesScrollers = true
        scroll.scrollerStyle = .overlay
        scroll.automaticallyAdjustsContentInsets = false
        scroll.documentView = track
        scroll.contentView.postsBoundsChangedNotifications = true
        NotificationCenter.default.addObserver(
            self, selector: #selector(scrolled), name: NSView.boundsDidChangeNotification,
            object: scroll.contentView)
        add(scroll, fade)
    }
    required init?(coder: NSCoder) { nil }

    func arrange(_ items: [ViewedImage], assets: TranscriptAssets, offset: CGFloat, width: CGFloat) {
        restoring = true
        defer { restoring = false }
        scroll.place(24, 0, width - 24, 86)
        fade.place(width - 20, 0, 20, 82)
        if items != self.items || self.assets.revision != assets.revision {
            self.items = items
            self.assets = assets
            for tile in tiles.values { tile.removeFromSuperview() }
            tiles.removeAll()
            var x: CGFloat = 0
            frames = items.map { item in
                let ratio = item.width > 0 && item.height > 0 ? CGFloat(item.width) / CGFloat(item.height) : 1
                let w = max(1, (82 * ratio).rounded())
                let rect = CGRect(x: x, y: 0, width: w, height: 82)
                x += w + 4
                return rect
            }
            track.place(0, 0, frames.last?.maxX ?? 0, 86)
        }
        let start = min(max(0, offset), max(0, track.frame.width - scroll.contentSize.width))
        if abs(scroll.documentVisibleRect.minX - start) >= 0.5 {
            scroll.contentView.scroll(to: CGPoint(x: start, y: 0))
            scroll.reflectScrolledClipView(scroll.contentView)
        }
        mount()
    }

    @objc private func scrolled() {
        guard !restoring else { return }
        mount()
        moved(scroll.documentVisibleRect.minX)
    }

    func focus(_ index: Int) {
        guard frames.indices.contains(index) else { return }
        track.scrollToVisible(frames[index])
        mount()
        if let tile = tiles[index] { window?.makeFirstResponder(tile) }
    }

    private func mount() {
        let visible = scroll.documentVisibleRect
        fade.isHidden = visible.maxX >= track.frame.width - 1
        let margin = visible.insetBy(dx: -120, dy: 0)
        for (i, tile) in tiles where !frames[i].intersects(margin) {
            tiles[i] = nil
            tile.removeFromSuperview()
        }
        for i in frames.indices where tiles[i] == nil && frames[i].intersects(margin) {
            let item = items[i]
            let tile = Thumbnail(item, image: assets.images[item.id]?(), index: i, total: items.count)
            tile.frame = frames[i]
            tile.open = { [weak self, weak tile] in
                guard let tile, let image = tile.image else { return }
                self?.preview(item, image, tile)
            }
            tile.move = { [weak self] key in
                guard let self else { return }
                switch key {
                case 115: focus(0)
                case 119: focus(items.count - 1)
                case 123: focus(i - 1)
                default: focus(i + 1)
                }
            }
            track.addSubview(tile)
            tiles[i] = tile
        }
    }

    override func draw(_ dirtyRect: NSRect) { drawToolRule(height: bounds.height) }
}
