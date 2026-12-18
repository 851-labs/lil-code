import AppKit
import LilCodeTranscript
@preconcurrency import Metal
@preconcurrency import QuartzCore

enum PresentationError: Error {
    case deviceUnavailable
    case shaderUnavailable
    case resourceUnavailable
}

/// Present the *entire* scrollable transcript. The texture contains the real
/// Core Text glyphs, selections, tools, image and custom blocks in one bitmap.
/// Only texture coordinates change between two worker updates.
private let transcriptShader = """
    #include <metal_stdlib>
    using namespace metal;
    struct Vertex { float4 position [[position]]; float2 uv; };
    vertex Vertex cover(uint i [[vertex_id]]) {
        float2 p = float2(i == 1 ? 2.0f : 0.0f, i == 2 ? 2.0f : 0.0f);
        return {float4(p.x * 2 - 1, 1 - p.y * 2, 0, 1), p};
    }
    fragment float4 content(Vertex v [[stage_in]], texture2d<float> strip [[texture(0)]],
                            constant float2 &bounds [[buffer(0)]]) {
        constexpr sampler s(coord::normalized, filter::linear, address::clamp_to_edge);
        return strip.sample(s, float2(v.uv.x, bounds.x + v.uv.y * bounds.y));
    }
    """

private struct Submission: @unchecked Sendable {
    // Drawable acquisition never blocks AppKit event handling.
    let surface: CAMetalLayer
    let frame: TranscriptFrame
    let staged: TranscriptTexture
    let top: CGFloat
    let index: Int
    let trace: PresentationTrace?
}

private final class TranscriptGPU: @unchecked Sendable {
    let device: any MTLDevice
    private let commands: any MTLCommandQueue
    private let pipeline: any MTLRenderPipelineState
    private let queue = DispatchQueue(label: "playground.transcript.present", qos: .userInteractive)
    private let available = DispatchSemaphore(value: 1)
    let stager: TranscriptStager

    init() throws {
        guard let device = MTLCreateSystemDefaultDevice(), let commands = device.makeCommandQueue()
        else { throw PresentationError.deviceUnavailable }
        self.device = device
        stager = TranscriptStager(device)
        self.commands = commands
        let library = try device.makeLibrary(source: transcriptShader, options: nil)
        let descriptor = MTLRenderPipelineDescriptor()
        descriptor.vertexFunction = library.makeFunction(name: "cover")
        descriptor.fragmentFunction = library.makeFunction(name: "content")
        descriptor.colorAttachments[0].pixelFormat = .bgra8Unorm
        pipeline = try device.makeRenderPipelineState(descriptor: descriptor)
    }

    func send(_ request: Submission) -> Bool {
        guard available.wait(timeout: .now()) == .success else {
            request.trace?.edit(request.index) { $0.skipped = "encoder busy" }
            return false
        }
        queue.async { [self] in
            defer { available.signal() }
            autoreleasepool {
                do { try encode(request) } catch {
                    request.trace?.edit(request.index) { $0.skipped = "encoder error" }
                }
            }
        }
        return true
    }

    private func encode(_ request: Submission) throws {
        let strip = request.frame
        let texture = request.staged.texture
        guard let drawable = request.surface.nextDrawable() else {
            request.trace?.edit(request.index) { $0.skipped = "no drawable" }
            return
        }
        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].texture = drawable.texture
        pass.colorAttachments[0].loadAction = .dontCare
        pass.colorAttachments[0].storeAction = .store
        guard let command = commands.makeCommandBuffer(),
            let encoder = command.makeRenderCommandEncoder(descriptor: pass)
        else { throw PresentationError.resourceUnavailable }
        let pixels = CGFloat(texture.height)
        var region = SIMD2<Float>(
            Float((request.top - strip.origin) * strip.scale / pixels),
            Float(drawable.texture.height) / Float(pixels))
        encoder.setRenderPipelineState(pipeline)
        encoder.setFragmentTexture(texture, index: 0)
        encoder.setFragmentBytes(&region, length: MemoryLayout.size(ofValue: region), index: 0)
        encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
        encoder.endEncoding()
        if let trace = request.trace {
            let index = request.index
            drawable.addPresentedHandler { drawable in
                trace.presented(index, time: drawable.presentedTime)
            }
            command.addCompletedHandler { command in
                trace.edit(index) { item in
                    item.gpuMS = (command.gpuEndTime - command.gpuStartTime) * 1000
                    item.gpuError = command.status == .error
                }
            }
            trace.edit(index) {
                $0.surfaceWidthPixels = drawable.texture.width
                $0.surfaceHeightPixels = drawable.texture.height
            }
            trace.committed(index, ink: request.staged.ink)
        }
        // A Metal command retains its texture, but our pool also needs the
        // storage lease until the last sample has completed on the GPU.
        if let lease = request.staged.lease {
            command.addCompletedHandler { _ in withExtendedLifetime(lease) {} }
        }
        command.present(drawable)
        command.commit()
    }
    func drain() { queue.sync {} }
}

/// Shared by the interactive gallery and the opt-in measurement. The optional
/// trace observes the same display callback and Metal drawable in both modes.
@MainActor final class TranscriptPresenter: NSObject {
    let surface = CAMetalLayer()
    private let gpu: TranscriptGPU
    private var link: CADisplayLink!
    private weak var canvas: TranscriptCanvas?
    private var motion = ScrollMotion()
    var stager: TranscriptStager { gpu.stager }
    private var manual: CGFloat = 0
    private var stopped = false
    private var dirty = true
    private struct Pulse {
        let entry: Double
        let target: Double
        var scheduled: Double
    }
    private var pending: Pulse?
    private var rate: Float = 0
    var trace: PresentationTrace?
    var automatic: Bool { motion.epoch != nil }

    init(canvas: TranscriptCanvas) throws {
        self.canvas = canvas
        gpu = try TranscriptGPU()
        surface.device = gpu.device
        surface.pixelFormat = .bgra8Unorm
        surface.colorspace = CGColorSpace(name: CGColorSpace.sRGB)
        surface.isOpaque = true
        surface.framebufferOnly = true
        surface.displaySyncEnabled = true
        surface.presentsWithTransaction = false
        surface.maximumDrawableCount = 2
        super.init()
        link = canvas.displayLink(target: self, selector: #selector(tick(_:)))
        link.isPaused = true
        canvas.layer?.insertSublayer(surface, at: 0)
        resize()
        link.add(to: .main, forMode: .common)
    }

    /// Keep the backing at the largest recent height across composer wraps.
    /// The canvas still changes height on every wrap. Clip from the bottom
    /// instead of stretching text or draining the drawable queue to resize it.
    static func backingSize(viewport: CGSize, scale: CGFloat, previous: CGSize) -> CGSize {
        let width = ceil(viewport.width * scale)
        var height = ceil(viewport.height * scale)
        if previous.width == width, previous.height >= height, previous.height - height <= 128 * scale {
            height = previous.height
        }
        return CGSize(width: width, height: height)
    }

    func resize() {
        guard let canvas, let screen = canvas.window?.screen, canvas.bounds.width > 0, canvas.bounds.height > 0
        else { return }
        let scale = screen.backingScaleFactor
        let backing = Self.backingSize(viewport: canvas.bounds.size, scale: scale, previous: surface.drawableSize)
        if surface.drawableSize != backing || surface.contentsScale != scale {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            surface.frame = CGRect(x: 0, y: 0, width: backing.width / scale, height: backing.height / scale)
            surface.contentsScale = scale
            surface.drawableSize = backing
            CATransaction.commit()
        }
        let newRate = Float(max(1, min(120, screen.maximumFramesPerSecond)))
        if rate != newRate {
            link.preferredFrameRateRange = CAFrameRateRange(minimum: newRate, maximum: newRate, preferred: newRate)
            rate = newRate
        }
        request(manual)
    }

    func setAutomatic(_ enabled: Bool, epoch: Double = CACurrentMediaTime()) {
        motion = ScrollMotion()
        motion.epoch = enabled ? epoch : nil
        request(manual)
    }

    func request(_ top: CGFloat) {
        manual = top
        dirty = true
        if link.isPaused { link.isPaused = false }
    }

    @objc private func tick(_ link: CADisplayLink) {
        let entry = CACurrentMediaTime()
        if let pending { sample(pending) }
        guard dirty || automatic, canvas?.prepared?.texture != nil else {
            link.isPaused = true
            return
        }
        let target = link.targetTimestamp
        var pulse = Pulse(entry: entry, target: target, scheduled: entry)
        // Sample once in this refresh, after the renderer has had time to
        // deliver fresher text. Leave at least half a refresh for submission.
        let delay = min(0.004, (target - entry) * 0.5)
        if delay < 0.0005 {
            sample(pulse)
            return
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
            guard let self, let pending, pending.entry == entry else { return }
            self.sample(pending)
        }
        pulse.scheduled = CACurrentMediaTime()
        pending = pulse
    }

    private func sample(_ pulse: Pulse) {
        let sampled = CACurrentMediaTime()
        pending = nil
        guard !stopped, let canvas, let window = canvas.window, let value = canvas.prepared,
            let staged = value.texture
        else { return }
        dirty = false
        let target = pulse.target
        let position = motion.position(
            frame: value.frame, manual: manual, target: target, clipHeight: canvas.bounds.height)
        canvas.didPresent(at: position)
        let index =
            trace?.begin(
                value, top: position, viewport: canvas.bounds.size, callback: pulse.entry, target: target,
                visible: window.occlusionState.contains(.visible)) ?? 0
        dirty = !gpu.send(
            Submission(
                surface: surface, frame: value.frame, staged: staged, top: position, index: index, trace: trace))
        trace?.edit(index) {
            $0.scheduled = pulse.scheduled
            $0.sampled = sampled
            $0.mainEnd = CACurrentMediaTime()
        }
    }

    func stop() {
        guard !stopped else { return }
        stopped = true
        pending = nil
        link.invalidate()
        surface.removeFromSuperlayer()
    }
    func drain() { gpu.drain() }
}
