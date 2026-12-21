import AppKit
import CoreImage.CIFilterBuiltins

/// Draw the original TextKit glyphs into a short, layer-backed excerpt.
/// Only the last few baselines soften. The button and live example never
/// enter the filter, and scrolling reuses the layer's existing contents.
final class CodeExcerpt: NSView {
    private var pending: Task<Void, Never>?
    private let text: NSTextView
    override var wantsUpdateLayer: Bool { true }

    init(_ text: NSTextView) {
        self.text = text
        super.init(frame: .zero)
        wantsLayer = true
        setAccessibilityElement(false)
        layerContentsRedrawPolicy = .onSetNeedsDisplay
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        needsDisplay = true
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        needsDisplay = true
    }

    override func setFrameSize(_ size: NSSize) {
        let changed = size != frame.size
        super.setFrameSize(size)
        if changed { needsDisplay = true }
    }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil { pending?.cancel() }
        super.viewWillMove(toWindow: newWindow)
    }

    override func updateLayer() {
        pending?.cancel()
        guard let layer, !bounds.isEmpty, let layout = text.layoutManager, let container = text.textContainer
        else { return }
        // AppKit can give a detached preview a Retina backing, too.
        let backing = convertToBacking(bounds)
        let scale = backing.width / bounds.width
        let bitmapSize = backing.integral.size
        guard
            let bitmap = CGContext(
                data: nil, width: Int(bitmapSize.width), height: Int(bitmapSize.height),
                bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            )
        else { return }
        bitmap.translateBy(x: 0, y: bitmapSize.height)
        bitmap.scaleBy(x: scale, y: -scale)
        bitmap.translateBy(x: text.frame.minX, y: 0)
        let range = layout.glyphRange(forBoundingRect: bounds.intersection(text.bounds), in: container)
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(cgContext: bitmap, flipped: true)
        layout.drawGlyphs(forGlyphRange: range, at: text.textContainerOrigin)
        NSGraphicsContext.restoreGraphicsState()
        guard let image = bitmap.makeImage() else { return }
        layer.contents = image
        // Never wait on the GPU or build a queue of obsolete resize frames.
        pending = Task { [weak self] in
            let result = await ExcerptBlur.shared.render(image, scale: scale)
            guard !Task.isCancelled, let self, let result else { return }
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            self.layer?.contents = result
            CATransaction.commit()
        }
    }
}

private actor ExcerptBlur {
    static let shared = ExcerptBlur()
    private lazy var renderer = CIContext(options: [.cacheIntermediates: false])

    func render(_ image: CGImage, scale: CGFloat) -> CGImage? {
        guard !Task.isCancelled else { return nil }
        let source = CIImage(cgImage: image)
        // Core Image starts at the bottom edge. Curve the ramp so the
        // radius grows slowly at first, then quickly behind the disclosure.
        let gradient = CIFilter.linearGradient()
        gradient.point0 = .zero
        gradient.point1 = CGPoint(x: 0, y: 72 * scale)
        gradient.color0 = .white
        gradient.color1 = .black
        let curve = CIFilter.gammaAdjust()
        curve.inputImage = gradient.outputImage
        curve.power = 2.5
        let blur = CIFilter.maskedVariableBlur()
        blur.inputImage = source
        blur.mask = curve.outputImage
        blur.radius = Float(7 * scale)
        return blur.outputImage.flatMap { renderer.createCGImage($0, from: source.extent) }
    }
}
