import Foundation
import LilCodeSDK
import Testing

struct SidebarTests {
    @Test func readsIndependentPinAndSectionOrderIncludingEmptySections() async throws {
        let transport = RecordingTransport(
            """
            {"groupBy":"host","pinnedThreadIds":["b","a"],"sections":[
            {"sectionId":"s2","name":"Side Projects","threadIds":["a","c"]},
            {"sectionId":"s1","name":"Icebox","threadIds":[]}]}
            """)
        let sidebar = try await fixtureAPI(transport).readSidebar()
        #expect(sidebar.grouping == .host && sidebar.pinned == ["b", "a"])
        #expect(sidebar.sections.map(\.id) == ["s2", "s1"])
        #expect(sidebar.sections.map(\.threadIDs) == [["a", "c"], []])
        #expect(await transport.requests.map(\.operation) == ["sidebarRead"])
    }

    @Test func rejectsAmbiguousPlacement() async throws {
        let section = #"{"sectionId":"s","name":"Work","threadIds":["a"]}"#
        for body in [
            #"{"groupBy":"other","pinnedThreadIds":[],"sections":[]}"#,
            #"{"groupBy":"none","pinnedThreadIds":["a","a"],"sections":[]}"#,
            #"{"groupBy":"none","pinnedThreadIds":[],"sections":[\#(section),\#(section)]}"#,
            #"{"groupBy":"project","pinnedThreadIds":[],"sections":[\#(section),"#
                + #"{"sectionId":"t","name":"More","threadIds":["a"]}]}"#,
        ] {
            let api = try fixtureAPI(RecordingTransport(body))
            await #expect(throws: LilCodeAPI.Failure.invalidResponse) { try await api.readSidebar() }
        }
    }

    @Test func writesUseExactAnchorsAndRetryTheOriginalBody() async throws {
        let create = RecordingTransport(#"{"sectionId":"s"}"#)
        let section = try fixtureAPI(create).prepareSectionCreate(requestID: "c", name: "Work")
        #expect(try await section.send() == "s")
        #expect(await create.requests.map(\.operation) == ["sectionCreate"])
        let changes: [(LilCodeAPI.SidebarChange, String, String)] = [
            (.group(.project), "sidebarGroup", #"{"groupBy":"project","requestId":"r"}"#),
            (.rename("s", name: "New"), "sectionRename", #"{"name":"New","requestId":"r","sectionId":"s"}"#),
            (.move("s", before: "x"), "sectionMove", #"{"beforeSectionId":"x","requestId":"r","sectionId":"s"}"#),
            (.move("s", before: nil), "sectionMove", #"{"requestId":"r","sectionId":"s"}"#),
            (.delete("s"), "sectionDelete", #"{"requestId":"r","sectionId":"s"}"#),
            (.thread("a", .pin(false)), "threadUpdate", #"{"pinned":false,"requestId":"r","threadId":"a"}"#),
            (.thread("a", .archive(true)), "threadUpdate", #"{"archived":true,"requestId":"r","threadId":"a"}"#),
            (.thread("a", .title("Chat")), "threadUpdate", #"{"requestId":"r","threadId":"a","title":"Chat"}"#),
            (
                .thread("a", .place(.section("s", before: "b"))), "threadUpdate",
                #"{"placement":{"beforeThreadId":"b","kind":"section","sectionId":"s"},"requestId":"r","threadId":"a"}"#
            ),
            (
                .thread("a", .place(.pinned(before: nil))), "threadUpdate",
                #"{"placement":{"kind":"pinned"},"requestId":"r","threadId":"a"}"#
            ),
            (
                .thread("a", .place(.ungrouped)), "threadUpdate",
                #"{"placement":{"kind":"default"},"requestId":"r","threadId":"a"}"#
            ),
        ]
        for (change, operation, body) in changes {
            let transport = RecordingTransport(#"{"ok":true}"#)
            let mutation = try fixtureAPI(transport).prepareSidebarChange(requestID: "r", change)
            try await mutation.send()
            try await mutation.send()
            let sent = await transport.requests
            #expect(sent.map(\.operation) == [operation, operation])
            #expect(sent.map(\.body) == [Data(body.utf8), Data(body.utf8)])
        }
    }

    @Test func rejectsInvalidNamesAndSelfAnchorsAndNeverRetriesDeniedWrites() async throws {
        let transport = RecordingTransport("{}", status: .forbidden)
        let api = try fixtureAPI(transport)
        let invalid: [LilCodeAPI.SidebarChange] = [
            .thread("a", .place(.pinned(before: "a"))), .move("s", before: "s"),
            .thread("", .pin(true)), .rename("s", name: " \n "), .thread("a", .title("line\nbreak")),
        ]
        for change in invalid {
            #expect(throws: LilCodeAPI.Failure.invalidRequest) { try api.prepareSidebarChange(change) }
        }
        let archive = try api.prepareSidebarChange(.thread("a", .archive(false)))
        await #expect(throws: LilCodeAPI.Failure.server(status: 403, code: nil, message: nil)) {
            try await archive.send()
        }
        #expect(await transport.requests.count == 1)
    }
}
