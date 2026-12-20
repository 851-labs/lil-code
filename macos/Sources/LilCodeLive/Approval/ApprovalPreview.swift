import Foundation
import LilCodeSDK

/// Both subscriptions and API keys use the host's project tools. Never infer
/// permission from a provider's title or accept a provider's raw tool request.
struct ApprovalPreview {
    private typealias Object = [String: Any]
    let summary: String
    let target: String?
    let json: String
    let explanation: String
    let billing: String

    init?(_ approval: LilCodeAPI.Approval, subscription: Bool) {
        guard approval.actionJSON.utf8.count <= 128 * 1024,
            let action = try? JSONSerialization.jsonObject(with: Data(approval.actionJSON.utf8)) as? Object,
            let kind = action["kind"] as? String, approval.kind == kind,
            Self.validLine(approval.cwd), approval.cwd.utf8.first == 0x2F,
            Self.validComponents(approval.cwd.utf8.dropFirst())
        else { return nil }

        if approval.agent == "fake" {
            let demo = "Record a simulated tool result"
            guard !subscription, kind == "demo", action.count == 2, action["description"] as? String == demo
            else { return nil }
            summary = demo
            target = nil
            explanation = ""
            billing = "Test account"
        } else {
            guard approval.agent == "codex" || (approval.agent == "claude" && subscription),
                let cwd = action["cwd"] as? String, cwd.utf8.elementsEqual(approval.cwd.utf8)
            else { return nil }
            billing = subscription ? "Subscription" : "API key · billed separately"
            switch kind {
            case "command":
                guard Set(action.keys) == ["kind", "cwd", "command", "isolatedCopy", "network"],
                    Self.flag(action["isolatedCopy"], equals: true), Self.flag(action["network"], equals: false),
                    let command = action["command"] as? String, Self.validLine(command),
                    command.utf8.count <= 4096, command.utf8.first != 0x2D,
                    command.utf8.elementsEqual(command.trimmingCharacters(in: .whitespacesAndNewlines).utf8)
                else { return nil }
                summary = "Run a command in a temporary offline copy"
                target = command
                explanation = "Files this command creates or changes won’t be written back to your checkout.\n\n"
            case "fileChange":
                guard Set(action.keys) == ["kind", "cwd", "changes"],
                    let changes = action["changes"] as? [Object], changes.count == 1, let change = changes.first,
                    Set(change.keys) == ["type", "path", "oldText", "newText"],
                    change["type"] as? String == "diff",
                    let file = change["path"] as? String, Self.validLine(file),
                    Self.validComponents(file.utf8[...]),
                    let after = change["newText"] as? String, !after.utf8.contains(0), let old = change["oldText"]
                else { return nil }
                if old is NSNull {
                    summary = "Create one file"
                } else {
                    guard let before = old as? String, !before.utf8.contains(0),
                        !before.utf8.elementsEqual(after.utf8)
                    else { return nil }
                    summary = "Change one file"
                }
                target = file
                explanation =
                    "This change will be saved in the selected checkout. Review the entire file below.\n\n"
            default: return nil
            }
        }
        guard
            let bytes = try? JSONSerialization.data(
                withJSONObject: action, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
        else { return nil }
        json = String(decoding: bytes, as: UTF8.self)
    }

    private static func flag(_ value: Any?, equals expected: Bool) -> Bool {
        guard let number = value as? NSNumber, CFGetTypeID(number) == CFBooleanGetTypeID() else { return false }
        return number.boolValue == expected
    }

    private static func validLine(_ value: String) -> Bool {
        !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && value.rangeOfCharacter(from: CharacterSet.controlCharacters.union(.newlines)) == nil
    }

    // Check path separators byte-for-byte, including next to combining marks.
    // The owner rechecks the checkout and symlinks at execution.
    private static func validComponents(_ bytes: Substring.UTF8View) -> Bool {
        !bytes.isEmpty
            && bytes.split(separator: 0x2F, omittingEmptySubsequences: false).allSatisfy {
                !$0.isEmpty && !$0.elementsEqual(".".utf8) && !$0.elementsEqual("..".utf8)
            }
    }
}
