#if LIL_CODE_FIXTURE
    import Foundation

    /// Valid offline metadata, but no Anthropic signature. On macOS the host
    /// must refuse to start even the login check for this executable.
    @main private struct UnsignedClaudeFixture {
        static func main() {
            switch Array(CommandLine.arguments.dropFirst()) {
            case ["--restricted", "--strict-mcp-config", "--version"]:
                print("2.1.99 (Claude Code)")
            case ["--restricted", "--strict-mcp-config", "--help"]:
                print("  --model <model>  Model for this session")
            default:
                exit(2)
            }
        }
    }
#endif
