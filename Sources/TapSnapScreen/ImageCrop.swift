import CoreGraphics
import Foundation
import TapSnapCore

/// 像素级裁剪。
///
/// 屏幕坐标以磅（point）为单位，`CGImage` 以像素为单位；两者相差一个 `scale`。
/// 截图链路上几乎所有坐标换算最后都要落到这里。
public enum ImageCrop {
    /// 从底部连续数完全透明或不透明纯白的像素行；整张空白时保留原图。
    public static func blankBottomRows(in image: CGImage) -> Int {
        // Keep integer RGB16 samples at their native precision. HDR/float samples
        // may be outside the SDR white range; leave that content intact.
        let deep = image.bitsPerComponent > 8
        guard !image.bitmapInfo.contains(.floatComponents), !deep || (image.bitsPerComponent <= 16 && image.colorSpace?.model == .rgb) else { return 0 }
        let stride = image.width * (deep ? 8 : 4)
        let tileHeight = min(image.height, max(1, 262_144 / stride))
        let space = image.colorSpace.flatMap { $0.model == .rgb ? $0 : nil } ?? CGColorSpaceCreateDeviceRGB()
        let info = deep ? CGBitmapInfo.byteOrder16Little.rawValue | CGImageAlphaInfo.premultipliedLast.rawValue
                        : CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.premultipliedFirst.rawValue
        guard let context = CGContext(data: nil, width: image.width, height: tileHeight, bitsPerComponent: deep ? 16 : 8,
                                      bytesPerRow: stride, space: space, bitmapInfo: info),
              let data = context.data else { return 0 }
        context.setBlendMode(.copy)
        context.interpolationQuality = .none
        var end = image.height
        while end > 0 {
            let rows = min(tileHeight, end)
            guard let tile = image.cropping(to: CGRect(x: 0, y: end - rows, width: image.width, height: rows)) else { return 0 }
            // Upper-align the final partial tile so its first row is at byte zero.
            context.draw(tile, in: CGRect(x: 0, y: tileHeight - rows, width: image.width, height: rows))
            for row in (0..<rows).reversed() {
                let indices = row * image.width..<(row + 1) * image.width
                let colored: Bool
                if deep {
                    let pixels = data.assumingMemoryBound(to: UInt64.self)
                    colored = indices.contains { pixels[$0] != .max && pixels[$0] >> 48 != 0 }
                } else {
                    let pixels = data.assumingMemoryBound(to: UInt32.self)
                    colored = indices.contains { pixels[$0] != .max && pixels[$0] >> 24 != 0 }
                }
                if colored { return image.height - (end - rows + row + 1) }
            }
            end -= rows
        }
        return 0
    }

    /// 从整屏图里裁出 `rect`（相对于该屏幕左上角的磅坐标）。
    public static func crop(_ image: CGImage, to rect: CGRect, scale: CGFloat) -> CGImage? {
        guard scale > 0 else { return nil }

        let scaled = CGRect(
            x: (rect.minX * scale).rounded(.down),
            y: (rect.minY * scale).rounded(.down),
            width: (rect.width * scale).rounded(.down),
            height: (rect.height * scale).rounded(.down)
        )
        let bounds = CGRect(x: 0, y: 0, width: image.width, height: image.height)
        let pixelRect = scaled.intersection(bounds)

        guard !pixelRect.isEmpty else { return nil }
        return image.cropping(to: pixelRect)
    }
}
