// Generate the icon from native vector paths at each required output scale.
import AppKit

@MainActor func drawMark(_ size: CGFloat, playground: Bool) {
    let transform = NSAffineTransform()
    transform.scale(by: size / 1024)
    transform.concat()
    func color(_ red: CGFloat, _ green: CGFloat, _ blue: CGFloat) -> NSColor {
        NSColor(srgbRed: red / 255, green: green / 255, blue: blue / 255, alpha: 1)
    }
    let back = NSBezierPath(
        roundedRect: CGRect(x: 91, y: 91, width: 842, height: 842),
        xRadius: 193, yRadius: 193)
    NSGraphicsContext.saveGraphicsState()
    let shadow = NSShadow()
    shadow.shadowColor = NSColor.black.withAlphaComponent(0.35)
    shadow.shadowBlurRadius = 23
    shadow.shadowOffset = CGSize(width: 0, height: -16)
    shadow.set()
    NSColor.black.setFill()
    back.fill()
    NSGraphicsContext.restoreGraphicsState()
    NSGradient(starting: color(66, 65, 85), ending: color(27, 26, 36))?.draw(in: back, angle: -90)
    if !playground {
        let glyph = NSBezierPath()
        for side: CGFloat in [-1, 1] {
            glyph.move(to: CGPoint(x: 512 + 144 * side, y: 637))
            glyph.line(to: CGPoint(x: 512 + 272 * side, y: 512))
            glyph.line(to: CGPoint(x: 512 + 144 * side, y: 387))
        }
        glyph.lineCapStyle = .round
        glyph.lineJoinStyle = .round
        glyph.lineWidth = 78
        color(232, 230, 254).setStroke()
        glyph.stroke()
        let slash = NSBezierPath()
        slash.move(to: CGPoint(x: 450, y: 290))
        slash.line(to: CGPoint(x: 574, y: 734))
        slash.lineCapStyle = .round
        slash.lineWidth = 78
        color(165, 143, 255).setStroke()
        slash.stroke()
        return
    }
    for (i, ink) in [color(118, 95, 230), color(167, 148, 255), color(221, 217, 255)].enumerated() {
        let mid = CGFloat(376 + 134 * i)
        let diamond = NSBezierPath()
        diamond.move(to: CGPoint(x: 242, y: mid))
        diamond.line(to: CGPoint(x: 512, y: mid + 141))
        diamond.line(to: CGPoint(x: 782, y: mid))
        diamond.line(to: CGPoint(x: 512, y: mid - 141))
        diamond.close()
        diamond.lineWidth = 82
        diamond.lineJoinStyle = .round
        ink.set()
        diamond.fill()
        diamond.stroke()
    }
    let chevrons = NSBezierPath()
    for side: CGFloat in [-1, 1] {
        chevrons.move(to: CGPoint(x: 512 + 43 * side, y: 700))
        chevrons.line(to: CGPoint(x: 512 + 128 * side, y: 644))
        chevrons.line(to: CGPoint(x: 512 + 43 * side, y: 588))
    }
    chevrons.lineCapStyle = .round
    chevrons.lineJoinStyle = .round
    chevrons.lineWidth = 34
    color(52, 41, 106).setStroke()
    chevrons.stroke()
}

let folder = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
for side in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let size = side * scale
        let bitmap = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8,
            samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 0, bitsPerPixel: 0)!
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
        drawMark(CGFloat(size), playground: CommandLine.arguments[2] == "lil-code-playground")
        NSGraphicsContext.restoreGraphicsState()
        let filename = "icon_\(side)x\(side)" + (scale == 2 ? "@2x" : "") + ".png"
        try bitmap.representation(using: .png, properties: [:])!.write(to: folder.appendingPathComponent(filename))
    }
}
