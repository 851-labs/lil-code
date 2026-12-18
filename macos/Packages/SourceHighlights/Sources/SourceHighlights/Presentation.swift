/// Coarse semantic roles for a source view. Colors are resolved by the host
/// so the scanner stays independent of the UI framework and its appearance.
public enum HighlightRole: Sendable {
    case plain, keyword, string, number, type, call, comment
}

// Resolve prefixes once for the whole catalog, never per displayed token.
let roles: [HighlightRole] = tokens.map { capture in
    switch capture.prefix(while: { $0 != "." }) {
    case "keyword", "boolean", "operator": .keyword
    case "string": .string
    case "number", "constant": .number
    case "type", "tag", "constructor", "namespace": .type
    case "function", "attribute", "property": .call
    case "comment", "punctuation": .comment
    default: .plain
    }
}

extension SourceHighlighter {
    /// Use a file label when the host has no explicit language tag.
    /// Never guess from contents or interpret an arbitrary bare name as a tag.
    public static func language(forFilename filename: String) -> String? {
        let start = filename.lastIndex(of: "/").map { filename.index(after: $0) } ?? filename.startIndex
        let base = filename[start...]
        guard !base.isEmpty, base.utf8.count <= 255 else { return nil }
        let name = base.lowercased()
        switch name {
        case "dockerfile", "containerfile", "makefile", "justfile", "codeowners": return name
        case ".bashrc", ".bash_profile": return "bash"
        case ".zshrc", ".zprofile": return "zsh"
        case ".env": return "dotenv"
        case ".htaccess": return "htaccess"
        case "cmakelists.txt": return "cmake"
        default: break
        }
        guard let dot = name.lastIndex(of: "."), dot != name.startIndex else { return nil }
        let tag = String(name[name.index(after: dot)...])
        guard let id = aliases[tag], id != 0 else { return nil }
        return tag
    }
}
