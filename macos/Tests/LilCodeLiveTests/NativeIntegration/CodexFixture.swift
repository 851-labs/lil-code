// Compiled as a separate native executable only by the opt-in integration
// tests. The Rust login sandbox deliberately cannot run a script interpreter.
#if LIL_CODE_FIXTURE
    import Foundation

    /// Respond to the sandboxed app-server protocol without opening any login
    /// file, invoking a shell or making a provider request.
    @main
    private struct CodexFixture {
        typealias Object = [String: Any]
        static let model = "gpt-fixture"
        static let thread = "fixture-session"

        static func main() throws {
            let args = CommandLine.arguments
            if args.dropFirst() == ["--version"] {
                print("codex-cli 0.178.0")
                return
            }
            let native = args.contains("cli_auth_credentials_store=\"file\"")
            guard args.contains("app-server"), args.contains("sandbox_mode=\"read-only\""),
                args.contains("approval_policy=\"never\""),
                native != args.contains("cli_auth_credentials_store=\"ephemeral\"")
            else { exit(1) }

            let cwd = FileManager.default.currentDirectoryPath
            var signedIn = false
            var resumed = false
            var project: ProjectScenario?
            while let line = readLine() {
                guard let message = try JSONSerialization.jsonObject(with: Data(line.utf8)) as? Object,
                    let method = message["method"] as? String
                else { exit(1) }
                if method == "initialized" { continue }
                guard let id = message["id"] as? Int else { exit(1) }
                let params = message["params"] as? Object ?? [:]
                var result: Object
                switch method {
                case "initialize", "account/rateLimits/read", "account/usage/read":
                    result = [:]
                case "config/read":
                    result = ["config": configuration(native: native)]
                case "account/read":
                    guard native, params["refreshToken"] as? Bool == false else { exit(1) }
                    signedIn = true
                    result = ["account": ["type": "chatgpt"], "requiresOpenaiAuth": true]
                case "account/login/start":
                    guard !native, params["type"] as? String == "apiKey",
                        params["apiKey"] as? String == "inert-test-value"
                    else { exit(1) }
                    signedIn = true
                    result = ["type": "apiKey"]
                case "model/list":
                    guard native, signedIn else { exit(1) }
                    let metadata: Object = [
                        "model": model, "hidden": false, "isDefault": true, "inputModalities": ["text"],
                    ]
                    result = ["data": [metadata]]
                case "thread/start", "thread/resume":
                    resumed = method == "thread/resume"
                    guard signedIn, !resumed || params["threadId"] as? String == thread,
                        params["approvalPolicy"] as? String == "never",
                        params["sandbox"] as? String == "read-only",
                        params["cwd"] as? String == cwd
                    else { exit(1) }
                    result = [
                        "thread": ["id": thread], "cwd": cwd, "model": model, "modelProvider": "openai",
                        "approvalPolicy": "never", "approvalsReviewer": "user",
                        "sandbox": ["type": "readOnly", "networkAccess": false],
                    ]
                    if params["isolatedDynamicTools"] as? Bool == true {
                        guard !resumed, params["ephemeral"] as? Bool == true,
                            (params["environments"] as? [Any])?.isEmpty == true,
                            let tools = params["dynamicTools"] as? [Object]
                        else { exit(1) }
                        project = ProjectScenario(tools: tools)
                        result["isolatedDynamicTools"] = true
                        result["thread"] = projectThread(cwd)
                    } else {
                        guard params["dynamicTools"] == nil else { exit(1) }
                        project = nil
                    }
                case "thread/settings/update":
                    guard resumed, (params["environments"] as? [Any])?.isEmpty == true else { exit(1) }
                    result = [:]
                case "thread/read":
                    let record: Object = [
                        "id": thread, "cwd": cwd, "model": model,
                        "modelProvider": "openai", "environments": [],
                    ]
                    result = ["thread": project != nil ? projectThread(cwd) : record]
                case "turn/start":
                    guard signedIn, params["threadId"] as? String == thread,
                        params["approvalPolicy"] as? String == "never", params["cwd"] as? String == cwd,
                        let access = params["sandboxPolicy"] as? Object,
                        access["type"] as? String == "readOnly", access["networkAccess"] as? Bool == false,
                        try FileManager.default.contentsOfDirectory(atPath: cwd).isEmpty,
                        (params["environments"] as? [Any])?.isEmpty == true
                    else { exit(1) }
                    if let project {
                        try projectTurn(id: id, params: params, scenario: project)
                    } else {
                        let text = (native ? "Native" : "API") + (resumed ? " resumed" : " started")
                        try complete(id: id, text: text)
                    }
                    continue
                default:
                    exit(1)
                }
                try send(["id": id, "result": result])
                // API auth finishes after Codex refreshes the session policy.
                if method == "account/login/start" {
                    try send([
                        "method": "account/login/completed",
                        "params": ["loginId": NSNull(), "success": true, "error": NSNull()] as Object,
                    ])
                }
            }
        }

        private static func projectThread(_ cwd: String) -> Object {
            [
                "id": thread, "cwd": cwd, "model": model, "modelProvider": "openai",
                "ephemeral": true, "environments": [],
            ]
        }

        // This process stays in an empty sandbox. Only the host may perform
        // an edit or run a command after the user's decision in the app.
        private static func projectTurn(id: Int, params: Object, scenario: ProjectScenario) throws {
            guard let input = params["input"] as? [Object], let prompt = input.first?["text"] as? String,
                let current = prompt.components(separatedBy: "Current request:").last
            else { exit(1) }
            let turn = "fixture-turn"
            try send(["id": id, "result": ["turn": ["id": turn, "status": "inProgress"]]])
            let delta: Object = ["threadId": thread, "turnId": turn, "itemId": "m", "delta": "Working "]
            try send(["method": "item/agentMessage/delta", "params": delta])
            let text = try scenario.run(current: current, history: prompt) { number, tool, args, expected in
                let call = "c\(number)"
                func item(_ status: String) throws {
                    let item: Object = [
                        "type": "dynamicToolCall", "id": call, "status": status,
                        "tool": tool, "arguments": args,
                    ]
                    let fields: Object = ["threadId": thread, "turnId": turn, "item": item]
                    try send([
                        "method": status == "inProgress" ? "item/started" : "item/completed", "params": fields,
                    ])
                }
                try item("inProgress")
                let fields: Object = [
                    "threadId": thread, "turnId": turn, "callId": call,
                    "tool": tool, "arguments": args,
                ]
                try send(["method": "item/tool/call", "id": number, "params": fields])
                guard let line = readLine(),
                    let reply = try JSONSerialization.jsonObject(with: Data(line.utf8)) as? Object,
                    reply["id"] as? Int == number, let result = reply["result"] as? Object,
                    result["success"] as? Bool == expected,
                    let items = result["contentItems"] as? [Object], let content = items.first?["text"] as? String
                else { exit(1) }
                try item("completed")
                return content
            }
            let message = ["type": "agentMessage", "id": "m", "text": "Working \(text)"]
            let sent: Object = ["threadId": thread, "turnId": turn, "item": message]
            try send(["method": "item/completed", "params": sent])
            let done: Object = ["threadId": thread, "turn": ["id": turn, "status": "completed"]]
            try send(["method": "turn/completed", "params": done])
        }

        private static func configuration(native: Bool) -> Object {
            let disabled = [
                "shell_tool", "unified_exec", "view_image", "hooks", "apps", "plugins", "multi_agent",
                "code_mode", "js_repl", "memories", "image_generation", "browser_use", "computer_use",
            ]
            return [
                "cli_auth_credentials_store": native ? "file" : "ephemeral",
                "sandbox_mode": "read-only", "approval_policy": "never",
                "model_provider": "openai", "web_search": "disabled",
                "features": Dictionary(uniqueKeysWithValues: disabled.map { ($0, false) }),
            ]
        }

        private static func complete(id: Int, text: String) throws {
            let turn = "fixture-turn"
            try send(["id": id, "result": ["turn": ["id": turn]]])
            let item = ["type": "agentMessage", "text": text, "id": "reply"]
            let params: Object = ["threadId": thread, "turnId": turn, "item": item]
            try send(["method": "item/completed", "params": params])
            let done: Object = ["threadId": thread, "turn": ["id": turn, "status": "completed"]]
            try send(["method": "turn/completed", "params": done])
        }

        private static func send(_ frame: Object) throws {
            var body = try JSONSerialization.data(withJSONObject: frame)
            body.append(10)
            try FileHandle.standardOutput.write(contentsOf: body)
        }
    }
#endif
