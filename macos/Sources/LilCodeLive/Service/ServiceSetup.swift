import Foundation

enum ServiceSetup {
    static func validate(_ method: String, body: Data) throws {
        let input = try object(body)
        switch method {
        case "project.list", "account.list", "server.hello":
            guard input.isEmpty else { throw ServiceFailure.denied }
        case "project.register", "project.bind":
            var fields: Set<String> = ["requestId", "path", "trusted"]
            if method == "project.bind" { fields.insert("projectId") }
            guard Set(input.keys) == fields, input["trusted"] as? Bool == true else {
                throw ServiceFailure.denied
            }
        case "account.bind":
            guard Set(input.keys) == ["requestId", "accountId", "connected"],
                input["connected"] as? Bool == true
            else { throw ServiceFailure.denied }
        case "agent.inspect":
            guard Set(input.keys) == ["agent", "accountId"],
                let agent = input["agent"] as? String, ["codex", "claude"].contains(agent)
            else { throw ServiceFailure.denied }
        case "account.save":
            // Only create a local provider label. Do not accept credentials,
            // edit an existing account or clear its portable key.
            guard Set(input.keys) == ["requestId", "name", "agent"],
                let agent = input["agent"] as? String, ["codex", "claude"].contains(agent)
            else { throw ServiceFailure.denied }
        default:
            throw ServiceFailure.denied
        }
    }
}

struct NativeScope {
    let projectID: String
    let accountID: String
    let agent: String
    var projectSubscription = false

    func followUp(method: String, body: Data) throws -> String? {
        let input = try object(body)
        guard ["codex", "claude"].contains(agent), !projectID.isEmpty, !accountID.isEmpty else {
            throw ServiceFailure.denied
        }
        switch method {
        case "thread.start":
            let intent = input["subscriptionMode"]
            guard matches(input) else { throw ServiceFailure.denied }
            if projectSubscription {
                guard intent as? String == "project" else { throw ServiceFailure.denied }
            } else if intent != nil && intent as? String != "chat" {
                throw ServiceFailure.denied
            }
            return nil
        case "turn.start":
            guard let id = input["threadId"] as? String, !id.isEmpty,
                Set(input.keys).isSubset(of: ["threadId", "requestId", "prompt", "attachmentIds"])
            else { throw ServiceFailure.invalidRequest }
            return id
        default:
            throw ServiceFailure.denied
        }
    }

    func checkThread(_ data: Data, threadID: String, ownerID: String) throws {
        let reply = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        guard let thread = reply?["thread"] as? [String: Any],
            thread["threadId"] as? String == threadID, thread["ownerId"] as? String == ownerID, matches(thread)
        else { throw ServiceFailure.denied }
    }

    private func matches(_ thread: [String: Any]) -> Bool {
        guard thread["projectId"] as? String == projectID, thread["accountId"] as? String == accountID,
            thread["agent"] as? String == agent,
            thread["access"] as? String == (projectSubscription ? "edit" : "read"),
            let location = thread["location"] as? [String: String]
        else { return false }
        if location == ["kind": "local"] { return true }
        return projectSubscription && location.count == 2 && location["kind"] == "newWorktree"
            && location["base"]?.isEmpty == false
    }

    func checkAccount(_ data: Data) throws {
        struct List: Decodable {
            struct Account: Decodable {
                let accountId: String
                let agent: String
                let credentialStatus: String
            }
            let accounts: [Account]
        }
        guard let list = try? JSONDecoder().decode(List.self, from: data) else {
            throw ServiceFailure.invalidResponse
        }
        let matches = list.accounts.filter { $0.accountId == accountID }
        guard matches.count == 1, matches.first?.agent == agent, matches.first?.credentialStatus == "localLogin"
        else {
            throw ServiceFailure.denied
        }
    }
}

private func object(_ body: Data) throws -> [String: Any] {
    guard body.count <= 1 << 20, !body.contains(0), String(data: body, encoding: .utf8) != nil,
        let object = try? JSONSerialization.jsonObject(with: body) as? [String: Any],
        let encoded = try? JSONSerialization.data(withJSONObject: object),
        keyCount(body) == keyCount(encoded)
    else { throw ServiceFailure.invalidRequest }
    return object
}

// Foundation and serde_json can select opposite sides of a duplicate key.
// Reject any lost members, even within location, while retaining the caller's
// exact UTF-8 request for delivery and retries. The JSON is already validated.
private func keyCount(_ data: Data) -> Int {
    var count = 0
    var quoted = false
    var escaped = false
    for byte in data {
        if escaped {
            escaped = false
        } else if byte == 0x5c {
            escaped = true
        } else if byte == 0x22 {
            quoted.toggle()
        } else if byte == 0x3a && !quoted {
            count += 1
        }
    }
    return count
}
