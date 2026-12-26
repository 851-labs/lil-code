import Foundation
import MisoSDK

/// A one-time preview, never a grant. The caller verifies the live client's permission,
/// presents the complete details as plain text, then checks a fresh snapshot before sending.
package struct ApprovalReview: Sendable, Equatable {
    package let approval: MisoAPI.Approval?
    package let summary: String
    package let details: String
    package let refusal: String?
    package var canDecide: Bool { approval != nil }

    /// Both now and expiresAt are Unix milliseconds on the execution owner.
    package init(
        pending: [MisoAPI.Approval], thread: MisoAPI.ThreadRecord, turn: MisoAPI.Turn?,
        ownerID: String, projectID: String?, accountID: String, now: UInt64, subscription: Bool
    ) {
        guard pending.count == 1, let item = pending.first else {
            self.init(refusing: "Refresh the conversation to check which action is still pending.")
            return
        }
        guard let projectID, let turn, thread.access == "edit", turn.access == "edit" else {
            self.init(refusing: "This turn has no permission to request edits or commands.")
            return
        }
        guard thread.knownStatus == .waiting, turn.knownStatus == .waiting, turn.finishedAt == nil,
            thread.imported == nil,
            !thread.archived, Self.matches(turn.ownerID, ownerID),
            Self.matches(turn.threadID, thread.threadID), Self.matches(turn.turnID, thread.turnID),
            Self.matches(thread.ownerID, ownerID), Self.matches(thread.projectID, projectID),
            Self.matches(thread.accountID, accountID),
            Self.matches(thread.threadID, item.threadID), Self.matches(thread.turnID, item.turnID),
            Self.matches(thread.agent, item.agent), Self.matches(thread.path, item.cwd),
            Self.valid(item.approvalID)
        else {
            self.init(refusing: "This action does not match the current conversation and waiting turn.")
            return
        }
        guard now > 0, item.expiresAt > now else {
            self.init(refusing: "This approval has expired.")
            return
        }
        guard item.scope == "once", item.choices.count == 2, Set(item.choices) == ["allowOnce", "deny"],
            let preview = ApprovalPreview(item, subscription: subscription)
        else {
            self.init(refusing: "Miso cannot verify this one-time action. Stop the turn or let it expire.")
            return
        }
        self.init(item: item, ownerID: ownerID, projectID: projectID, accountID: accountID, preview: preview)
    }

    /// Compare the full displayed request, including the profile and checkout. Swift string
    /// equality alone treats canonically equivalent but byte-distinct command arguments as equal.
    package func permits(
        _ decision: MisoAPI.ApprovalDecision, current: ApprovalReview, now: UInt64
    ) -> Bool {
        guard let approval, now > 0, approval.expiresAt > now, self == current else { return false }
        return approval.choices.contains(decision.rawValue)
    }

    package static func == (lhs: Self, rhs: Self) -> Bool {
        guard lhs.approval == rhs.approval, lhs.details.utf8.elementsEqual(rhs.details.utf8),
            lhs.summary == rhs.summary, lhs.refusal == rhs.refusal
        else { return false }
        guard let old = lhs.approval, let new = rhs.approval else { return true }
        return old.actionJSON.utf8.elementsEqual(new.actionJSON.utf8)
    }

    private init(refusing reason: String) {
        approval = nil
        summary = "Approval unavailable"
        details = reason
        refusal = reason
    }

    private init(
        item: MisoAPI.Approval, ownerID: String, projectID: String, accountID: String, preview: ApprovalPreview
    ) {
        approval = item
        summary = preview.summary
        refusal = nil
        let expiration = Date(timeIntervalSince1970: Double(item.expiresAt) / 1000)
        let label = item.kind == "command" ? "Command" : "File"
        let target = preview.target.map { "\n\(label)  \(Self.quoted($0))" } ?? ""
        details = """
            \(preview.summary)
            Folder  \(Self.quoted(item.cwd))\(target)

            \(preview.explanation)Agent  \(Self.quoted(item.agent))
            Billing  \(preview.billing)
            Owner device  \(Self.quoted(ownerID))
            Project  \(Self.quoted(projectID))
            Account  \(Self.quoted(accountID))
            Access  Ask before edits and commands
            Thread  \(Self.quoted(item.threadID))
            Turn  \(Self.quoted(item.turnID))
            Approval  \(Self.quoted(item.approvalID))
            Scope  \(item.scope)
            Choices  \(item.choices.joined(separator: ", "))
            Expires  \(expiration.ISO8601Format()) (\(item.expiresAt) ms since Unix epoch)

            Complete action
            \(Self.visible(preview.json))
            """
    }

    private static func matches(_ actual: String?, _ expected: String) -> Bool {
        guard let actual else { return false }
        return valid(actual) && actual.utf8.elementsEqual(expected.utf8)
    }

    private static func valid(_ field: String) -> Bool {
        !field.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && field.rangeOfCharacter(from: CharacterSet.controlCharacters.union(.newlines)) == nil
    }

    private static func quoted(_ value: String) -> String {
        // The preceding guards exclude controls and line breaks from identity fields.
        visible(
            "\""
                + value.replacingOccurrences(of: "\\", with: "\\\\")
                .replacingOccurrences(of: "\"", with: "\\\"") + "\"")
    }

    /// JSON already quotes commands and escapes ASCII controls. Make bidirectional overrides,
    /// zero-width format controls and Unicode line separators visible in the same notation.
    private static func visible(_ text: String) -> String {
        var result = ""
        for scalar in text.unicodeScalars {
            if scalar != "\n"
                && (CharacterSet.controlCharacters.contains(scalar)
                    || CharacterSet.newlines.contains(scalar))
            {
                for unit in String(scalar).utf16 { result += String(format: "\\u%04X", unit) }
            } else {
                result.unicodeScalars.append(scalar)
            }
        }
        return result
    }
}
