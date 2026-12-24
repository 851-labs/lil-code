#if LIL_CODE_FIXTURE
    import Foundation

    /// A script of JSON tool requests. The fixture gets its evidence through
    /// the protocol and never opens a file or starts a process itself.
    enum ProjectScenario {
        case read, edit

        init(tools: [[String: Any]]) {
            let names = Set(tools.compactMap { $0["name"] as? String })
            guard names.count == tools.count else { exit(1) }
            let inspection: Set<String> = ["list_files", "search_files", "read_file"]
            if names == inspection {
                self = .read
            } else if names == inspection.union(["create_file", "write_file", "run_command"]) {
                self = .edit
            } else {
                exit(1)
            }
        }

        func run(
            current: String, history: String,
            call: (Int, String, [String: String], Bool) throws -> String
        ) throws -> String {
            if current.contains("pending") {
                guard self == .edit else { exit(1) }
                _ = try call(1, "create_file", ["path": "pending.txt", "text": "unwanted"], true)
                exit(1)  // The test stops this turn at its approval.
            }
            let read = try call(1, "read_file", ["path": "fixture.txt"], true)
            guard let file = try JSONSerialization.jsonObject(with: Data(read.utf8)) as? [String: Any],
                let text = file["text"] as? String, let version = file["version"] as? String
            else { exit(1) }
            if current.contains("follow up") {
                guard self == .read, history.contains("FIXTURE_DONE"), text == "after\n" else { exit(1) }
                return "FOLLOW_OK"
            }
            if current.contains("Read second marker") {
                guard self == .read, text == "second\n" else { exit(1) }
                return "SECOND_OK"
            }
            guard text == "before\n" else { exit(1) }
            if current.contains("Read first marker") {
                guard self == .read else { exit(1) }
                return "READ_OK"
            }
            guard self == .edit else { exit(1) }
            if current.contains("Edit marker") {
                _ = try call(
                    2, "write_file", ["path": "fixture.txt", "version": version, "text": "after\n"], true)
                return "Project edited"
            }
            _ = try call(2, "create_file", ["path": "denied.txt", "text": "decline me"], false)
            _ = try call(3, "write_file", ["path": "fixture.txt", "version": version, "text": "after\n"], true)
            let command = "grep -qx after fixture.txt && echo temporary > fixture.txt && echo TEST_OK"
            let report = try call(4, "run_command", ["command": command], true)
            guard report.contains("TEST_OK") else { exit(1) }
            return "FIXTURE_DONE"
        }
    }
#endif
