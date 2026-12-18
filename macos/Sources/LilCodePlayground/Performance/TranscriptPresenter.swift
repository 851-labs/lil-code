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
    // Accessed only by queue. A newer image never mutates a texture that
    // may still be referenced by an earlier command buffer.
    private var previous: CGImage?
    private var texture: (any MTLTexture)?
    private var ink: UInt64?

    init() throws {
        guard let device = MTLCreateSystemDefaultDevice(), let commands = device.makeCommandQueue()
        else { throw PresentationError.deviceUnavailable }
        self.device = device
        self.commands = commands
        let library = try device.makeLibrary(source: transcriptShader, options: nil)
        let descriptor = MTLRenderPipelineDescriptor()
        descriptor.vertexFunction = library.makeFunction(name: "cover")
        descriptor.fragmentFunction = library.makeFunction(name: "content")
        descriptor.colorAttachments[0].pixelFormat = .bgra8Unorm
        pipeline = try device.makeRenderPipelineState(descriptor: descriptor)
    }

    private func upload(_ frame: TranscriptFrame, sampling: Bool) throws -> any MTLTexture {
        let image = frame.image
        if previous === image, let texture { return texture }
        let spec = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .bgra8Unorm, width: image.width, height: image.height, mipmapped: false)
        spec.usage = .shaderRead
        spec.storageMode = .shared
        guard let texture = device.makeTexture(descriptor: spec), let data = image.dataProvider?.data,
            let bytes = CFDataGetBytePtr(data), CFDataGetLength(data) >= image.height * image.bytesPerRow
        else { throw PresentationError.resourceUnavailable }
        texture.replace(
            region: MTLRegionMake2D(0, 0, image.width, image.height), mipmapLevel: 0,
            withBytes: bytes, bytesPerRow: image.bytesPerRow)
        ink = nil
        if sampling, let rect = frame.liveInk {
            let top = max(0, Int((rect.minY - frame.origin) * frame.scale))
            let bottom = min(image.height, Int((rect.maxY - frame.origin) * frame.scale))
            let x = max(0, Int(rect.minX * frame.scale))
            let end = min(image.width, Int(ceil(rect.maxX * frame.scale)))
            if top < bottom && x < end {
                // Fingerprint pixels from the line actually submitted. Nothing
                // is drawn on top of the transcript to obtain measurements.
                var hash: UInt64 = 14_695_981_039_346_656_037
                for y in stride(from: top, to: bottom, by: 2) {
                    let row = bytes + image.bytesPerRow * y
                    for column in stride(from: x, to: end, by: 2) {
                        hash = (hash ^ UInt64(row[column * 4 + 1])) &* 1_099_511_628_211
                    }
                }
                ink = hash
            }
        }
        previous = image
        self.texture = texture
        return texture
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
        let texture = try upload(strip, sampling: request.trace != nil)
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
            Float(strip.viewport.height * strip.scale / pixels))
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
            trace.committed(index, ink: ink)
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
    private var manual: CGFloat = 0
    private var stopped = false
    private var dirty = true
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

    func resize() {
        guard let canvas, let screen = canvas.window?.screen, canvas.bounds.width > 0, canvas.bounds.height > 0
        else { return }
        let scale = screen.backingScaleFactor
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        surface.frame = canvas.bounds
        surface.contentsScale = scale
        surface.drawableSize = CGSize(
            width: ceil(canvas.bounds.width * scale), height: ceil(canvas.bounds.height * scale))
        CATransaction.commit()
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
        guard let canvas, let window = canvas.window, let value = canvas.prepared else {
            link.isPaused = true
            return
        }
        if !dirty && !automatic {
            link.isPaused = true
            return
        }
        dirty = false
        let target = link.targetTimestamp
        let position = motion.position(frame: value.frame, manual: manual, target: target)
        canvas.didPresent(at: position)
        let index =
            trace?.begin(
                value, top: position, callback: entry, target: target,
                visible: window.occlusionState.contains(.visible)) ?? 0
        dirty = !gpu.send(
            Submission(surface: surface, frame: value.frame, top: position, index: index, trace: trace))
        trace?.edit(index) { $0.mainEnd = CACurrentMediaTime() }
    }

    func stop() {
        guard !stopped else { return }
        stopped = true
        link.invalidate()
        surface.removeFromSuperlayer()
    }
    func drain() { gpu.drain() }
}
