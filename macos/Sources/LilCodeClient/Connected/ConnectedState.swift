import Foundation

/// A window presents already-authorized snapshots. Process control, provider
/// credentials and the generated network client never enter the view target.
package struct ConnectedState {
    package let project: String
    package let provider: String
    package let accountID: String
    package let accountName: String
    package let coding: Bool
    package let subscription: Bool
    var canChooseAccess: Bool { coding && !subscription }
    var subscriptionName: String {
        provider == accountName ? provider : "\(provider) · \(accountName)"
    }
    package var threads: [Row] = []
    package var selected: String?
    package var fresh = Input()
    package var branches: [String] = []
    package var canSend = false
    package var canStop = false
    package var canDecide = false
    package var hasOlder = false
    package var locked = false
    package var notice: String?
    package var recovery: Recovery?

    package init(
        project: String, provider: String, accountID: String, accountName: String, coding: Bool,
        subscription: Bool = false
    ) {
        self.project = project
        self.provider = provider
        self.accountID = accountID
        self.accountName = accountName
        self.coding = coding
        self.subscription = subscription
    }

    package struct Input: Equatable {
        package var text: String
        package var worktree: Bool
        package var base: String
        package var edit: Bool

        package init(text: String = "", worktree: Bool = false, base: String = "HEAD", edit: Bool = false) {
            self.text = text
            self.worktree = worktree
            self.base = base
            self.edit = edit
        }
    }

    package struct Row {
        package let id: String
        package let title: String
        package let model: String
        package var pinned = false
        package var age = ""
        package var input = Input()
        package var messages: [Message] = []
        package var status: Status = .idle
        package var files: [File] = []
        package var reviewNotice: String?

        package init(id: String, title: String, model: String) {
            self.id = id
            self.title = title
            self.model = model
        }
    }

    package enum Status {
        case idle
        case working
        case approval(id: String, summary: String, folder: String, details: String)
    }

    package enum Message {
        case prompt(id: String, text: String)
        case reply(id: String, text: String)
        case tool(id: String, text: String)
        case notice(id: String, text: String)
    }

    package struct File {
        let path: String
        let patch: String
        let before: Bool

        package init(path: String, patch: String, before: Bool = false) {
            self.path = path
            self.patch = patch
            self.before = before
        }
    }

    package enum Recovery {
        case reconnect, refresh, retry, setup
    }
}

package enum WindowIntent {
    case select(String?)
    case edit(String?, ConnectedState.Input)
    case send(String?)
    case stop(String)
    case decide(thread: String, approval: String, details: String, allow: Bool)
    case loadOlder(String)
    case recover(ConnectedState.Recovery)
    case newWindow
}
