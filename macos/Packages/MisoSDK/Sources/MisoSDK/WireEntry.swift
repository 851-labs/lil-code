/// The shared fields and the selected payload occupy the same JSON object.
struct WireEntry: Codable, Hashable, Sendable {
    let header: Components.Schemas.ThreadReadResultEntryHeader
    let content: Components.Schemas.ThreadReadResultEntryContent

    init(from decoder: any Decoder) throws {
        header = try .init(from: decoder)
        content = try .init(from: decoder)
    }

    func encode(to encoder: any Encoder) throws {
        try header.encode(to: encoder)
        try content.encode(to: encoder)
    }

    func kind(projectID: String?) throws -> MisoAPI.Entry.Kind {
        switch content {
        case .case1(let message):
            let attachments = try (message.attachments ?? []).map { file in
                guard file.projectId == projectID else { throw MisoAPI.Failure.invalidResponse }
                return MisoAPI.Attachment(
                    attachmentID: file.attachmentId, projectID: file.projectId, ownerID: file.ownerId,
                    name: file.name, mediaType: file.mediaType, byteLength: file.byteLength)
            }
            return .message(
                role: message.role, text: message.text, phase: message.phase, attachments: attachments)
        case .case2(let tool):
            return .tool(state: tool.state, call: MisoAPI.ToolCall(tool.call), output: tool.output)
        case .case3(let plan):
            return .plan(
                explanation: plan.explanation, steps: plan.steps.map { .init(step: $0.step, status: $0.status) })
        case .case4(let question):
            return .question(
                state: question.state, fields: question.fields.map(MisoAPI.Question.Field.init),
                answers: question.answers.map { .init(fieldID: $0.fieldId, value: $0.value) })
        case .case5(let compaction):
            return .compaction(state: compaction.state)
        case .case6(let other):
            // A malformed known payload can also reach the open fallback.
            guard !["message", "tool", "plan", "question", "compaction"].contains(other.kind)
            else { throw MisoAPI.Failure.invalidResponse }
            return .unknown(other.kind)
        }
    }
}

extension MisoAPI.ToolCall {
    fileprivate init(_ call: Components.Schemas.ThreadReadResultToolCall) {
        switch call {
        case .case1(let value): self = .command(command: value.command, exitCode: value.exitCode)
        case .case2(let value): self = .read(path: value.path)
        case .case3(let value): self = .list(path: value.path)
        case .case4(let value): self = .search(query: value.query, scope: value.scope)
        case .case5(let value):
            self = .edit(path: value.path, created: value.created, added: value.added, removed: value.removed)
        case .case6, .case7: self = .other
        }
    }
}

extension MisoAPI.Question.Field {
    init(_ value: Components.Schemas.ThreadReadResultQuestionField) {
        self.init(
            fieldID: value.fieldId, header: value.header, question: value.question,
            options: value.options.map { .init(label: $0.label, description: $0.description) },
            allowText: value.allowText)
    }
}
