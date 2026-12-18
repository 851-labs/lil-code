import Foundation
import Testing
@testable import SourceHighlights

@Test func fileLabelsUseEnabledAliases() throws {
    let names = [
        "Sources/UI/Document.SWIFT": "swift", "lib.rs": "rs", "src/⛵️.d.ts": "ts",
        "view.TSX": "tsx", "index.js": "js", "component.jsx": "jsx", "assets.mjs": "mjs",
        "démo.py": "py", "build.sh": "sh", "Cargo.toml": "toml", "manifest.json": "json",
        "Makefile": "makefile", "Dockerfile": "dockerfile", "Containerfile": "containerfile",
        ".env": "dotenv", "Justfile": "justfile", ".github/CODEOWNERS": "codeowners",
        ".zshrc": "zsh", ".bashrc": "bash", ".htaccess": "htaccess", "CMakeLists.txt": "cmake",
    ]
    for (file, tag) in names {
        #expect(SourceHighlighter.language(forFilename: file) == tag)
        #expect(try #require(aliases[tag]) != 0)
    }
    for file in ["", "/", "swift", "a.swift/", "dir.rs/LICENSE", ".gitignore", "build.", "foo.txt",
                 "a.rst", "b.adoc", "c.imba", "d.marko", "test.xyz", "file.swift extra", "test.rs.log.txt"] {
        #expect(SourceHighlighter.language(forFilename: file) == nil)
    }
}

@Test func paletteUsesFullCaptureKinds() throws {
    let spans = try SourceHighlighter().highlight("let x = \"🪴\" // demo", language: "swift")
    #expect(spans.map(\.role) == [.keyword, .plain, .keyword, .string, .comment])
    #expect(roles.count == tokens.count)
    #expect(roles[tokens.firstIndex(of: "type.builtin")!] == .type)
    #expect(roles[tokens.firstIndex(of: "property.json_key")!] == .call)
    #expect(roles[tokens.firstIndex(of: "constant.builtin")!] == .number)
}

@Test func simultaneousSnapshotsKeepTheirOwnRanges() async throws {
    let engine = SourceHighlighter()
    let examples = [
        ("swift", "let café = \"👩🏻‍💻\""), ("rs", "fn main() { println!(\"🦀\"); }"),
        ("typescript", "const value: number = 42"), ("js", "let s = 'e\u{301}'\r\n"),
        ("py", "def greet(name):\n    return f'Hello {name}"),
    ]
    let expected = try examples.map { try SourceHighlighter().highlight($0.1, language: $0.0) }
    #expect(expected.allSatisfy { !$0.isEmpty })
    try await withThrowingTaskGroup(of: Void.self) { group in
        for i in 0..<100 {
            let index = i % examples.count
            let (language, source) = examples[index]
            group.addTask {
                let spans = try engine.highlight(source, language: language)
                await Task.yield()
                #expect(spans == expected[index])
            }
        }
        try await group.waitForAll()
    }
}
