import Foundation

package enum Host: String, CaseIterable {
    case mac = "This Mac"
    case mini = "Mac mini"
}

package struct Account: Identifiable, Equatable {
    package let id: String
    let name: String
    let provider: String
    let models: [String]
    var connected: Set<Host>
}

package struct Identity: Equatable {
    let accountID: String
    package let provider: String
    var host: Host
    var model: String
}

extension ConversationModel {
    var account: Account? { accounts.first { $0.id == draft.identity.accountID } }
    package var available: Bool {
        if let state = connection?.state {
            return !state.locked && (state.canSend || state.canDecide)
        }
        guard !browsing, let account, account.provider == draft.identity.provider,
            account.models.contains(draft.identity.model)
        else { return false }
        return account.connected.contains(draft.identity.host)
    }
}
