import CMD4C

/// Attribute fragments distinguish escaped literals from entity references.
func attribute(_ value: MD_ATTRIBUTE) -> String {
    guard let bytes = value.text, value.size > 0, let types = value.substr_types,
        let offsets = value.substr_offsets
    else { return "" }
    var index = 0
    var result = ""
    while offsets[index] < value.size {
        let start = Int(offsets[index])
        let end = Int(offsets[index + 1])
        guard end > start && end <= value.size else { break }
        let buffer = UnsafeRawBufferPointer(start: bytes.advanced(by: start), count: end - start)
        result.append(decode(types[index], buffer))
        index += 1
    }
    return result
}

/// Keep unsupported named entities literal. Neither HTML nor image URLs are loaded.
func decode(_ type: MD_TEXTTYPE, _ bytes: UnsafeRawBufferPointer) -> String {
    if type == MD_TEXT_NULLCHAR { return "�" }
    let text = String(decoding: bytes, as: UTF8.self)
    guard type == MD_TEXT_ENTITY else { return text }
    switch text {
    case "&amp;", "&AMP;": return "&"
    case "&lt;", "&LT;": return "<"
    case "&gt;", "&GT;": return ">"
    case "&quot;", "&QUOT;": return "\""
    case "&apos;": return "'"
    case "&nbsp;": return "\u{a0}"
    case "&copy;", "&COPY;": return "©"
    default:
        guard text.hasPrefix("&#"), text.hasSuffix(";") else { return text }
        let digits = text.dropFirst(2).dropLast()
        let hex = digits.first == "x" || digits.first == "X"
        guard let value = UInt32(hex ? digits.dropFirst() : digits, radix: hex ? 16 : 10),
            value != 0, let scalar = Unicode.Scalar(value)
        else { return "�" }
        return String(scalar)
    }
}
