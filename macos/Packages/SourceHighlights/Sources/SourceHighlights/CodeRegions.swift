import Foundation

/// Code fences in a display string. Validate their UTF-16 ranges in source
/// order and resolve the corresponding byte offsets once, in a forward scan.
public struct CodeRegions: Sendable {
    public struct Region: Sendable {
        public let range: NSRange
        public let language: String

        public init(range: NSRange, language: String) {
            self.range = range
            self.language = language
        }
    }

    public let regions: [Region]
    let text: String
    let bounds: [Range<Int>]

    public init(_ text: String, regions: [Region]) throws {
        self.regions = regions
        var text = text
        bounds = try text.withUTF8 { bytes in
            var events = Events(source: bytes)
            var next = events.next(), delta = 0, previous = 0
            func seek(_ target: Int) throws -> Int {
                guard target >= previous, target <= bytes.count - delta else { throw HighlightError.invalidOffset }
                // A supplementary scalar occupies two UTF-16 units. A range
                // through its middle has no equivalent UTF-8 boundary.
                while next < target + delta {
                    let byte = bytes[next]
                    if byte >= 240 && next + 1 == target + delta { throw HighlightError.invalidOffset }
                    if byte >= 192 { delta += byte < 224 ? 1 : 2 }
                    guard target <= bytes.count - delta else { throw HighlightError.invalidOffset }
                    next = events.next()
                }
                previous = target
                return target + delta
            }

            return try regions.map { region in
                let range = region.range
                let start = try seek(range.location)
                guard range.length >= 0, range.length <= bytes.count - start else {
                    throw HighlightError.invalidOffset
                }
                return try start..<seek(range.location + range.length)
            }
        }
        self.text = text
    }

    /// Materialize a region only for consumers that require a String.
    public subscript(index: Int) -> String {
        var text = text
        return text.withUTF8 { String(decoding: $0[bounds[index]], as: UTF8.self) }
    }
}
