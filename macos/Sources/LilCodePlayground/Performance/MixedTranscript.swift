import CoreGraphics
import Foundation
import ImageIO
import LilCodeTranscript

/// This fixture lives entirely in Playground. The app target has no dependency
/// on the experimental renderer, the parser or the native syntax engine.
enum MixedTranscript {
    static let historyCount = 10_000
    static let fenceLines = 10_000
    static let preview = """
        ## Keep the reader in place

        Only **visible rows** need text layout. The rest keep their reading positions.

        ~~~swift
        let title = "Hello, 世界"
        let visible = rows.filter { $0.isVisible }
        let updated = visible.count + 1
        ~~~

        > Scroll up while output arrives, then return to the latest line.
        """
    static let expanded: Set<String> = ["activity", "preview"]

    static var history: [TranscriptBlock] {
        var history = [TranscriptBlock]()
        history.reserveCapacity(historyCount + 5)
        for i in 0..<historyCount {
            if i == historyCount / 2 {
                let code = (0..<fenceLines).map(fenceLine).joined(separator: "\n")
                history += TranscriptBlock.markdown(
                    "fixture", source: "## 10,000 lines of Swift\n\n~~~swift\n\(code)\n~~~")
            }
            let n = i + 1
            if i.isMultiple(of: 40) {
                history.append(
                    .tool(
                        "log/\(i)", title: "Inspected \(n) changes",
                        children: [
                            .paragraph("detail/\(i)", "The visible rows and the active selection are unchanged.")
                        ]))
            } else {
                let body = [
                    "The next update keeps the same selection.",
                    "Only the current reply needs syntax highlighting.",
                    "A longer line wraps without replacing the editor.",
                    "The last change arrived while you were reading.",
                ][i % 4]
                history.append(.paragraph("log/\(i)", "\(n)   \(body)"))
            }
        }
        return history
    }

    static func fenceLine(_ i: Int) -> String { "let sample\(i) = \(i) // reading \(i+1)" }

    static let middleOfFence: TextPosition = {
        let offset = (0..<(fenceLines / 2)).reduce(0) { $0 + fenceLine($1).utf16.count + 1 }
        return TextPosition("fixture/1", offset)
    }()

    // These are ordinary trailing transcript rows. They share the document
    // origin and move with the active reply, including during a timed scroll.
    static let continuation: [TranscriptBlock] = [
        .tool(
            "activity", title: "Reviewed 2 changes",
            children: [
                .tool(
                    "preview", title: "Read AppIcon.icns",
                    children: [
                        .image("icon", description: "Playground icon")
                    ]),
                .custom(
                    "checks",
                    attachment: Attachment(kind: "checks", fallback: "3 checks passed", fields: ["count": "3"])),
            ])
    ]

    static func reply(_ source: String) -> [TranscriptBlock] {
        TranscriptBlock.markdown("live", source: source.isEmpty ? preview : source)
    }

    static func loadIcon() -> CGImage? {
        guard let url = Bundle.main.url(forResource: "AppIcon", withExtension: "icns"),
            let source = CGImageSourceCreateWithURL(url as CFURL, nil)
        else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: 256, kCGImageSourceShouldCacheImmediately: true,
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    }
}

struct CheckSummary: AttachmentRenderer {
    func height(for attachment: Attachment, width: CGFloat) -> CGFloat { 44 }
    func draw(_ attachment: Attachment, in context: CGContext, rect: CGRect, theme: TranscriptTheme) {
        let area = rect.insetBy(dx: 0, dy: 4)
        context.setFillColor(theme.panel)
        context.addPath(CGPath(roundedRect: area, cornerWidth: 8, cornerHeight: 8, transform: nil))
        context.fillPath()
        theme.drawLabel("✓", in: context, rect: area.insetBy(dx: 12, dy: 0), color: theme.success, bold: true)
        let label = CGRect(x: rect.minX + 32, y: rect.minY, width: max(0, rect.width - 44), height: rect.height)
        theme.drawLabel(attachment.fallback, in: context, rect: label, color: theme.label, bold: true)
        if rect.width >= 336 {
            let names = CGRect(x: rect.maxX - 184, y: rect.minY, width: 174, height: rect.height)
            theme.drawLabel("Layout  ·  Selection  ·  Copy", in: context, rect: names, color: theme.secondary)
        }
    }
}
