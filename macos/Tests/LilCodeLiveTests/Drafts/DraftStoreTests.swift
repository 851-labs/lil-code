import Darwin
import Foundation
import LilCodeClient
import Testing

@testable import LilCodeLive

struct DraftFixture {
    let root = URL.temporaryDirectory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
    var directory: URL { root.appending(path: "Support/Drafts", directoryHint: .isDirectory) }
    var store: DraftStore { DraftStore(directory: directory) }
    let scope = DraftScope(deviceID: "server", clientID: "grant", projectID: "p", accountID: "account")

    init() throws {
        try FileManager.default.createDirectory(
            at: root, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    }

    func remove() { try? FileManager.default.removeItem(at: root) }
    func files() throws -> [URL] {
        try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
    }
    func archive() throws -> URL { try #require(files().first) }

    func mode(_ value: Int, _ item: URL) throws {
        try FileManager.default.setAttributes([.posixPermissions: value], ofItemAtPath: item.path)
    }
}

struct DraftStoreTests {
    typealias Failure = DraftStore.Failure

    @Test func movingFreshTextKeepsAnExistingDraftAndItsRetryInTheOriginalScope() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let store = fixture.store
        let scope = fixture.scope
        let previous = SavedWindow(
            selected: "other", fresh: SavedDraft(text: "Pending", access: .edit, requestID: "one"),
            threads: ["other": SavedDraft(text: "Existing reply", access: .read)])
        let sibling = SavedWindow(fresh: SavedDraft(text: "Independent window"))
        try await store.save([previous, sibling], for: scope)
        let moved = SavedDraft(text: "New message")
        let displaced = try #require(try await store.adopt(moved, replacing: previous, for: scope))
        let archive = try await fixture.store.load(scope)
        #expect(archive.count == 3 && archive[1] == sibling)
        #expect(archive[0].id == previous.id && archive[0].selected == nil && archive[0].fresh == moved)
        #expect(archive[0].threads == previous.threads)
        #expect(archive[2] == SavedWindow(id: displaced, fresh: previous.fresh))
        await #expect(throws: Failure.unavailable) {
            try await store.adopt(moved, replacing: previous, for: scope)
        }
        #expect(try await store.load(scope) == archive)
    }

    @Test func fourIndependentWindowsRestoreSelectionFreshInputAndConversationDrafts() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let store = fixture.store
        #expect(try await store.load(fixture.scope).isEmpty)
        var windows = (0..<4).map { n in
            SavedWindow(
                selected: n == 0 ? nil : "conversation",
                fresh: SavedDraft(
                    text: "fresh \(n)", location: .newWorktree, access: .edit, baseBranch: "feature/\(n)"),
                threads: ["conversation": SavedDraft(text: "reply \(n)"), "2": SavedDraft(text: "other \(n)")])
        }
        try await store.save(windows, for: fixture.scope)
        try await store.flush()
        #expect(try await fixture.store.load(fixture.scope) == windows)

        windows[2].selected = "2"
        windows[2].threads["2"] = SavedDraft(text: "edited")
        try await store.save(windows[2], for: fixture.scope)
        let removed = windows.remove(at: 1)
        try await store.remove(removed.id, for: fixture.scope)
        try await store.flush()
        #expect(try await fixture.store.load(fixture.scope) == windows)
        try await store.save([], for: fixture.scope)
        try await store.flush()
        #expect(try await fixture.store.load(fixture.scope).isEmpty)
    }

    @Test func concurrentWindowSavesPreserveTheLatestEditFromEachOwner() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let store = fixture.store
        let windows = (0..<4).map { _ in SavedWindow(selected: "shared") }
        try await store.save(windows, for: fixture.scope)
        try await withThrowingTaskGroup(of: Void.self) { tasks in
            for (index, initial) in windows.enumerated() {
                tasks.addTask {
                    var window = initial
                    for revision in 1...8 {
                        window.threads["shared"] = SavedDraft(text: "window-\(index)-\(revision)")
                        try await store.save(window, for: fixture.scope)
                    }
                }
            }
            try await tasks.waitForAll()
        }
        try await store.flush()
        let restored = try await fixture.store.load(fixture.scope)
        #expect(restored.map(\.id) == windows.map(\.id))
        #expect(restored.compactMap { $0.threads["shared"]?.text } == (0..<4).map { "window-\($0)-8" })
    }

    @Test func stableScopeBoundariesAreIndependentOfPathsDelimitersAndUnicodeNormalization() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let store = fixture.store
        let scopes = [
            fixture.scope,
            DraftScope(deviceID: "other", clientID: "grant", projectID: "p", accountID: "account"),
            DraftScope(deviceID: "server", clientID: "other", projectID: "p", accountID: "account"),
            DraftScope(deviceID: "server", clientID: "grant", projectID: "other", accountID: "account"),
            DraftScope(
                deviceID: "server", clientID: "grant", projectID: "p", accountID: "account", projectBinding: "1:2"),
            DraftScope(
                deviceID: "server", clientID: "grant", projectID: "p", accountID: "account", projectBinding: "1:3"),
            DraftScope(deviceID: "server", clientID: "grant", projectID: "p", accountID: "other"),
            DraftScope(deviceID: "server", clientID: "grant", accountID: "account"),
            DraftScope(deviceID: "server", clientID: "grant", accountID: "other"),
            DraftScope(deviceID: "server", clientID: "grant", projectID: "-", accountID: "account"),
            DraftScope(deviceID: "a:b", clientID: "c", projectID: "../d", accountID: "account"),
            DraftScope(deviceID: "a", clientID: "b:c", projectID: "../d", accountID: "account"),
            DraftScope(deviceID: "é", clientID: "c", projectID: "p", accountID: "account"),
            DraftScope(deviceID: "e\u{301}", clientID: "c", projectID: "p", accountID: "account"),
        ]
        #expect(Set(scopes).count == scopes.count)
        let windowID = UUID()
        for (index, scope) in scopes.enumerated() {
            let window = SavedWindow(
                id: windowID, selected: "same", threads: ["same": SavedDraft(text: "input-\(index)")])
            try await store.save(window, for: scope)
        }
        try await store.flush()
        let files = try fixture.files()
        #expect(files.count == scopes.count)
        #expect(
            files.allSatisfy {
                !$0.lastPathComponent.contains("grant") && !$0.lastPathComponent.contains("server")
            })
        for (index, scope) in scopes.enumerated() {
            let saved = try await fixture.store.load(scope)
            #expect(saved.first?.threads["same"]?.text == "input-\(index)")
        }
    }

    @Test func uncertainSubmissionSurvivesRelaunchAndOnlyItsExactAcknowledgementClearsIt() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let payload = SavedDraft(
            text: "café\n\n", location: .newWorktree, access: .edit, baseBranch: "feature/work",
            requestID: "pending-id")
        let reply = SavedDraft(text: "next", access: .read, requestID: "follow-up-id", expectedHeadTurnID: "head")
        let window = SavedWindow(selected: "thread", fresh: payload, threads: ["thread": reply])
        let store = fixture.store
        try await store.save(window, for: fixture.scope)
        try await store.flush()
        var restored = try #require(try await fixture.store.load(fixture.scope).first)
        #expect(restored == window)
        let missing = restored.acknowledge(payload, threadID: "missing")
        #expect(!missing)
        var changed = payload
        changed.requestID = "different"
        let different = restored.acknowledge(changed, threadID: nil)
        #expect(!different)
        restored.fresh.text = "cafe\u{301}\n\n"
        let normalized = restored.acknowledge(payload, threadID: nil)
        #expect(!normalized)
        restored.fresh = payload
        restored.threads["thread"]?.text = "new edit"
        let late = restored.acknowledge(reply, threadID: "thread")
        #expect(!late)
        let freshReceipt = restored.acknowledge(payload, threadID: nil)
        #expect(freshReceipt)
        #expect(restored.fresh == SavedDraft())
        #expect(restored.threads["thread"]?.text == "new edit")
        restored.threads["thread"] = reply
        let threadReceipt = restored.acknowledge(reply, threadID: "thread")
        #expect(threadReceipt)
        try await store.save(restored, for: fixture.scope)
        try await store.flush()
        let final = try #require(try await fixture.store.load(fixture.scope).first)
        #expect(final.selected == "thread" && final.threads["thread"] == SavedDraft())
        #expect(!String(reflecting: payload).contains("pending-id"))
        #expect(!String(reflecting: window).contains("café"))
        #expect(!String(reflecting: fixture.scope).contains("grant"))
    }

    @Test func replacingThePrivateFileDoesNotModifyTheOldInode() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let store = fixture.store
        var window = SavedWindow(fresh: SavedDraft(text: "one"))
        try await store.save(window, for: fixture.scope)
        let file = try fixture.archive()
        let original = try Data(contentsOf: file)
        let old = try FileHandle(forReadingFrom: file)
        defer { try? old.close() }
        window.fresh.text = "two"
        try await store.save(window, for: fixture.scope)
        try await store.flush()
        #expect(try old.readToEnd() == original)
        #expect(try Data(contentsOf: file) != original)
        #expect(try fixture.files() == [file])
        let directory = try FileManager.default.attributesOfItem(atPath: fixture.directory.path)
        let archive = try FileManager.default.attributesOfItem(atPath: file.path)
        #expect(directory[.posixPermissions] as? Int == 0o700)
        #expect(archive[.posixPermissions] as? Int == 0o600)
    }

    @Test func aBlockedFlushIsRetriedAndKeepsTheNewestEditPerWindow() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let store = fixture.store
        var changed = SavedWindow(fresh: SavedDraft(text: "first"))
        let sibling = SavedWindow(fresh: SavedDraft(text: "sibling"))
        try await store.save([changed, sibling], for: fixture.scope)
        try fixture.mode(0o755, fixture.directory)
        await #expect(throws: Failure.unsafeStorage) { try await store.flush() }
        try fixture.mode(0o700, fixture.directory)
        try await store.flush()

        let file = try fixture.archive()
        let first = try Data(contentsOf: file)
        try fixture.mode(0o640, file)
        for text in ["second", "third"] {
            changed.fresh.text = text
            await #expect(throws: Failure.unsafeStorage) { try await store.save(changed, for: fixture.scope) }
        }
        await #expect(throws: Failure.unsafeStorage) { try await store.flush() }
        #expect(try Data(contentsOf: file) == first)
        try fixture.mode(0o600, file)
        try await store.flush()
        #expect(try await fixture.store.load(fixture.scope) == [changed, sibling])
    }

    @Test func aSecondInstallCheckDetectsDamageAndCanRetryAfterRepair() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let window = SavedWindow(fresh: SavedDraft(text: "keep this"))
        let store = fixture.store
        try await store.save(window, for: fixture.scope)
        try await store.flush()
        let file = try fixture.archive()
        let good = try Data(contentsOf: file)
        try Data("truncated".utf8).write(to: file)
        await #expect(throws: Failure.corrupt) { try await store.flush() }
        await #expect(throws: Failure.corrupt) { try await store.flush() }
        try good.write(to: file)
        try await store.flush()
        #expect(try await fixture.store.load(fixture.scope) == [window])
    }

    @Test func misplacedTruncatedAndDamagedFilesAreNeverOverwritten() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let store = fixture.store
        let window = SavedWindow(fresh: SavedDraft(text: "changed"))
        try await store.save(window, for: fixture.scope)
        let first = try fixture.archive()
        let bytes = try Data(contentsOf: first)
        let otherScope = DraftScope(deviceID: "other", clientID: "grant", projectID: "project", accountID: "a")
        try await store.save(SavedWindow(), for: otherScope)
        try await store.flush()
        let other = try #require(try fixture.files().first { $0 != first })
        var changed = bytes
        let match = try #require(changed.range(of: Data("changed".utf8)))
        changed[match.lowerBound] = 67
        for invalid in [Data(bytes.prefix(10)), changed, try Data(contentsOf: other)] {
            try invalid.write(to: first)
            let attempt = fixture.store
            await #expect(throws: Failure.corrupt) { try await attempt.load(fixture.scope) }
            await #expect(throws: Failure.corrupt) { try await attempt.save([window], for: fixture.scope) }
            await #expect(throws: Failure.corrupt) { try await attempt.flush() }
            #expect(try Data(contentsOf: first) == invalid)
        }
        try bytes.write(to: first)
        #expect(try await store.load(fixture.scope) == [window])
    }

    @Test(arguments: ["symlink", "hardlink", "fifo", "directory", "oversize"])
    func refusesUnsafeArchivesWithoutBlockingOrWritingThroughThem(_ kind: String) async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let store = fixture.store
        try await store.save(SavedWindow(), for: fixture.scope)
        try await store.flush()
        let file = try fixture.archive()
        let target = fixture.root.appending(path: "untouched")
        let manager = FileManager.default
        try manager.moveItem(at: file, to: target)
        let original = try Data(contentsOf: target)
        switch kind {
        case "symlink": try manager.createSymbolicLink(at: file, withDestinationURL: target)
        case "hardlink": try manager.linkItem(at: target, to: file)
        case "fifo": try #require(mkfifo(file.path, 0o600) == 0)
        case "directory": try manager.createDirectory(at: file, withIntermediateDirectories: false)
        default:
            try #require(
                manager.createFile(atPath: file.path, contents: nil, attributes: [.posixPermissions: 0o600]))
            let handle = try FileHandle(forWritingTo: file)
            try handle.truncate(atOffset: UInt64(DraftFolder.limit + 1))
            try handle.close()
        }
        let failure: Failure = kind == "oversize" ? .tooLarge : .unsafeStorage
        await #expect(throws: failure) { try await store.load(fixture.scope) }
        await #expect(throws: failure) { try await store.save(SavedWindow(), for: fixture.scope) }
        await #expect(throws: failure) { try await store.flush() }
        #expect(try Data(contentsOf: target) == original)
    }

    @Test func rejectsSymlinksInTheDirectoryChain() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let target = fixture.root.appending(path: "elsewhere")
        let manager = FileManager.default
        try manager.createDirectory(
            at: target, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        try manager.createSymbolicLink(
            at: fixture.directory.deletingLastPathComponent(), withDestinationURL: target)
        await #expect(throws: Failure.unsafeStorage) { try await fixture.store.load(fixture.scope) }
        await #expect(throws: Failure.unsafeStorage) {
            try await fixture.store.save(SavedWindow(), for: fixture.scope)
        }
        #expect(try manager.contentsOfDirectory(atPath: target.path).isEmpty)
    }

    @Test func invalidIdentitiesAndDuplicateWindowsCannotReplaceGoodState() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let store = fixture.store
        let window = SavedWindow()
        try await store.save(window, for: fixture.scope)
        for invalid in [
            DraftScope(deviceID: "server", clientID: "", projectID: "p", accountID: "a"),
            DraftScope(deviceID: "server", clientID: "grant", projectID: " ", accountID: "a"),
            DraftScope(deviceID: "server", clientID: "grant", accountID: "\n"),
        ] {
            await #expect(throws: Failure.invalidInput) { try await store.load(invalid) }
        }
        await #expect(throws: Failure.invalidInput) { try await store.save([window, window], for: fixture.scope) }
        await #expect(throws: Failure.invalidInput) {
            try await store.save(SavedWindow(fresh: SavedDraft(requestID: "")), for: fixture.scope)
        }
        try await store.flush()
        #expect(try await fixture.store.load(fixture.scope) == [window])
    }
}
