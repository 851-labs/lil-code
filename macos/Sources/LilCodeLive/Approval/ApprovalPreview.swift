import Foundation
import LilCodeSDK

/// Match the server's public action previews, never a provider's title or an inferred command.
struct ApprovalPreview {
    private typealias Object = [String: Any]
    let summary: String
    let json: String
    let explanation: String

    init?(_ approval: LilCodeAPI.Approval, canEdit: Bool, subscriptionProject: Bool = false) {
        guard approval.actionJSON.utf8.count <= 128 * 1024,
            let action = try? JSONSerialization.jsonObject(with: Data(approval.actionJSON.utf8)) as? Object,
            let kind = action["kind"] as? String, approval.kind == kind,
            let summary = subscriptionProject
                ? Self.projectAction(action, kind, approval.agent, approval.cwd, canEdit)
                : Self.describe(action, kind, approval.agent, approval.cwd, canEdit),
            let bytes = try? JSONSerialization.data(
                withJSONObject: action, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
        else { return nil }
        self.summary = summary
        if subscriptionProject {
            explanation =
                kind == "command"
                ? "This command runs in a temporary offline copy. Files it creates or changes won’t be written back to your checkout.\n\n"
                : "This change will be saved in the selected checkout. Review the entire file below.\n\n"
        } else {
            explanation = ""
        }
        json = String(decoding: bytes, as: UTF8.self)
    }

    /// Project tools run on the host. Their action and the enclosing
    /// approval have different schemas from the provider's native API.
    private static func projectAction(
        _ action: Object, _ kind: String, _ agent: String, _ root: String, _ canEdit: Bool
    ) -> String? {
        guard canEdit, agent == "codex" || agent == "claude", root.hasPrefix("/"),
            let cwd = action["cwd"] as? String, exact(cwd, root), path(cwd, in: root) != nil
        else { return nil }
        switch kind {
        case "command":
            guard Set(action.keys) == ["kind", "cwd", "command", "isolatedCopy", "network"],
                let isolated = action["isolatedCopy"] as? NSNumber,
                CFGetTypeID(isolated) == CFBooleanGetTypeID(), isolated.boolValue,
                let network = action["network"] as? NSNumber,
                CFGetTypeID(network) == CFBooleanGetTypeID(), !network.boolValue,
                let command = text(action["command"]), command.utf8.count <= 4096,
                !command.hasPrefix("-"), exact(command, command.trimmingCharacters(in: .whitespacesAndNewlines)),
                command.rangeOfCharacter(from: .controlCharacters) == nil
            else { return nil }
            return "Run a command in a temporary offline copy"
        case "fileChange":
            guard Set(action.keys) == ["kind", "cwd", "changes"], let changes = action["changes"] as? [Object],
                changes.count == 1, let change = changes.first,
                Set(change.keys) == ["type", "path", "oldText", "newText"], change["type"] as? String == "diff",
                let file = text(change["path"]), !file.hasPrefix("/"), path(file, in: root) != nil,
                let after = change["newText"] as? String, !after.utf8.contains(0), let old = change["oldText"]
            else { return nil }
            if old is NSNull { return "Create one file" }
            guard let before = old as? String, !before.utf8.contains(0), !exact(before, after) else { return nil }
            return "Change one file"
        default: return nil
        }
    }

    private static func describe(
        _ action: Object, _ kind: String, _ agent: String, _ root: String, _ canEdit: Bool
    ) -> String? {
        guard root.hasPrefix("/"), path(root, in: root) != nil else { return nil }
        if agent == "fake" {
            let demo = "Record a simulated tool result"
            guard kind == "demo", action.count == 2, action["description"] as? String == demo else { return nil }
            return demo
        }
        guard action["scope"] as? String == "once", let cwd = action["cwd"] as? String,
            cwd.hasPrefix("/"), path(cwd, in: root) != nil
        else { return nil }
        var fields: Set<String> = ["kind", "cwd", "scope"]
        var input: Object?
        switch agent {
        case "codex":
            if let reason = action["reason"] {
                guard reason is NSNull || reason is String else { return nil }
                fields.insert("reason")
            }
        case "opencode":
            guard text(action["toolCallId"]) != nil, text(action["title"]) != nil,
                let raw = action["rawInput"] as? Object
            else { return nil }
            fields.formUnion(["title", "toolCallId", "rawInput"])
            input = raw
        default: return nil
        }
        switch kind {
        case "command":
            guard Set(action.keys) == fields.union(["command"]), let command = text(action["command"])
            else { return nil }
            if let input {
                guard input.count == 2, let raw = text(input["command"]), exact(raw, command),
                    let dir = path(input["workdir"] ?? input["cwd"], in: root), exact(dir, cwd)
                else { return nil }
            }
            return "Run a command"
        case "fileChange":
            guard canEdit, exact(cwd, root), Set(action.keys) == fields.union(["changes"]),
                let changes = action["changes"] as? [Object], !changes.isEmpty
            else { return nil }
            if let input {
                guard changes.count == 1, matchesEdit(changes[0], input, root) else { return nil }
            } else {
                guard validPatches(changes, root) else { return nil }
            }
            return changes.count == 1 ? "Change one file" : "Change \(changes.count) files"
        default: return nil
        }
    }

    private static func validPatches(_ changes: [Object], _ root: String) -> Bool {
        var paths = Set<String>()
        for change in changes {
            guard change.count == 3, let file = path(change["path"], in: root), file != root,
                paths.insert(file).inserted, text(change["diff"]) != nil,
                let kind = change["kind"] as? Object, let type = kind["type"] as? String,
                ["add", "update", "delete"].contains(type)
            else { return false }
            if kind.count == 1 { continue }
            guard kind.count == 2, let move = kind["movePath"] ?? kind["move_path"] else { return false }
            if move is NSNull { continue }
            guard type == "update", let target = path(move, in: root), target != root,
                paths.insert(target).inserted
            else { return false }
        }
        return true
    }

    /// OpenCode provides both raw input and a full before/after diff. Accept one exact write
    /// or literal replacement, never a second target, a fuzzy match or a hidden extra edit.
    private static func matchesEdit(_ change: Object, _ input: Object, _ root: String) -> Bool {
        guard change.count == 4, change["type"] as? String == "diff",
            let target = path(input["filePath"] ?? input["path"], in: root), target != root,
            let file = change["path"] as? String, exact(target, file),
            let after = change["newText"] as? String, let before = change["oldText"],
            before is NSNull || before is String
        else { return false }
        if let contents = input["content"] as? String {
            return input.count == 2 && exact(contents, after)
        }
        if let all = input["replaceAll"] {
            guard let flag = all as? NSNumber, CFGetTypeID(flag) == CFBooleanGetTypeID(),
                !flag.boolValue, input.count == 4
            else { return false }
        } else if input.count != 3 {
            return false
        }
        guard let original = before as? String, let old = input["oldString"] as? String,
            let new = input["newString"] as? String, !old.isEmpty, !exact(old, new)
        else { return false }
        var bytes = Data(original.utf8)
        let match = Data(old.utf8)
        guard let range = bytes.range(of: match), bytes.range(of: match, options: .backwards) == range
        else { return false }
        bytes.replaceSubrange(range, with: new.utf8)
        return bytes.elementsEqual(after.utf8)
    }

    // Lexical checks only. The execution owner rechecks the checkout and symlinks at execution.
    private static func path(_ value: Any?, in root: String) -> String? {
        guard let value = text(value), value.rangeOfCharacter(from: .controlCharacters) == nil else { return nil }
        let absolute = value.utf8.first == 0x2F ? value : root + "/" + value
        guard exact(absolute, root) || absolute.utf8.starts(with: (root + "/").utf8),
            absolute.utf8.dropFirst().split(separator: 0x2F, omittingEmptySubsequences: false).allSatisfy({
                !$0.isEmpty && !$0.elementsEqual(".".utf8) && !$0.elementsEqual("..".utf8)
            })
        else { return nil }
        return absolute
    }

    private static func exact(_ a: String, _ b: String) -> Bool { a.utf8.elementsEqual(b.utf8) }

    private static func text(_ value: Any?) -> String? {
        guard let value = value as? String, !value.utf8.contains(0),
            !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return nil }
        return value
    }
}
