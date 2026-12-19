import AVFoundation
import AppKit
import LilCodeUI
import MarkdownBlocks

/// The timer is local to the floating status pill. It never invalidates
/// the transcript or modifies the stored timestamps.
final class WorkingPill: Surface {
    private let pill = NSBox()
    private let infinity = NSImageView()
    private let title = label("Working", 13)
    let elapsed = label("", 13, .secondaryLabelColor)
    private var started: Date?
    private var ticker: Task<Void, Never>?

    init() {
        super.init()
        isHidden = true
        pill.boxType = .custom
        pill.titlePosition = .noTitle
        pill.fillColor = .textBackgroundColor
        pill.borderWidth = 1
        pill.cornerRadius = 17
        pill.borderColor = .separatorColor
        infinity.image = NSImage(systemSymbolName: "infinity", accessibilityDescription: nil)
        infinity.contentTintColor = .systemPurple
        infinity.setAccessibilityElement(false)
        elapsed.font = .monospacedDigitSystemFont(ofSize: 13, weight: .regular)
        add(pill, infinity, title, elapsed)
    }
    required init?(coder: NSCoder) { nil }

    deinit { ticker?.cancel() }

    func show(running: Bool, record: TurnRecord?) {
        let start = running ? record?.started : nil
        isHidden = !running
        if started != start {
            started = start
            restart()
        }
        update(seconds: start.map { Int(Date().timeIntervalSince($0)) } ?? record?.elapsed)
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        restart()
    }

    private func restart() {
        ticker?.cancel()
        ticker = nil
        guard window != nil, let started else { return }
        ticker = Task { [weak self] in
            while !Task.isCancelled {
                self?.update(seconds: Int(Date().timeIntervalSince(started)))
                do { try await Task.sleep(for: .seconds(1)) } catch { return }
            }
        }
    }

    func update(seconds: Int?) {
        let value = seconds.map(TurnRecord.duration) ?? ""
        guard elapsed.stringValue != value else { return }
        elapsed.stringValue = value
        needsLayout = true
    }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func layout() {
        super.layout()
        let duration = elapsed.stringValue.isEmpty ? 0 : elapsed.intrinsicContentSize.width + 8
        let w = min(bounds.width, 54 + title.intrinsicContentSize.width + duration)
        let x = (bounds.width - w) / 2
        pill.place(x, 0, w, 34)
        infinity.place(x + 12, 9, 17, 16)
        title.place(x + 34, 8, title.intrinsicContentSize.width + 8, 18)
        elapsed.place(title.frame.maxX + 1, 8, duration, 18)
    }
}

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

    private func menuForAnswer() {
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
