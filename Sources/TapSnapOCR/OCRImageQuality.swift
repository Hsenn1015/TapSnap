import CoreGraphics
import CoreImage
import Foundation

/// Select at most one additional input for a patch. Work in source pixels:
/// measuring edges on a thumbnail would make small, sharp text look blurred.
struct OCRImageQuality {
    enum Retry: Equatable {
        case contrast(Int, Int)
        case sharpen
        case denoise
        case smooth
        case enlarge
        // Tighter glyph proportions help Vision distinguish brackets from vertical strokes.
        case code
    }

    let retry: Retry?
    private let gray: CGContext
    private static let context = CIContext(options: [.workingColorSpace: NSNull(), .cacheIntermediates: false])

    init?(_ image: CGImage, weak: Bool) {
        let w = image.width, h = image.height
        guard w >= 3, h > 0, max(w, h) <= 1400,
              let space = CGColorSpace(name: CGColorSpace.genericGrayGamma2_2),
              let c = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w,
                                space: space, bitmapInfo: CGImageAlphaInfo.none.rawValue),
              let p = c.data?.assumingMemoryBound(to: UInt8.self) else { return nil }
        c.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        gray = c
        var hist = [Int](repeating: 0, count: 256)
        var samples = 0, variation = 0, curvature = 0, edges = 0, changes = 0, strongEdges = 0
        var faintRows = 0, faintLow = 255, faintHigh = 0
        for y in stride(from: 0, to: h, by: max(1, h / 180)) {
            var rowLow = 255, rowHigh = 0, strokes = 0
            for x in stride(from: 0, to: w - 2, by: max(1, w / 240)) {
                let i = y * w + x
                let b = Int(p[i + 1]), left = b - Int(p[i]), right = Int(p[i + 2]) - b
                hist[b] += 1
                samples += 1
                rowLow = min(rowLow, b)
                rowHigh = max(rowHigh, b)
                if abs(left) > 4 { changes += 1 }
                if abs(left) >= 10 { strokes += 1 }
                if max(abs(left), abs(right)) >= 16 {
                    edges += 1
                    if max(abs(left), abs(right)) >= 130 { strongEdges += 1 }
                    variation += abs(left) + abs(right)
                    curvature += abs(right - left)
                }
            }
            // A crisp header can hide a low-contrast body in the global histogram.
            if strokes >= 8 && (16...64).contains(rowHigh - rowLow) {
                faintRows += 1
                faintLow = min(faintLow, rowLow)
                faintHigh = max(faintHigh, rowHigh)
            }
        }
        // Trim outliers so a handful of isolated pixels don't set the contrast.
        func percentile(_ rank: Int) -> Int {
            var sum = 0
            for (i, count) in hist.enumerated() {
                sum += count
                if sum >= rank { return i }
            }
            return 255
        }
        let lo = percentile((samples + 999) / 1000)
        let hi = percentile((samples * 999 + 999) / 1000)
        if (10...64).contains(hi - lo), changes >= 12 {
            retry = .contrast(lo, hi)
        } else if weak && edges >= 20 && curvature * 100 < variation * 35 {
            // Broad smooth transitions, unlike the abrupt steps of JPEG artifacts.
            retry = .sharpen
        } else if weak && changes * 2 > samples {
            retry = .denoise
        } else if weak && edges >= 40 && strongEdges * 12 < edges && hi - lo > 80 {
            // Resampled lettering has many small steps but few crisp transitions.
            retry = .smooth
        } else if hi - lo > 100 && faintRows >= 8 && faintHigh - faintLow <= 64 && hist.max()! > samples / 2 {
            retry = .contrast(faintLow, faintHigh)
        } else if weak && edges >= 20 && (hi - lo < 205 || curvature * 3 < variation * 2) {
            retry = .enlarge
        } else {
            retry = nil
        }
    }

    func enhanced(_ image: CGImage, using strategy: Retry) -> CGImage? {
        if case let .contrast(low, high) = strategy {
            guard let pixels = gray.data?.assumingMemoryBound(to: UInt8.self) else { return nil }
            let span = high - low
            let table = (0...255).map { UInt8(clamping: (($0 - low) * 255 + span / 2) / span) }
            for i in 0..<(gray.width * gray.height) { pixels[i] = table[Int(pixels[i])] }
            return gray.makeImage()
        }
        return Self.upscaled(image, using: strategy)
    }

    static func upscaled(_ image: CGImage, using strategy: Retry) -> CGImage? {
        let source = CIImage(cgImage: image)
        var input = source.clampedToExtent()
        if strategy == .sharpen {
            input = input.applyingFilter("CIUnsharpMask", parameters: [kCIInputRadiusKey: 1.5, kCIInputIntensityKey: 2.7])
        } else if strategy == .smooth {
            input = input.applyingGaussianBlur(sigma: 0.6)
        } else if strategy == .denoise {
            input = input.applyingFilter("CINoiseReduction", parameters: ["inputNoiseLevel": 0.04, "inputSharpness": 0.4])
        }
        let scaled = input.cropped(to: source.extent).applyingFilter("CILanczosScaleTransform",
            parameters: [kCIInputScaleKey: 2, kCIInputAspectRatioKey: strategy == .code ? 0.75 : 1])
        return Self.context.createCGImage(scaled, from: scaled.extent, format: .RGBA8, colorSpace: CGColorSpace(name: CGColorSpace.sRGB))
    }
}
