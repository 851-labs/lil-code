import Foundation

package struct SavedDraft: Codable, Equatable, Sendable, CustomStringConvertible {
    package enum Location: String, Codable, Sendable { case local, newWorktree }
    package enum Access: String, Codable, Sendable { case none, read, edit }

    package var text: String
    package var location: Location
    package var access: Access
    package var baseBranch: String
    /// An unconfirmed submission must be reconciled before any explicit retry.
    package var requestID: String? {
        didSet {
            if requestID == nil {
                expectedHeadTurnID = nil
                requestModel = nil
            }
        }
    }
    /// A retry must target the same head even if another window has moved the thread forward.
    package var expectedHeadTurnID: String?
    package var requestModel: String?

    package init(
        text: String = "", location: Location = .local, access: Access = .none, baseBranch: String = "HEAD",
        requestID: String? = nil, expectedHeadTurnID: String? = nil
    ) {
        self.text = text
        self.location = location
        self.access = access
        self.baseBranch = baseBranch
        self.requestID = requestID
        self.expectedHeadTurnID = expectedHeadTurnID
    }

    /// An edit to any submission field, including access, starts a new request.
    package mutating func preserveRequestID(from previous: Self?) {
        guard let previous, previous.requestID != nil, matchesInput(previous) else {
            requestID = nil
            return
        }
        requestID = previous.requestID
        expectedHeadTurnID = previous.expectedHeadTurnID
        requestModel = previous.requestModel
    }

    // A visually identical Unicode edit can change the submitted UTF-8 bytes.
    private func matchesInput(_ other: Self) -> Bool {
        location == other.location && access == other.access
            && text.utf8.elementsEqual(other.text.utf8)
            && baseBranch.utf8.elementsEqual(other.baseBranch.utf8)
    }

    package static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.matchesInput(rhs)
            && lhs.requestModel == rhs.requestModel
            && lhs.requestID.map { Data($0.utf8) } == rhs.requestID.map { Data($0.utf8) }
            && lhs.expectedHeadTurnID.map { Data($0.utf8) } == rhs.expectedHeadTurnID.map { Data($0.utf8) }
    }

    fileprivate var forRecovery: Self {
        guard requestID == nil, text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return self }
        return Self(text: text)
    }

    package var description: String { "SavedDraft(<private>)" }
}

package struct SavedWindow: Codable, Equatable, Sendable, Identifiable, CustomStringConvertible {
    package let id: UUID
    package var selected: String?
    package var fresh: SavedDraft
    package var threads: [String: SavedDraft]

    package init(
        id: UUID = UUID(), selected: String? = nil, fresh: SavedDraft = .init(),
        threads: [String: SavedDraft] = [:]
    ) {
        self.id = id
        self.selected = selected
        self.fresh = fresh
        self.threads = threads
    }

    /// The thread owns its checkout. The window only supplies unsent text
    /// and this message's access choice, even after returning to a worktree.
    package func reply(to id: String, worktree: Bool, base: String) -> ConnectedState.Input {
        let draft = threads[id]
        return ConnectedState.Input(
            text: draft?.text ?? "", worktree: worktree, base: base, access: draft?.input.access ?? .none)
    }

    /// Clear only the submitted copy. A late receipt cannot consume a new edit
    /// or a different request, even when the selection has since changed.
    @discardableResult
    package mutating func acknowledge(_ submitted: SavedDraft, threadID: String?) -> Bool {
        let current = threadID.map { threads[$0] } ?? fresh
        guard submitted.requestID != nil, current == submitted else { return false }
        if let threadID {
            threads[threadID] = SavedDraft()
        } else {
            fresh = SavedDraft()
        }
        return true
    }

    /// A choice made before typing applies only while this composer is active.
    /// Only a draft with content or a pending retry can restore project access.
    package var forRecovery: Self {
        Self(id: id, selected: selected, fresh: fresh.forRecovery, threads: threads.mapValues(\.forRecovery))
    }

    package var description: String { "SavedWindow(<private>)" }

    /// A deliberate change of account may transfer the fresh draft. Keep
    /// unfinished input at the destination available to reopen separately.
    package mutating func adopt(_ incoming: SavedDraft) -> SavedWindow? {
        let displaced = SavedWindow(fresh: fresh).reopeningDraft
        selected = nil
        fresh = incoming
        return displaced
    }

    /// Prefer the last selected reply, then a fresh draft, then another
    /// unfinished reply. An empty access choice alone is never a draft.
    package var reopeningDraft: SavedWindow? {
        func unfinished(_ draft: SavedDraft) -> Bool {
            !draft.text.isEmpty || draft.requestID != nil
        }
        var copy = self
        if let selected, let draft = threads[selected], unfinished(draft) { return self }
        if unfinished(fresh) {
            copy.selected = nil
        } else if let thread = threads.keys.sorted().first(where: { threads[$0].map(unfinished) == true }) {
            copy.selected = thread
        } else {
            return nil
        }
        return copy
    }
}

extension SavedDraft {
    package var input: ConnectedState.Input {
        let permission: LilCodeClient.Access =
            switch access {
            case .none: .none
            case .read: .readOnly
            case .edit: .ask
            }
        return .init(text: text, worktree: location == .newWorktree, base: baseBranch, access: permission)
    }

    package init(_ input: ConnectedState.Input) {
        let permission: Access =
            switch input.access {
            case .none: .none
            case .readOnly: .read
            case .ask: .edit
            }
        self.init(
            text: input.text, location: input.worktree ? .newWorktree : .local, access: permission,
            baseBranch: input.base)
    }
}
