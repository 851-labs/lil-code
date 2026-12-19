import Foundation
import LilCodeSDK

/// A one-time preview, never a grant. The caller verifies the live client's permission,
/// presents the complete details as plain text, then checks a fresh snapshot before sending.
package struct ApprovalReview: Sendable, Equatable {
    package let approval: LilCodeAPI.Approval?
    package let summary: String
    package let details: String
    package let refusal: String?
    package var canDecide: Bool { approval != nil }

    /// Both now and expiresAt are Unix milliseconds on the execution owner.
    package init(
        pending: [LilCodeAPI.Approval], thread: LilCodeAPI.ThreadRecord,
        ownerID: String, projectID: String, accountID: String?, now: UInt64, subscriptionProject: Bool = false
    ) {
        guard pending.count == 1, let item = pending.first else {
            self.init(refusing: "Refresh the conversation to check which action is still pending.")
            return
        }
        guard thread.knownStatus == .waiting, thread.imported == nil,
            ["read", "edit"].contains(thread.access),
            Self.matches(thread.ownerID, ownerID), Self.matches(thread.projectID, projectID),
            Self.matches(thread.accountID, accountID), accountID != nil || thread.agent == "fake",
            Self.matches(thread.threadID, item.threadID), Self.matches(thread.turnID, item.turnID),
            Self.matches(thread.agent, item.agent), Self.matches(thread.path, item.cwd),
            Self.valid(item.approvalID)
        else {
            self.init(refusing: "This action does not match the current workspace and waiting turn.")
            return
        }
        guard now > 0, item.expiresAt > now else {
            self.init(refusing: "This approval has expired.")
            return
        }
        guard item.scope == "once", item.choices.count == 2, Set(item.choices) == ["allowOnce", "deny"],
            let preview = ApprovalPreview(
                item, canEdit: thread.access == "edit", subscriptionProject: subscriptionProject)
        else {
            self.init(refusing: "Lil Code cannot verify this one-time action. Stop the turn or let it expire.")
            return
        }
        self.init(item: item, thread: thread, preview: preview)
    }

    /// Compare the full displayed request, including the profile and checkout. Swift string
    /// equality alone treats canonically equivalent but byte-distinct command arguments as equal.
    package func permits(
        _ decision: LilCodeAPI.ApprovalDecision, current: ApprovalReview, now: UInt64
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

    private init(item: LilCodeAPI.Approval, thread: LilCodeAPI.ThreadRecord, preview: ApprovalPreview) {
        approval = item
        summary = preview.summary
        refusal = nil
        let expiration = Date(timeIntervalSince1970: Double(item.expiresAt) / 1000)
        let account = thread.accountID.map(Self.quoted) ?? "None"
        details = """
            \(preview.explanation)Agent  \(Self.quoted(item.agent))
            Owner device  \(Self.quoted(thread.ownerID))
            Project  \(Self.quoted(thread.projectID))
            Account  \(account)
            Checkout  \(Self.quoted(item.cwd))
            Access  \(thread.access)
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

    private static func matches(_ actual: String?, _ expected: String?) -> Bool {
        guard let actual, let expected else { return actual == nil && expected == nil }
        return valid(actual) && actual.utf8.elementsEqual(expected.utf8)
    }

    private static func valid(_ field: String) -> Bool {
        !field.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && field.rangeOfCharacter(from: .controlCharacters) == nil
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
