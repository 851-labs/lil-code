import Foundation
import LilCodeClient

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
                let agent = input["agent"] as? String, LocalProvider(rawValue: agent) != nil
            else { throw ServiceFailure.denied }
        case "account.save":
            // The secure key sheet has its own single-purpose command.
            guard Set(input.keys) == ["requestId", "name", "agent", "auth"],
                input["auth"] as? String == "subscription", input["requestId"] is String,
                (input["name"] as? String)?.isEmpty == false,
                let agent = input["agent"] as? String, ["codex", "claude"].contains(agent)
            else { throw ServiceFailure.denied }
        default:
            throw ServiceFailure.denied
        }
    }
}

struct NativeScope {
    let projectID: String?
    let accountID: String
    let agent: String
    let isSubscription: Bool

    func followUp(method: String, body: Data) throws -> String? {
        let input = try object(body)
        guard LocalProvider(rawValue: agent) != nil, projectID?.isEmpty != true, !accountID.isEmpty else {
            throw ServiceFailure.denied
        }
        // The server can inherit a previous turn's access. The Mac always
        // commits to the composer's explicit choice, including on retries.
        guard (input["requestId"] as? String)?.isEmpty == false, input["prompt"] is String,
            permits(input["access"]), projectID != nil || input["attachmentIds"] == nil
        else { throw ServiceFailure.invalidRequest }
        switch method {
        case "thread.start":
            let allowed: Set<String> = [
                "requestId", "accountId", "projectId", "access", "location", "model", "effort",
                "prompt", "attachmentIds",
            ]
            guard Set(input.keys).isSubset(of: allowed), matches(input, starting: true)
            else { throw ServiceFailure.denied }
            return nil
        case "turn.start":
            // Compare the head atomically on the server. A successful request
            // whose reply was lost must still replay with its original head.
            let allowed: Set<String> = [
                "threadId", "requestId", "prompt", "access", "expectedHeadTurnId", "attachmentIds",
            ]
            guard Set(input.keys).isSubset(of: allowed), let id = input["threadId"] as? String, !id.isEmpty,
                (input["expectedHeadTurnId"] as? String)?.isEmpty == false
            else { throw ServiceFailure.invalidRequest }
            return id
        default:
            throw ServiceFailure.denied
        }
    }

    func checkThread(_ data: Data, threadID: String, ownerID: String) throws {
        let reply = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        guard let thread = reply?["thread"] as? [String: Any],
            thread["threadId"] as? String == threadID, thread["ownerId"] as? String == ownerID,
            thread["archived"] as? Bool != true, thread["imported"] == nil || thread["imported"] is NSNull,
            thread["agent"] as? String == agent, permits(thread["access"]), matches(thread, starting: false)
        else { throw ServiceFailure.denied }
    }

    private func permits(_ access: Any?) -> Bool {
        switch access as? String {
        case "none": true
        case "read", "edit": projectID != nil
        default: false
        }
    }

    private func matches(_ thread: [String: Any], starting: Bool) -> Bool {
        guard thread["accountId"] as? String == accountID,
            let location = thread["location"] as? [String: String]
        else { return false }
        if let projectID {
            guard thread["projectId"] as? String == projectID else { return false }
        } else {
            guard thread["projectId"] == nil || (!starting && thread["projectId"] is NSNull) else { return false }
        }
        if location == ["kind": "local"] { return true }
        // A later turn can withdraw access to an existing worktree.
        return projectID != nil && (!starting || thread["access"] as? String != "none")
            && location.count == 2 && location["kind"] == "newWorktree"
            && location["base"]?.isEmpty == false
    }

    func checkAccount(_ data: Data) throws {
        struct List: Decodable {
            let accounts: [SetupOwner.Account]
        }
        guard let list = try? JSONDecoder().decode(List.self, from: data) else {
            throw ServiceFailure.invalidResponse
        }
        let matches = list.accounts.filter { $0.accountId == accountID }
        guard let provider = LocalProvider(rawValue: agent), matches.count == 1, let account = matches.first,
            account.matches(provider)
        else { throw ServiceFailure.denied }
        if isSubscription {
            guard provider.supportsSubscription, account.auth == "subscription",
                account.credentialStatus == "localLogin"
            else {
                throw ServiceFailure.denied
            }
        } else {
            guard provider.supportsKey, account.auth == "apiKey", account.credentialStatus == "apiKey" else {
                throw ServiceFailure.denied
            }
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
