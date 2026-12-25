import CoreGraphics
import Foundation

public struct ViewportMetrics: Sendable, Codable {
    public internal(set) var indexedBlocks = 0
    public internal(set) var mountedBlocks = 0
    public internal(set) var mountedPages = 0
    public internal(set) var retainedLines = 0
    public internal(set) var shapedLines = 0
    public internal(set) var drawnLines = 0
    public internal(set) var reusedTextBlocks = 0
    public internal(set) var coloredSpans = 0
    public internal(set) var syntaxScans = 0
    public internal(set) var syntaxFailures = 0
    public internal(set) var measuredBlocks = 0
}

struct Caret: Sendable {
    let x: CGFloat
    let offset: Int
}

public struct LineHit: Sendable {
    public let id: String
    public let rect: CGRect
    public let range: NSRange
    public let text: String
    let stops: [Caret]

    func position(_ x: CGFloat) -> TextPosition {
        let local = x - rect.minX
        let stop = stops.min { abs($0.x - local) < abs($1.x - local) }
        return TextPosition(id, stop?.offset ?? range.location)
    }
}

public struct BlockHit: Sendable {
    public enum Kind: String, Sendable, Codable { case markdown, code, tool, image, custom }
    public let id: String
    public let rect: CGRect
    public let kind: Kind
    public let title: String
    public let expandable: Bool
    public let expanded: Bool
}

/// Rows, line hit maps and the live ink rectangle use document coordinates.
/// The bitmap is a bounded strip beginning at origin. Moving inside the
/// strip requires neither re-parsing nor another Core Text layout.
public struct TranscriptFrame: Sendable {
    public let image: CGImage
    public let scale: CGFloat
    public let origin: CGFloat
    public let top: CGFloat
    public let viewport: CGSize
    public let documentHeight: CGFloat
    public let following: Bool
    public let liveInk: CGRect?
    public let blocks: [BlockHit]
    public let lines: [LineHit]
    public let metrics: ViewportMetrics
    public var upperLimit: CGFloat {
        max(origin, min(documentHeight, origin + CGFloat(image.height) / scale) - viewport.height)
    }

    public func textPosition(at point: CGPoint) -> TextPosition? {
        lines.min { abs($0.rect.midY - point.y) < abs($1.rect.midY - point.y) }?.position(point.x)
    }
}
