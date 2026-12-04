import CoreGraphics
import Foundation
import os
import Vision

public struct PrivacyScanResult {
    public let findings: [PrivacyFinding]
    let text: [PrivacyTextLocation]
    let matches: [PrivacyTextMatch]
    let imageBounds: CGRect

    func finding(for match: PrivacyTextMatch) -> PrivacyFinding {
        text[match.line].finding(for: match, inside: imageBounds)
    }
}

struct PrivacyTextLocation {
    let candidate: VNRecognizedText
    let tile: CGRect
    let line: PrivacyTextLine

    func promotingDeterministic(_ match: PrivacyTextMatch, settings: PrivacySettings) -> PrivacyTextMatch {
        // High-certainty patterns (masked/known secrets, private IPs, emails, checksum-verified IDs)
        // identify the same sensitive value in alternative OCR candidates.
        guard let rule = PrivacyRule.allCases.first(where: { $0.title == match.label }),
              settings[rule] == .automatic,
              let range = Range(match.range, in: line.normalized) else { return match }
        let value = String(line.normalized[range])
        let deterministic: Bool
        switch rule {
        case .token:
            deterministic = TextRules.isHighConfidenceToken(value)
        case .privateIP:
            deterministic = TextRules.isPrivateIPv4(value) || TextRules.isPrivateIPv6(value)
        case .email:
            deterministic = value.contains("@") && value.contains(".")
        case .identity:
            deterministic = TextRules.isIdentity(value.filter { !$0.isWhitespace && !"-‐–".contains($0) }.uppercased())
        default:
            deterministic = false
        }
        guard deterministic else { return match }
        return PrivacyTextMatch(label: match.label, line: match.line, range: match.range, covered: true)
    }

    func finding(for match: PrivacyTextMatch, inside imageBounds: CGRect) -> PrivacyFinding {
        let proportional = PrivacyScanner.proportionalSlice(range: match.range, in: line.normalized, line: line.rect)
        var fragment = Range(match.range, in: candidate.string).flatMap { range in
            (try? candidate.boundingBox(for: range)).map { PrivacyScanner.pixels($0.boundingBox, in: tile) }
        }
        if let box = fragment,
           match.range.length < line.normalized.utf16.count,
           let proportional,
           box.width >= line.rect.width * 0.96,
           proportional.width < line.rect.width * 0.72 {
            // Vision occasionally returns the whole line box for a sub-range; avoid blanking neighboring text.
            fragment = proportional
        } else if fragment == nil || fragment?.isEmpty == true || (fragment.map { !$0.intersects(line.rect) } ?? true) {
            fragment = proportional
        }
        if var box = fragment, !box.isEmpty, box.intersects(line.rect) {
            let totalUnits = line.normalized.utf16.count
            // Vision's boundingBox(for:) can truncate before spaces/semicolons on long Cookie/Address lines.
            if match.range.location == 0, box.minX > line.rect.minX + 4 {
                box = CGRect(x: line.rect.minX, y: box.minY, width: box.maxX - line.rect.minX, height: box.height)
            }
            if NSMaxRange(match.range) == totalUnits, box.maxX < line.rect.maxX - 4 {
                box = CGRect(x: box.minX, y: box.minY, width: line.rect.maxX - box.minX, height: box.height)
            }
            fragment = box
        }
        let rect = PrivacyScanner.coverageRect(fragment: fragment, line: line.rect, inside: imageBounds)
        return PrivacyFinding(label: match.label, bounds: rect, isCovered: match.covered)
    }
}

public enum PrivacyScanner {
    private static let queue = DispatchQueue(label: "com.sensnap.privacy-scan", qos: .userInitiated)

    public static func scan(_ image: CGImage, settings: PrivacySettings) async throws -> [PrivacyFinding] {
        try await inspect(image, settings: settings, includeText: false).findings
    }

    public static func inspect(_ image: CGImage, settings: PrivacySettings, includeText: Bool) async throws -> PrivacyScanResult {
        let cancellation = OSAllocatedUnfairLock(initialState: false)
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                queue.async {
                    continuation.resume(with: Result {
                        try scanImage(image, settings: settings, includeText: includeText,
                                      cancelled: { cancellation.withLock { $0 } })
                    })
                }
            }
        } onCancel: {
            cancellation.withLock { $0 = true }
        }
    }

    private static func scanImage(_ image: CGImage, settings: PrivacySettings, includeText: Bool,
                                  cancelled: () -> Bool) throws -> PrivacyScanResult {
        if cancelled() { throw CancellationError() }
        let suffixes = settings.domainSuffixes
        let readsText = includeText || PrivacyRule.allCases.contains {
            !$0.isVisual && settings[$0] != .off && ($0 != .internalDomain || !suffixes.isEmpty)
        } || settings.customRules.contains { $0.mode != .off }
        let scansFaces = settings[.face] != .off
        let scansCodes = settings[.barcode] != .off
        let imageBounds = CGRect(x: 0, y: 0, width: image.width, height: image.height)
        guard readsText || scansFaces || scansCodes else {
            return PrivacyScanResult(findings: [], text: [], matches: [], imageBounds: imageBounds)
        }
        let rules = try TextRules(settings: settings)
        let textTiles = textTileRects(width: image.width, height: image.height)
        let visualTiles = tileRects(width: image.width, height: image.height)
        var textLocations: [PrivacyTextLocation] = []
        var alternatives: [Int: PrivacyTextLocation] = [:]
        var findings: [PrivacyFinding] = []

        if readsText {
            for rect in textTiles {
                if cancelled() { throw CancellationError() }
                try autoreleasepool {
                    guard let patch = textTiles.count == 1 ? image : image.cropping(to: rect) else {
                        throw PrivacyScanError.imageProcessingFailed
                    }
                    let text = VNRecognizeTextRequest()
                    text.recognitionLevel = .accurate
                    text.usesLanguageCorrection = false
                    text.automaticallyDetectsLanguage = false
                    // Default Vision minimumTextHeight (~0.031) skips small 10-14px UI text on 1080p/2K screens.
                    text.minimumTextHeight = 0.004
                    let supported = try text.supportedRecognitionLanguages()
                    let languages = ["zh-Hans", "en-US"].filter(supported.contains)
                    if !languages.isEmpty { text.recognitionLanguages = languages }
                    let textPatch = upscaledForText(patch) ?? patch
                    try VNImageRequestHandler(cgImage: textPatch).perform([text])
                    for observation in text.results ?? [] {
                        let candidates = observation.topCandidates(3)
                        guard let candidate = candidates.first, !candidate.string.isEmpty else { continue }
                        let bounds = pixels(observation.boundingBox, in: rect)
                        // Keep a complete line from either side of a vertical tile seam.
                        if (rect.minY > 0 && bounds.minY < rect.minY + 2)
                            || (rect.maxY < imageBounds.maxY && bounds.maxY > rect.maxY - 2) { continue }
                        // Drop short fragments clipped by an internal horizontal tile seam;
                        // the overlapping neighbor tile contains the intact line.
                        let touchesInternalXSeam = (rect.minX > 0 && bounds.minX < rect.minX + 2)
                            || (rect.maxX < imageBounds.maxX && bounds.maxX > rect.maxX - 2)
                        if touchesInternalXSeam && bounds.width < 220 { continue }
                        func location(_ text: VNRecognizedText) -> PrivacyTextLocation {
                            PrivacyTextLocation(candidate: text, tile: rect,
                                                line: .init(text: text.string, rect: bounds, confidence: text.confidence))
                        }
                        if let alternative = candidates.dropFirst().first(where: {
                            $0.confidence >= 0.2 && $0.string != candidate.string
                        }) {
                            alternatives[textLocations.count] = location(alternative)
                        }
                        textLocations.append(location(candidate))
                    }
                }
            }
        }

        if scansCodes || scansFaces {
            for rect in visualTiles {
                if cancelled() { throw CancellationError() }
                try autoreleasepool {
                    guard let patch = visualTiles.count == 1 ? image : image.cropping(to: rect) else {
                        throw PrivacyScanError.imageProcessingFailed
                    }
                    let codes = VNDetectBarcodesRequest()
                    let faces = VNDetectFaceRectanglesRequest()
                    let visualRequests: [VNRequest] = [scansCodes ? codes : nil, scansFaces ? faces : nil].compactMap { $0 }
                    try VNImageRequestHandler(cgImage: patch).perform(visualRequests)
                    if scansCodes {
                        for observation in codes.results ?? [] {
                            appendVisual(.barcode, rect: pixels(observation.boundingBox, in: rect), confidence: observation.confidence)
                        }
                    }
                    if scansFaces {
                        for observation in faces.results ?? [] {
                            appendVisual(.face, rect: pixels(observation.boundingBox, in: rect), confidence: observation.confidence)
                        }
                    }
                }
            }
        }

        if cancelled() { throw CancellationError() }
        let lines = textLocations.map(\.line)
        let matches = try rules.matches(in: lines, cancelled: cancelled)
        for match in matches {
            if cancelled() { throw CancellationError() }
            let location = textLocations[match.line]
            findings.append(location.finding(for: location.promotingDeterministic(match, settings: settings), inside: imageBounds))
        }
        if !alternatives.isEmpty {
            let alternateLines = lines.enumerated().map { alternatives[$0.offset]?.line ?? $0.element }
            for match in try rules.matches(in: alternateLines, includeCustom: false, cancelled: cancelled) {
                guard let alternate = alternatives[match.line] else { continue }
                let suggestion = PrivacyTextMatch(label: match.label, line: match.line, range: match.range, covered: false)
                findings.append(alternate.finding(for: alternate.promotingDeterministic(suggestion, settings: settings), inside: imageBounds))
            }
        }
        return PrivacyScanResult(findings: coalesced(findings.filter { !$0.bounds.isEmpty }),
                                 text: includeText ? textLocations : [], matches: includeText ? matches : [],
                                 imageBounds: imageBounds)

        func appendVisual(_ rule: PrivacyRule, rect: CGRect, confidence: Float) {
            let margin = rule == .face ? max(rect.width, rect.height) * 0.18 : max(4, min(rect.width, rect.height) * 0.06)
            let padded = padding(rect, amount: margin, inside: imageBounds)
            guard !padded.isEmpty else { return }
            findings.append(.init(label: rule.title, bounds: padded,
                                  isCovered: settings[rule] == .automatic && confidence >= 0.5))
        }
    }

    /// Overlapping bands keep visual detections near a seam at original resolution.
    static func tileRects(width: Int, height: Int) -> [CGRect] {
        let tileSide = 2_048
        let overlap = 192
        func bands(_ length: Int) -> [Range<Int>] {
            var bands: [Range<Int>] = []
            var start = 0
            while start < length {
                let end = min(start + tileSide, length)
                bands.append(start..<end)
                if end == length { break }
                start = end - overlap
            }
            return bands
        }
        // Preserve one horizontal pass for ordinary screenshots. Very wide strips
        // need overlap along x as well to retain small faces and codes in Vision.
        let columns = width >= tileSide * 2 && width >= 3 * height ? bands(width) : [0..<width]
        return bands(height).flatMap { rows in
            columns.map { CGRect(x: $0.lowerBound, y: rows.lowerBound, width: $0.count, height: rows.count) }
        }
    }

    /// 2D overlapping tiles keep small 10-13px UI text inside Vision's internal detector resolution
    /// on wide 1080p/2K/Retina screens instead of shrinking the entire screen into a single pass.
    static func textTileRects(width: Int, height: Int) -> [CGRect] {
        let maxSinglePassSide = 1_200
        let tileSide = 1_024
        let overlap = 256
        func spans(_ total: Int) -> [(Int, Int)] {
            guard total > maxSinglePassSide else { return [(0, total)] }
            var result: [(Int, Int)] = []
            var start = 0
            while start < total {
                if start + tileSide >= total {
                    result.append((max(0, total - tileSide), min(tileSide, total)))
                    break
                }
                result.append((start, tileSide))
                start += tileSide - overlap
            }
            return result
        }
        var rects: [CGRect] = []
        for (y, h) in spans(height) {
            for (x, w) in spans(width) {
                rects.append(CGRect(x: x, y: y, width: w, height: h))
            }
        }
        return rects
    }

    fileprivate static func pixels(_ rect: CGRect, in tile: CGRect) -> CGRect {
        CGRect(x: tile.minX + rect.minX * tile.width, y: tile.minY + (1 - rect.maxY) * tile.height,
               width: rect.width * tile.width, height: rect.height * tile.height)
    }

    /// Upscale 1x screenshots, cropped regions, and 1080p video frames 2x so small 10-13px UI text
    /// (IPs, emails, keys) is legible to Vision without doubling already-Retina captures.
    private static func upscaledForText(_ image: CGImage) -> CGImage? {
        let width = image.width
        let height = image.height
        guard width >= 16, height >= 16,
              max(width, height) <= 2_100,
              width * height <= 2_400_000 else { return nil }
        let targetWidth = width * 2
        let targetHeight = height * 2
        let colorSpace = image.colorSpace ?? CGColorSpaceCreateDeviceRGB()
        guard let context = CGContext(
            data: nil,
            width: targetWidth,
            height: targetHeight,
            bitsPerComponent: 8,
            bytesPerRow: 0,
            space: colorSpace.model == .rgb ? colorSpace : CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { return nil }
        context.interpolationQuality = .high
        context.draw(image, in: CGRect(x: 0, y: 0, width: targetWidth, height: targetHeight))
        return context.makeImage()
    }

    static func proportionalSlice(range: NSRange, in text: String, line: CGRect) -> CGRect? {
        guard !line.isEmpty, range.length > 0 else { return nil }
        let ns = text as NSString
        let totalUnits = ns.length
        guard totalUnits > 0 else { return nil }
        let startUnit = max(0, min(range.location, totalUnits))
        let endUnit = max(startUnit, min(NSMaxRange(range), totalUnits))
        guard endUnit > startUnit else { return nil }
        if startUnit == 0 && endUnit == totalUnits { return line }

        var totalWeight: CGFloat = 0
        var startWeight: CGFloat = 0
        var endWeight: CGFloat = 0
        for index in 0..<totalUnits {
            let unit = ns.character(at: index)
            let weight: CGFloat
            if unit >= 0x2E80 {
                weight = 1.85
            } else if let scalar = UnicodeScalar(unit), " .,:;il|!1'\"`\t".unicodeScalars.contains(scalar) {
                weight = 0.55
            } else {
                weight = 1.0
            }
            if index < startUnit { startWeight += weight }
            if index < endUnit { endWeight += weight }
            totalWeight += weight
        }
        guard totalWeight > 0, endWeight > startWeight else { return nil }
        let x = line.minX + (startWeight / totalWeight) * line.width
        let width = ((endWeight - startWeight) / totalWeight) * line.width
        return CGRect(x: x, y: line.minY, width: max(1, width), height: line.height)
    }

    static func coverageRect(fragment: CGRect?, line: CGRect, inside bounds: CGRect) -> CGRect {
        // Vision's word bounds can be tighter vertically than the observed text line.
        let slice: CGRect
        if let fragment, !fragment.isEmpty, fragment.intersects(line) {
            slice = fragment.union(CGRect(x: fragment.minX, y: line.minY, width: fragment.width, height: line.height))
        } else {
            slice = line
        }
        return padding(slice, amount: max(3, line.height * 0.15), inside: bounds)
    }

    fileprivate static func padding(_ rect: CGRect, amount: CGFloat, inside bounds: CGRect) -> CGRect {
        let padded = rect.insetBy(dx: -amount, dy: -amount).integral.intersection(bounds)
        return padded.isNull ? .zero : padded
    }

    private static func coalesced(_ findings: [PrivacyFinding]) -> [PrivacyFinding] {
        var rows: [PrivacyFinding] = []
        for finding in findings.sorted(by: { $0.bounds.minY < $1.bounds.minY }) {
            let rect = finding.bounds
            if let index = rows.indices.reversed().prefix(30).first(where: { index in
                let previous = rows[index]
                guard previous.label == finding.label else { return false }
                let other = previous.bounds
                let overlap = rect.intersection(other)
                return !overlap.isNull && overlap.width * overlap.height >= 0.65 * min(rect.width * rect.height, other.width * other.height)
            }) {
                let previous = rows[index]
                rows[index] = .init(label: finding.label, bounds: previous.bounds.union(rect),
                                    isCovered: previous.isCovered || finding.isCovered)
            } else {
                rows.append(finding)
            }
        }
        return rows
    }
}
