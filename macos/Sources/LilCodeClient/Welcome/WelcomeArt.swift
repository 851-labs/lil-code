import AppKit

/// AppIcon.swift’s brackets open to let the slash draw itself. Only this
/// illustration moves. The window and its controls are ready on frame one.
final class WelcomeArt: NSView {
    @objc dynamic var progress: CGFloat = 1 { didSet { needsDisplay = true } }
    @objc dynamic var caret: CGFloat = 0 { didSet { needsDisplay = true } }
    private var presented = false
    private var connecting = false

    override class func defaultAnimation(forKey key: NSAnimatablePropertyKey) -> Any? {
        key == "progress" || key == "caret" ? CABasicAnimation() : super.defaultAnimation(forKey: key)
    }

    func animateIn(reduceMotion: Bool = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion) {
        guard !presented else { return }
        presented = true
        guard !reduceMotion else { return }
        progress = 0
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.55
            context.timingFunction = CAMediaTimingFunction(name: .linear)
            animator().progress = 1
        }
    }

    func connect(_ active: Bool, reduceMotion: Bool = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion) {
        guard connecting != active else { return }
        connecting = active
        guard presented, !reduceMotion else {
            caret = active && !reduceMotion ? 1 : 0
            return
        }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.18
            context.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
            animator().caret = active ? 1 : 0
        }
    }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func draw(_ dirtyRect: NSRect) {
        let origin = NSPoint(x: bounds.midX, y: bounds.height - 91)
        let glow = NSColor(srgbRed: 0.58, green: 0.44, blue: 1, alpha: 0.31)
        NSGradient(starting: glow, ending: glow.withAlphaComponent(0))?.draw(
            fromCenter: origin, radius: 0, toCenter: NSPoint(x: origin.x, y: origin.y + 80),
            radius: 220, options: [])
        let transform = NSAffineTransform()
        transform.translateX(by: origin.x, yBy: origin.y)
        transform.concat()
        let bounce = sin(progress * .pi) * (1 - progress)
        sparks(bounce)
        let tile = NSBezierPath(
            roundedRect: NSRect(x: -44, y: -44, width: 88, height: 88), xRadius: 21, yRadius: 21)
        NSGraphicsContext.saveGraphicsState()
        let shadow = NSShadow()
        shadow.shadowColor = NSColor(srgbRed: 0.14, green: 0.08, blue: 0.35, alpha: 0.32)
        shadow.shadowOffset = NSSize(width: 0, height: 4)
        shadow.shadowBlurRadius = 14
        shadow.set()
        NSColor.black.setFill()
        tile.fill()
        NSGraphicsContext.restoreGraphicsState()
        NSGradient(
            starting: NSColor(srgbRed: 0.27, green: 0.26, blue: 0.36, alpha: 1),
            ending: NSColor(srgbRed: 0.1, green: 0.09, blue: 0.15, alpha: 1)
        )?.draw(in: tile, angle: -90)
        NSColor.white.withAlphaComponent(0.25).setStroke()
        tile.stroke()

        let brackets = NSBezierPath()
        for side: CGFloat in [-1, 1] {
            let offset = 10 * bounce - 6 * pow(1 - progress, 4)
            brackets.move(to: NSPoint(x: side * (15 + offset), y: 13))
            brackets.line(to: NSPoint(x: side * (28 + offset), y: 0))
            brackets.line(to: NSPoint(x: side * (15 + offset), y: -13))
        }
        brackets.lineWidth = 8
        brackets.lineCapStyle = .round
        brackets.lineJoinStyle = .round
        NSColor(srgbRed: 0.91, green: 0.90, blue: 1, alpha: 1).setStroke()
        brackets.stroke()
        let stroke = min(1, max(caret, (progress - 0.16) * 2))
        let tilt = 6.5 * (1 - caret)
        let slash = NSBezierPath()
        slash.move(to: NSPoint(x: -tilt, y: -23))
        slash.line(to: NSPoint(x: tilt * (2 * stroke - 1), y: 46 * stroke - 23))
        slash.lineWidth = 8 - 2 * caret
        slash.lineCapStyle = .round
        NSColor(srgbRed: 0.66, green: 0.55, blue: 1, alpha: min(1, stroke * 4)).setStroke()
        slash.stroke()
    }

    private func sparks(_ bounce: CGFloat) {
        let sparks: [(CGFloat, CGFloat, CGFloat)] = [
            (-76, 17, 9), (-93, 1, 3), (-64, -16, 4), (68, 27, 5), (86, 7, 3), (74, -12, 8),
        ]
        for (x, y, size) in sparks {
            NSGraphicsContext.saveGraphicsState()
            let transform = NSAffineTransform()
            transform.translateX(by: x * (1 + bounce / 4), yBy: y * (1 + bounce / 2))
            transform.scale(by: size * (1 + bounce / 2))
            transform.concat()
            let spark = NSBezierPath()
            spark.move(to: NSPoint(x: 0, y: 1))
            for point in [NSPoint(x: 1, y: 0), NSPoint(x: 0, y: -1), NSPoint(x: -1, y: 0), NSPoint(x: 0, y: 1)] {
                let start = spark.currentPoint
                spark.curve(
                    to: point, controlPoint1: NSPoint(x: start.x * 0.23, y: start.y * 0.23),
                    controlPoint2: NSPoint(x: point.x * 0.23, y: point.y * 0.23))
            }
            NSColor(srgbRed: 0.56, green: 0.43, blue: 1, alpha: 0.95).setFill()
            spark.fill()
            NSGraphicsContext.restoreGraphicsState()
        }
    }
}
