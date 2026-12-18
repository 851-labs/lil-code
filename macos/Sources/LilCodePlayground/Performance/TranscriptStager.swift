import CoreGraphics
@preconcurrency import Metal

/// Written once on the rendering worker. Metal retains each immutable strip
/// until its last command buffer has finished reading it.
struct TranscriptTexture: @unchecked Sendable {
    let texture: any MTLTexture
    let ink: UInt64?
}

/// The AppKit and benchmark paths both prepare the texture here, before
/// publishing the matching geometry to the main thread. No AppKit objects
/// or GPU fences are needed to copy the worker's current raster.
final class TranscriptStager: @unchecked Sendable {
    private let device: any MTLDevice
    init(_ device: any MTLDevice) { self.device = device }

    func prepare(_ pixels: UnsafeRawBufferPointer, width: Int, height: Int, stride: Int, line: CGRect?)
        -> TranscriptTexture?
    {
        guard let base = pixels.baseAddress, stride >= width * 4, pixels.count >= height * stride else {
            return nil
        }
        let spec = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .bgra8Unorm, width: width, height: height, mipmapped: false)
        spec.usage = .shaderRead
        spec.storageMode = .shared
        guard let texture = device.makeTexture(descriptor: spec) else { return nil }
        texture.replace(
            region: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0, withBytes: base, bytesPerRow: stride)
        let ink = line.flatMap { fingerprint(pixels, width: width, height: height, bytesPerRow: stride, line: $0) }
        return TranscriptTexture(texture: texture, ink: ink)
    }

    /// Sample the newest actual text pixels. No marker is added to the image.
    private func fingerprint(
        _ pixels: UnsafeRawBufferPointer, width: Int, height: Int, bytesPerRow: Int, line: CGRect
    ) -> UInt64? {
        let bounds = line.integral.intersection(CGRect(x: 0, y: 0, width: width, height: height))
        guard !bounds.isEmpty else { return nil }
        var hash: UInt64 = 14_695_981_039_346_656_037
        for y in stride(from: Int(bounds.minY), to: Int(bounds.maxY), by: 2) {
            let row = bytesPerRow * y
            for x in stride(from: Int(bounds.minX), to: Int(bounds.maxX), by: 2) {
                hash = (hash ^ UInt64(pixels[row + x * 4 + 1])) &* 1_099_511_628_211
            }
        }
        return hash
    }
}
