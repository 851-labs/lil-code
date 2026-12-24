import AppKit
import LilCodeClient

/// Small, deterministic vector studies. They can scale up in the preview sheet
/// without bundling user screenshots or decoding every image in the run.
enum SampleImages {
    static let landscapes = descriptors(
        count: 48, prefix: "ridge", name: "Lake study",
        widths: [560, 890, 420, 610, 270, 540, 680, 430])
    static let windows = descriptors(
        count: 15, prefix: "window", name: "Route preview",
        widths: [580, 580, 650, 490, 570, 520, 640])

    private static func descriptors(count: Int, prefix: String, name: String, widths: [Int]) -> [ViewedImage] {
        (0..<count).map { i in
            ViewedImage(
                id: "\(prefix)-\(i)", name: "\(name) \(i + 1)", width: widths[i % widths.count], height: 420)
        }
    }

    @MainActor static func assets(for items: [ViewedImage]) -> TranscriptAssets {
        var assets = TranscriptAssets()
        for (i, item) in items.enumerated() {
            assets.images[item.id] = {
                NSImage(size: NSSize(width: item.width, height: item.height), flipped: true) { frame in
                    if item.id.hasPrefix("window-") {
                        drawWindow(frame, index: i)
                    } else {
                        drawLake(frame, index: i)
                    }
                    return true
                }
            }
        }
        return assets
    }

    private static func color(_ value: Int) -> NSColor {
        NSColor(
            srgbRed: CGFloat(value >> 16) / 255, green: CGFloat((value >> 8) & 255) / 255,
            blue: CGFloat(value & 255) / 255, alpha: 1)
    }

    private static func drawLake(_ frame: NSRect, index: Int) {
        let palettes = [
            [0x5485A7, 0xFAD5A5, 0xFFF1C6, 0x8A9CA9, 0x476E85, 0x1E455D, 0x112E3C],
            [0x6E989E, 0xFFDFB4, 0xFFF1CB, 0x85AAA4, 0x497F79, 0x275C5D, 0x183434],
            [0xDB8780, 0xFFCB92, 0xFFE0A5, 0xBC8682, 0x956C76, 0x593F60, 0x342742],
            [0x3D4272, 0xFCA089, 0xFFCF90, 0xB37184, 0x695579, 0x393760, 0x211E3D],
            [0x364066, 0x98A6C9, 0xFFF6D0, 0x727CA0, 0x505984, 0x293967, 0x191C36],
        ]
        let palette = palettes[index % palettes.count].map(color)
        let w = frame.width
        let h = frame.height
        let seed = CGFloat(index) * 1.84
        func point(_ x: CGFloat, _ y: CGFloat) -> NSPoint { NSPoint(x: frame.minX + w * x, y: frame.minY + h * y) }
        func polygon(_ points: [NSPoint], _ fill: NSColor) {
            let path = NSBezierPath()
            for (i, p) in points.enumerated() {
                if i == 0 { path.move(to: p) } else { path.line(to: p) }
            }
            path.close()
            fill.setFill()
            path.fill()
        }
        NSGraphicsContext.saveGraphicsState()
        NSBezierPath(rect: frame).addClip()
        NSGradient(starting: palette[0], ending: palette[1])?.draw(in: frame, angle: 90)
        let sun = point(0.55 + 0.22 * cos(seed), 0.23 + 0.08 * sin(seed * 2))
        let r = h * 0.094
        palette[2].setFill()
        NSBezierPath(ovalIn: NSRect(x: sun.x - r, y: sun.y - r, width: 2 * r, height: 2 * r)).fill()
        for layer in 0...2 {
            var points = [point(0, 0.70)]
            for i in 0...28 {
                let x = CGFloat(i) / 28
                let offset = CGFloat(layer) * 2.3 + seed
                let wave = 0.08 * sin(x * 7 + offset) + 0.045 * sin(x * 17 + offset) + 0.017 * cos(x * 40 + offset)
                points.append(point(x, 0.39 + CGFloat(layer) * 0.10 + wave))
            }
            polygon(points + [point(1, 0.70)], palette[3 + layer])
        }
        let water = NSRect(origin: point(0, 0.67), size: NSSize(width: w, height: h * 0.33))
        NSGradient(starting: palette[1], ending: palette[4])?.draw(in: water, angle: 90)
        for i in 0..<19 {
            let k = CGFloat(i)
            let length = h * (0.04 + 0.11 * abs(cos(seed + k * 3.64)))
            palette[2].withAlphaComponent(0.65).setFill()
            NSRect(
                x: sun.x - length / 2 + cos(k * 1.9) * h * 0.06, y: water.minY + h * k / 63,
                width: length, height: h * 0.005
            ).fill()
        }
        polygon([point(0, 0.76), point(0.42, 0.91), point(0.72, 1), point(0, 1)], palette[6])
        for i in 0..<17 {
            let x = CGFloat(i) * 0.022
            let base = 0.79 + x * 0.35
            let size = (0.17 + 0.1 * sin(CGFloat(i) * 2.1 + seed)) * (1 - 2 * x)
            let half = size * h / w * 0.18
            polygon([point(x - half, base), point(x, base - size), point(x + half, base)], palette[6])
        }
        NSGraphicsContext.restoreGraphicsState()
    }

    private static func drawWindow(_ frame: NSRect, index: Int) {
        let dark = index % 3 == 1
        let ink = dark ? NSColor.white : color(0x17232C)
        let paper = dark ? color(0x25272C) : .white
        let accent = dark ? color(0x4CAEEE) : color(0x207BA2)
        func text(
            _ value: String, x: CGFloat, y: CGFloat, size: CGFloat, color: NSColor,
            weight: NSFont.Weight = .regular
        ) {
            (value as NSString).draw(
                at: NSPoint(x: x, y: y),
                withAttributes: [
                    .font: NSFont.systemFont(ofSize: size, weight: weight), .foregroundColor: color,
                ])
        }
        paper.setFill()
        frame.fill()
        let inset: CGFloat = 24
        for i in 0..<3 {
            ink.withAlphaComponent(0.22).setFill()
            NSBezierPath(ovalIn: NSRect(x: inset + CGFloat(i) * 20, y: 23, width: 12, height: 12)).fill()
        }
        text("Fieldbook", x: frame.midX - 41, y: 17, size: 20, color: ink, weight: .semibold)
        let banner = NSRect(x: inset, y: 57, width: frame.width - 2 * inset, height: 192)
        NSGraphicsContext.saveGraphicsState()
        NSBezierPath(roundedRect: banner, xRadius: 14, yRadius: 14).addClip()
        drawLake(banner, index: index / 2)
        NSGraphicsContext.restoreGraphicsState()
        let names = ["Alder Loop", "Orchard Path", "North Pier", "East Bank"]
        text(names[(index / 2) % names.count], x: inset, y: 268, size: 30, color: ink, weight: .semibold)
        text(
            index.isMultiple(of: 2) ? "3.2 km    ·    50 min" : "2.6 km    ·    40 min",
            x: inset, y: 313, size: 22, color: ink.withAlphaComponent(0.72))
        accent.setFill()
        NSBezierPath(roundedRect: NSRect(x: inset, y: 359, width: 170, height: 40), xRadius: 20, yRadius: 20)
            .fill()
        text("View route", x: inset + 31, y: 366, size: 20, color: .white, weight: .medium)
    }
}
