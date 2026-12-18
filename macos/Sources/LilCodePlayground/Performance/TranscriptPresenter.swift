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

final class TranscriptGPU: @unchecked Sendable {
    let device: any MTLDevice
    private let commands: any MTLCommandQueue
    private let pipeline: any MTLRenderPipelineState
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

    func encode(
        _ strip: TranscriptFrame, texture staged: TranscriptTexture, top: CGFloat,
        drawable: CAMetalDrawable, trace: PresentationTrace?, index: Int
    ) throws {
        let texture = staged.texture
        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].texture = drawable.texture
        pass.colorAttachments[0].loadAction = .dontCare
        pass.colorAttachments[0].storeAction = .store
        guard let command = commands.makeCommandBuffer(),
            let encoder = command.makeRenderCommandEncoder(descriptor: pass)
        else { throw PresentationError.resourceUnavailable }
        let pixels = CGFloat(texture.height)
        var region = SIMD2<Float>(
            Float((top - strip.origin) * strip.scale / pixels),
            Float(drawable.texture.height) / Float(pixels))
        encoder.setRenderPipelineState(pipeline)
        encoder.setFragmentTexture(texture, index: 0)
        encoder.setFragmentBytes(&region, length: MemoryLayout.size(ofValue: region), index: 0)
        encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
        encoder.endEncoding()
        if let trace {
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
            trace.committed(index, ink: staged.ink)
        }
        // A Metal command retains its texture, but our pool also needs the
        // storage lease until the last sample has completed on the GPU.
        if let lease = staged.lease {
            command.addCompletedHandler { _ in withExtendedLifetime(lease) {} }
        }
        command.present(drawable)
        command.commit()
    }
}

/// The gallery and the measured run use the same canvas, clock and drawable.
@MainActor final class TranscriptPresenter: NSObject {
    private let clock: TranscriptClock
    var surface: CAMetalLayer { clock.surface }
    private weak var canvas: TranscriptCanvas?
    var stager: TranscriptStager { clock.gpu.stager }
    private var manual: CGFloat = 0
    private var stopped = false
    private var rate: Float = 0
    var trace: PresentationTrace? { didSet { request(manual) } }
    private(set) var automatic = false
    var top: CGFloat? { clock.top }

    init(canvas: TranscriptCanvas) throws {
        self.canvas = canvas
        clock = try TranscriptClock(canvas: canvas)
        super.init()
        canvas.layer?.insertSublayer(surface, at: 0)
        NotificationCenter.default.addObserver(
            self, selector: #selector(visibilityChanged),
            name: NSWindow.didChangeOcclusionStateNotification, object: canvas.window)
        resize()
    }

    @objc private func visibilityChanged() { request(manual) }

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
            clock.rate(newRate)
            rate = newRate
        }
        request(manual)
    }

    func setAutomatic(_ enabled: Bool, epoch: Double = CACurrentMediaTime()) {
        automatic = enabled
        clock.setMotion(epoch: enabled ? epoch : nil)
        request(manual)
    }

    func request(_ top: CGFloat) {
        manual = top
        guard !stopped, let canvas, let window = canvas.window, let value = canvas.prepared, value.texture != nil
        else { return }
        clock.request(
            TranscriptClock.Scene(
                value: value, viewport: canvas.bounds.size, manualTop: top,
                visible: window.occlusionState.contains(.visible), trace: trace))
    }

    func stop() {
        guard !stopped else { return }
        stopped = true
        NotificationCenter.default.removeObserver(self)
        clock.stop()
        surface.removeFromSuperlayer()
    }
    func drain() { clock.drain() }
}
