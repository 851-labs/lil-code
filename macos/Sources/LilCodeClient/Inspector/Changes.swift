import Foundation

package struct FileChange: Equatable, Identifiable {
    package let path: String
    package let patch: String
    var preexisting = false
    package var id: String { (preexisting ? "before:" : "after:") + path }
    var added: Int { patch.split(separator: "\n").filter { $0.hasPrefix("+") && !$0.hasPrefix("+++") }.count }
    var removed: Int { patch.split(separator: "\n").filter { $0.hasPrefix("-") && !$0.hasPrefix("---") }.count }
}

extension MockClient {
    package static let existing = FileChange(
        path: "README.md",
        patch: """
            @@ -4,2 +4,3 @@
             ## Getting started
            +Requires macOS 15 or later.
             Open a project to begin.
            """, preexisting: true)

    package static let pinnedPatch = FileChange(
        path: "Sources/ThreadList.swift",
        patch: """
            @@ -18,4 +18,8 @@
             struct ThreadList {
                 let threads: [Thread]
            -    var ordered: [Thread] { threads }
            +    var ordered: [Thread] {
            +        let pinned = threads.filter(\\.pinned)
            +        let other = threads.filter { !$0.pinned }
            +        return pinned + other
            +    }
             }
            """)

    package static func approvedPatch(_ request: Approval) -> FileChange {
        if request.id == review.id {
            return FileChange(
                path: "Tests/SidebarTests.swift",
                patch: """
                    @@ -12,2 +12,9 @@
                     final class SidebarTests {
                    +    func testNewThreadKeepsDraft() {
                    +        let sidebar = makeSidebar()
                    +        sidebar.type("Draft")
                    +        sidebar.pressCommandN()
                    +        sidebar.openPreviousThread()
                    +        XCTAssertEqual(sidebar.text, "Draft")
                    +    }
                     }
                    """)
        }
        return FileChange(
            path: "Tests/ExampleTests.swift",
            patch: """
                @@ -4,2 +4,6 @@
                 final class ExampleTests {
                +    func testExample() {
                +        let result = example(input: "Sample")
                +        XCTAssertEqual(result, "Sample")
                +    }
                 }
                """)
    }
}
