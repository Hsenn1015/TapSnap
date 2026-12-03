import CoreGraphics
import CoreText
import Foundation

public enum PrivacyMaskStyle: String, CaseIterable, Codable, Hashable, Sendable {
    case frosted, mosaic, halftone, stripes, wave, graphite, erase, mist, solid

    public var title: String {
        switch self {
        case .frosted: return "液态磨砂"
        case .mosaic: return "极光像素砖"
        case .halftone: return "半调波点"
        case .stripes: return "编织斜纹"
        case .wave: return "丝绒波纹"
        case .graphite: return "胶囊黑曜"
        case .erase: return "同色擦除"
        case .mist: return "雾白"
        case .solid: return "自选色"
        }
    }

    public var usesPatternSize: Bool {
        self == .mosaic || self == .halftone || self == .stripes || self == .wave
    }
    public var usesSurroundings: Bool { self != .graphite && self != .solid }
}

public struct PrivacyMaskAppearance: Codable, Hashable, Sendable {
    public var style: PrivacyMaskStyle = .frosted
    public var patternSize: Double = 8
    public var rgb: UInt32 = 0x46566C
    public var showsLabel: Bool = false

    public init(style: PrivacyMaskStyle = .frosted, patternSize: Double = 8, rgb: UInt32 = 0x46566C,
                showsLabel: Bool = false) {
        self.style = style
        self.patternSize = patternSize
        self.rgb = rgb
        self.showsLabel = showsLabel
    }

    private enum CodingKeys: String, CodingKey {
        case style, patternSize, rgb, showsLabel
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        style = try container.decodeIfPresent(PrivacyMaskStyle.self, forKey: .style) ?? .frosted
        patternSize = try container.decodeIfPresent(Double.self, forKey: .patternSize) ?? 8
        rgb = try container.decodeIfPresent(UInt32.self, forKey: .rgb) ?? 0x46566C
        showsLabel = try container.decodeIfPresent(Bool.self, forKey: .showsLabel) ?? false
    }
}

public enum PrivacyMask {
    /// Maximum distance in document points from the protected rectangle to the end of the fade.
    public static let feather: CGFloat = 5
    public static let samplingOutset: CGFloat = 8

    public static func shortLabel(for label: String?) -> String {
        guard let raw = label?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else {
            return "脱敏"
        }
        switch raw {
        case "内网 IP 和端口": return "内网 IP"
        case "Token、API Key 和密钥": return "密钥"
        case "大陆手机号": return "手机号"
        case "座机号码": return "座机"
        case "账号和密码": return "密码"
        case "身份证号": return "身份证"
        case "银行卡号": return "银行卡"
        case "详细地址": return "地址"
        case "二维码和条形码": return "二维码"
        default: return raw
        }
    }

    public static func draw(_ rect: CGRect, appearance: PrivacyMaskAppearance, in context: CGContext,
                            patch: CGImage? = nil, label: String? = nil) {
        guard !rect.isEmpty else { return }
        let effectBounds = rect.insetBy(dx: -feather, dy: -feather)
        let solidFill = appearance.style == .solid ? appearance.rgb : 0x1E2532
        let fill = patch == nil ? color(solidFill) : CGColor(gray: 1, alpha: 1)

        context.saveGState()
        context.setBlendMode(.normal)
        context.setAlpha(1)
        context.clip(to: effectBounds)
        context.beginTransparencyLayer(auxiliaryInfo: nil)
        context.setShouldAntialias(true)
        // Each round outline expands outward from the protected rectangle. Feather
        // width stays the same at different zoom levels and backing scales.
        context.setBlendMode(.copy)
        for index in stride(from: 8, through: 1, by: -1) {
            let progress = CGFloat(index) / 9
            let expansion = feather * progress
            let opacity = 1 - progress * progress * (3 - 2 * progress)
            let outline = rect.insetBy(dx: -expansion, dy: -expansion)
            let radius = min(expansion * 1.8, 5, min(outline.width, outline.height) / 2)
            context.setFillColor(fill.copy(alpha: opacity) ?? fill)
            context.addPath(CGPath(roundedRect: outline, cornerWidth: radius, cornerHeight: radius, transform: nil))
            context.fillPath()
        }

        // Keep every pixel in the protected rectangle opaque, including the corners.
        context.setShouldAntialias(false)
        context.setFillColor(fill)
        context.fill(rect)

        if let patch {
            context.setShouldAntialias(true)
            context.setBlendMode(.sourceIn)
            context.interpolationQuality = .high
            context.saveGState()
            context.translateBy(x: effectBounds.minX, y: effectBounds.maxY)
            context.scaleBy(x: 1, y: -1)
            context.draw(patch, in: CGRect(origin: .zero, size: effectBounds.size))
            context.restoreGState()
        } else if appearance.style == .graphite {
            // Sleek Obsidian Pill gradient + subtle top specular edge inside the feathered mask.
            context.setShouldAntialias(true)
            context.setBlendMode(.sourceIn)
            if let gradient = CGGradient(
                colorsSpace: colorSpace,
                colors: [color(0x2B3445), color(0x161C26)] as CFArray,
                locations: [0, 1]
            ) {
                context.drawLinearGradient(
                    gradient,
                    start: CGPoint(x: effectBounds.midX, y: effectBounds.minY),
                    end: CGPoint(x: effectBounds.midX, y: effectBounds.maxY),
                    options: []
                )
            }
            context.setBlendMode(.sourceAtop)
            context.setFillColor(CGColor(colorSpace: colorSpace, components: [1, 1, 1, 0.14])!)
            context.fill(CGRect(x: rect.minX, y: rect.minY, width: rect.width, height: min(1.5, rect.height * 0.2)))
        }
        context.endTransparencyLayer()

        if appearance.showsLabel, rect.width >= 30, rect.height >= 11 {
            drawStamp(shortLabel(for: label), in: rect, appearance: appearance, patch: patch, context: context)
        }
        context.restoreGState()
    }

    private static func drawStamp(_ text: String, in rect: CGRect, appearance: PrivacyMaskAppearance,
                                  patch: CGImage?, context: CGContext) {
        let isDark: Bool
        switch appearance.style {
        case .graphite:
            isDark = true
        case .solid:
            let r = Double((appearance.rgb >> 16) & 255)
            let g = Double((appearance.rgb >> 8) & 255)
            let b = Double(appearance.rgb & 255)
            isDark = (0.21 * r + 0.72 * g + 0.07 * b) < 138
        default:
            isDark = isPatchDark(patch)
        }

        let fontSize = min(11, max(7.5, rect.height * 0.56))
        let font = CTFontCreateWithName("PingFangSC-Semibold" as CFString, fontSize, nil)
        let fgColor = isDark
            ? CGColor(colorSpace: colorSpace, components: [0.95, 0.97, 1.0, 0.94])!
            : CGColor(colorSpace: colorSpace, components: [0.18, 0.24, 0.34, 0.92])!
        let pillBg = isDark
            ? CGColor(colorSpace: colorSpace, components: [0.06, 0.09, 0.15, 0.52])!
            : CGColor(colorSpace: colorSpace, components: [1.0, 1.0, 1.0, 0.76])!

        let display = "🔒 " + text
        let attrs: [NSAttributedString.Key: Any] = [
            NSAttributedString.Key(kCTFontAttributeName as String): font,
            NSAttributedString.Key(kCTForegroundColorAttributeName as String): fgColor
        ]
        let line = CTLineCreateWithAttributedString(NSAttributedString(string: display, attributes: attrs))
        var ascent: CGFloat = 0
        var descent: CGFloat = 0
        var leading: CGFloat = 0
        let textWidth = CGFloat(CTLineGetTypographicBounds(line, &ascent, &descent, &leading))
        let textHeight = ascent + descent
        let pillW = min(rect.width - 2, textWidth + 8)
        let pillH = min(rect.height - 1, textHeight + 3)
        guard pillW >= 18, pillH >= 9, textWidth <= rect.width - 4 else { return }

        let pillRect = CGRect(
            x: rect.midX - pillW / 2,
            y: rect.midY - pillH / 2,
            width: pillW,
            height: pillH
        )
        context.saveGState()
        context.clip(to: rect)
        context.setShouldAntialias(true)
        context.setFillColor(pillBg)
        let radius = min(pillH / 2, 4.5)
        context.addPath(CGPath(roundedRect: pillRect, cornerWidth: radius, cornerHeight: radius, transform: nil))
        context.fillPath()

        // EditCanvasView / EditDocument uses a flipped (top-left origin) CGContext.
        let baselineY = pillRect.midY + (ascent - descent) / 2
        context.textMatrix = CGAffineTransform(scaleX: 1, y: -1)
        context.textPosition = CGPoint(x: pillRect.midX - textWidth / 2, y: baselineY)
        CTLineDraw(line, context)
        context.restoreGState()
    }

    private static func isPatchDark(_ patch: CGImage?) -> Bool {
        guard let patch, let provider = patch.dataProvider, let data = provider.data as Data?,
              patch.width > 0, patch.height > 0 else { return false }
        let cx = patch.width / 2
        let cy = patch.height / 2
        let offset = cy * patch.bytesPerRow + cx * 4
        guard offset + 2 < data.count else { return false }
        let lum = 0.21 * Double(data[offset]) + 0.72 * Double(data[offset + 1]) + 0.07 * Double(data[offset + 2])
        return lum < 138
    }

    /// Reconstruct an opaque low-resolution patch using only pixels outside all covered regions.
    public static func backgroundPatch(around bounds: CGRect, in image: CGImage, appearance: PrivacyMaskAppearance,
                                       scale: CGFloat = 1, excluding masks: [CGRect] = []) -> CGImage? {
        guard appearance.style.usesSurroundings, !bounds.isEmpty else { return nil }
        let bounds = bounds.integral
        let imageBounds = CGRect(x: 0, y: 0, width: image.width, height: image.height)
        let effect = bounds.insetBy(dx: -feather * scale, dy: -feather * scale)
        let patternSize = min(max(appearance.patternSize.isFinite ? appearance.patternSize : 8, 3), 24)
        let highDetail = appearance.style == .mosaic || appearance.style == .halftone
            || appearance.style == .stripes || appearance.style == .wave
        let rawStep = highDetail ? max(1.0, min(effect.width, effect.height) / 256.0) : (2.0 * scale)
        let step = max(1.0, rawStep)
        let width = min(256, max(1, Int(ceil(effect.width / step))))
        let height = min(256, max(1, Int(ceil(effect.height / step))))
        guard let output = bitmap(width: width, height: height), let data = output.data else { return nil }
        let depth = min(samplingOutset * scale, max(2, bounds.height * 0.28)).rounded(.up)

        func sample(_ strip: CGRect, horizontal: Bool) -> [SIMD3<Double>]? {
            let strip = strip.intersection(imageBounds)
            guard !strip.isEmpty, !masks.contains(where: { $0.integral.intersects(strip) }),
                  let crop = image.cropping(to: strip),
                  let sample = bitmap(width: horizontal ? width : 1, height: horizontal ? 1 : height),
                  let data = sample.data else { return nil }
            sample.interpolationQuality = .high
            sample.draw(crop, in: CGRect(x: 0, y: 0, width: sample.width, height: sample.height))
            let pixels = data.assumingMemoryBound(to: UInt8.self)
            let stride = horizontal ? 4 : sample.bytesPerRow
            return (0..<(horizontal ? width : height)).map { i in
                let pixel = pixels + i * stride
                return SIMD3(Double(pixel[0]), Double(pixel[1]), Double(pixel[2]))
            }
        }

        let above = sample(CGRect(x: effect.minX, y: bounds.minY - depth, width: effect.width, height: depth), horizontal: true)
        let below = sample(CGRect(x: effect.minX, y: bounds.maxY, width: effect.width, height: depth), horizontal: true)
        let left = sample(CGRect(x: bounds.minX - depth, y: effect.minY, width: depth, height: effect.height), horizontal: false)
        let right = sample(CGRect(x: bounds.maxX, y: effect.minY, width: depth, height: effect.height), horizontal: false)

        let top = above ?? below
        let bottom = below ?? above
        let leading = left ?? right
        let trailing = right ?? left
        let across = bounds.height / (bounds.width + bounds.height)
        let neutral = SIMD3<Double>(226, 232, 240)
        let pixels = data.assumingMemoryBound(to: UInt8.self)

        let cellPx = max(4.0, patternSize * scale)
        for y in 0..<height {
            let py = effect.minY + (Double(y) + 0.5) * effect.height / Double(height)
            let v = min(1, max(0, (py - bounds.minY) / bounds.height))
            let line = exp(-pow((v - 0.5) / 0.34, 2))
            for x in 0..<width {
                let px = effect.minX + (Double(x) + 0.5) * effect.width / Double(width)
                let u = min(1, max(0, (px - bounds.minX) / bounds.width))
                let vertical = top.map { $0[x] * (1 - v) + (bottom?[x] ?? $0[x]) * v }
                let horizontal = leading.map { $0[y] * (1 - u) + (trailing?[y] ?? $0[y]) * u }
                let base = interpolate(vertical, horizontal, weight: across) ?? neutral
                let luminance = base.x * 0.21 + base.y * 0.72 + base.z * 0.07
                let isDark = luminance < 135
                let edge = min(1, min(u, 1 - u) / 0.14)
                let interior = min(1, min(v, 1 - v) / 0.18) * edge
                var color = base

                switch appearance.style {
                case .frosted:
                    // Liquid Frost: luminous frosted glass tint + subtle top specular highlight.
                    let target = isDark ? SIMD3<Double>(56, 70, 92) : SIMD3<Double>(224, 233, 246)
                    let blend = 0.58 * (0.45 + 0.55 * interior)
                    color = base * (1 - blend) + target * blend
                    let topSheen = max(0, 1 - v * 2.8) * (isDark ? 24.0 : 18.0) * edge
                    let bottomShade = max(0, (v - 0.65) * 2.2) * (isDark ? -12.0 : -10.0) * edge
                    color += SIMD3<Double>(repeating: topSheen + bottomShade)

                case .mosaic:
                    // Crystal Pixel: crisp modern tiled bricks with subtle 1px mortar seams and cool accents.
                    let lx = px - effect.minX
                    let ly = py - effect.minY
                    let bx = Int(floor(lx / cellPx))
                    let by = Int(floor(ly / cellPx))
                    let fx = (lx / cellPx) - floor(lx / cellPx)
                    let fy = (ly / cellPx) - floor(ly / cellPx)
                    let mortarWidth = min(0.16, max(0.07, 1.15 * scale / cellPx))
                    let isMortar = fx < mortarWidth || fy < mortarWidth
                    let palette: [SIMD3<Double>] = isDark
                        ? [SIMD3(48, 62, 86), SIMD3(36, 48, 68), SIMD3(58, 76, 108), SIMD3(42, 55, 78)]
                        : [SIMD3(226, 232, 240), SIMD3(203, 213, 225), SIMD3(219, 234, 254), SIMD3(224, 231, 255)]
                    let hash = abs((bx &* 73) ^ (by &* 31) ^ ((bx &+ by) &* 17)) % palette.count
                    let brick = palette[hash]
                    let tinted = base * 0.25 + brick * 0.75
                    if isMortar {
                        color = isDark ? tinted * 0.72 : tinted * 0.65 + SIMD3<Double>(255, 255, 255) * 0.35
                    } else {
                        color = tinted
                    }

                case .halftone:
                    // Halftone Dots: clean staggered dual-tone circular micro-dot matrix.
                    let spacing = max(5.0 * scale, cellPx)
                    let baseTint = isDark ? SIMD3<Double>(30, 38, 54) : SIMD3<Double>(237, 242, 248)
                    color = base * 0.30 + baseTint * 0.70
                    let gx = (px - effect.minX) / spacing
                    let gy = (py - effect.minY) / spacing
                    let dx1 = gx - (floor(gx) + 0.5)
                    let dy1 = gy - (floor(gy) + 0.5)
                    let d1 = sqrt(dx1 * dx1 + dy1 * dy1)
                    let gx2 = gx + 0.5
                    let gy2 = gy + 0.5
                    let dx2 = gx2 - (floor(gx2) + 0.5)
                    let dy2 = gy2 - (floor(gy2) + 0.5)
                    let d2 = sqrt(dx2 * dx2 + dy2 * dy2)
                    let dot1 = max(0, min(1, (0.24 - d1) / 0.08))
                    let dot2 = max(0, min(1, (0.20 - d2) / 0.08))
                    let dotColor1 = isDark ? SIMD3<Double>(148, 163, 184) : SIMD3<Double>(100, 116, 139)
                    let dotColor2 = isDark ? SIMD3<Double>(56, 189, 248) : SIMD3<Double>(99, 102, 241)
                    if dot1 > 0 { color = color * (1 - dot1 * 0.52) + dotColor1 * (dot1 * 0.52) }
                    if dot2 > 0 { color = color * (1 - dot2 * 0.36) + dotColor2 * (dot2 * 0.36) }

                case .stripes:
                    // Refined Hatch: crisp anti-aliased 45° diagonal lines over clean adaptive base.
                    let pitch = max(5.5 * scale, cellPx * 0.9)
                    let baseTint = isDark ? SIMD3<Double>(30, 41, 59) : SIMD3<Double>(241, 245, 249)
                    color = base * 0.28 + baseTint * 0.72
                    let diag = ((px - effect.minX) + (py - effect.minY)) / pitch
                    let frac = diag - floor(diag)
                    let dist = min(abs(frac - 0.5), min(frac, 1 - frac))
                    // Smooth anti-aliased band around frac in [0, 0.30]
                    let stripe = frac < 0.28 ? 1.0 : (frac < 0.36 ? (0.36 - frac) / 0.08 : (frac > 0.92 ? (frac - 0.92) / 0.08 : 0.0))
                    let lineColor = isDark ? SIMD3<Double>(148, 163, 184) : SIMD3<Double>(100, 116, 139)
                    let strength = stripe * (isDark ? 0.34 : 0.28)
                    color = color * (1 - strength) + lineColor * strength
                    _ = dist

                case .wave:
                    // Silk Wave: gentle flowing wave contour over adaptive soft backdrop.
                    let wavelength = max(6.0 * scale, cellPx * 1.1)
                    let baseTint = isDark ? SIMD3<Double>(39, 50, 68) : SIMD3<Double>(232, 239, 248)
                    let waveShift = sin((px - effect.minX) / (wavelength * 1.8)) * (wavelength * 0.45)
                    let crest = sin(((py - effect.minY) + waveShift) * .pi * 2.0 / wavelength)
                    let blend = 0.68
                    color = base * (1 - blend) + baseTint * blend
                    let amp = (isDark ? 16.0 : 12.0) * crest * (0.4 + 0.6 * line)
                    color += SIMD3<Double>(amp * 0.85, amp * 0.95, amp * 1.1)

                case .mist:
                    let shift = (255 - luminance) * line * edge * 0.14
                    color += SIMD3<Double>(repeating: shift)

                case .erase, .graphite, .solid:
                    break
                }

                let pixel = pixels + y * output.bytesPerRow + x * 4
                for channel in 0..<3 {
                    pixel[channel] = UInt8(min(255, max(0, color[channel].rounded())))
                }
                pixel[3] = 255
            }
        }
        return output.makeImage()
    }

    private static func interpolate(_ vertical: SIMD3<Double>?, _ horizontal: SIMD3<Double>?,
                                    weight: Double) -> SIMD3<Double>? {
        if let vertical, let horizontal { return vertical * (1 - weight) + horizontal * weight }
        return vertical ?? horizontal
    }

    public static func flattened(_ image: CGImage, covering rects: [CGRect]) throws -> CGImage {
        guard !rects.isEmpty else { return image }
        guard let context = bitmap(width: image.width, height: image.height) else {
            throw PrivacyScanError.imageProcessingFailed
        }
        context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        context.translateBy(x: 0, y: CGFloat(image.height))
        context.scaleBy(x: 1, y: -1)
        context.setBlendMode(.copy)
        context.setShouldAntialias(false)
        context.setFillColor(color(0))
        context.fill(rects.map(\.integral))
        guard let result = context.makeImage() else { throw PrivacyScanError.imageProcessingFailed }
        return result
    }

    private static let colorSpace = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()

    private static func color(_ rgb: UInt32) -> CGColor {
        CGColor(red: CGFloat((rgb >> 16) & 255) / 255, green: CGFloat((rgb >> 8) & 255) / 255,
                blue: CGFloat(rgb & 255) / 255, alpha: 1)
    }

    private static func bitmap(width: Int, height: Int) -> CGContext? {
        CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
                  space: colorSpace,
                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    }
}
