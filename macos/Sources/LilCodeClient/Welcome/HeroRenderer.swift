import AppKit
import Metal
import QuartzCore

struct HeroFrame: Sendable, Equatable {
    static let duration: Float = 4.2
    let seconds: Float
    let caret: Float
    let dark: Bool
}

struct HeroArtwork: Sendable {
    let renderer: HeroRenderer
    let light: CGImage
    let dark: CGImage

    // Metal library compilation and the two blocking readbacks never run on AppKit's queue.
    static let preparation = Task.detached(priority: .userInitiated) {
        let renderer = try HeroRenderer()
        func poster(_ dark: Bool) throws -> CGImage {
            try renderer.image(
                width: 1000, height: 332, frame: HeroFrame(seconds: HeroFrame.duration, caret: 0, dark: dark))
        }
        return try HeroArtwork(renderer: renderer, light: poster(false), dark: poster(true))
    }
}

extension WelcomeView {
    static var prepared: HeroArtwork?

    package static var hasPreparedArtwork: Bool { prepared != nil }

    package static func prepareArtwork() async throws {
        guard prepared == nil else { return }
        prepared = try await HeroArtwork.preparation.value
    }

    package static func sampleHero(
        width: Int = 1000, height: Int = 332, seconds: Float, caret: Float = 0, dark: Bool
    ) async throws -> CGImage {
        let artwork = try await HeroArtwork.preparation.value
        let frame = HeroFrame(seconds: seconds, caret: caret, dark: dark)
        return try await Task.detached {
            try artwork.renderer.image(width: width, height: height, frame: frame)
        }.value
    }
}

/// Only immutable Metal objects are shared. Each command owns its pass, parameters and target.
final class HeroRenderer: Sendable {
    enum Failure: Error { case unavailable, resource, render }

    let device: any MTLDevice
    private let commands: any MTLCommandQueue
    private let pipeline: any MTLRenderPipelineState

    fileprivate init() throws {
        guard let device = MTLCreateSystemDefaultDevice(), let commands = device.makeCommandQueue() else {
            throw Failure.unavailable
        }
        self.device = device
        self.commands = commands
        let library = try device.makeLibrary(source: HeroScene.source, options: nil)
        let descriptor = MTLRenderPipelineDescriptor()
        descriptor.vertexFunction = library.makeFunction(name: "heroVertex")
        descriptor.fragmentFunction = library.makeFunction(name: "heroFragment")
        descriptor.colorAttachments[0].pixelFormat = .bgra8Unorm
        pipeline = try device.makeRenderPipelineState(descriptor: descriptor)
    }

    func encode(_ frame: HeroFrame, into target: any MTLTexture) throws -> any MTLCommandBuffer {
        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].texture = target
        pass.colorAttachments[0].loadAction = .dontCare
        pass.colorAttachments[0].storeAction = .store
        guard let command = commands.makeCommandBuffer(),
            let encoder = command.makeRenderCommandEncoder(descriptor: pass)
        else { throw Failure.resource }
        var parameters = SIMD4<Float>(Float(target.width), Float(target.height), frame.seconds, frame.caret)
        var dark: Float = frame.dark ? 1 : 0
        encoder.setRenderPipelineState(pipeline)
        encoder.setFragmentBytes(&parameters, length: MemoryLayout.size(ofValue: parameters), index: 0)
        encoder.setFragmentBytes(&dark, length: MemoryLayout.size(ofValue: dark), index: 1)
        encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
        encoder.endEncoding()
        return command
    }

    fileprivate func image(width: Int, height: Int, frame: HeroFrame) throws -> CGImage {
        guard (1...4096).contains(width), (1...4096).contains(height) else { throw Failure.resource }
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .bgra8Unorm, width: width, height: height, mipmapped: false)
        descriptor.usage = .renderTarget
        descriptor.storageMode = device.hasUnifiedMemory ? .shared : .managed
        guard let texture = device.makeTexture(descriptor: descriptor) else { throw Failure.resource }
        let command = try encode(frame, into: texture)
        if !device.hasUnifiedMemory {
            guard let blit = command.makeBlitCommandEncoder() else { throw Failure.resource }
            blit.synchronize(resource: texture)
            blit.endEncoding()
        }
        command.commit()
        command.waitUntilCompleted()
        guard command.status == .completed else { throw command.error ?? Failure.render }
        let stride = width * 4
        var pixels = Data(count: stride * height)
        pixels.withUnsafeMutableBytes { bytes in
            texture.getBytes(
                bytes.baseAddress!, bytesPerRow: stride, from: MTLRegionMake2D(0, 0, width, height),
                mipmapLevel: 0)
        }
        let alpha = CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue)
        guard let provider = CGDataProvider(data: pixels as CFData),
            let space = CGColorSpace(name: CGColorSpace.sRGB),
            let image = CGImage(
                width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: stride,
                space: space, bitmapInfo: [.byteOrder32Little, alpha], provider: provider, decode: nil,
                shouldInterpolate: true, intent: .defaultIntent)
        else { throw Failure.resource }
        return image
    }
}
