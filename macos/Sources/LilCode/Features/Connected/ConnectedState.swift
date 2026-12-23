import Foundation

/// A window presents already-authorized snapshots. Process control, provider
/// credentials and the generated network client never enter the view target.
package struct ConnectedState {
    package let project: String
    package let provider: String
    package let accountID: String
    package let accountName: String
    package let projectID: String?
    package let projectPath: String?
    package var projects: [Project] = []
    package var accounts: [Account] = []
    package var harnesses: [Harness] = []
    package var directory: ConversationDirectory?
    package var hasAccount: Bool { !accountID.isEmpty && !connecting }
    package let subscription: Bool
    package var initialModel: String?
    package var projectBinding: String?
    package var projectAvailable = true
    /// A window-local discriminator for the verified grant. No credentials
    /// or server grant identifiers are required to isolate editor state.
    package var authorizationID: UUID?
    package var canRequestApproval = false
    /// A read-only page can still navigate, scroll, search and load earlier messages.
    package var browsing = false

    package mutating func showArchivedConversation() {
        browsing = true
        canSend = false
        canStop = false
        canDecide = false
        notice = "Archived conversation"
        recovery = nil
    }

    var canChooseAccess: Bool { projectID != nil && projectAvailable && !locked && !browsing }

    struct Profile: Hashable {
        let device: String
        let reader: String
    }
    var profile: Profile? { directory.map { Profile(device: $0.deviceID, reader: $0.readerID) } }

    struct EditorScope: Hashable {
        let authorizationID: UUID?
        let accountID: String
        let projectID: String?
        let projectBinding: String?
    }
    var editorScope: EditorScope {
        EditorScope(
            authorizationID: authorizationID, accountID: accountID, projectID: projectID,
            projectBinding: projectBinding)
    }

    package struct Project: Equatable, Identifiable {
        package let id: String
        package let name: String
        package let path: String

        package init(id: String, name: String, path: String) {
            self.id = id
            self.name = name
            self.path = path
        }
    }

    /// A supported tool can be chosen before it has an account on this Mac.
    package struct Harness: Equatable, Identifiable, Sendable {
        package enum Setup: Equatable, Sendable {
            case subscription, key, install
        }
        package let id: String
        package let name: String
        package let setup: Setup

        package init(id: String, name: String, setup: Setup) {
            self.id = id
            self.name = name
            self.setup = setup
        }
    }

    package struct Account: Equatable, Identifiable {
        package let id: String
        package let name: String
        package let provider: String
        package let subscription: Bool
        package var needsConnection = false

        package init(id: String, name: String, provider: String, subscription: Bool) {
            self.id = id
            self.name = name
            self.provider = provider
            self.subscription = subscription
        }
    }

    var subscriptionName: String {
        provider == accountName ? provider : "\(provider) · \(accountName)"
    }
    package var threads: [Row] = []
    package var selected: String?
    package var fresh = Input()
    /// Shared only across an explicit move of the same unsent draft.
    package var freshIdentity: UUID?
    package var branches: [String] = []
    package var canSend = false
    package var canStop = false
    package var canDecide = false
    package var hasOlder = false
    /// Authorizes only editing the current unsent draft during verification.
    /// The pending provider never supplies a grant or a conversation.
    package var connectingTo: String?
    package var connecting: Bool { connectingTo != nil }
    package var choosingProject = false
    package var acceptsDraftEdits: Bool { !locked || connecting || choosingProject }
    package var locked = false
    package var notice: String?
    package var recovery: Recovery?

    package init(
        project: String, provider: String, accountID: String, accountName: String, subscription: Bool = true,
        projectID: String? = nil, projectPath: String? = nil
    ) {
        self.project = project
        self.provider = provider
        self.accountID = accountID
        self.accountName = accountName
        self.projectID = projectID
        self.projectPath = projectPath
        self.subscription = subscription
    }

    package struct Input: Equatable {
        package var text: String
        package var worktree: Bool
        package var base: String
        package var access: Access

        package init(text: String = "", worktree: Bool = false, base: String = "HEAD", access: Access = .none) {
            self.text = text
            self.worktree = worktree
            self.base = base
            self.access = access
        }
    }

    package struct Row {
        package let id: String
        package let title: String
        package let model: String
        package var pinned = false
        package var age = ""
        package var updatedAt: UInt64 = 0
        package var owner: Account?
        package var needsReview = false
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
        case reconnect, refresh, retry, setup, signIn, cancelSignIn, reopenDraft
    }
}

package enum WindowIntent {
    case organize(SidebarEdit)
    case chooseProject(String?)
    case addProject
    case chooseAccount(String)
    case chooseHarness(String)
    case addAccount
    case select(String?)
    case edit(String?, ConnectedState.Input)
    case send(String?)
    case stop(String)
    case decide(thread: String, approval: String, details: String, allow: Bool)
    case loadOlder(String)
    case recover(ConnectedState.Recovery)
    case newWindow
    case reopenDraft
}

extension ConnectedState.Project {
    // Show enough of the parent path to distinguish same-named folders.
    static func parent(of path: String, among paths: [String]) -> String {
        let parent = (path as NSString).deletingLastPathComponent
        let others = paths.filter { $0 != path }.map { ($0 as NSString).deletingLastPathComponent }
        let components = parent.split(separator: "/")
        for depth in components.indices {
            let suffix = components.suffix(depth + 1).joined(separator: "/")
            if !others.contains(where: { $0.hasSuffix("/" + suffix) }) { return suffix }
        }
        return parent
    }
}
