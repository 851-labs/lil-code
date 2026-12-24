import AppKit
import CryptoKit
import DependenciesTestSupport
import Testing

@testable import LilCodeClient
@testable import Pixelbook

@MainActor struct ReadingFixtureTests {
    @Test func preserveInputBytesFromTheMacComparison() throws {
        for (scenario, count, digest) in [
            (ReadingCase.chat, 360, "8fb565331281"), (.history, 10000, "54508945a4de"),
            (.mixed, 2, "43a3dcd1ca4e"), (.code, 2, "2c6a8ef5f3f1"), (.markdown, 2, "9488cb568e99"),
            (.fences, 2, "3ade030ca9bf"),
        ] {
            let input = ReadingInput(scenario)
            #expect(input.turns.count * 2 == count)
            var hash = SHA256()
            for turn in input.turns {
                for item in [turn.prompt, turn.reply] {
                    hash.update(data: Data(item.utf8))
                    hash.update(data: Data([0]))
                }
            }
            #expect(hash.finalize().prefix(6).map { String(format: "%02x", $0) }.joined() == digest)
        }
        #expect(ReadingInput(.prose).turns[0].reply.utf8.count == 75776)
        #expect(ReadingInput(.paragraph).turns[0].reply.utf8.count == 1_048_576)
        #expect(ReadingInput(.longLine).turns[0].reply.split(separator: "\n")[1].utf8.count == 65536)
    }

    @Test func streamPacketsReassembleExactly() throws {
        for key in [ReadingCase.live, .cancel, .soak] {
            let input = ReadingInput(key)
            let count = key.streamSeconds * 20
            #expect(input.stream.count == count * 64)
            #expect(String(data: input.stream.prefix(64), encoding: .utf8) == nil)
            let text = (0..<count).map { input.chunk($0) }.joined()
            #expect(Data(text.utf8) == input.stream)
            #expect(text.contains("🚀"))
            #expect(text.contains("[note]:") == (key != .cancel))
        }
    }

    @Test func stopCutsOffTheSameLiveReplyBeforeTheLateReference() {
        let completed = ReadingInput(.live)
        let partial = ReadingInput(.cancel)
        #expect(partial.stream.count == 25 * 20 * 64)
        #expect(partial.stream == completed.stream.prefix(partial.stream.count))
        #expect(partial.chunk(499) == completed.chunk(499))
        #expect(!String(decoding: partial.stream, as: UTF8.self).contains("All tests passed."))
    }

    @Test(.dependency(\.uuid, .incrementing)) func conversationUsesRealClientAndPreservesTheReader() async throws {
        _ = NSApplication.shared
        let input = ReadingInput(.chat)
        let playback = TranscriptPlayback(input.turns)
        defer { playback.window.close() }
        #expect(playback.window.contentView is Content)
        #expect(playback.lastReplyReady)
        #expect(playback.following)
        #expect(!playback.inspect().blank)
        playback.jumpToMiddle()
        let saved = playback.inspect().first
        #expect(saved == 180)
        #expect(playback.visibleReplyStarts[181]?.hasPrefix("Change 90 fixes ") == true)
        #expect(playback.mounted < 25)
        playback.select(false)
        playback.select(true)
        #expect(playback.inspect().first == saved)
        #expect(!playback.lastReplyReady)
        playback.latest()
        playback.closeThread()
        playback.select(true)
        #expect(playback.following)
        #expect(playback.lastReplyReady)
        playback.latest()
        playback.beginReply()
        playback.append("**Hello** 👋")
        for _ in 0..<50 {
            if playback.answer == "**Hello** 👋" { break }
            try await Task.sleep(for: .milliseconds(5))
        }
        playback.finish(cancel: true)
        #expect(playback.answer == "**Hello** 👋")
        #expect(playback.settled)
    }

    @Test func toolsUseTheSameHeadersAndStripsAsTheGallery() throws {
        _ = NSApplication.shared
        let playback = TranscriptPlayback([], tools: true)
        defer { playback.window.close() }
        var previous: Data?
        for action in TranscriptPlayback.Action.allCases {
            let valid = playback.perform(action)
            try #require(valid, "Failed at \(action.rawValue)")
            if [.pan48, .images48, .pan15, .images15].contains(action) {
                let images =
                    action == .pan48 || action == .images48 ? SampleImages.landscapes : SampleImages.windows
                let id = try #require(images.last?.id)
                let sample = try #require(playback.transcript.assets.images[id]?()?.tiffRepresentation)
                if action == .pan48 || action == .pan15 {
                    previous = sample
                } else {
                    #expect(previous == sample)
                }
            }
        }
    }
}
