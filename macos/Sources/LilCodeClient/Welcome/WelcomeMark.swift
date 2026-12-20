import AppKit

extension WelcomeArt {
    /// A native approximation of the closed prism at t = 0. It is available on
    /// the first draw, before the Metal device or its compiler has responded.
    func drawOpening(dark: Bool, caret: CGFloat) {
        let base = NSColor(srgbRed: 30 / 255, green: 30 / 255, blue: 30 / 255, alpha: 1)
        let background = dark ? base : NSColor.white
        let center = NSPoint(x: bounds.midX, y: bounds.height * 0.482)
        if caret < 1 {
            let colors: [Int] =
                dark
                ? [
                    0x0D0E23, 0x22263F, 0x181B31, 0x2A3A6B, 0x546FC6, 0x6080EC, 0x609CFF, 0xFFFFFF, 0xFFFFFF,
                    0xEE85DB, 0xBC5EB3, 0xA15398, 0x522A51, 0x1D182F, 0x21263E, 0x0F0E23,
                ]
                : [
                    0xC7C7E5, 0xD3D5F7, 0xCBCAE8, 0xCCC9EA, 0xE6E1FF, 0xF0E9FF, 0xA6C9FF, 0xFFFFFF, 0xFFFFFF,
                    0xFFBFFF, 0xFFE3FF, 0xEFDDFF, 0xC9C9EC, 0xC9CAE9, 0xD2D4F7, 0xC8C7E6,
                ]
            let stops: [CGFloat] = [
                0, 0.2, 0.3, 0.38, 0.43, 0.464, 0.484, 0.494, 0.506, 0.516, 0.536, 0.57,
                0.62, 0.70, 0.8, 1,
            ]
            let palette = colors.map {
                NSColor(
                    srgbRed: CGFloat($0 >> 16) / 255, green: CGFloat(($0 >> 8) & 255) / 255,
                    blue: CGFloat($0 & 255) / 255, alpha: 1)
            }
            let span = bounds.width * 0.464
            NSGradient(colors: palette, atLocations: stops, colorSpace: .sRGB)?.draw(
                from: NSPoint(x: center.x - span, y: center.y + span * 0.28),
                to: NSPoint(x: center.x + span, y: center.y - span * 0.28),
                options: [.drawsBeforeStartingLocation, .drawsAfterEndingLocation])
            NSGradient(starting: background, ending: background.withAlphaComponent(0))?.draw(
                from: .zero, to: NSPoint(x: 0, y: bounds.height * 0.246),
                options: [.drawsBeforeStartingLocation])
        }
        guard caret > 0 else { return }
        background.withAlphaComponent(caret).setFill()
        bounds.fill()
        let path = NSBezierPath()
        let height = bounds.height * (0.22 - 0.131 * caret)
        let tilt = height * 0.28 * (1 - caret)
        path.move(to: NSPoint(x: center.x - tilt, y: bounds.midY - height))
        path.line(to: NSPoint(x: center.x + tilt, y: bounds.midY + height))
        path.lineCapStyle = .round
        path.lineWidth = 1.55
        NSColor(srgbRed: 0.56, green: 0.36, blue: 1, alpha: caret).setStroke()
        path.stroke()
    }
}
