import Foundation
import Testing

@testable import LilCodeSDK

struct SavedPatchTests {
    typealias Failure = LilCodeAPI.Failure

    private let saved = #"""
        {
            "threadId": "t", "turnId": "u", "ownerId": "owner", "available": true,
            "omitted": true, "preexisting": ["Notes.txt"], "future": 1,
            "files": [
                {"path":"Notes.txt","status":"future","patch":"-old\n+new\n","truncated":true,"more":1},
                {"path":"README","status":"added","patch":"+read","truncated":false}
            ]
        }
        """#

    @Test func selectedTurnPreservesPatchAndLimitations() async throws {
        let recorder = RecordingTransport(saved)
        let review = try await fixtureAPI(recorder).changesDiff(threadID: "t", turnID: "u")
        #expect(review.threadID == "t" && review.turnID == "u" && review.ownerID == "owner")
        #expect(review.available && review.omitted)
        #expect(review.preexisting == ["Notes.txt"])
        #expect(review.files.map(\.path) == ["Notes.txt", "README"])
        let file = try #require(review.files.first)
        #expect(file.truncated && file.status == "future" && file.patch == "-old\n+new\n")
        let call = try #require(await recorder.requests.first)
        #expect(call.request.path == "/v1/changes.diff")
        let body = try #require(call.body)
        #expect(try JSONDecoder().decode([String: String].self, from: body) == ["threadId": "t", "turnId": "u"])
    }

    @Test func latestTurnDistinguishesUnavailableFromClean() async throws {
        for available in [true, false] {
            let recorder = RecordingTransport(
                """
                {"threadId":"t","turnId":"u","ownerId":"owner","available":\(available),"files":[],"preexisting":[]}
                """)
            let review = try await fixtureAPI(recorder).changesDiff(threadID: "t")
            #expect(review.available == available)
            #expect(review.turnID == "u" && !review.omitted && review.files.isEmpty)
            let bytes = try #require(await recorder.requests.first?.body)
            #expect(try JSONDecoder().decode([String: String].self, from: bytes) == ["threadId": "t"])
        }
    }

    @Test func rejectsMissingInputsAndUnrelatedReviews() async throws {
        let recorder = RecordingTransport(saved)
        let api = try fixtureAPI(recorder)
        await #expect(throws: Failure.invalidRequest) { try await api.changesDiff(threadID: " ") }
        await #expect(throws: Failure.invalidRequest) { try await api.changesDiff(threadID: "t", turnID: "") }
        #expect(await recorder.requests.isEmpty)
        await #expect(throws: Failure.invalidResponse) { try await api.changesDiff(threadID: "other") }
        await #expect(throws: Failure.invalidResponse) {
            try await api.changesDiff(threadID: "t", turnID: "other")
        }
    }
}
