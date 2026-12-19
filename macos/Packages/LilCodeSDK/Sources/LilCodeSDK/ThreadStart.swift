import Foundation

extension LilCodeAPI {
    public struct Receipt: Equatable, Sendable {
        public let threadID: String
        public let turnID: String
    }

    /// A mutation is bound to this client and to the entire original byte sequence.
    /// Reconcile a lost reply before explicitly sending the same request again.
    public struct PreparedStart: Sendable {
        public enum Effort: Equatable, Sendable {
            case omitted
            case null
            case value(String)
        }

        public var requestID: String { input.requestId }
        public let effort: Effort
        fileprivate let input: Components.Schemas.ThreadStartInput
        fileprivate let client: Client

        public func send() async throws -> Receipt {
            let receipt = try await LilCodeAPI.perform {
                try await client.threadStart(body: .json(input)).ok.body.json
            }
            return Receipt(threadID: receipt.threadId, turnID: receipt.turnId)
        }
    }

    /// Validate the input once. Decoding and then encoding a mutation
    /// would turn an explicit null into an absent field under the same request ID.
    public func prepareThreadStart(json: Data) throws -> PreparedStart {
        guard json.count <= (1 << 20), !json.contains(0), String(data: json, encoding: .utf8) != nil,
            let start = try? JSONDecoder().decode(ValidatedStart.self, from: json)
        else { throw Failure.invalidRequest }
        return PreparedStart(effort: start.effort, input: start.input, client: makeClient(startBody: json))
    }
}

private struct ValidatedStart: Decodable {
    typealias Input = Components.Schemas.ThreadStartInput
    let input: Input
    let effort: LilCodeAPI.PreparedStart.Effort

    init(from decoder: any Decoder) throws {
        input = try Input(from: decoder)
        let fields = try decoder.container(keyedBy: Input.CodingKeys.self)
        // Generated optionals cannot distinguish a defaulted non-null key
        // from a nullable key. Only the latter may be explicitly null.
        for key in [Input.CodingKeys.access, .location, .attachmentIds, .subscriptionMode]
        where fields.contains(key) {
            if try fields.decodeNil(forKey: key) { throw LilCodeAPI.Failure.invalidRequest }
        }
        if let mode = input.subscriptionMode {
            guard input.agent == "codex" || input.agent == "claude",
                let account = input.accountId, !account.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else { throw LilCodeAPI.Failure.invalidRequest }
            switch mode {
            case .chat:
                if case .case2 = input.location { throw LilCodeAPI.Failure.invalidRequest }
                guard (input.access ?? .read) == .read else { throw LilCodeAPI.Failure.invalidRequest }
            case .project:
                guard input.access == .edit else { throw LilCodeAPI.Failure.invalidRequest }
            }
        }
        let attachments = input.attachmentIds ?? []
        guard
            [input.projectId, input.requestId, input.prompt].allSatisfy({
                !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            }), input.prompt.utf8.count <= 128 * 1024, attachments.count <= 4,
            Set(attachments).count == attachments.count
        else { throw LilCodeAPI.Failure.invalidRequest }
        if let value = input.effort {
            effort = .value(value.rawValue)
        } else {
            effort = fields.contains(.effort) ? .null : .omitted
        }
    }
}
