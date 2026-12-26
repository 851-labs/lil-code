import Foundation
import HTTPTypes
import Testing

@testable import MisoSDK

struct CompatibilityTests {
    typealias Failure = MisoAPI.Failure

    @Test func discoveryAcceptsNewCapabilitiesWithoutRelaxingRequiredFields() async throws {
        let newer = RecordingTransport(
            #"{"deviceId":"future","version":255,"capabilities":["sse","newHint"],"maxRequestBytes":18446744073709551615,"instanceId":"extra"}"#
        )
        let info = try await fixtureAPI(newer).hello()
        #expect(info.version == 255)
        #expect(info.maxRequestBytes == UInt.max)
        #expect(info.capabilities == ["sse", "newHint"])
        for invalid in [
            #"{"deviceId":"old","capabilities":[],"maxRequestBytes":100}"#,
            #"{"deviceId":"new","version":256,"capabilities":[],"maxRequestBytes":100}"#,
            #"{"deviceId":"new","version":-1,"capabilities":[],"maxRequestBytes":100}"#,
            #"{"deviceId":"new","version":1,"capabilities":[],"maxRequestBytes":-1}"#,
        ] {
            let api = try fixtureAPI(RecordingTransport(invalid))
            await #expect(throws: Failure.invalidResponse) { try await api.hello() }
        }
    }

    @Test func unfamiliarMethodsAndGrantsSurviveDiscovery() async throws {
        let transport = RecordingTransport(
            #"{"methods":[{"name":"future.inspect","grant":"future","mutation":false,"summary":"Inspect","peer":true}],"revision":2}"#
        )
        let api = try fixtureAPI(transport)
        let catalog = try await api.client.apiList(body: .json(.init())).ok.body.json
        let method = try #require(catalog.methods.first)
        #expect(method.name == "future.inspect" && method.grant == "future")
    }

    private func page(status: String = "completed", extra: String = "", before: String = "null") -> String {
        """
        {
            "cursor":"start","seq": 9223372036854775807, "before": \(before),
            "thread": {
                "threadId":"18446744073709551615", "turnId":"9223372036854775808",
                "projectId":"sample", "ownerId":"owner", "title":"Example", "agent":"fake",
                "location":{"kind":"local"}, "access":"read", "status":"\(status)",
                "updatedAt":18446744073709551615\(extra)
            },
            "turns":[], "entries":[], "pending":[]
        }
        """
    }

    @Test func earlierThreadOmitsOrClearsOptionalValues() async throws {
        for extra in ["", #","effort":null,"origin":null"#] {
            let transport = RecordingTransport(page(extra: extra))
            let api = try fixtureAPI(transport)
            let data = try await api.readThread(id: String(UInt64.max))
            #expect(data.knownStatus == .completed)
            #expect(data.turnID == "9223372036854775808")
            #expect(data.before == nil && data.effort == nil)
            let sent = try #require(await transport.requests.first?.body)
            let json = try JSONSerialization.jsonObject(with: sent)
            #expect(json as? [String: String] == ["threadId": String(UInt64.max)])
        }
    }

    @Test func futureThreadPreservesUnknownValuesAndFullWidths() async throws {
        let reply = page(
            status: "pausedElsewhere", extra: #","effort":"extended","future":{"x":1}"#,
            before: "18446744073709551615"
        ).replacingOccurrences(of: #""pending":[]"#, with: #""pending":[], "newKey":true"#)
        let transport = RecordingTransport(reply)
        let api = try fixtureAPI(transport)
        let data = try await api.readThread(id: String(UInt64.max), before: .max, limit: 100)
        #expect(data.knownStatus == nil && data.status == "pausedElsewhere")
        #expect(data.effort == "extended")
        #expect(data.updatedAt == .max && data.before == .max)
        #expect(data.sequence == .max && data.threadID == "18446744073709551615")
        let call = try #require(await transport.requests.first)
        let input = try JSONDecoder().decode(Components.Schemas.ThreadReadInput.self, from: #require(call.body))
        #expect(input.before == UInt64.max && input.limit == 100)
    }

    @Test func invalidPagesAndReadInputsFailClosed() async throws {
        let transport = RecordingTransport(page())
        let api = try fixtureAPI(transport)
        for limit: UInt in [0, 101, .max] {
            await #expect(throws: Failure.invalidRequest) { try await api.readThread(id: "t", limit: limit) }
        }
        await #expect(throws: Failure.invalidRequest) { try await api.readThread(id: " ") }
        #expect(await transport.requests.isEmpty)
        await #expect(throws: Failure.invalidResponse) { try await api.readThread(id: "other") }
        for cursor in ["-1", "18446744073709551616", "1.5"] {
            let api = try fixtureAPI(RecordingTransport(page(before: cursor)))
            await #expect(throws: Failure.invalidResponse) { try await api.readThread(id: String(UInt64.max)) }
        }
    }

    @Test(arguments: [UInt64(0), 9_007_199_254_740_993, UInt64(Int64.max), UInt64(Int64.max) + 1, UInt64.max])
    func terminalCursorsAreExact(_ cursor: UInt64) throws {
        typealias Input = Components.Schemas.TerminalReadInput
        let bytes = Data(#"{"terminalId":"term","cursor":\#(cursor)}"#.utf8)
        let request = try JSONDecoder().decode(Input.self, from: bytes)
        #expect(request.cursor == cursor)
        let encoded = try JSONEncoder().encode(request)
        #expect(String(decoding: encoded, as: UTF8.self).contains(#""cursor":\#(cursor)"#))
    }

    @Test func unknownServerCodesAndStatusesRemainInspectable() async throws {
        let failure = #"{"error":{"code":"future_denial","message":"Unavailable","retry":true},"hint":1}"#
        for status in [HTTPResponse.Status.forbidden, .init(code: 429)] {
            let api = try fixtureAPI(RecordingTransport(failure, status: status))
            await #expect(
                throws: Failure.server(status: status.code, code: "future_denial", message: "Unavailable")
            ) {
                try await api.hello()
            }
        }
        let proxy = try fixtureAPI(
            RecordingTransport("unrecognized", status: .badGateway, contentType: "text/plain"))
        await #expect(throws: Failure.server(status: 502, code: nil, message: nil)) { try await proxy.hello() }
    }
}
