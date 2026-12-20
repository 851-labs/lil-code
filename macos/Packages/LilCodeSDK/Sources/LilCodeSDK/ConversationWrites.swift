import Foundation
import HTTPTypes
import OpenAPIRuntime

extension LilCodeAPI {
    /// Keep this value in memory while reconciling a lost reply. A retry uses the
    /// original transport, operation and bytes. Changed input needs a new request.
    public struct PreparedMutation<Output: Sendable>: Sendable {
        public let requestID: String
        fileprivate let native: (route: NativeRoute, bytes: Data)?
        fileprivate let attempt: @Sendable () async throws -> Output

        public func send() async throws -> Output {
            try await LilCodeAPI.perform(attempt)
        }
    }

    public enum ThreadLocation: Equatable, Sendable {
        case local
        case newWorktree(base: String)
    }

    public enum ThreadAccess: String, Sendable {
        case none, read, edit
    }

    public enum ApprovalDecision: String, Sendable {
        case allowOnce, deny
    }

    /// The saved account selects the provider and billing method. Selecting a
    /// project alone never grants the agent access to its files.
    public func prepareThreadStart(
        requestID: String = UUID().uuidString, accountID: String, prompt: String,
        projectID: String? = nil, location: ThreadLocation = .local,
        model: String? = nil, effort: String? = nil, access: ThreadAccess = .none,
        attachmentIDs: [String] = []
    ) throws -> PreparedMutation<Receipt> {
        guard let permission = Components.Schemas.ThreadStartInputAccess(rawValue: access.rawValue)
        else { throw Failure.invalidRequest }
        let target: Components.Schemas.ThreadStartInputLocation
        switch location {
        case .local:
            target = .case1(.init(kind: .local))
        case .newWorktree(let base):
            target = .case2(.init(base: base, kind: .newWorktree))
        }
        let reasoning = try effort.map { value in
            guard let level = Components.Schemas.ThreadStartInputReasoningEffort(rawValue: value)
            else { throw Failure.invalidRequest }
            return level
        }
        let input = Components.Schemas.ThreadStartInput(
            access: permission, accountId: accountID,
            attachmentIds: attachmentIDs.isEmpty ? nil : attachmentIDs, effort: reasoning,
            location: target, model: model, projectId: projectID, prompt: prompt, requestId: requestID)
        try input.validateStart()
        return try prepare(requestID, Operations.ThreadStart.id, input, native: .thread) {
            client, input in
            let result = try await client.threadStart(body: .json(input)).ok.body.json
            return try receipt(result.threadId, result.turnId)
        }
    }

    /// Always freeze the composer's explicit permission. An omitted access field
    /// would silently inherit the latest choice made in any other window.
    public func prepareTurnStart(
        requestID: String = UUID().uuidString, threadID: String, prompt: String,
        access: ThreadAccess, expectedHeadTurnID: String, attachmentIDs: [String] = []
    ) throws -> PreparedMutation<Receipt> {
        guard present(threadID), present(expectedHeadTurnID),
            let permission = Components.Schemas.TurnStartInputAccess(rawValue: access.rawValue)
        else { throw Failure.invalidRequest }
        try validatePrompt(prompt, attachmentIDs: attachmentIDs)
        let input = Components.Schemas.TurnStartInput(
            access: permission, attachmentIds: attachmentIDs.isEmpty ? nil : attachmentIDs,
            expectedHeadTurnId: expectedHeadTurnID, prompt: prompt,
            requestId: requestID, threadId: threadID)
        return try prepare(requestID, Operations.TurnStart.id, input, native: .turn(threadID)) { client, input in
            let result = try await client.turnStart(body: .json(input)).ok.body.json
            return try receipt(result.threadId, result.turnId, matching: input.threadId)
        }
    }

    /// Stop only the turn the user selected. Acknowledgement means the request
    /// was accepted. The snapshot determines when the worker actually stopped.
    public func prepareTurnCancel(
        requestID: String = UUID().uuidString, threadID: String, turnID: String
    ) throws -> PreparedMutation<Void> {
        guard present(threadID), present(turnID) else { throw Failure.invalidRequest }
        let input = Components.Schemas.TurnCancelInput(requestId: requestID, threadId: threadID, turnId: turnID)
        return try prepare(requestID, Operations.TurnCancel.id, input) { client, input in
            guard try await client.turnCancel(body: .json(input)).ok.body.json.ok
            else { throw Failure.invalidResponse }
        }
    }

    /// Present and understand the whole pending action before allowing it.
    /// Respond only with an advertised choice under the original authorization.
    public func prepareApprovalResponse(
        requestID: String = UUID().uuidString, threadID: String, turnID: String, approvalID: String,
        decision: ApprovalDecision
    ) throws -> PreparedMutation<Void> {
        guard present(threadID), present(turnID), present(approvalID) else { throw Failure.invalidRequest }
        let input = Components.Schemas.ApprovalRespondInput(
            approvalId: approvalID, decision: decision == .allowOnce ? .allowOnce : .deny,
            requestId: requestID, threadId: threadID, turnId: turnID)
        return try prepare(requestID, Operations.ApprovalRespond.id, input, native: .approval) { client, input in
            guard try await client.approvalRespond(body: .json(input)).ok.body.json.ok
            else { throw Failure.invalidResponse }
        }
    }

    private func prepare<Input: Encodable & Sendable, Output: Sendable>(
        _ requestID: String, _ operationID: String, _ input: Input, native: NativeRoute? = nil,
        send: @escaping @Sendable (Client, Input) async throws -> Output
    ) throws -> PreparedMutation<Output> {
        // A restored unsent draft may reconstruct this same request after a restart.
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        guard present(requestID), requestID.utf8.count <= 128,
            let bytes = try? encoder.encode(input), bytes.count <= (1 << 20)
        else { throw Failure.invalidRequest }
        let frozen = MutationTransport(base: transport, operation: operationID, bytes: bytes)
        let client = LilCodeAPI(serverURL: serverURL, transport: frozen).client
        return PreparedMutation(requestID: requestID, native: native.map { ($0, bytes) }) {
            try await send(client, input)
        }
    }
}

private enum NativeRoute: Sendable {
    case thread
    case turn(String)
    case approval
}

extension LilCodeAPI.PreparedMutation where Output == LilCodeAPI.Receipt {
    /// Explicit owner-only path for a local native login. The caller must
    /// verify the native account binding and instance before every attempt.
    /// Never use this to retry a rejected scoped request with more authority.
    public func sendNative(
        via call: @Sendable (String, Data) async throws -> Data
    ) async throws -> LilCodeAPI.Receipt {
        try Task.checkCancellation()
        guard let native else { throw LilCodeAPI.Failure.invalidRequest }
        switch native.route {
        case .approval: throw LilCodeAPI.Failure.invalidRequest
        case .thread:
            let reply = try await call("thread.start", native.bytes)
            try Task.checkCancellation()
            guard let result = try? JSONDecoder().decode(Components.Schemas.ThreadStartResult.self, from: reply)
            else { throw LilCodeAPI.Failure.invalidResponse }
            return try receipt(result.threadId, result.turnId)
        case .turn(let threadID):
            let reply = try await call("turn.start", native.bytes)
            try Task.checkCancellation()
            guard let result = try? JSONDecoder().decode(Components.Schemas.TurnStartResult.self, from: reply)
            else { throw LilCodeAPI.Failure.invalidResponse }
            return try receipt(result.threadId, result.turnId, matching: threadID)
        }
    }
}

extension LilCodeAPI.PreparedMutation where Output == Void {
    /// The native host requires owner authentication for a subscription
    /// decision. Do not send other mutations (including Stop) on this path.
    public func sendNativeApproval(
        via call: @Sendable (Data) async throws -> Data
    ) async throws {
        try Task.checkCancellation()
        guard let native, case .approval = native.route else { throw LilCodeAPI.Failure.invalidRequest }
        let reply = try await call(native.bytes)
        try Task.checkCancellation()
        guard let result = try? JSONDecoder().decode(Components.Schemas.ApprovalRespondResult.self, from: reply),
            result.ok
        else { throw LilCodeAPI.Failure.invalidResponse }
    }
}

private func receipt(_ threadID: String, _ turnID: String, matching expected: String? = nil) throws
    -> LilCodeAPI.Receipt
{
    guard present(threadID), present(turnID), expected == nil || threadID == expected
    else { throw LilCodeAPI.Failure.invalidResponse }
    return LilCodeAPI.Receipt(threadID: threadID, turnID: turnID)
}

private func present(_ value: String) -> Bool {
    !value.contains("\0") && !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
}

extension Components.Schemas.ThreadStartInput {
    /// Raw and typed starts must make the same authorization checks.
    func validateStart() throws {
        let permission = access ?? .none
        let attachments = attachmentIds ?? []
        guard present(requestId), requestId.utf8.count <= 128, let accountId, present(accountId),
            projectId.map(present) ?? true, model.map(present) ?? true,
            projectId != nil || (permission == .none && attachments.isEmpty)
        else { throw LilCodeAPI.Failure.invalidRequest }
        if case .case2(let worktree) = location {
            let base = worktree.base
            guard permission != .none, !base.isEmpty, base.utf8.count <= 1024, !base.hasPrefix("-"),
                !base.contains(".."),
                base.unicodeScalars.allSatisfy({
                    CharacterSet.alphanumerics.contains($0) || "-_./".unicodeScalars.contains($0)
                })
            else { throw LilCodeAPI.Failure.invalidRequest }
        }
        try validatePrompt(prompt, attachmentIDs: attachments)
    }
}

private func validatePrompt(_ prompt: String, attachmentIDs: [String]) throws {
    guard prompt.utf8.count <= 128 * 1024, !prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
        attachmentIDs.count <= 4, Set(attachmentIDs).count == attachmentIDs.count,
        attachmentIDs.allSatisfy({ id in
            id.utf8.count == 64 && id.allSatisfy { $0.isASCII && $0.isHexDigit && !$0.isUppercase }
        })
    else { throw LilCodeAPI.Failure.invalidRequest }
}

/// The generated client handles routing, headers, decoding and error mapping.
/// Replace just this operation's JSON body with the prepared byte sequence.
private struct MutationTransport: ClientTransport {
    let base: any ClientTransport
    let operation: String
    let bytes: Data

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (
        HTTPResponse, HTTPBody?
    ) {
        guard operationID == operation else { throw LilCodeAPI.Failure.invalidRequest }
        var request = request
        request.headerFields[.contentLength] = String(bytes.count)
        return try await base.send(request, body: HTTPBody(bytes), baseURL: baseURL, operationID: operationID)
    }
}
