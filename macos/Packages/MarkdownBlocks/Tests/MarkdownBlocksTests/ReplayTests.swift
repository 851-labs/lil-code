import Dispatch
import Foundation
import MarkdownBlocks
import Testing

/// Measures complete reply parsing including UTF-16 ranges, independently of UI and syntax highlighting.
@Test(.enabled(if: ProcessInfo.processInfo.environment["LIL_CODE_PERF"] == "1"))
func replayMarkdownSnapshots() {
    let fragment = """
        ## Changes

        A **mixed** reply in *progress* with `code` and [links](https://example.org).

        > 1. Read the source
        > 2. Check the output

        ```swift title="📦"
        func hello() {
            print("こんにちは")
        }
        ```

        | Language | Status |
        | :--- | ---: |
        | Swift | Ready |

        """ + "\n"
    for target in [32_768, 131_072] {
        let source = String(repeating: fragment, count: target / fragment.utf8.count + 1)
        let expected = MarkdownParser.parse(source)
        var elapsed: [Double] = []
        var blockCount = 0
        for _ in 0..<120 {
            let start = DispatchTime.now().uptimeNanoseconds
            let doc = MarkdownParser.parse(source)
            elapsed.append(Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000)
            blockCount += doc.blocks.count
        }
        #expect(expected.blocks.count > 1 && blockCount == expected.blocks.count * elapsed.count)
        elapsed.sort()
        print(
            String(
                format: "Markdown %d bytes · %d blocks · p50 %.3f ms · p95 %.3f ms · p99 %.3f ms",
                source.utf8.count, expected.blocks.count, elapsed[60], elapsed[114], elapsed[118]))
    }
}
