import AVFoundation
import AppKit
import MarkdownBlocks
import MisoMacUI

@MainActor private final class SpeechCompletion: NSObject, AVSpeechSynthesizerDelegate {
    var completed: (ObjectIdentifier) -> Void = { _ in }
    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance)
    {
        let id = ObjectIdentifier(synthesizer)
        Task { @MainActor [weak self] in self?.completed(id) }
    }
}

final class AnswerActions: Surface {
    private let completion = SpeechCompletion()
    let copy = TranscriptButton("doc.on.doc", "Copy answer")
    private let speak = TranscriptButton("speaker.wave.2", "Read aloud")
    private let more = TranscriptButton("ellipsis", "More actions")
    private var speech: AVSpeechSynthesizer?
    private var showingMenu = false
    private(set) var source = ""

    init() {
        super.init()
        copy.invoke = { [weak self] in
            guard let self else { return }
            copy.copyText(source, name: "Copy answer")
        }
        speak.invoke = { [weak self] in self?.read() }
        more.invoke = { [weak self] in self?.menuForAnswer() }
        add(copy, speak, more)
    }
    required init?(coder: NSCoder) { nil }

    func show(_ value: String, stopped: Bool) {
        source = value
        if stopped { stop() }
        speak.isHidden = stopped
        needsLayout = true
    }

    override func viewWillMove(toSuperview newSuperview: NSView?) {
        if newSuperview == nil { stop() }
        super.viewWillMove(toSuperview: newSuperview)
    }

    func prepareForReuse() -> Bool {
        guard speech == nil, !showingMenu, copy.icon == "doc.on.doc",
            ![copy, speak, more].contains(where: { $0.isHighlighted || window?.firstResponder === $0 })
        else { return false }
        source = ""
        return true
    }

    private func menuForAnswer() {
        showingMenu = true
        defer { showingMenu = false }
        let menu = NSMenu()
        for (title, action) in [
            ("Copy as plain text", #selector(plain)), ("Copy as Markdown", #selector(markdown)),
        ] {
            menu.addItem(withTitle: title, action: action, keyEquivalent: "").target = self
        }
        menu.popUp(positioning: nil, at: NSPoint(x: 0, y: more.bounds.height), in: more)
    }

    @objc private func plain() { copy.copyText(MarkdownParser.parse(source).text, name: "Copy answer") }
    @objc private func markdown() { copy.invoke() }

    private func read() {
        if speech != nil {
            stop()
            return
        }
        let voice = AVSpeechSynthesizer()
        speech = voice
        completion.completed = { [weak self] id in
            guard let self, let speech, id == ObjectIdentifier(speech) else { return }
            stop()
        }
        voice.delegate = completion
        speak.setIcon("stop", "Stop reading")
        voice.speak(AVSpeechUtterance(string: MarkdownParser.parse(source).text))
    }

    private func stop() {
        guard let voice = speech else { return }
        speech = nil
        voice.delegate = nil
        voice.stopSpeaking(at: .immediate)
        speak.setIcon("speaker.wave.2", "Read aloud")
    }

    override func layout() {
        super.layout()
        copy.place(-4, 0, 26, 26)
        speak.place(24, 0, 26, 26)
        more.place(speak.isHidden ? 24 : 52, 0, 26, 26)
    }
}
