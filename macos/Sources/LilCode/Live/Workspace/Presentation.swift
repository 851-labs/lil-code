import Foundation
import LilCodeClient
import LilCodeSDK

extension SavedDraft {
    var input: ConnectedState.Input {
        let permission: LilCodeClient.Access =
            switch access {
            case .none: .none
            case .read: .readOnly
            case .edit: .ask
            }
        return .init(text: text, worktree: location == .newWorktree, base: baseBranch, access: permission)
    }

    init(_ input: ConnectedState.Input) {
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

struct WindowNotice: Equatable {
    static let allowKeychain = WindowNotice("Allow Keychain Access…", .reconnect)

    let text: String
    let action: ConnectedState.Recovery?

    init(_ text: String, _ action: ConnectedState.Recovery? = nil) {
        self.text = text
        self.action = action
    }
}

extension WorkspaceAccess {
    func presentation(
        snapshot: WorkspaceView, saved: SavedWindow, mutation: Bool, locked: Bool, notice: WindowNotice?
    ) -> ConnectedState {
        let title = LocalProvider(rawValue: agent)?.title ?? agent
        var state = ConnectedState(
            project: project, provider: title, accountID: scope.accountID,
            accountName: account, subscription: isSubscription, projectID: scope.projectID,
            projectPath: projectURL?.path)
        state.fresh = saved.fresh.input
        state.initialModel = initialModel
        state.selected = saved.selected
        state.locked = locked
        state.projectBinding = scope.projectBinding
        state.projectAvailable =
            snapshot.phase == .ready
            && snapshot.projects.contains {
                $0.projectID == scope.projectID && $0.trusted
            }
        if let projectID = scope.projectID {
            state.branches = ["HEAD"] + (snapshot.branches[projectID]?.branches.map(\.name) ?? [])
        }
        let rows = snapshot.threads.filter {
            !$0.archived && $0.projectID == scope.projectID && $0.ownerID == scope.deviceID
                && $0.accountID == scope.accountID && $0.agent == agent
        }
        let selected = rows.first { $0.threadID == saved.selected }
        state.threads = rows.map { row in
            let id = row.threadID
            var item = ConnectedState.Row(id: id, title: row.title, model: row.model ?? "Default")
            item.pinned = row.pinned
            item.updatedAt = row.updatedAt
            item.age = Self.age(row.updatedAt)
            item.input = .init(
                text: saved.threads[id]?.text ?? "", worktree: row.location.kind == "newWorktree",
                base: row.location.base ?? "HEAD", access: saved.threads[id]?.input.access ?? .none)
            let history = snapshot.transcripts[id]
            switch row.knownStatus {
            case .running, .stopping:
                item.status = .working
            case .waiting:
                let shown = review(row, turn: history?.turns.last, pending: history?.pending ?? [])
                item.status = .approval(
                    id: shown.approval?.approvalID ?? "", summary: shown.summary,
                    folder: shown.approval?.cwd ?? shown.details, details: shown.details)
            default: break
            }
            if saved.selected == id {
                item.messages = Self.messages(history)
                Self.apply(snapshot.changes[id], to: &item)
                state.hasOlder = history?.before != nil
            }
            return item
        }
        // Never reinterpret a draft for a missing, revoked or loading thread as a new prompt.
        if let id = saved.selected, selected == nil {
            var row = ConnectedState.Row(id: id, title: "Saved conversation", model: "Default")
            row.input = saved.threads[id]?.input ?? .init()
            row.reviewNotice = "Review unavailable"
            state.threads.insert(row, at: 0)
        }

        let active = saved.selected.flatMap { saved.threads[$0] } ?? (saved.selected == nil ? saved.fresh : nil)
        let feedback: WindowNotice?
        switch snapshot.phase {
        case .connecting: feedback = WindowNotice("Connecting to the local server…")
        case .retrying: feedback = WindowNotice("Connection interrupted · Reconnect", .reconnect)
        case .denied: feedback = WindowNotice("Access denied · Check your account", .setup)
        case .unsupported: feedback = WindowNotice("This server needs an update · Review setup", .setup)
        case .ready:
            let unavailable: WindowNotice?
            if scope.projectID != nil && !state.projectAvailable {
                unavailable = WindowNotice("Project unavailable · Review setup", .setup)
            } else if let id = saved.selected {
                unavailable = permissions(for: id, row: selected, snapshot: snapshot, state: &state)
            } else {
                state.canSend = canStart
                unavailable = canStart ? nil : WindowNotice("Starting a thread requires run access", .setup)
            }
            if let notice, notice.action != .reopenDraft {
                feedback = notice
            } else if let unavailable {
                feedback = unavailable
            } else if active?.requestID != nil && !mutation {
                feedback = WindowNotice("Message unconfirmed · Retry the same request", .retry)
                state.canSend = false
            } else {
                feedback = notice
            }
        }
        if mutation || locked {
            state.canSend = false
            state.canStop = false
            state.canDecide = false
        }
        state.notice = feedback?.text
        state.recovery = feedback?.action
        return state
    }

    private func permissions(
        for id: String, row: LilCodeAPI.ThreadRecord?, snapshot: WorkspaceView, state: inout ConnectedState
    ) -> WindowNotice? {
        guard let row else { return WindowNotice("Conversation unavailable · Refresh", .refresh) }
        guard permits(row) else {
            return WindowNotice("This conversation is read-only")
        }
        guard let history = snapshot.transcripts[id], history.thread == row else {
            return WindowNotice("Loading messages…", .refresh)
        }
        switch row.knownStatus {
        case .waiting:
            state.canStop = canStop
            let shown = review(row, turn: history.turns.last, pending: history.pending)
            if let reason = shown.refusal { return WindowNotice(reason, .refresh) }
            state.canDecide = hasApproval
            return hasApproval ? nil : WindowNotice("Approval requires additional access", .setup)
        case .running:
            state.canStop = canStop
        case .stopping:
            return WindowNotice("Stopping…")
        case .completed, .failed, .cancelled, .interrupted:
            state.canSend = canContinue
            if !canContinue { return WindowNotice("This account cannot continue the thread", .setup) }
        case nil:
            return WindowNotice("Unrecognized server state", .refresh)
        }
        return nil
    }

    private static func messages(_ page: FeedTranscript?) -> [ConnectedState.Message] {
        guard let page else { return [] }
        let grouped = Dictionary(grouping: page.items, by: \.turnID)
        var messages: [ConnectedState.Message] = []
        for turn in page.turns {
            for item in grouped[turn.turnID] ?? [] {
                let id = item.itemID
                let attachments = item.attachments.map { "Attachment · " + $0.name }
                let text = ([item.text] + attachments).joined(separator: "\n")
                switch item.role {
                case "user": messages.append(.prompt(id: id, text: text))
                case "assistant": messages.append(.reply(id: id, text: text))
                case "tool": messages.append(.tool(id: id, text: text))
                default: messages.append(.notice(id: "item/" + id, text: "Unsupported message"))
                }
            }
            let outcome: String?
            switch turn.knownStatus {
            case .cancelled: outcome = "Stopped"
            case .interrupted: outcome = "Interrupted"
            case .failed: outcome = "The turn failed. Send a follow-up to continue."
            case nil: outcome = "Unknown turn status"
            default: outcome = nil
            }
            if let outcome { messages.append(.notice(id: "turn/" + turn.turnID, text: outcome)) }
        }
        return messages
    }

    private static func apply(_ patch: LilCodeAPI.SavedPatch?, to row: inout ConnectedState.Row) {
        guard let patch, patch.available else {
            row.reviewNotice = "Review unavailable"
            return
        }
        if patch.omitted { row.reviewNotice = "Some changes omitted" }
        var paths = Set<String>()
        for file in patch.files where paths.insert(file.path).inserted {
            let description = file.patch.isEmpty ? "No patch · " + file.status : file.patch
            let suffix = file.truncated ? "\n[Patch truncated]" : ""
            row.files.append(.init(path: file.path, patch: description + suffix))
        }
        paths.removeAll()
        for path in patch.preexisting where paths.insert(path).inserted {
            row.files.append(
                .init(path: path, patch: "Present before this turn. No patch was saved.", before: true))
        }
    }

    static func age(_ timestamp: UInt64) -> String {
        let elapsed = now > timestamp ? (now - timestamp) / 1000 : 0
        if elapsed < 60 { return "now" }
        if elapsed < 3600 { return "\(elapsed / 60)m" }
        if elapsed < 86400 { return "\(elapsed / 3600)h" }
        return "\(elapsed / 86400)d"
    }
}
