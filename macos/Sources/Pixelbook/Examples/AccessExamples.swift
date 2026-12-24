import AppKit
import LilCodeClient

extension ComponentStory {
    static let serverAccess = ComponentStory(
        "server-access", "Server Access", "server.rack",
        "Compare sample servers, try an update or answer a pending approval. All actions stay in this example.",
        variants: AccessSample.allCases.map(\.rawValue),
        keywords: ["compatibility", "API", "grants", "updates", "approvals", "discovery"]
    ) { index in
        let sample = AccessSample.allCases[index]
        let session = AccessSession(sample: sample)
        let view = ServerAccessView()
        session.bind(view)
        let height: CGFloat = session.hasApproval ? 196 : 143
        let example = ComponentExample(view, widths: 456...704, resettable: true) { _, _ in height }
        switch sample {
        case .revoked:
            example.note = "Try either decision. This sample loses access before the response arrives."
        case .unfamiliarGrant:
            example.note =
                "The server grants read access and an unfamiliar permission. Only the known grant applies."
        case .newer:
            example.note = "Extra methods and features are ignored. An unfamiliar activity state pauses actions."
        default: break
        }
        example.stop = { session.cancel() }
        return example
    }
}
