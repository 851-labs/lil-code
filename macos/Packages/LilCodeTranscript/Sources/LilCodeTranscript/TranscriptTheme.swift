import AppKit
import CoreText

/// Resolve AppKit's dynamic values on the main thread. Workers only read the
/// resulting immutable Core Graphics colors and Core Text fonts.
public struct TranscriptTheme: @unchecked Sendable {
    public let background, panel, label, secondary, accent, success, separator, selection: CGColor
    let keyword, string, numeric, type, call, comment: CGColor
    let body, bold, italic, boldItalic, heading, subhead, mono, small, smallBold: CTFont

    @MainActor public init(appearance: NSAppearance) {
        func resolve(_ color: NSColor) -> CGColor {
            var concrete: CGColor!
            appearance.performAsCurrentDrawingAppearance {
                concrete = color.usingColorSpace(.sRGB)?.cgColor ?? color.cgColor
            }
            return concrete
        }
        background = resolve(.textBackgroundColor)
        panel = resolve(.quaternaryLabelColor)
        label = resolve(.labelColor)
        secondary = resolve(.secondaryLabelColor)
        accent = resolve(.linkColor)
        success = resolve(.systemGreen)
        separator = resolve(.separatorColor)
        selection = resolve(.selectedTextBackgroundColor)
        keyword = resolve(.systemPink)
        string = resolve(.systemRed)
        numeric = resolve(.systemBlue)
        type = resolve(.systemTeal)
        call = resolve(.systemPurple)
        comment = resolve(.secondaryLabelColor)
        body = NSFont.systemFont(ofSize: 14)
        bold = NSFont.systemFont(ofSize: 14, weight: .semibold)
        italic = NSFontManager.shared.convert(NSFont.systemFont(ofSize: 14), toHaveTrait: .italicFontMask)
        boldItalic = NSFontManager.shared.convert(
            NSFont.systemFont(ofSize: 14, weight: .semibold), toHaveTrait: .italicFontMask)
        heading = NSFont.systemFont(ofSize: 18, weight: .semibold)
        subhead = NSFont.systemFont(ofSize: 15, weight: .semibold)
        mono = NSFont.monospacedSystemFont(ofSize: 12.5, weight: .regular)
        small = NSFont.systemFont(ofSize: 12)
        smallBold = NSFont.systemFont(ofSize: 12, weight: .semibold)
    }

    func color(for capture: String) -> CGColor {
        switch capture.prefix(while: { $0 != "." }) {
        case "keyword", "boolean", "operator", "storage": keyword
        case "string", "escape", "regexp", "character": string
        case "number", "constant", "float": numeric
        case "type", "tag", "class", "constructor", "namespace": type
        case "function", "attribute", "method", "property", "decorator": call
        case "comment", "punctuation": comment
        default: label
        }
    }

    /// Coordinates are in points from the top left of the bitmap.
    public func drawLabel(_ text: String, in context: CGContext, rect: CGRect, color: CGColor, bold: Bool = false)
    {
        let attributes: [NSAttributedString.Key: Any] = [.font: bold ? smallBold : small, .coreTextColor: color]
        let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: attributes))
        let width = CTLineGetTypographicBounds(line, nil, nil, nil)
        let fitted: CTLine
        if width > rect.width {
            let ellipsis = CTLineCreateWithAttributedString(
                NSAttributedString(string: "…", attributes: attributes))
            fitted = CTLineCreateTruncatedLine(line, rect.width, .end, ellipsis) ?? ellipsis
        } else {
            fitted = line
        }
        context.paint(fitted, rect: rect)
    }
}

extension NSAttributedString.Key {
    static let coreTextColor = NSAttributedString.Key(kCTForegroundColorAttributeName as String)
}

extension CGContext {
    func paint(_ line: CTLine, rect: CGRect) {
        var ascent: CGFloat = 0
        var descent: CGFloat = 0
        CTLineGetTypographicBounds(line, &ascent, &descent, nil)
        textMatrix = CGAffineTransform(scaleX: 1, y: -1)
        textPosition = CGPoint(x: rect.minX, y: round(rect.midY + (ascent - descent) / 2))
        CTLineDraw(line, self)
    }

    func panel(_ rect: CGRect, color: CGColor) {
        setFillColor(color)
        addPath(CGPath(roundedRect: rect, cornerWidth: 8, cornerHeight: 8, transform: nil))
        fillPath()
    }
}

/// These handlers are compiled into the app. They share the same clipping,
/// scroll coordinates and recycling as the built-in content types.
public protocol AttachmentRenderer: Sendable {
    func height(for attachment: Attachment, width: CGFloat) -> CGFloat
    func draw(_ attachment: Attachment, in context: CGContext, rect: CGRect, theme: TranscriptTheme)
}
